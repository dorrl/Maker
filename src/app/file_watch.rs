use super::*;
use std::{
    collections::HashMap,
    ffi::{OsString, c_void},
    os::windows::ffi::{OsStrExt, OsStringExt},
    time::{Duration, Instant, SystemTime},
};

pub(super) const TIMER: usize = 31;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Stamp {
    bytes: u64,
    modified: SystemTime,
    created: Option<SystemTime>,
}

impl Stamp {
    fn read(path: &Path) -> io::Result<Option<Self>> {
        match path.metadata() {
            Ok(meta) if meta.is_file() => Ok(Some(Self {
                bytes: meta.len(),
                modified: meta.modified()?,
                created: meta.created().ok(),
            })),
            Ok(_) => Ok(None),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }
}

#[repr(C)]
#[derive(Default)]
struct Overlapped {
    internal: usize,
    transferred: usize,
    offset: [u32; 2],
    event: Handle,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateFileW(
        path: *const u16,
        access: u32,
        share: u32,
        security: *const c_void,
        disposition: u32,
        flags: u32,
        template: Handle,
    ) -> Handle;
    fn ReadDirectoryChangesW(
        directory: Handle,
        buffer: *mut u32,
        length: u32,
        subtree: i32,
        filter: u32,
        bytes: *mut u32,
        overlapped: *mut Overlapped,
        completion: *const c_void,
    ) -> i32;
    fn GetOverlappedResult(
        file: Handle,
        overlapped: *mut Overlapped,
        bytes: *mut u32,
        wait: i32,
    ) -> i32;
    fn CancelIoEx(file: Handle, overlapped: *mut Overlapped) -> i32;
    fn CloseHandle(handle: Handle) -> i32;
}

struct Directory {
    path: PathBuf,
    subtree: bool,
    handle: Handle,
    // Windows owns these addresses until the outstanding read completes.
    buffer: Box<[u32]>,
    io: Box<Overlapped>,
    pending: bool,
    rename_from: Option<PathBuf>,
}

#[derive(Default)]
struct Changes {
    paths: HashSet<PathBuf>,
    structure: HashSet<PathBuf>,
    renames: Vec<(PathBuf, PathBuf)>,
    rescan: bool,
    lost_events: bool,
}

impl Directory {
    fn open(path: PathBuf, subtree: bool) -> io::Result<Self> {
        let name: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        let handle = unsafe {
            // FILE_LIST_DIRECTORY, share read/write/delete, directory and overlapped I/O.
            CreateFileW(name.as_ptr(), 1, 7, std::ptr::null(), 3, 0x4200_0000, 0)
        };
        if handle == -1 {
            return Err(io::Error::last_os_error());
        }
        let mut directory = Self {
            path,
            subtree,
            handle,
            buffer: vec![0; 8192].into_boxed_slice(),
            io: Box::default(),
            pending: false,
            rename_from: None,
        };
        directory.start()?;
        Ok(directory)
    }

