//! Route Explorer launches on the current desktop. Only paths cross processes.
//! The destination UI thread owns all tab lookups, edits and activation.
use super::*;
use std::{
    ffi::{OsString, c_void},
    os::windows::ffi::{OsStrExt, OsStringExt},
    ptr,
};

pub(super) const COPY_DATA: u32 = 0x004a;
pub(super) const TIMER: usize = 32;
const SUBMIT: usize = 0x4d4b0101;
const QUERY: usize = 0x4d4b0102;
const ACTIVATE: usize = 0x4d4b0103;
const ACCEPTED: usize = 1;
const ABSENT: usize = 2;
const MAX_UNITS: usize = 32_768;
const MAX_FILES: usize = 1024;
const ACTIVE: windows_core::PCWSTR = windows_core::w!("Maker.OpenFiles.v1.Active");

#[repr(C)]
struct CopyData {
    tag: usize,
    bytes: u32,
    data: *const u16,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateMutexW(attributes: *const c_void, owner: i32, name: *const u16) -> Handle;
    fn WaitForSingleObject(handle: Handle, millis: u32) -> u32;
    fn ReleaseMutex(handle: Handle) -> i32;
    fn CloseHandle(handle: Handle) -> i32;
    fn QueryPerformanceCounter(value: *mut i64) -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn SetPropW(window: Handle, name: *const u16, data: Handle) -> i32;
    fn GetPropW(window: Handle, name: *const u16) -> Handle;
    fn RemovePropW(window: Handle, name: *const u16) -> Handle;
    fn FindWindowExW(parent: Handle, after: Handle, class: *const u16, title: *const u16)
    -> Handle;
    fn GetWindowThreadProcessId(window: Handle, pid: *mut u32) -> u32;
    fn AllowSetForegroundWindow(pid: u32) -> i32;
    fn IsIconic(window: Handle) -> i32;
    fn ShowWindow(window: Handle, how: i32) -> i32;
    fn FlashWindow(window: Handle, invert: i32) -> i32;
    fn SendMessageTimeoutW(
        window: Handle,
        message: u32,
        wp: usize,
        lp: isize,
        flags: u32,
        timeout: u32,
        result: *mut usize,
    ) -> isize;
}

// Explorer can start one process per selected file. Serialize discovery only until
// the first window can accept messages, never for the lifetime of that window.
pub(super) struct Startup(Handle);

impl Startup {
    pub(super) fn acquire() -> io::Result<Self> {
        let name = windows_core::w!("Local\\Maker.OpenFiles.v1.Startup");
        unsafe {
            let handle = CreateMutexW(ptr::null(), 0, name.as_ptr());
            if handle == 0 {
                return Err(io::Error::last_os_error());
            }
            match WaitForSingleObject(handle, 5000) {
                0 | 0x80 => Ok(Self(handle)), // acquired, including an abandoned mutex
                status => {
                    let error = if status == 0x102 {
                        io::ErrorKind::TimedOut.into()
                    } else {
                        io::Error::last_os_error()
                    };
                    CloseHandle(handle);
                    Err(error)
                }
            }
        }
    }
}

impl Drop for Startup {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}

pub(super) fn file_request(paths: &[PathBuf]) -> bool {
    !paths.is_empty() && paths.iter().all(|p| !archive::supported(p) && !p.is_dir())
}

pub(super) fn mark_active(window: Handle) {
    let mut counter = 0;
    unsafe {
        QueryPerformanceCounter(&mut counter);
        SetPropW(window, ACTIVE.as_ptr(), counter as Handle);
    }
}

pub(super) fn forget(window: Handle) {
    unsafe { RemovePropW(window, ACTIVE.as_ptr()) };
}

fn windows_by_recency() -> Vec<Handle> {
    let class: Vec<u16> = WINDOW_CLASS.encode_utf16().chain([0]).collect();
    let mut windows = Vec::new();
    let mut window = 0;
    loop {
        window = unsafe { FindWindowExW(0, window, class.as_ptr(), ptr::null()) };
        if window == 0 {
            break;
        }
        let active = unsafe { GetPropW(window, ACTIVE.as_ptr()) };
        if active != 0 && unsafe { IsWindowVisible(window) } != 0 {
            windows.push((active, window));
        }
    }
    windows.sort_by_key(|&(active, _)| std::cmp::Reverse(active));
    windows.into_iter().map(|(_, window)| window).collect()
}

fn allow_activation(window: Handle) {
    let mut pid = 0;
    unsafe {
        if GetWindowThreadProcessId(window, &mut pid) != 0 {
            AllowSetForegroundWindow(pid);
        }
    }
}

