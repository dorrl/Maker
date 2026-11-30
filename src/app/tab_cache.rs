use super::*;
use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    os::windows::fs::OpenOptionsExt,
    sync::atomic::AtomicU64,
};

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

pub(super) struct Text {
    file: File,
    pub selection: Selection,
    pub scroll: Point,
}

impl Text {
    fn store(editor: Handle) -> io::Result<Self> {
        let mut file = file()?;
        file.write_all(editor_text(editor).as_bytes())?;
        let selection = selection(editor);
        let mut scroll = Point::default();
        send(editor, EM_GETSCROLLPOS, 0, &mut scroll as *mut _ as isize);
        Ok(Self {
            file,
            selection,
            scroll,
        })
    }

    pub fn load(&self) -> io::Result<String> {
        let mut file = &self.file;
        file.seek(SeekFrom::Start(0))?;
        let mut text = String::new();
        file.read_to_string(&mut text)?;
        Ok(text)
    }
}

impl App {
    pub(super) fn schedule_tab_cache(&self) {
        unsafe { SetTimer(self.window, TIMER, 1800, 0) };
    }

    pub(super) fn suspend_hidden_tabs(&mut self) {
        unsafe { KillTimer(self.window, TIMER) };
        let visible: HashSet<_> = self.visible_documents().collect();
        for (index, doc) in self.documents.iter_mut().enumerate() {
            if visible.contains(&index) {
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
            let source = cache.load()?;
            let editor = doc.editor;
            let selection = cache.selection;
            let scroll = cache.scroll;
            let mask = send(editor, EM_SETEVENTMASK, 0, 0);
            set_editor_text(editor, &source);
            send(editor, EM_EMPTYUNDOBUFFER, 0, 0);
            send(editor, EM_SETMODIFY, 0, 0);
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
        assert_eq!(editor_text(editor), source);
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
