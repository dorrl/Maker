use super::*;
use std::{
    collections::HashMap,
    sync::{Condvar, LazyLock, Mutex},
};

pub(super) const GUIDE: usize = 379;
pub(super) const SPLITTER_FIRST: usize = 1900;
pub(super) const SPLITTER_LAST: usize = SPLITTER_FIRST + MAX_EDITOR_PANES - 1;
pub(super) const NEW_SECONDARY: usize = 381;
pub(super) const CLOSE_SECONDARY: usize = 382;
pub(super) const SIDEBAR_SPLITTER: usize = 383;
pub(super) const WINDOW_DROP: u32 = 0x8024;
pub(super) const WINDOW_RECEIPT: u32 = 0x8025;
pub(super) const WINDOW_PREVIEW: u32 = 0x8029;

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub(super) enum TabKind {
    File = 1,
    AudioFile,
    AudioClip,
}

impl TabKind {
    fn label(self) -> &'static str {
        i18n::text(match self {
            Self::File | Self::AudioFile | Self::AudioClip => "ui.drop.file.tab.here",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Destination {
    Left,
    Right,
    Top,
    Bottom,
    Sidebar,
    Window,
}

#[derive(Clone, Copy)]
pub(super) struct TabInsertion {
    pub edge: i32,
    index: usize,
    after: bool,
}

impl TabInsertion {
    pub fn at(index: usize, cell: Rect, x: i32) -> Self {
        let after = x >= cell.left + cell.width() / 2;
        Self {
            edge: if after { cell.right } else { cell.left },
            index,
            after,
        }
    }

    pub fn index(self, source: usize) -> usize {
        let slot = self.index + usize::from(self.after);
        slot - usize::from(source < slot)
    }
}

pub(super) fn moved_tab_index(index: usize, from: usize, to: usize) -> usize {
    if index == from {
        to
    } else if from < index && index <= to {
        index - 1
    } else if to <= index && index < from {
        index + 1
    } else {
        index
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct LocalGuide {
    destination: Option<Destination>,
    pane: Option<usize>,
    area: Rect,
}

struct EditorSplit {
    tree: panes::PaneTree,
    group: usize,
    divider: usize,
}

pub(super) enum Transfer {
    Empty,
    Path(PathBuf),
    Browser(PathBuf, bool, String),
    Raster(Option<PathBuf>, String, Option<image_view::Raster>),
    Pdf(Option<PathBuf>, String, Vec<u8>, bool, i32),
    Video(PathBuf, String, video_view::Playback),
    Audio(
        Option<PathBuf>,
        String,
        Box<audio_view::Wave>,
        bool,
        audio_view::TabState,
    ),
    Sound(
        PathBuf,
        String,
        audio_view::ProjectData,
        bool,
        audio_view::TabState,
    ),
    AudioClip(audio_view::Clip),
    Editor(Box<TransferredEditor>),
    Terminal(String, MovingTerminal, Option<(Handle, Handle)>),
}

#[derive(Clone)]
pub(super) struct MovingTerminal(Arc<Mutex<Option<terminal::Tab>>>);

impl MovingTerminal {
    pub(super) fn take(&self) -> Option<terminal::Tab> {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take()
    }
}

pub(super) struct TransferredEditor {
    path: Option<PathBuf>,
    label: String,
    text: String,
    encoding: Encoding,
    language: Language,
    dirty: bool,
    saved_text: Option<tab_cache::SavedText>,
    response: bool,
    response_url: Option<String>,
    git_diff: Option<(PathBuf, bool)>,
    archive_member: Option<(PathBuf, PathBuf)>,
    selection: Selection,
    data_mode: data_view::ViewMode,
}

pub(super) struct DropTarget {
    window: Handle,
    point: Point,
}

struct Incoming {
    transfer: Transfer,
    point: Point,
    source: Option<(Handle, Handle)>,
}

static WINDOWS: LazyLock<Mutex<HashMap<Handle, mpsc::Sender<Incoming>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(super) struct WindowRegistration(Handle);

impl Drop for WindowRegistration {
    fn drop(&mut self) {
        WINDOWS
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&self.0);
    }
}

impl DropTarget {
    pub fn send(
        &self,
        transfer: Transfer,
        source: Option<(Handle, Handle)>,
    ) -> Result<(), Transfer> {
        let windows = WINDOWS.lock().unwrap_or_else(|error| error.into_inner());
        let Some(sender) = windows.get(&self.window) else {
            return Err(transfer);
        };
        if unsafe { PostMessageW(self.window, WINDOW_DROP, 0, 0) } == 0 {
            return Err(transfer);
        }
        sender
            .send(Incoming {
                transfer,
                point: self.point,
                source,
            })
            .map_err(|error| error.0.transfer)
    }
}

pub(super) struct Dock {
    pub guide: Handle,
    splitters: Vec<Handle>,
    pub sidebar_splitter: Handle,
    pub sidebar_ratio: i32,
    pub sidebar_area: Rect,
    pub area: Rect,
    pub sidebar: Rect,
    pub tree: panes::PaneTree,
    pub editor_layout: panes::PaneLayout,
    preview: Option<LocalGuide>,
    incoming_preview: Option<(TabKind, Rect)>,
    guide_clip: Option<Rect>,
    preview_window: Option<Handle>,
    resizing: Option<Handle>,
    pending_resize: Option<Point>,
    list_drag: Option<ListDrag>,
    incoming: Option<mpsc::Receiver<Incoming>>,
    pending: HashMap<Handle, u64>,
}

struct ListDrag {
    control: Handle,
    origin: Point,
    path: PathBuf,
    folder: bool,
    row: usize,
}

static DETACHED: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

struct WindowThread;

impl WindowThread {
    fn new() -> Self {
        *DETACHED.0.lock().unwrap_or_else(|error| error.into_inner()) += 1;
        Self
    }
}

impl Drop for WindowThread {
    fn drop(&mut self) {
        *DETACHED.0.lock().unwrap_or_else(|error| error.into_inner()) -= 1;
        DETACHED.1.notify_all();
    }
}

pub(super) fn wait_for_windows() {
    let count = DETACHED.0.lock().unwrap_or_else(|error| error.into_inner());
    drop(DETACHED.1.wait_while(count, |count| *count != 0));
}

pub(super) fn notify_other_windows(origin: Handle, message: u32) {
    let windows = WINDOWS.lock().unwrap_or_else(|error| error.into_inner());
    for &window in windows.keys().filter(|&&window| window != origin) {
        unsafe { PostMessageW(window, message, 0, 0) };
    }
}

impl Dock {
    pub fn new(window: Handle) -> io::Result<Self> {
        Ok(Self {
            guide: child(window, GUIDE, chrome::SURFACE, "", 0)?,
            splitters: Vec::new(),
            sidebar_splitter: child(window, SIDEBAR_SPLITTER, chrome::SURFACE, "", 0)?,
            sidebar_ratio: 50,
            sidebar_area: Rect::default(),
            area: Rect::default(),
            sidebar: Rect::default(),
            tree: panes::PaneTree::new(0),
            editor_layout: panes::PaneLayout::default(),
            preview: None,
            incoming_preview: None,
            guide_clip: None,
            preview_window: None,
            resizing: None,
            pending_resize: None,
            list_drag: None,
            incoming: None,
            pending: HashMap::new(),
        })
    }

    pub fn forget_window_move(&mut self, editor: Handle) {
        self.pending.remove(&editor);
    }

    pub fn register(&mut self, window: Handle) -> WindowRegistration {
        let (sender, receiver) = mpsc::channel();
        WINDOWS
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(window, sender);
        self.incoming = Some(receiver);
        WindowRegistration(window)
    }

    pub fn ensure_splitter(&mut self, window: Handle, id: usize) -> io::Result<()> {
        if id >= MAX_EDITOR_PANES {
            return Err(io::Error::other(i18n::text("ui.editor.pane.limit")));
        }
        while self.splitters.len() <= id {
            let handle = child(
                window,
                SPLITTER_FIRST + self.splitters.len(),
                chrome::SURFACE,
                "",
                0,
            )?;
            self.splitters.push(handle);
        }
        Ok(())
    }

    pub fn layout_editor(&mut self, gap: i32) {
        self.editor_layout = self.tree.layout(self.area, gap);
        for (id, &window) in self.splitters.iter().enumerate() {
            let rect = self
                .editor_layout
                .dividers
                .iter()
                .find(|divider| divider.id == id)
                .map(|divider| divider.rect);
            if let Some(rect) = rect {
                place(window, rect.left, rect.top, rect.width(), rect.height());
            }
            show(
                window,
                rect.is_some_and(|rect| rect.width() > 0 && rect.height() > 0),
            );
        }
    }
}

pub(super) fn pane_drop_direction(area: Rect, pt: Point) -> Option<Destination> {
    if !area.has(pt) {
        return None;
    }
    let x = (pt.x - area.left) * 100 / area.width().max(1);
    let y = (pt.y - area.top) * 100 / area.height().max(1);
    if x < 25 {
        Some(Destination::Left)
    } else if x >= 75 {
        Some(Destination::Right)
    } else if y < 26 {
        Some(Destination::Top)
    } else if y >= 74 {
        Some(Destination::Bottom)
    } else {
        None
    }
}

impl App {
    pub(super) fn transfer_target(&self, from: Handle, point: Point) -> Option<DropTarget> {
        let (window, point) = window_at(from, point);
        (window != self.window
            && WINDOWS
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .contains_key(&window))
        .then_some(DropTarget { window, point })
    }

    pub(super) fn preview_tab_transfer(
        &mut self,
        from: Handle,
        point: Point,
        kind: TabKind,
    ) -> bool {
        let target = self.transfer_target(from, point);
        let next = target.as_ref().map(|target| target.window);
        let unchanged = self.dock.preview_window == next;
        if !unchanged {
            self.clear_transfer_preview();
            self.dock.preview_window = next;
        }
        let Some(target) = target else {
            return false;
        };
        self.hide_local_dock();
        self.show_audio_drop(None);
        {
            let position = target.point.x as u16 as u32 | ((target.point.y as u16 as u32) << 16);
            unsafe {
                PostMessageW(
                    target.window,
                    WINDOW_PREVIEW,
                    kind as usize,
                    position as isize,
                );
            }
        }
        true
    }

    fn clear_transfer_preview(&mut self) {
        if let Some(window) = self.dock.preview_window.take() {
            unsafe { PostMessageW(window, WINDOW_PREVIEW, 0, 0) };
        }
    }

    fn receiving_editor_group(&self, point: Point) -> usize {
        self.pane_group_at(point)
            .unwrap_or_else(|| self.active_group())
    }

    pub(super) fn receive_tab_preview(&mut self, kind: usize, point: Point) {
        let audio = kind == TabKind::AudioFile as usize || kind == TabKind::AudioClip as usize;
        let location = if audio {
            self.audio_drop_at(point)
        } else {
            None
        };
        self.show_audio_drop(location);
        let target = match kind {
            value
                if value == TabKind::File as usize
                    || value == TabKind::AudioFile as usize && location.is_none() =>
            {
                let group = self.receiving_editor_group(point);
                let tabs = self.chrome.tab_handle(group);
                let header = if is_shown(tabs) {
                    relative_rect(tabs, self.window)
                } else {
                    let area = self.dock.area;
                    Rect {
                        bottom: (area.top + self.px(34)).min(area.bottom),
                        ..area
                    }
                };
                Some((TabKind::File, header))
            }
            _ => None,
        };
        let preview = target.and_then(|(kind, header)| {
            let inset = self.px(3);
            let width = (header.width() - inset * 2).min(self.px(225));
            let height = header.height() - inset * 2;
            (width > 0 && height > 0).then(|| {
                (
                    kind,
                    Rect::from_size(
                        header.left + (header.width() - width) / 2,
                        header.top + inset,
                        width,
                        height,
                    ),
                )
            })
        });
        if self.dock.incoming_preview == preview {
            return;
        }
        self.dock.incoming_preview = preview;
        self.update_dock_guide();
    }

    pub(super) fn receive_window_drops(&mut self) {
        // Synchronize with posting the message and queuing the payload.
        let incoming = {
            let _windows = WINDOWS.lock().unwrap_or_else(|error| error.into_inner());
            self.dock
                .incoming
                .as_ref()
                .into_iter()
                .flat_map(|inbox| inbox.try_iter())
                .collect::<Vec<_>>()
        };
        self.receive_tab_preview(0, Point::default());
        for item in incoming {
            let result = self.receive_drop(item.transfer, item.point);
            if let Some((window, handle)) = item.source {
                unsafe {
                    PostMessageW(
                        window,
                        WINDOW_RECEIPT,
                        handle as usize,
                        isize::from(result.is_ok()),
                    );
                }
            }
            if let Err(error) = result {
                self.show_error(error);
            } else {
                unsafe {
                    SetForegroundWindow(self.window);
                }
            }
            self.queue_session_save();
        }
    }

    fn receive_drop(&mut self, transfer: Transfer, point: Point) -> io::Result<()> {
        if let Transfer::AudioClip(clip) = transfer {
            return self.drop_audio_clip(point, clip);
        }
        if let Transfer::Path(path) = &transfer
            && let Some(result) = self.drop_audio_files(point, std::slice::from_ref(path))
        {
            return result;
        }
        if let Some(index) = self.group_document(self.receiving_editor_group(point)) {
            self.activate(index, false);
        }
        self.receive_transfer(transfer)
    }

    pub(super) fn finish_window_move(&mut self, editor: Handle, accepted: bool) {
        let Some(revision) = self.dock.pending.remove(&editor) else {
            return;
        };
        if let Some(index) = self.documents.iter().position(|doc| doc.editor == editor) {
            if !accepted {
                self.recover_terminal_move(index);
            } else if self.documents[index].revision == revision {
                self.remove_document(index, false);
                self.close_empty_after_move();
            } else {
                self.report(crate::i18n::text("ui.edits.made.during.the.move.were.kept"));
            }
        }
    }

    fn recover_terminal_move(&mut self, index: usize) {
        let doc = &mut self.documents[index];
        if let Some(moving) = doc.terminal_move.take() {
            doc.terminal = moving.take();
            repaint(doc.editor);
        }
    }

    pub(super) fn close_empty_after_move(&self) {
        if self.documents.is_empty() {
            unsafe {
                PostMessageW(self.window, WM_CLOSE, 0, 0);
            }
        }
    }

    pub(super) fn move_document_to_window(
        &mut self,
        index: usize,
        target: DropTarget,
    ) -> io::Result<()> {
        self.commit_tree_edit(index)?;
        let editor = self.documents[index].editor;
        if self.dock.pending.contains_key(&editor) {
            return Ok(());
        }
        let transfer = self.document_transfer(index)?;
        if target.send(transfer, Some((self.window, editor))).is_err() {
            self.recover_terminal_move(index);
            return Err(io::Error::other(i18n::text(
                "ui.could.not.move.the.tab.to.the",
            )));
        }
        self.dock
            .pending
            .insert(editor, self.documents[index].revision);
        Ok(())
    }

    pub(super) fn new_window_sender(&self) -> io::Result<mpsc::SyncSender<Transfer>> {
        let (payload, receiver) = mpsc::sync_channel(1);
        let (ready, started) = mpsc::sync_channel(1);
        let guard = WindowThread::new();
        let worker = thread::Builder::new()
            .name("maker-window".into())
            .spawn(move || {
                let _guard = guard;
                let result = (|| {
                    let _ole = Ole::init()?;
                    let window = main_window(WINDOW_CLASS)?;
                    let app = App::new(window);
                    let mut app = match app {
                        Ok(app) => app,
                        Err(error) => {
                            unsafe {
                                DestroyWindow(window);
                            }
                            return Err(error);
                        }
                    };
                    app.detached = true;
                    app.sidebar = false;
                    if ready.send(Ok(())).is_err() {
                        unsafe {
                            DestroyWindow(window);
                        }
                        return Ok(());
                    }
                    if let Ok(transfer) = receiver.recv() {
                        let source = match &transfer {
                            Transfer::Terminal(_, _, source) => *source,
                            _ => None,
                        };
                        let result = app.receive_transfer(transfer);
                        if let Some((source_window, editor)) = source {
                            unsafe {
                                PostMessageW(
                                    source_window,
                                    WINDOW_RECEIPT,
                                    editor as usize,
                                    isize::from(result.is_ok()),
                                );
                            }
                            if result.is_err() {
                                unsafe { DestroyWindow(window) };
                                return Ok(());
                            }
                        }
                        if let Err(error) = result {
                            app.show_error(error);
                        }
                        run_window(app, false, None)?;
                    } else {
                        unsafe {
                            DestroyWindow(window);
                        }
                    }
                    Ok(())
                })();
                if let Err(error) = result {
                    let _ = ready.try_send(Err(error));
                }
            })?;
        drop(worker);
        started
            .recv_timeout(std::time::Duration::from_secs(3))
            .map_err(|_| {
                io::Error::other(crate::i18n::text("ui.could.not.initialize.a.new.window"))
            })??;
        Ok(payload)
    }

    fn receive_transfer(&mut self, transfer: Transfer) -> io::Result<()> {
        match transfer {
            Transfer::Empty => {
                self.sidebar = true;
                Ok(())
            }
            Transfer::Path(path) => self.browse_path(&path),
            Transfer::Browser(base, folder, query) => {
                self.add_browser(base, folder)?;
                let view = self.documents[self.active.unwrap()]
                    .browser
                    .as_mut()
                    .unwrap();
                title(view.query, &query);
                let query_handle = view.query;
                self.browse_input(query_handle);
                self.layout();
                Ok(())
            }
            Transfer::Raster(path, label, draft) => {
                let conflict = path.as_deref().and_then(|path| self.find_open_path(path));
                if let Some(draft) = draft {
                    if conflict.is_some() {
                        let label = i18n::message("ui.moved.draft", std::slice::from_ref(&label));
                        self.add_raster_draft(None, label, draft)
                    } else {
                        self.add_raster_draft(path, label, draft)
                    }
                } else if let Some(index) = conflict {
                    self.activate(index, true);
                    Ok(())
                } else {
                    self.add_raster_document(
                        path.ok_or_else(|| io::Error::other(i18n::text("image.error")))?,
                        label,
                        None,
                    )
                }
            }
            Transfer::Pdf(mut path, mut label, bytes, dirty, page) => {
                if let Some(index) = path.as_deref().and_then(|path| self.find_open_path(path)) {
                    if !dirty {
                        self.activate(index, true);
                        return Ok(());
                    }
                    label = i18n::message("ui.moved.draft", &[label]);
                    path = None;
                }
                self.add_pdf_document(path, label, bytes, dirty, page, None)
            }
            Transfer::Audio(path, label, wave, dirty, state) => {
                if let Some(index) = path.as_deref().and_then(|path| self.find_open_path(path)) {
                    if dirty {
                        let label = i18n::message("ui.moved.draft", std::slice::from_ref(&label));
                        self.add_audio_document(None, label, *wave, true, state, None)
                    } else {
                        self.activate(index, true);
                        Ok(())
                    }
                } else {
                    self.add_audio_document(path, label, *wave, dirty, state, None)
                }
            }
            Transfer::Sound(path, label, project, dirty, state) => {
                if let Some(index) = self.find_open_path(&path) {
                    if dirty {
                        let label = i18n::message("ui.moved.draft", std::slice::from_ref(&label));
                        self.duplicate_sound_project(&path, label, project, state)
                    } else {
                        self.activate(index, true);
                        Ok(())
                    }
                } else {
                    self.add_sound_document(path, label, project, dirty, state, None)
                }
            }
            Transfer::Video(path, label, playback) => {
                if let Some(index) = self.find_open_path(&path) {
                    self.activate(index, true);
                    Ok(())
                } else {
                    self.add_video_document(path, label, playback, None)
                }
            }
            Transfer::AudioClip(_) => Err(io::Error::other(i18n::text("audio.drop.target"))),
            Transfer::Editor(editor) => {
                let TransferredEditor {
                    path,
                    label,
                    text,
                    encoding,
                    language,
                    dirty,
                    saved_text,
                    response,
                    response_url,
                    git_diff,
                    archive_member,
                    selection,
                    data_mode,
                } = *editor;
                let conflict = path.as_ref().and_then(|path| {
                    self.documents
                        .iter()
                        .position(|doc| doc.path.as_ref().is_some_and(|open| same_path(open, path)))
                });
                if !dirty && let Some(index) = conflict {
                    self.activate(index, true);
                    return Ok(());
                }
                let label = if conflict.is_some() {
                    crate::i18n::message("ui.moved.draft", std::slice::from_ref(&label))
                } else {
                    label
                };
                self.add_document(
                    if conflict.is_some() { None } else { path },
                    label,
                    &text,
                    encoding,
                )?;
                let index = self.active.unwrap();
                let doc = &mut self.documents[index];
                doc.language = language;
                doc.dirty = dirty;
                doc.saved_text = if conflict.is_some() { None } else { saved_text };
                doc.response = response;
                doc.response_url = response_url;
                doc.git_diff = git_diff;
                doc.archive_member = archive_member;
                send(doc.editor, EM_SETREADONLY, usize::from(doc.is_preview()), 0);
                send(doc.editor, EM_SETMODIFY, usize::from(dirty), 0);
                select(doc.editor, selection.start, selection.end);
                send(doc.editor, EM_SCROLLCARET, 0, 0);
                self.format(index, true);
                self.update_status();
                if data_mode != data_view::ViewMode::Raw {
                    // The editor has already arrived even if creating the preview fails.
                    if let Err(error) = self.change_document_data_mode(index, data_mode) {
                        self.report(&error.to_string());
                    }
                }
                Ok(())
            }
            Transfer::Terminal(label, moving, _) => {
                let body = self.new_terminal_body()?;
                let Some(tab) = moving.take() else {
                    unsafe { DestroyWindow(body) };
                    return Err(io::Error::other(i18n::text(
                        "ui.could.not.move.the.tab.to.the",
                    )));
                };
                let index = self.attach_terminal(body, tab, label, self.active_group(), None);
                self.activate(index, true);
                self.animate_editor_tab_open(index);
                Ok(())
            }
        }
    }

    fn document_transfer(&mut self, index: usize) -> io::Result<Transfer> {
        if self.documents[index].codex.is_some() {
            return Err(io::Error::other(i18n::text("codex.same_window")));
        }
        self.wake_tab(index)?;
        let doc = &mut self.documents[index];
        if let Some(tab) = doc.terminal.take() {
            let moving = MovingTerminal(Arc::new(Mutex::new(Some(tab))));
            doc.terminal_move = Some(moving.clone());
            return Ok(Transfer::Terminal(doc.label.clone(), moving, None));
        }
        let document = &self.documents[index];
        if document
            .browser
            .as_ref()
            .is_some_and(browser::Browser::loading)
        {
            return Err(io::Error::other(crate::i18n::text(
                "ui.wait.for.the.get.request.to.finish",
            )));
        }
        let payload = if let Some(view) = &document.browser {
            Transfer::Browser(
                view.base().to_owned(),
                view.folder().is_some(),
                caption(view.query),
            )
        } else if let Some(view) = &document.audio {
            if view.busy() {
                return Err(io::Error::other(i18n::text("audio.busy.move")));
            }
            if view.is_project() {
                Transfer::Sound(
                    document.path.clone().unwrap(),
                    document.label.clone(),
                    audio_view::ProjectData::from_view(view)?,
                    view.dirty(),
                    view.tab_state(),
                )
            } else {
                Transfer::Audio(
                    document.path.clone(),
                    document.label.clone(),
                    Box::new(view.wave.clone()),
                    view.dirty(),
                    view.tab_state(),
                )
            }
        } else if let Some(view) = &document.video {
            Transfer::Video(
                document.path.clone().unwrap(),
                document.label.clone(),
                view.saved(),
            )
        } else if let Some(pdf) = document.pdf() {
            Transfer::Pdf(
                document.path.clone(),
                document.label.clone(),
                pdf.bytes()?,
                pdf.dirty(),
                pdf.page(),
            )
        } else if document.is_raster() {
            let draft = document
                .image
                .as_ref()
                .and_then(|view| view.raster.as_ref())
                .filter(|raster| raster.dirty())
                .map(image_view::Raster::copy_draft);
            Transfer::Raster(document.path.clone(), document.label.clone(), draft)
        } else {
            Transfer::Editor(Box::new(TransferredEditor {
                path: document.path.clone(),
                label: document.label.clone(),
                text: editor_text(document.content_editor()),
                encoding: document.encoding,
                language: document.language,
                dirty: document.modified(),
                saved_text: document.saved_text.clone(),
                response: document.response,
                response_url: document.response_url.clone(),
                git_diff: document.git_diff.clone(),
                archive_member: document.archive_member.clone(),
                selection: selection(document.content_editor()),
                data_mode: document.data_mode(),
            }))
        };
        Ok(payload)
    }

    pub(super) fn audio_transfer_pending(&self, editor: Handle) -> bool {
        self.dock.pending.contains_key(&editor)
    }

    pub(super) fn detach_document(&mut self, index: usize) -> io::Result<()> {
        if self.documents[index].codex.is_some() {
            return Err(io::Error::other(i18n::text("codex.same_window")));
        }
        self.commit_tree_edit(index)?;
        if self
            .dock
            .pending
            .contains_key(&self.documents[index].editor)
        {
            return Ok(());
        }
        let sender = self.new_window_sender()?;
        let mut payload = self.document_transfer(index)?;
        let doc = &self.documents[index];
        let editor = doc.editor;
        let revision = doc.revision;
        let terminal = if let Transfer::Terminal(_, _, receipt) = &mut payload {
            *receipt = Some((self.window, editor));
            true
        } else {
            false
        };
        if sender.send(payload).is_err() {
            self.recover_terminal_move(index);
            return Err(io::Error::other(i18n::text("ui.the.new.window.closed")));
        }
        if terminal {
            self.dock.pending.insert(editor, revision);
        } else {
            self.remove_document(index, false);
            self.close_empty_after_move();
        }
        Ok(())
    }

    pub(super) fn move_document(&mut self, from: usize, to: usize) {
        if from == to || from >= self.documents.len() || to >= self.documents.len() {
            return;
        }
        let document = self.documents.remove(from);
        self.documents.insert(to, document);
        self.active = self.active.map(|index| moved_tab_index(index, from, to));
        self.clear_tab_motion();
        self.tab_reveal(to);
        self.queue_session_save();
    }

    pub(super) fn split_document(
        &mut self,
        index: usize,
        target: Destination,
        previous: Option<usize>,
        target_group: Option<usize>,
    ) {
        let source = self.documents[index].group;
        let keeps_source = self.keeps_split_source(source, target_group);
        let new_group = match self
            .plan_dock_split(target, target_group)
            .and_then(|split| self.install_editor_split(split))
        {
            Ok((group, _)) => group,
            Err(error) => {
                self.report(&error.to_string());
                return;
            }
        };
        let replacement = previous
            .filter(|&i| i != index && self.documents.get(i).is_some_and(|doc| doc.group == source))
            .or_else(|| {
                self.documents
                    .iter()
                    .enumerate()
                    .rfind(|(i, doc)| *i != index && doc.group == source)
                    .map(|(i, _)| i)
            });
        if keeps_source && replacement.is_none() {
            self.activate(index, false);
            if let Err(error) = self.new_browser() {
                self.dock.tree.remove(new_group);
                self.show_error(error);
                return;
            }
        } else if let Some(replacement) = replacement {
            if self.editor_panes[source].selected == Some(self.documents[index].editor) {
                self.editor_panes[source].selected = Some(self.documents[replacement].editor);
            }
        }
        self.documents[index].group = new_group;
        self.remove_empty_editor_pane(source);
        self.clear_tab_motion();
        self.activate(index, true);
        self.animate_editor_tab_open(index);
    }

    fn keeps_split_source(&self, source: usize, target_pane: Option<usize>) -> bool {
        target_pane == Some(source) || matches!(self.dock.tree, panes::PaneTree::Pane(_))
    }

    pub(super) fn create_editor_split(
        &mut self,
        target: usize,
        stacked: bool,
        after: bool,
    ) -> io::Result<(usize, usize)> {
        let split = self.plan_editor_split(Some(target), stacked, after, 50)?;
        self.install_editor_split(split)
    }

    fn plan_dock_split(
        &self,
        direction: Destination,
        pane: Option<usize>,
    ) -> io::Result<EditorSplit> {
        let stacked = matches!(direction, Destination::Top | Destination::Bottom);
        let after = matches!(direction, Destination::Right | Destination::Bottom);
        let size = if stacked {
            self.dock.area.height()
        } else {
            self.dock.area.width()
        };
        let available = (size - self.px(6)).max(1);
        let minimum = self.px(if stacked { 80 } else { 110 });
        let share = 32.max((minimum * 100 + available - 1) / available).min(50);
        let ratio = if after { 100 - share } else { share };
        self.plan_editor_split(pane, stacked, after, ratio)
    }

    fn plan_editor_split(
        &self,
        target: Option<usize>,
        stacked: bool,
        after: bool,
        ratio: i32,
    ) -> io::Result<EditorSplit> {
        let space = || io::Error::other(i18n::text("ui.editor.pane.space"));
        let area = match target {
            Some(group) => self.pane_rect(group).ok_or_else(space)?,
            None => self.dock.area,
        };
        if stacked && area.height() < self.px(170) || !stacked && area.width() < self.px(240) {
            return Err(space());
        }
        let limit = || io::Error::other(i18n::text("ui.editor.pane.limit"));
        let group = (0..MAX_EDITOR_PANES)
            .find(|&id| !self.dock.tree.contains(id))
            .ok_or_else(limit)?;
        let divider = (0..MAX_EDITOR_PANES)
            .find(|&id| !self.dock.tree.has_divider(id))
            .ok_or_else(limit)?;
        let mut tree = self.dock.tree.clone();
        if let Some(target) = target {
            if !tree.split(target, group, divider, stacked, after) {
                return Err(limit());
            }
        } else {
            tree.split_root(group, divider, stacked, after, ratio);
        }
        Ok(EditorSplit {
            tree,
            group,
            divider,
        })
    }

    fn install_editor_split(&mut self, split: EditorSplit) -> io::Result<(usize, usize)> {
        let EditorSplit {
            tree,
            group,
            divider,
        } = split;
        self.ensure_editor_pane(group)?;
        self.dock.ensure_splitter(self.window, divider)?;
        self.dock.tree = tree;
        Ok((group, divider))
    }

    pub(super) fn split_workbench_below(&mut self) -> io::Result<usize> {
        let height = self.dock.area.height();
        if height < self.px(170) {
            return Err(io::Error::other(i18n::text("ui.editor.pane.space")));
        }
        let ratio = 66.min(100 - self.px(90) * 100 / (height - self.px(6)));
        let split = self.plan_editor_split(None, true, true, ratio)?;
        self.install_editor_split(split).map(|(group, _)| group)
    }

    pub(super) fn move_to_group(
        &mut self,
        index: usize,
        group: usize,
        insertion: Option<TabInsertion>,
    ) {
        let source = self.documents[index].group;
        if source == group || !self.dock.tree.contains(group) {
            return;
        }
        self.pin_tab(index);
        self.documents[index].group = group;
        self.remove_empty_editor_pane(source);
        self.clear_tab_motion();
        let to = insertion.map_or(index, |target| target.index(index));
        self.move_document(index, to);
        self.activate(to, true);
        self.animate_editor_tab_open(to);
    }

    fn remove_empty_editor_pane(&mut self, group: usize) {
        if !self.documents.iter().any(|doc| doc.group == group) {
            self.editor_panes[group].selected = None;
            self.dock.tree.remove(group);
        }
    }

    pub(super) fn close_editor_pane(&mut self) {
        let Some(active) = self.active else {
            return;
        };
        let group = self.documents[active].group;
        let groups = self.editor_groups();
        let Some(slot) = groups.iter().position(|&id| id == group) else {
            return;
        };
        let Some(&neighbor) = groups
            .get(slot + 1)
            .or_else(|| slot.checked_sub(1).and_then(|i| groups.get(i)))
        else {
            return;
        };
        for doc in &mut self.documents {
            if doc.group == group {
                doc.group = neighbor;
            }
        }
        self.remove_empty_editor_pane(group);
        self.clear_tab_motion();
        self.activate(active, true);
    }

    pub(super) fn docking_for_tab(
        &self,
        from: Handle,
        point: Point,
    ) -> (Destination, Option<usize>) {
        self.docking_at(from, point, false)
    }

    fn docking_at(&self, from: Handle, point: Point, folder: bool) -> (Destination, Option<usize>) {
        let point = map_point(from, self.window, point);
        if folder && self.dock.sidebar.has(point) {
            return (Destination::Sidebar, None);
        }
        let workbench = self.dock.area;
        if workbench.has(point) {
            let edge = (workbench.width() / 5).min(self.px(280));
            if point.x < workbench.left + edge {
                return (Destination::Left, None);
            }
            if point.x >= workbench.right - edge {
                return (Destination::Right, None);
            }
            if let Some(guide) = self.dock.preview
                && guide.pane.is_none()
                && let Some(side @ (Destination::Left | Destination::Right)) = guide.destination
                && guide.area.has(point)
            {
                return (side, None);
            }
        }
        let pane = self.pane_group_at(point);
        let area = pane
            .and_then(|group| self.pane_rect(group))
            .unwrap_or(self.dock.area);
        (
            pane_drop_direction(area, point).unwrap_or(Destination::Window),
            pane,
        )
    }

    pub(super) fn show_tab_dock(
        &mut self,
        target: Destination,
        pane: Option<usize>,
        moving: Option<usize>,
    ) {
        if matches!(
            target,
            Destination::Left | Destination::Right | Destination::Top | Destination::Bottom
        ) {
            if let Some(area) = self.dock_split_preview(target, pane, moving) {
                self.show_local_guide(LocalGuide {
                    destination: Some(target),
                    pane,
                    area,
                });
            } else {
                self.hide_local_dock();
            }
            return;
        }
        let area = if target == Destination::Sidebar {
            self.dock.sidebar
        } else {
            pane.and_then(|group| self.pane_rect(group))
                .unwrap_or(self.dock.area)
        };
        let [gap, width, height] = [self.px(10), area.width(), area.height()];
        if width < gap * 3 || height < gap * 3 {
            self.hide_local_dock();
            return;
        }
        let x = area.left + gap;
        let zone = match target {
            Destination::Sidebar => Rect::from_size(
                x,
                area.bottom - height / 3 - gap,
                width - gap * 2,
                height / 3,
            ),
            Destination::Window => {
                let button = width.min(self.px(200));
                Rect::from_size(
                    area.left + (width - button) / 2,
                    area.top + height / 2 - self.px(23),
                    button,
                    self.px(46),
                )
            }
            _ => unreachable!(),
        };
        self.show_local_guide(LocalGuide {
            destination: Some(target),
            pane,
            area: zone,
        });
    }

    fn dock_split_preview(
        &self,
        target: Destination,
        pane: Option<usize>,
        moving: Option<usize>,
    ) -> Option<Rect> {
        let mut split = self.plan_dock_split(target, pane).ok()?;
        if let Some(index) = moving {
            let source = self.documents[index].group;
            if !self.keeps_split_source(source, pane)
                && self
                    .documents
                    .iter()
                    .enumerate()
                    .all(|(i, doc)| i == index || doc.group != source)
            {
                split.tree.remove(source);
            }
        }
        split
            .tree
            .layout(self.dock.area, self.px(6))
            .panes
            .into_iter()
            .find_map(|(group, rect)| (group == split.group).then_some(rect))
    }

    pub(super) fn show_tab_insertion(&mut self, strip: Handle, edge: i32) {
        self.clear_transfer_preview();
        let rect = bounds(strip);
        let inset = self.px(3).min(rect.height() / 4);
        let width = self.px(3).min(rect.width());
        let x = (edge - width / 2).clamp(0, rect.width() - width);
        let point = map_point(strip, self.window, Point { x, y: inset });
        let area = Rect::from_size(point.x, point.y, width, rect.height() - 2 * inset);
        self.show_local_guide(LocalGuide {
            destination: None,
            pane: None,
            area,
        });
    }

    fn show_local_guide(&mut self, guide: LocalGuide) {
        let preview = Some(guide);
        if self.dock.preview == preview {
            return;
        }
        self.dock.preview = preview;
        if self.dock.incoming_preview.is_none() {
            self.update_dock_guide();
        }
    }

    pub(super) fn clear_dock(&mut self) {
        self.clear_transfer_preview();
        self.hide_local_dock();
        self.show_audio_drop(None);
    }

    fn hide_local_dock(&mut self) {
        if self.dock.preview.take().is_some() && self.dock.incoming_preview.is_none() {
            self.update_dock_guide();
        }
    }

    fn update_dock_guide(&mut self) {
        let guide = self.dock.guide;
        let area = self
            .dock
            .incoming_preview
            .map(|(_, area)| area)
            .or_else(|| self.dock.preview.map(|preview| preview.area));
        motion::clear(guide);
        if let Some(area) = area {
            show_overlay(guide, area);
            if self.dock.incoming_preview.is_some()
                || self
                    .dock
                    .preview
                    .is_some_and(|preview| preview.destination.is_some())
            {
                motion::animate(
                    self.window,
                    motion::Key::control(guide, motion::Effect::DropGuide),
                    motion::Area::Control,
                    false,
                    true,
                );
            } else {
                repaint(guide);
            }
        } else {
            show(guide, false);
        }
        self.finish_dock_motion();
    }

    pub(super) fn finish_dock_motion(&mut self) {
        let guide = self.dock.guide;
        let key = motion::Key::control(guide, motion::Effect::DropGuide);
        let clip = motion::active(key).then(|| {
            let area = bounds(guide);
            guide_clip(area, self.px(12), self.px(5), motion::value(key, true))
        });
        if self.dock.guide_clip != clip {
            self.dock.guide_clip = clip;
            if let Some(clip) = clip {
                clip_client(guide, clip);
            } else {
                clear_clip(guide);
            }
        }
    }

    pub(super) fn paint_dock(&self, id: usize, dc: Handle, area: Rect, palette: Paint) {
        if matches!(id, SPLITTER_FIRST..=SPLITTER_LAST | SIDEBAR_SPLITTER) {
            fill(dc, area, palette.chrome);
            let stacked = id == SIDEBAR_SPLITTER
                || self
                    .dock
                    .editor_layout
                    .dividers
                    .iter()
                    .find(|divider| SPLITTER_FIRST + divider.id == id)
                    .is_some_and(|divider| divider.stacked);
            let edge = if stacked {
                Rect {
                    top: area.bottom / 2,
                    bottom: area.bottom / 2 + 1,
                    ..area
                }
            } else {
                Rect {
                    left: area.right / 2,
                    right: area.right / 2 + 1,
                    ..area
                }
            };
            fill(dc, edge, palette.border);
        } else {
            let incoming = self.dock.incoming_preview;
            let local = self.dock.preview.and_then(|preview| preview.destination);
            if incoming.is_none() && self.dock.preview.is_some() && local.is_none() {
                fill(dc, area, palette.accent_brush);
                return;
            }
            let Some(label) = incoming.map(|(kind, _)| kind.label()).or_else(|| {
                local.map(|target| {
                    i18n::text(match target {
                        Destination::Window => "ui.open.in.new.window",
                        Destination::Sidebar => "ui.open.in.secondary.explorer",
                        Destination::Left => "ui.open.on.the.left",
                        Destination::Right => "ui.open.on.the.right",
                        Destination::Top => "ui.open.above",
                        Destination::Bottom => "ui.open.below",
                    })
                })
            }) else {
                return;
            };
            let reveal = motion::value(
                motion::Key::control(self.dock.guide, motion::Effect::DropGuide),
                true,
            );
            let frame = self.dock.guide_clip.unwrap_or(area);
            let border = motion::mix(palette.border_rgb, palette.accent, 0.55 + reveal * 0.45);
            fill_color(dc, frame, border);
            fill(
                dc,
                Rect {
                    left: frame.left + 2,
                    top: frame.top + 2,
                    right: frame.right - 2,
                    bottom: frame.bottom - 2,
                },
                palette.control,
            );
            draw_label(
                dc,
                Rect {
                    left: frame.left + 3,
                    right: frame.right - 3,
                    ..frame
                },
                label,
                palette.font,
                motion::mix(palette.muted, palette.foreground, reveal),
                true,
            );
        }
    }

    pub(super) fn splitter_mouse(&mut self, window: Handle, event: u32, point: Point) {
        let sidebar = window == self.dock.sidebar_splitter;
        let divider = self.editor_splitter(window);
        match event {
            WM_LBUTTONDOWN => {
                self.layout_resizing = true;
                self.dock.resizing = Some(window);
                unsafe {
                    SetCapture(window);
                }
            }
            WM_MOUSEMOVE if self.dock.resizing == Some(window) => {
                let point = map_point(window, self.window, point);
                if self.dock.pending_resize.replace(point).is_none()
                    && unsafe { SetTimer(self.window, chrome::LAYOUT_RESIZE_TIMER, 16, 0) } == 0
                {
                    self.flush_splitter_resize();
                }
            }
            WM_LBUTTONUP | WM_CAPTURECHANGED if self.dock.resizing == Some(window) => {
                if event == WM_LBUTTONUP {
                    self.dock.pending_resize = Some(map_point(window, self.window, point));
                }
                self.flush_splitter_resize();
                self.dock.resizing = None;
                self.finish_layout_resize();
                if event == WM_LBUTTONUP {
                    unsafe {
                        ReleaseCapture();
                    }
                }
            }
            WM_LBUTTONDBLCLK => {
                if sidebar {
                    self.dock.sidebar_ratio = 50;
                } else if let Some(divider) = divider {
                    self.dock.tree.set_ratio(divider.id, 50);
                }
                self.layout();
                self.queue_session_save();
            }
            _ => {}
        }
    }

    pub(super) fn flush_splitter_resize(&mut self) {
        let Some(point) = self.dock.pending_resize.take() else {
            return;
        };
        unsafe { KillTimer(self.window, chrome::LAYOUT_RESIZE_TIMER) };
        let Some(window) = self.dock.resizing else {
            return;
        };
        let changed = if window == self.dock.sidebar_splitter {
            let area = self.dock.sidebar_area;
            let ratio = ((point.y - area.top) * 100 / area.height().max(1)).clamp(22, 78);
            std::mem::replace(&mut self.dock.sidebar_ratio, ratio) != ratio
        } else {
            let gap = self.px(6);
            self.editor_splitter(window)
                .is_some_and(|divider| self.dock.tree.resize(divider, point, gap))
        };
        if changed {
            self.layout_geometry();
        }
    }

    fn editor_splitter(&self, window: Handle) -> Option<panes::Divider> {
        self.dock
            .editor_layout
            .dividers
            .iter()
            .copied()
            .find(|divider| self.dock.splitters.get(divider.id) == Some(&window))
    }

    pub(super) fn editor_split_stacked(&self, window: Handle) -> Option<bool> {
        self.editor_splitter(window).map(|divider| divider.stacked)
    }

    pub(super) fn list_drag(
        &mut self,
        control: Handle,
        event: u32,
        wp: usize,
        packed: isize,
    ) -> bool {
        let point = Point::packed(packed);
        if event == WM_LBUTTONDOWN && wp & 0x0c == 0 {
            let Some(row) = list_at(control, packed) else {
                return false;
            };
            let path = if control == self.list && self.is_tree() {
                match self.list_items.get(row) {
                    Some(
                        ListItem::File(path, _)
                        | ListItem::Folder { path, .. }
                        | ListItem::Archive { path, .. },
                    ) => Some(path.clone()),
                    _ => None,
                }
            } else {
                self.browser_row_path(control, row)
            };
            let Some(path) = path else {
                return false;
            };
            self.dock.list_drag = Some(ListDrag {
                control,
                origin: point,
                folder: path.is_dir(),
                path,
                row,
            });
            chrome::select_file_row(control, row);
            if control == self.list {
                self.track_explorer_selection();
            } else {
                self.browser_focus(control);
            }
            unsafe {
                SetFocus(control);
                SetCapture(control);
            }
            return true;
        }
        let Some(drag) = self
            .dock
            .list_drag
            .as_ref()
            .filter(|drag| drag.control == control)
        else {
            return false;
        };
        let moved = (point.x - drag.origin.x)
            .abs()
            .max((point.y - drag.origin.y).abs())
            >= self.px(7);
        let (target, group) = self.docking_at(control, point, drag.folder);
        let audio = !drag.folder && audio_view::supported(&drag.path);
        let outside = !bounds(control).has(point)
            || control == self.list
                && target == Destination::Sidebar
                && (point.y - drag.origin.y).abs() >= self.px(24);
        match event {
            WM_MOUSEMOVE => {
                if moved && outside {
                    let moving = if drag.folder {
                        None
                    } else {
                        std::path::absolute(&drag.path)
                            .ok()
                            .and_then(|path| self.find_open_path(&path))
                    };
                    let kind = if audio {
                        TabKind::AudioFile
                    } else {
                        TabKind::File
                    };
                    if !self.preview_tab_transfer(control, point, kind) {
                        let (root, local) = window_at(control, point);
                        let location = if audio && root == self.window {
                            self.audio_drop_at(local)
                        } else {
                            None
                        };
                        self.show_audio_drop(location);
                        if location.is_some() {
                            self.hide_local_dock();
                        } else {
                            self.show_tab_dock(target, group, moving);
                        }
                    }
                } else {
                    self.clear_dock();
                }
            }
            WM_LBUTTONUP => {
                let drag = self.dock.list_drag.take().unwrap();
                self.clear_dock();
                unsafe {
                    ReleaseCapture();
                }
                if moved && outside {
                    let result = if let Some(window) = self.transfer_target(control, point) {
                        window.send(Transfer::Path(drag.path), None).map_err(|_| {
                            io::Error::other(crate::i18n::text(
                                "ui.could.not.open.in.the.target.window",
                            ))
                        })
                    } else {
                        let (root, local) = window_at(control, point);
                        let audio_drop = if audio && root == self.window {
                            self.drop_audio_files(local, std::slice::from_ref(&drag.path))
                        } else {
                            None
                        };
                        audio_drop.unwrap_or_else(|| self.drop_path(drag.path, target, group))
                    };
                    if let Err(error) = result {
                        self.show_error(error);
                    }
                } else if !moved && control == self.list {
                    chrome::post_explorer_click(self.window, control, drag.row, point);
                } else if !moved {
                    self.post_browser_click(control, drag.row, point, false);
                }
            }
            WM_CAPTURECHANGED => {
                self.dock.list_drag = None;
                self.clear_dock();
            }
            _ => return false,
        }
        true
    }

    pub(super) fn drop_path(
        &mut self,
        path: PathBuf,
        target: Destination,
        group: Option<usize>,
    ) -> io::Result<()> {
        match target {
            Destination::Sidebar => self.open_secondary_browser(path),
            Destination::Window => self
                .new_window_sender()?
                .send(Transfer::Path(path))
                .map_err(|_| io::Error::other(crate::i18n::text("ui.the.new.window.closed"))),
            side => {
                if archive::supported(&path) {
                    return self.browse_path(&path);
                }
                if let Some(index) = group.and_then(|id| self.group_document(id)) {
                    self.activate(index, false);
                }
                let previous = self.active;
                self.browse_path(&path)?;
                if let Some(active) = self.active {
                    self.split_document(active, side, previous, group);
                }
                Ok(())
            }
        }
    }
}

fn guide_clip(area: Rect, horizontal: i32, vertical: i32, reveal: f32) -> Rect {
    let inset =
        |maximum: i32, size: i32| (maximum.min(size / 6) as f32 * (1.0 - reveal)).round() as i32;
    let x = inset(horizontal, area.width());
    let y = inset(vertical, area.height());
    Rect {
        left: area.left + x,
        top: area.top + y,
        right: area.right - x,
        bottom: area.bottom - y,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outer_right_drop_keeps_the_full_height_preview_when_the_source_pane_closes() -> io::Result<()>
    {
        let _ole = Ole::init()?;
        let class = "MakerOuterDockGuideTest";
        setup(class, window_proc)?;
        chrome::register()?;
        terminal::register()?;
        let window = main_window(class)?;
        let mut app = App::new(window)?;
        app.sidebar = false;
        app.new_document()?;
        let top = app.active_group();
        app.split_active(Some(Destination::Bottom));
        let bottom = app.active_group();
        app.activate(app.group_document(top).unwrap(), false);
        app.new_document()?;
        app.split_active(Some(Destination::Right));
        let moving = app.active.unwrap();
        let source = app.documents[moving].group;
        let area = app.dock.area;
        let edge = (area.width() / 5).min(app.px(280));
        let point = Point {
            x: area.right - edge + 2,
            y: area.top + area.height() / 2,
        };
        let (target, group) = app.docking_for_tab(window, point);
        assert_eq!((target, group), (Destination::Right, None));
        app.show_tab_dock(target, group, Some(moving));
        let preview = app.dock.preview.unwrap().area;
        assert_eq!(
            (preview.top, preview.right, preview.bottom),
            (area.top, area.right, area.bottom)
        );
        assert!(preview.width() > area.width() / 4);
        let inward = Point {
            x: preview.left + 2,
            y: preview.top + preview.height() / 2,
        };
        assert!(inward.x < area.right - edge);
        let (target, group) = app.docking_for_tab(window, inward);
        assert_eq!((target, group), (Destination::Right, None));
        app.clear_dock();
        app.split_document(moving, target, None, group);
        assert!(!app.dock.tree.contains(source));
        assert!(app.pane_rect(app.documents[moving].group).unwrap() == preview);
        assert!(app.pane_rect(bottom).unwrap().right < preview.left);
        unsafe { DestroyWindow(window) };
        Ok(())
    }

    #[test]
    fn fast_splitter_drag_applies_the_latest_move_and_final_release() -> io::Result<()> {
        let _ole = Ole::init()?;
        let class = "MakerFastSplitterResizeTest";
        setup(class, window_proc)?;
        chrome::register()?;
        terminal::register()?;
        let window = main_window(class)?;
        let mut app = App::new(window)?;
        app.new_document()?;
        app.split_active(Some(Destination::Right));
        let divider = app.dock.editor_layout.dividers[0];
        let splitter = app.dock.splitters[divider.id];
        let center = |rect: Rect| (rect.left + rect.right) / 2;
        let start = center(relative_rect(splitter, window));
        let local = |x| {
            map_point(
                window,
                splitter,
                Point {
                    x,
                    y: divider.area.top + 10,
                },
            )
        };
        app.splitter_mouse(splitter, WM_LBUTTONDOWN, local(start));
        app.splitter_mouse(splitter, WM_MOUSEMOVE, local(start - 100));
        app.splitter_mouse(splitter, WM_MOUSEMOVE, local(start + 45));
        assert_eq!(center(relative_rect(splitter, window)), start);
        app.flush_splitter_resize();
        assert!((center(relative_rect(splitter, window)) - start - 45).abs() < 16);
        app.splitter_mouse(splitter, WM_LBUTTONUP, local(start - 30));
        assert!((center(relative_rect(splitter, window)) - start + 30).abs() < 16);
        assert!(!app.layout_resizing);
        assert!(app.dock.pending_resize.is_none());
        unsafe { DestroyWindow(window) };
        Ok(())
    }

    #[test]
    fn terminal_transfer_preserves_the_shell_and_uses_the_receiving_pane() -> io::Result<()> {
        let _ole = Ole::init()?;
        let class = "MakerTerminalTransferTest";
        setup(class, window_proc)?;
        chrome::register()?;
        terminal::register()?;
        let sender = main_window(class)?;
        let receiver = main_window(class)?;
        let mut source = App::new(sender)?;
        let mut target = App::new(receiver)?;
        source.terminal_command(terminal::IN_PANE)?;
        let index = source.active.unwrap();
        let body = source.documents[index].editor;
        let label = "Moved shell";
        source.documents[index].label = label.into();
        let rejected = source.document_transfer(index)?;
        source.dock.pending.insert(body, 0);
        source.finish_window_move(body, false);
        drop(rejected);
        assert!(source.documents[index].terminal.is_some());

        target.new_document()?;
        let untitled = target.untitled;
        target.split_active(Some(Destination::Right));
        assert_eq!(target.untitled, untitled);
        let remaining = target.group_document(0).unwrap();
        assert!(target.documents[remaining].browser.is_some());
        let destination = target.active_group();
        let pane = target.pane_rect(destination).unwrap();
        let point = Point {
            x: pane.left + 10,
            y: pane.top + 5,
        };
        target.activate(0, false);
        let transfer = source.document_transfer(index)?;
        target.receive_drop(transfer, point)?;
        source.dock.pending.insert(body, 0);
        source.finish_window_move(body, true);
        assert!(source.documents.is_empty());
        let moved = &target.documents[target.active.unwrap()];
        assert_eq!(moved.label, label);
        assert_eq!(moved.group, destination);
        assert!(moved.terminal.is_some() && is_shown(moved.editor));
        unsafe {
            DestroyWindow(sender);
            DestroyWindow(receiver);
        }
        Ok(())
    }

    #[test]
    fn guide_expands_toward_the_drop_zone_without_leaving_it() {
        let area = Rect::from_size(0, 0, 150, 24);
        assert!(guide_clip(area, 12, 5, 0.0) == Rect::from_size(12, 4, 126, 16));
        assert!(guide_clip(area, 12, 5, 0.5) == Rect::from_size(6, 2, 138, 20));
        assert!(guide_clip(area, 12, 5, 1.0) == area);
    }
}