    fn start(&mut self) -> io::Result<()> {
        *self.io = Overlapped::default();
        self.pending = unsafe {
            ReadDirectoryChangesW(
                self.handle,
                self.buffer.as_mut_ptr(),
                std::mem::size_of_val(&*self.buffer) as u32,
                i32::from(self.subtree),
                0x5b, // File and directory names, size, last write and creation.
                std::ptr::null_mut(),
                &mut *self.io,
                std::ptr::null(),
            )
        } != 0;
        if self.pending {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    fn poll(&mut self, changes: &mut Changes) -> bool {
        let mut bytes = 0;
        let complete = unsafe { GetOverlappedResult(self.handle, &mut *self.io, &mut bytes, 0) };
        if complete == 0 {
            match io::Error::last_os_error().raw_os_error() {
                Some(996) => return true, // ERROR_IO_INCOMPLETE
                Some(1022) => bytes = 0,  // ERROR_NOTIFY_ENUM_DIR
                _ => {
                    self.pending = false;
                    changes.lost_events = true;
                    return false;
                }
            }
        }
        self.pending = false;
        if bytes == 0 {
            changes.lost_events = true;
            self.rename_from = None;
        }
        let mut offset = 0;
        while offset + 3 <= bytes as usize / 4 {
            let next = self.buffer[offset] as usize / 4;
            let action = self.buffer[offset + 1];
            let units = self.buffer[offset + 2] as usize / 2;
            let words = units.div_ceil(2);
            if (offset + 3) * 4 + units * 2 > bytes as usize {
                break;
            }
            let name: Vec<_> = self.buffer[offset + 3..offset + 3 + words]
                .iter()
                .flat_map(|&word| [word as u16, (word >> 16) as u16])
                .take(units)
                .collect();
            let path = self.path.join(OsString::from_wide(&name));
            if action != 3 {
                changes.structure.insert(path.clone());
            }
            match action {
                4 => self.rename_from = Some(path.clone()),
                5 => {
                    if let Some(before) = self.rename_from.take() {
                        changes.renames.push((before, path.clone()));
                    }
                }
                _ => self.rename_from = None,
            }
            changes.paths.insert(path);
            if next < 3 {
                break;
            }
            offset += next;
        }
        if self.start().is_err() {
            changes.lost_events = true;
            return false;
        }
        true
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        unsafe {
            if self.pending {
                CancelIoEx(self.handle, &mut *self.io);
                GetOverlappedResult(self.handle, &mut *self.io, &mut 0, 1);
            }
            CloseHandle(self.handle);
        }
    }
}

#[derive(Default)]
pub(super) struct Watcher {
    directories: Vec<Directory>,
    wanted: HashMap<PathBuf, bool>,
    retry_at: Option<Instant>,
    tree_dirty: bool,
    pending: Changes,
    settle_at: Option<Instant>,
}

impl Watcher {
    fn sync(&mut self, wanted: HashMap<PathBuf, bool>) {
        if self.wanted == wanted
            && (self.directories.len() == wanted.len()
                || self.retry_at.is_some_and(|at| Instant::now() < at))
        {
            return;
        }
        self.wanted = wanted;
        self.directories
            .retain(|watch| self.wanted.get(&watch.path) == Some(&watch.subtree));
        self.retry_at = None;
        for (path, &subtree) in &self.wanted {
            if !self.directories.iter().any(|watch| &watch.path == path) {
                match Directory::open(path.clone(), subtree) {
                    Ok(watch) => self.directories.push(watch),
                    Err(_) => self.retry_at = Some(Instant::now() + Duration::from_secs(1)),
                }
            }
        }
    }

    fn poll(&mut self) -> Changes {
        let now = Instant::now();
        let mut next = Changes::default();
        self.directories.retain_mut(|watch| watch.poll(&mut next));
        if self.directories.len() != self.wanted.len() && self.retry_at.is_none_or(|at| at <= now) {
            self.sync(self.wanted.clone());
            next.lost_events = true;
        }
        // Give rename pairs and editors that atomically replace files a chance to finish.
        if !next.paths.is_empty() && self.settle_at.is_none() {
            self.settle_at = Some(now + Duration::from_millis(65));
        }
        self.pending.paths.extend(next.paths);
        self.pending.structure.extend(next.structure);
        self.pending.renames.extend(next.renames);
        self.pending.lost_events |= next.lost_events;
        if self.settle_at.is_none_or(|at| now >= at) {
            self.settle_at = None;
            std::mem::take(&mut self.pending)
        } else {
            Changes::default()
        }
    }
}

fn under(path: &Path, parent: &Path) -> bool {
    path.ancestors().any(|ancestor| same_path(ancestor, parent))
}

impl Document {
    pub(super) fn capture_disk_stamp(&mut self) {
        self.disk_stamp = self
            .path
            .as_deref()
            .and_then(|path| Stamp::read(path).ok().flatten());
        self.failed_disk_stamp = None;
        self.external_change = false;
    }

    fn watch_path(&self) -> Option<&Path> {
        (!self.is_preview())
            .then_some(self.path.as_deref())
            .flatten()
    }

    fn has_disk_edits(&self) -> bool {
        self.modified()
            || self.audio.as_ref().is_some_and(audio_view::View::busy)
            || self
                .data_view
                .as_ref()
                .is_some_and(data_view::View::editing_tree)
    }
}

impl App {
    pub(super) fn sync_file_watches(&mut self) {
        let mut wanted = HashMap::new();
        for folder in self.watched_folders() {
            wanted.insert(folder.to_owned(), true);
            if let Some(parent) = folder.parent() {
                wanted.entry(parent.to_owned()).or_insert(false);
            }
        }
        for path in self.documents.iter().filter_map(Document::watch_path) {
            if let Some(parent) = path.parent()
                && !wanted
                    .iter()
                    .any(|(folder, subtree)| *subtree && under(parent, folder))
            {
                wanted.entry(parent.to_owned()).or_insert(false);
                if let Some(ancestor) = parent.parent() {
                    wanted.entry(ancestor.to_owned()).or_insert(false);
                }
            }
        }
        self.file_watch.sync(wanted);
    }

    fn watched_folders(&self) -> impl Iterator<Item = &Path> {
        self.root.as_deref().into_iter().chain(
            self.documents
                .iter()
                .filter_map(|doc| doc.browser.as_ref())
                .chain(self.secondary_browser.iter())
                .filter_map(browser::Browser::folder),
        )
    }

    pub(super) fn file_watch_tick(&mut self) {
        self.sync_file_watches();
        let mut changes = self.file_watch.poll();
        changes.paths.extend(
            self.documents
                .iter()
                .filter(|doc| doc.external_change && !doc.has_disk_edits())
                .filter_map(|doc| doc.path.clone()),
        );
        self.apply_disk_changes(changes);
    }

    pub(super) fn codex_disk_changes(&mut self, paths: HashSet<PathBuf>) {
        self.apply_disk_changes(Changes {
            paths,
            rescan: true,
            ..Changes::default()
        });
    }

    fn apply_disk_changes(&mut self, changes: Changes) {
        if changes.paths.is_empty() && !changes.rescan && !changes.lost_events {
            self.refresh_watched_tree();
            return;
        }
        let focus = unsafe { GetFocus() };
        let mut changed = false;
        for (before, after) in changes.renames {
            if !same_path(&before, &after) && before.exists() {
                continue;
            }
            if self
                .root
                .as_deref()
                .is_some_and(|root| under(root, &before))
                || self
                    .documents
                    .iter()
                    .filter_map(Document::watch_path)
                    .any(|path| under(path, &before))
                || self.expanded.iter().any(|path| under(path, &before))
                || self.watched_folders().any(|path| under(path, &before))
                || self
                    .explorer_selection
                    .as_deref()
                    .is_some_and(|path| under(path, &before))
            {
                self.follow_disk_rename(&before, &after);
                changed = true;
            }
        }
        for index in (0..self.documents.len()).rev() {
            let doc = &self.documents[index];
            let Some(path) = doc.watch_path() else {
                continue;
            };
            if !changed
                && !changes.rescan
                && !changes.lost_events
                && !changes.paths.iter().any(|affected| under(path, affected))
            {
                continue;
            }
            match Stamp::read(path) {
                Ok(Some(stamp)) if Some(stamp) != doc.disk_stamp => {
                    if Some(stamp) == doc.failed_disk_stamp {
                        continue;
                    }
                    match self.apply_disk_stamp(index, stamp) {
                        Ok(updated) => changed |= updated,
                        Err(error) => {
                            if matches!(error.raw_os_error(), Some(32 | 33)) {
                                self.file_watch
                                    .pending
                                    .paths
                                    .insert(self.documents[index].path.clone().unwrap());
                                self.file_watch.settle_at =
                                    Some(Instant::now() + Duration::from_millis(350));
                            } else {
                                self.documents[index].failed_disk_stamp = Some(stamp);
                                self.report(&error.to_string());
                            }
                        }
                    }
                }
                Ok(None) if doc.disk_stamp.is_some() && !doc.has_disk_edits() => {
                    self.remove_document(index, false);
                    changed = true;
                }
                Ok(None) if doc.disk_stamp.is_some() => self.mark_disk_conflict(index),
                Ok(_) if doc.external_change => self.documents[index].external_change = false,
                Err(_) | Ok(_) => {}
            }
        }
        if changed {
            self.layout();
            self.update_status();
            self.queue_session_save();
            if focus != 0
                && focus != unsafe { GetFocus() }
                && is_child(self.window, focus)
                && is_shown(focus)
            {
                unsafe { SetFocus(focus) };
            }
        }
        let visible_change = changes.structure.iter().any(|path| {
            self.root.as_deref().is_some_and(|root| {
                same_path(path, root)
                    || path.parent().is_some_and(|parent| {
                        same_path(parent, root) || self.expanded.contains(parent)
                    })
            })
        });
        if changes.rescan || changes.lost_events || visible_change {
            self.file_watch.tree_dirty = true;
        }
        if !changes.structure.is_empty() || changes.lost_events || changes.rescan {
            self.refresh_watched_browsers(
                &changes.structure,
                changes.lost_events || changes.rescan,
            );
        }
        self.refresh_watched_tree();
        let in_workspace = |path: &Path| {
            self.root.as_deref().is_some_and(|root| {
                path.strip_prefix(root).is_ok_and(|relative| {
                    relative.parent().is_none_or(|parent| {
                        !parent.components().any(|part| {
                            text::skipped_directory(&part.as_os_str().to_string_lossy())
                        })
                    }) && !relative
                        .components()
                        .any(|part| part.as_os_str().eq_ignore_ascii_case(".git"))
                })
            })
        };
        let file_index_changed = changes.structure.iter().any(|path| in_workspace(path));
        if changes.rescan || changed || changes.paths.iter().any(|path| in_workspace(path)) {
            self.request_git_refresh();
        }
        if changes.rescan || changes.lost_events || changed || file_index_changed {
            self.files_stale = true;
            if self.mode == Some(Mode::Quick) {
                self.refresh_file_index();
                self.show_files(&caption(self.query));
            }
        }
    }

    fn refresh_watched_tree(&mut self) {
        if self.file_watch.tree_dirty && self.is_tree() && !self.explorer_editing() {
            self.file_watch.tree_dirty = false;
            self.explorer_top = send(self.list, LB_GETTOPINDEX, 0, 0).max(0) as usize;
            self.show_files("");
        }
    }

    fn follow_disk_rename(&mut self, before: &Path, after: &Path) {
        let rebase = |path: &Path| explorer::rebase(path, before, after);
        if let Some(root) = self.root.as_deref().and_then(rebase) {
            self.root = Some(root);
            self.navigation = navigation::Navigation::default();
        }
        if let Some(updated) = self.explorer_selection.as_deref().and_then(rebase) {
            self.explorer_selection = Some(updated);
        }
        self.rebase_watched_browsers(rebase);
        self.rebase_explorer_paths(before, after);
        self.sync_file_watches();
    }

    fn mark_disk_conflict(&mut self, index: usize) {
        if !self.documents[index].external_change {
            self.documents[index].external_change = true;
            self.report(&i18n::message(
                "file.changed_on_disk",
                std::slice::from_ref(&self.documents[index].label),
            ));
        }
    }

    fn apply_disk_stamp(&mut self, index: usize, stamp: Stamp) -> io::Result<bool> {
        let doc = &self.documents[index];
        if doc.has_disk_edits() {
            self.mark_disk_conflict(index);
            return Ok(false);
        }
        let path = doc.path.clone().unwrap();
        if doc.audio.is_some() {
            self.reload_external_audio(index, &path)?;
        } else if doc.video.is_some() {
            self.reload_external_video(index, stamp.bytes)?;
        } else if doc.image.as_ref().is_some_and(|view| !view.svg) {
            self.reload_external_image(index, &path)?;
        } else {
            self.reload_external_text(index, &path)?;
        }
        let doc = &mut self.documents[index];
        doc.disk_stamp = Some(stamp);
        doc.failed_disk_stamp = None;
        doc.external_change = false;
        Ok(true)
    }

    fn reload_external_text(&mut self, index: usize, path: &Path) -> io::Result<()> {
        let (source, encoding) = text::read(path)?;
        if source.len() > 64 * 1024 * 1024 {
            return Err(io::Error::other(i18n::text(
                "ui.maker.opens.text.files.up.to.64",
            )));
        }
        self.wake_tab(index)?;
        let doc = &mut self.documents[index];
        doc.encoding = encoding;
        let editor = doc.editor;
        if editor_text(editor) == source {
            return Ok(());
        }
        let range = selection(editor);
        let mut scroll = Point::default();
        send(editor, EM_GETSCROLLPOS, 0, &mut scroll as *mut _ as isize);
        doc.auto_pairs.clear();
        doc.highlighting = None;
        doc.indent = editor_input::Indentation::detect(&source, self.settings.spaces);
        doc.revision = doc.revision.wrapping_add(1);
        let events = send(editor, EM_GETEVENTMASK, 0, 0);
        send(editor, EM_SETEVENTMASK, 0, 0);
        set_editor_text(editor, &source);
        send(editor, EM_EMPTYUNDOBUFFER, 0, 0);
        send(editor, EM_SETMODIFY, 0, 0);
        doc.saved_text = Some(tab_cache::SavedText::capture(editor));
        doc.dirty = false;
        let end = editor_size(editor) as i32;
        select(editor, range.start.min(end), range.end.min(end));
        send(editor, EM_SETSCROLLPOS, 0, &scroll as *const _ as isize);
        send(editor, EM_SETEVENTMASK, 0, events);
        self.refresh_external_data_view(index);
        self.format(index, true);
        self.schedule_tab_cache();
        Ok(())
    }

    pub(super) fn confirm_disk_write(&mut self, index: usize) -> io::Result<bool> {
        let doc = &self.documents[index];
        let Some(path) = doc.watch_path() else {
            return Ok(true);
        };
        let stamp = Stamp::read(path)?;
        if stamp == doc.disk_stamp && !doc.external_change {
            return Ok(true);
        }
        if !doc.has_disk_edits() {
            if let Some(stamp) = stamp
                && self.apply_disk_stamp(index, stamp)?
            {
                self.layout();
                self.update_status();
            }
            // With no local edits, Ctrl+S has nothing to write after a reload or removal.
            return Ok(false);
        }
        if ui::prompt(
            self.window,
            i18n::text("file.overwrite_changed"),
            MB_YESNOCANCEL | MB_ICONWARNING,
        ) != 6
        {
            self.mark_disk_conflict(index);
            return Ok(false);
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait_for(app: &mut App, mut done: impl FnMut(&App) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            app.file_watch_tick();
            if done(app) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "file change did not reach the window"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn native_workspace_changes_reload_rename_delete_and_keep_unsaved_edits() -> io::Result<()> {
        let _ole = Ole::init()?;
        let class = "MakerExternalFileWatchTest";
        setup(class, window_proc)?;
        chrome::register()?;
        let window = main_window(class)?;
        let root = std::env::temp_dir().join(format!("maker-watch-{}", std::process::id()));
        let folder = root.join("source");
        fs::create_dir_all(&folder)?;
        let result = (|| {
            let path = folder.join("한.txt");
            fs::write(&path, "before\n")?;
            let mut app = App::new(window)?;
            assert!(app.load_folder(root.clone())?);
            app.expanded.insert(folder.clone());
            app.show_files("");
            app.open_path(&path)?;
            let index = app.active.unwrap();
            let editor = app.documents[index].editor;
            select(editor, 2, 2);
            fs::write(&path, "new external content\n")?;
            wait_for(&mut app, |_| {
                editor_text(editor) == "new external content\n"
            });
            assert_eq!(selection(editor).start, 2);
            assert!(!app.documents[index].modified());

            let renamed_folder = root.join("renamed");
            let renamed_path = renamed_folder.join("한.txt");
            fs::rename(&folder, &renamed_folder)?;
            wait_for(&mut app, |app| {
                app.find_open_path(&renamed_path) == Some(index)
            });
            assert_eq!(app.documents[index].editor, editor);
            assert!(app.expanded.contains(&renamed_folder));

            set_editor_text(editor, "local edit\n");
            app.changed(editor);
            assert!(app.save_document(index, false)?);
            wait_for(&mut app, |app| app.file_watch.settle_at.is_none());
            assert!(!app.documents[index].external_change);
            fs::write(&renamed_path, "competing external edit\n")?;
            set_editor_text(editor, "unsaved local change\n");
            app.changed(editor);
            wait_for(&mut app, |app| app.documents[index].external_change);
            assert_eq!(editor_text(editor), "unsaved local change\n");
            assert_eq!(
                fs::read_to_string(&renamed_path)?,
                "competing external edit\n"
            );

            let another = renamed_folder.join("new.txt");
            fs::write(&another, "new file")?;
            wait_for(&mut app, |app| {
                app.list_items
                    .iter()
                    .any(|item| explorer::row_path(item) == Some(another.as_path()))
            });
            app.open_path(&another)?;
            fs::remove_file(&another)?;
            wait_for(&mut app, |app| app.find_open_path(&another).is_none());
            assert_eq!(editor_text(editor), "unsaved local change\n");
            fs::remove_file(&renamed_path)?;
            wait_for(&mut app, |app| app.file_watch.settle_at.is_none());
            assert_eq!(app.find_open_path(&renamed_path), Some(index));
            Ok(())
        })();
        unsafe { DestroyWindow(window) };
        let _ = fs::remove_dir(root.join("renamed"));
        let _ = fs::remove_dir(root);
        result
    }
}
