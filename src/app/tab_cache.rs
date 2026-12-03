use super::*;
use std::{
    fs::{File, OpenOptions},
    io::Write,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    sync::atomic::AtomicU64,
};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CloseHandle(handle: Handle) -> i32;
    fn CreateFileMappingW(
        file: Handle,
        attributes: *const std::ffi::c_void,
        protect: u32,
        size_high: u32,
        size_low: u32,
        name: *const u16,
    ) -> Handle;
    fn MapViewOfFile(
        mapping: Handle,
        access: u32,
        offset_high: u32,
        offset_low: u32,
        bytes: usize,
    ) -> *mut std::ffi::c_void;
    fn UnmapViewOfFile(address: *const std::ffi::c_void) -> i32;
}

pub(super) const TIMER: usize = 16;
pub(super) const MIN_BYTES: usize = 128 * 1024;

pub(super) fn file() -> io::Result<File> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let temp = std::env::temp_dir();
    let mut options = OpenOptions::new();
    options
        .create_new(true)
        .read(true)
        .write(true)
        .access_mode(0xc001_0000) // GENERIC_READ | GENERIC_WRITE | DELETE
        .share_mode(0)
        .custom_flags(0x0c00_0000); // FILE_FLAG_DELETE_ON_CLOSE | FILE_FLAG_SEQUENTIAL_SCAN
    loop {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("Maker-tab-{}-{id}.tmp", std::process::id());
        match options.open(temp.join(name)) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            result => return result,
        }
    }
}

#[derive(Debug)]
pub(super) struct Mapped {
    address: std::ptr::NonNull<u8>,
    bytes: usize,
    file: File,
}

// Cache files are private to Maker and their mapped contents are immutable.
unsafe impl Send for Mapped {}
unsafe impl Sync for Mapped {}

impl Mapped {
    pub fn store(bytes: &[u8]) -> io::Result<Self> {
        let mut file = file()?;
        file.write_all(bytes)?;
        Self::open(file, bytes.len())
    }

    pub fn open(file: File, bytes: usize) -> io::Result<Self> {
        if bytes == 0 || bytes > isize::MAX as usize || file.metadata()?.len() < bytes as u64 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid cache length",
            ));
        }
        let mapping = unsafe {
            CreateFileMappingW(
                file.as_raw_handle() as Handle,
                std::ptr::null(),
                2,
                0,
                0,
                std::ptr::null(),
            )
        };
        if mapping == 0 {
            return Err(io::Error::last_os_error());
        }
        let address = unsafe { MapViewOfFile(mapping, 4, 0, 0, bytes) };
        let error = address.is_null().then(io::Error::last_os_error);
        unsafe { CloseHandle(mapping) };
        if let Some(error) = error {
            return Err(error);
        }
        Ok(Self {
            address: std::ptr::NonNull::new(address.cast()).unwrap(),
            bytes,
            file,
        })
    }

    pub fn bytes(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.address.as_ptr(), self.bytes) }
    }

    pub fn backing_file(&self) -> io::Result<File> {
        self.file.try_clone()
    }

    fn utf16(&self) -> &[u16] {
        let bytes = self.bytes();
        // Windows maps views on page boundaries and every bit pattern is valid for u16.
        unsafe { std::slice::from_raw_parts(bytes.as_ptr().cast(), bytes.len() / size_of::<u16>()) }
    }
}

impl Drop for Mapped {
    fn drop(&mut self) {
        unsafe { UnmapViewOfFile(self.address.as_ptr().cast()) };
    }
}

#[derive(Clone)]
pub(super) enum SavedText {
    Memory(Arc<[u16]>),
    File(Arc<Mapped>),
}

impl SavedText {
    pub fn capture(editor: Handle) -> Self {
        let bytes = editor_size(editor) * size_of::<u16>();
        if bytes >= MIN_BYTES
            && let Ok(file) = store_editor(editor)
            && let Ok(mapped) = Mapped::open(file, bytes)
        {
            return Self::File(Arc::new(mapped));
        }
        Self::Memory(editor_utf16(editor).into())
    }

    pub fn from_units(units: Vec<u16>) -> Self {
        if units.len() >= MIN_BYTES / size_of::<u16>() {
            if let Ok(mapped) = Mapped::store(utf16_bytes(&units)) {
                return Self::File(Arc::new(mapped));
            }
        }
        Self::Memory(units.into())
    }

    pub fn matches(&self, editor: Handle) -> bool {
        let units = match self {
            Self::Memory(units) => units,
            Self::File(mapped) => mapped.utf16(),
        };
        editor_matches(editor, units)
    }
}

fn utf16_bytes(units: &[u16]) -> &[u8] {
    // u16 has no padding and the view cannot outlive the slice.
    unsafe { std::slice::from_raw_parts(units.as_ptr().cast(), std::mem::size_of_val(units)) }
}

fn store_editor(editor: Handle) -> io::Result<File> {
    let mut file = file()?;
    visit_editor_utf16(editor, |units| file.write_all(utf16_bytes(units)))?;
    Ok(file)
}

pub(super) struct Text {
    file: File,
    pub selection: Selection,
    pub scroll: Point,
}