fn send_paths(window: Handle, tag: usize, units: &[u16]) -> io::Result<usize> {
    if units.is_empty() || units.len() > MAX_UNITS {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let packet = CopyData {
        tag,
        bytes: size_of_val(units) as u32,
        data: units.as_ptr(),
    };
    let mut result = 0;
    // SMTO_BLOCK | SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT. Queries must not
    // leave another Maker window frozen if a peer isn't pumping messages.
    let sent = unsafe {
        SendMessageTimeoutW(
            window,
            COPY_DATA,
            0,
            &packet as *const _ as isize,
            0x23,
            if tag == QUERY { 300 } else { 2000 },
            &mut result,
        )
    };
    if sent == 0 {
        let error = io::Error::last_os_error();
        return Err(if error.raw_os_error() == Some(0) {
            io::ErrorKind::TimedOut.into()
        } else {
            error
        });
    }
    match result {
        ACCEPTED | ABSENT => Ok(result),
        _ => Err(io::Error::from_raw_os_error(170)), // ERROR_BUSY
    }
}

fn encode(paths: &[PathBuf]) -> Vec<u16> {
    paths
        .iter()
        .flat_map(|p| p.as_os_str().encode_wide().chain([0]))
        .collect()
}

fn decode(units: &[u16]) -> Option<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for path in units.strip_suffix(&[0])?.split(|&u| u == 0) {
        let path = PathBuf::from(OsString::from_wide(path));
        if paths.len() == MAX_FILES || !path.is_absolute() || archive::supported(&path) {
            return None;
        }
        paths.push(path);
    }
    Some(paths)
}

pub(super) fn forward(paths: &[PathBuf]) -> io::Result<bool> {
    let Some(&window) = windows_by_recency().first() else {
        return Ok(false);
    };
    let paths = paths
        .iter()
        .map(std::path::absolute)
        .collect::<io::Result<Vec<_>>>()?;
    allow_activation(window);
    send_paths(window, SUBMIT, &encode(&paths))?;
    Ok(true)
}

// SAFETY: called only from the window procedure for WM_COPYDATA. Windows
// marshals the packet for the duration of this call. Never retain its pointers.
pub(super) unsafe fn receive(window: Handle, lp: isize) -> isize {
    let Some(packet) = (unsafe { (lp as *const CopyData).as_ref() }) else {
        return 0;
    };
    let bytes = packet.bytes as usize;
    if !matches!(packet.tag, SUBMIT | QUERY | ACTIVATE)
        || bytes == 0
        || bytes > MAX_UNITS * 2
        || !bytes.is_multiple_of(2)
        || packet.data.is_null()
        || !packet.data.is_aligned()
    {
        return 0;
    }
    let units = unsafe { std::slice::from_raw_parts(packet.data, bytes / 2) };
    let Some(paths) = decode(units) else { return 0 };
    with_app(|app| {
        if app.window != window {
            return 0;
        }
        if packet.tag == SUBMIT {
            return usize::from(app.queue_external_files(paths).is_ok());
        }
        let [path] = paths.as_slice() else { return 0 };
        if app.find_open_path(path).is_none() {
            return ABSENT;
        }
        if packet.tag == ACTIVATE {
            // Finish the synchronous exchange before restoring/focusing a
            // window owned by a different input queue.
            return usize::from(app.enqueue(paths, 1).is_ok());
        }
        ACCEPTED
    })
    .unwrap_or_default() as isize
}

impl App {
    pub(super) fn queue_external_files(&mut self, paths: Vec<PathBuf>) -> io::Result<()> {
        // Combine adjacent Explorer launches before changing foreground windows.
        self.enqueue(paths, 75)
    }

    fn enqueue(&mut self, paths: Vec<PathBuf>, delay: u32) -> io::Result<()> {
        if self.pending_files.len() + paths.len() > MAX_FILES {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        if unsafe { SetTimer(self.window, TIMER, delay, 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        self.pending_files.extend(paths);
        Ok(())
    }

    fn raise_for_file(&self) {
        unsafe {
            if IsIconic(self.window) != 0 {
                ShowWindow(self.window, 9); // SW_RESTORE
            }
            if SetForegroundWindow(self.window) == 0 && GetForegroundWindow() != self.window {
                FlashWindow(self.window, 1);
            }
        }
        self.focus_editor();
    }

    pub(super) fn open_pending_files(&mut self) {
        unsafe { KillTimer(self.window, TIMER) };
        let paths = std::mem::take(&mut self.pending_files);
        if paths.is_empty() {
            return;
        }
        let mut peers = windows_by_recency();
        peers.retain(|&w| w != self.window);
        if let Err(error) = self.route_files(paths, &peers) {
            self.show_error(error);
        }
    }

    fn route_files(&mut self, paths: Vec<PathBuf>, peers: &[Handle]) -> io::Result<()> {
        let selection = select_files(paths, |path| {
            if self.find_open_path(path).is_some() {
                return Ok(Some(self.window));
            }
            if !peers.is_empty() {
                let units = encode(std::slice::from_ref(path));
                for &peer in peers {
                    if send_paths(peer, QUERY, &units)? == ACCEPTED {
                        return Ok(Some(peer));
                    }
                }
            }
            Ok(None)
        })?;
        let files = match selection {
            Selection::Existing(owner, path) if owner != self.window => {
                allow_activation(owner);
                if send_paths(owner, ACTIVATE, &encode(std::slice::from_ref(&path)))? == ACCEPTED {
                    return Ok(());
                }
                // The other window closed this tab after answering the query.
                vec![path]
            }
            Selection::Existing(_, path) => {
                if let Some(index) = self.find_open_path(&path) {
                    self.activate(index, true);
                }
                Vec::new()
            }
            Selection::New(files) => files,
        };
        for path in files {
            if let Err(error) = self.open_path_with_svg_preview(&path, true, self.active_new_tab())
            {
                self.show_error(error);
            }
        }
        self.raise_for_file();
        Ok(())
    }
}

#[derive(Debug, PartialEq)]
enum Selection {
    Existing(Handle, PathBuf),
    New(Vec<PathBuf>),
}

fn select_files(
    paths: Vec<PathBuf>,
    owner: impl Fn(&PathBuf) -> io::Result<Option<Handle>>,
) -> io::Result<Selection> {
    let mut files = Vec::new();
    let mut last = None;
    for path in paths {
        if let Some(window) = owner(&path)? {
            last = Some(Selection::Existing(window, path));
        } else {
            files.push(path);
        }
    }
    if files.is_empty()
        && let Some(existing) = last
    {
        return Ok(existing);
    }
    Ok(Selection::New(files))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explorer_packets_require_complete_absolute_paths() {
        let files = [
            PathBuf::from(r"C:\코드 😄\a b.js"),
            PathBuf::from(r"D:\글.md"),
        ];
        let packet = encode(&files);
        assert_eq!(decode(&packet).as_deref(), Some(files.as_slice()));
        assert!(decode(&packet[..packet.len() - 1]).is_none());
        for invalid in ["", "relative.md", r"C:\folder\a.zip"] {
            assert!(decode(&encode(&[invalid.into()])).is_none());
        }
        assert!(!file_request(&[]));
        assert!(!file_request(&[std::env::temp_dir()]));
    }

    #[test]
    fn mixed_selection_prefers_new_files_then_last_existing_owner() -> io::Result<()> {
        let a = PathBuf::from("first.md");
        let b = PathBuf::from("second.md");
        let js = PathBuf::from("file.js");
        let rs = PathBuf::from("file.rs");
        let owner = |p: &PathBuf| {
            Ok(if p == &a {
                Some(1)
            } else if p == &b {
                Some(2)
            } else {
                None
            })
        };
        assert_eq!(
            select_files(vec![js.clone(), a.clone(), rs.clone(), b.clone()], owner)?,
            Selection::New(vec![js, rs])
        );
        assert_eq!(
            select_files(vec![b.clone(), a.clone()], owner)?,
            Selection::Existing(1, a.clone())
        );
        assert_eq!(
            select_files(vec![a.clone(), b.clone()], owner)?,
            Selection::Existing(2, b.clone())
        );
        Ok(())
    }

    #[test]
    fn external_files_keep_the_preview_and_existing_edits() -> io::Result<()> {
        let _ole = Ole::init()?;
        let class = "MakerExternalFilesTest";
        setup(class, window_proc)?;
        chrome::register()?;
        terminal::register()?;
        let window = main_window(class)?;
        let mut app = App::new(window)?;
        app.detached = true;
        let [one, two] = ["미리 보기", "다른 파일"].map(|name| {
            std::env::temp_dir().join(format!("maker-open-{}-{name}.md", std::process::id()))
        });
        fs::write(&one, "first")?;
        fs::write(&two, "second")?;
        app.preview_path(&one, true)?;
        app.route_files(vec![two.clone(), one.clone()], &[])?;
        assert_eq!(app.documents.len(), 2);
        assert!(app.documents[0].transient);
        assert!(!app.documents[1].transient);
        assert_eq!(app.active, Some(1));
        let editor = app.editor().unwrap();
        app.insert(editor, "unsaved");
        let text = editor_text(editor);
        let cursor = selection(editor).end;
        app.activate(0, false);
        app.route_files(vec![two.clone()], &[])?;
        assert_eq!(app.documents.len(), 2);
        assert_eq!(app.editor(), Some(editor));
        assert_eq!(editor_text(editor), text);
        assert_eq!(selection(editor).end, cursor);
        assert!(app.documents[1].modified());
        unsafe { DestroyWindow(window) };
        fs::remove_file(one)?;
        fs::remove_file(two)
    }
}