impl Text {
    fn store(editor: Handle) -> io::Result<Self> {
        let file = store_editor(editor)?;
        let selection = selection(editor);
        let mut scroll = Point::default();
        send(editor, EM_GETSCROLLPOS, 0, &mut scroll as *mut _ as isize);
        Ok(Self {
            file,
            selection,
            scroll,
        })
    }

    fn map(&self) -> io::Result<Mapped> {
        let file = self.file.try_clone()?;
        Mapped::open(file, self.file.metadata()?.len() as usize)
    }

    fn source(mapped: &Mapped) -> String {
        String::from_utf16_lossy(mapped.utf16()).replace('\r', "\n")
    }
}

impl App {
    pub(super) fn schedule_tab_cache(&self) {
        unsafe { SetTimer(self.window, TIMER, 1800, 0) };
    }

    pub(super) fn suspend_hidden_tabs(&mut self) {
        unsafe { KillTimer(self.window, TIMER) };
        if self.layout_resizing {
            self.schedule_tab_cache();
            return;
        }
        let visible: HashSet<_> = self.visible_documents().collect();
        for (index, doc) in self.documents.iter_mut().enumerate() {
            if visible.contains(&index) {
                if let Some(view) = &mut doc.audio {
                    let _ = view.page_samples();
                }
                continue;
            }
            if let Some(view) = &mut doc.audio {
                let _ = view.suspend();
            } else if let Some(view) = &mut doc.image {
                let _ = view.suspend_raster();
            } else if doc.path.is_some()
                && doc.cached_text.is_none()
                && doc.source_visible()
                && doc.data_view.is_none()
                && !doc.is_preview()
                && !doc.modified()
                && send(doc.editor, EM_CANUNDO, 0, 0) == 0
                && send(doc.editor, EM_CANREDO, 0, 0) == 0
                && editor_size(doc.editor) >= MIN_BYTES / 2
                && let Ok(cache) = Text::store(doc.editor)
            {
                let mask = send(doc.editor, EM_SETEVENTMASK, 0, 0);
                set_editor_text(doc.editor, "");
                send(doc.editor, EM_SETMODIFY, 0, 0);
                send(doc.editor, EM_SETEVENTMASK, 0, mask);
                doc.highlighting = None;
                doc.colored_view = None;
                doc.saved_text = None;
                doc.cached_text = Some(cache);
            }
        }
    }

    pub(super) fn wake_tab(&mut self, index: usize) -> io::Result<()> {
        let doc = &mut self.documents[index];
        if let Some(view) = &mut doc.audio {
            view.wake()?;
        }
        if let Some(view) = &mut doc.image {
            view.wake_raster()?;
        }
        if let Some(cache) = &doc.cached_text {
            let saved = cache.map()?;
            let source = Text::source(&saved);
            let editor = doc.editor;
            let selection = cache.selection;
            let scroll = cache.scroll;
            let mask = send(editor, EM_SETEVENTMASK, 0, 0);
            set_editor_text(editor, &source);
            send(editor, EM_EMPTYUNDOBUFFER, 0, 0);
            send(editor, EM_SETMODIFY, 0, 0);
            doc.saved_text = Some(SavedText::File(Arc::new(saved)));
            doc.cached_text = None;
            self.format(index, true);
            select(editor, selection.start, selection.end);
            send(editor, EM_SETSCROLLPOS, 0, &scroll as *const _ as isize);
            send(editor, EM_SETEVENTMASK, 0, mask);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inactive_text_restores_source_selection_and_live_undo() -> io::Result<()> {
        let _ole = Ole::init()?;
        let class = "MakerTabCacheTest";
        setup(class, window_proc)?;
        chrome::register()?;
        terminal::register()?;
        let window = main_window(class)?;
        let mut app = App::new(window)?;
        let source = "한글 😀 and some text\n".repeat(8500);
        app.add_document(
            Some(PathBuf::from("inactive.txt")),
            "inactive.txt".into(),
            &source,
            Encoding::default(),
        )?;
        let editor = app.documents[0].editor;
        select(editor, 12, 17);
        app.new_document()?;
        app.suspend_hidden_tabs();
        assert!(app.documents[0].cached_text.is_some());
        assert_eq!(editor_size(editor), 0);
        app.activate(0, false);
        assert!(app.documents[0].cached_text.is_none());
        let restored = editor_text(editor);
        let matching = restored
            .chars()
            .zip(source.chars())
            .take_while(|(actual, expected)| actual == expected)
            .count();
        assert!(
            restored == source,
            "text differs at character {matching}: actual {:?}, expected {:?}",
            restored.chars().nth(matching),
            source.chars().nth(matching),
        );
        assert!(
            app.documents[0]
                .saved_text
                .as_ref()
                .unwrap()
                .matches(editor)
        );
        assert_eq!(selection(editor), Selection { start: 12, end: 17 });
        app.insert(editor, "draft");
        app.activate(1, false);
        app.suspend_hidden_tabs();
        assert!(app.documents[0].cached_text.is_none());
        assert_ne!(send(editor, EM_CANUNDO, 0, 0), 0);
        unsafe { DestroyWindow(window) };
        Ok(())
    }
}
