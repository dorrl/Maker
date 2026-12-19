mod archive;
mod associations;
mod audio_view;
mod browser;
mod build;
mod chrome;
mod codex;
mod data_view;
mod diagnostics;
mod dock;
mod editor_input;
mod explorer;
mod external_open;
mod file_actions;
mod file_watch;
mod git;
mod guide;
mod gutter;
mod highlight;
mod icons;
mod image_view;
mod media_picker;
mod media_volume;
mod motion;
mod navigation;
mod panes;
mod preferences;
mod session;
mod swatches;
mod tab_cache;
mod terminal;
mod ui;
mod video_edit;
mod video_view;

use crate::{
    i18n,
    text::{self, Color, Encoding, Language, Settings},
    theme::Theme,
    win::*,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    ffi::OsStr,
    fs, io,
    mem::zeroed,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};

const WINDOW_CLASS: &str = "MakerNativeWindow";
const COLOR_TIMER: usize = 1;
const COMPLETION_TIMER: usize = 5;
const VIEWPORT_TIMER: usize = 9;
const SEARCH_TIMER: usize = 2;
const EDITOR: usize = 300;
const LIST: usize = 302;
const QUERY: usize = 303;
const REPLACEMENT: usize = 304;
const MAX_EDITOR_PANES: usize = 128;
const GUTTER_FIRST: usize = 1400;
const GUTTER_LAST: usize = GUTTER_FIRST + MAX_EDITOR_PANES - 1;
const ACTION: usize = 306;
const SECOND: usize = 307;
const THIRD: usize = 308;
const DISMISS: usize = 309;
const HIGHLIGHT_LIMIT: usize = 160_000;
const HIGHLIGHT_WINDOW: i32 = 24_000;
const HIGHLIGHT_MARGIN: i32 = 256;
const BUTTONS: &[(usize, &str, i32)] = &[
    (FILE_MENU, "ui.file", 43),
    (EDIT_MENU, "ui.edit", 43),
    (TOOLS, "ui.view", 43),
    (terminal::MENU, "ui.terminal", 62),
    (PREFERENCES, "ui.settings", 43),
    (codex::OPEN, "codex.title", 62),
];

const NEW: usize = 100;
const OPEN: usize = 101;
const FOLDER: usize = 102;
const SAVE: usize = 103;
const SAVE_AS: usize = 104;
const SAVE_ALL: usize = 105;
const CLOSE: usize = 106;
const REOPEN: usize = 107;
const FIND: usize = 108;
const REPLACE: usize = 109;
const WORKSPACE: usize = 110;
const QUICK: usize = 111;
const GOTO: usize = 112;
const EXPLORER: usize = 113;
const REFRESH: usize = 114;
const CLOSE_FOLDER: usize = 115;
const PROBLEMS: usize = 116;
const TOOLS: usize = 117;
const PREFERENCES: usize = 118;
const THEME: usize = 119;
const FONT: usize = 120;
const BIGGER: usize = 121;
const SMALLER: usize = 122;
const RESET_FONT: usize = 123;
const WRAP: usize = 124;
const INDENT_TWO: usize = 125;
const INDENT_FOUR: usize = 126;
const INDENT_TAB: usize = 127;
const SPLIT: usize = 128;
const SPLIT_BELOW: usize = 148;
const CLOSE_EDITOR_PANE: usize = 149;
const FILE_MENU: usize = 129;
const EDIT_MENU: usize = 130;
const DOCK_SIDEBAR: usize = 131;
const COLLAPSE_FOLDERS: usize = 132;
const FULLSCREEN: usize = 133;
const SIDEBAR_TITLE: usize = 312;
const STATUS: usize = 313;
const LOCATION: usize = 314;
const EDITOR_TOOLS: usize = 315;
const WELCOME: usize = 370;
const WELCOME_OPEN: usize = 371;
const WELCOME_FOLDER: usize = 372;
const WELCOME_NEW: usize = 373;
const WELCOME_TERMINAL: usize = 395;
const NEW_WINDOW: usize = 374;
const OPEN_ANYTHING: usize = 355;
const EXPLORER_OPEN_ROOT: usize = 356;
const WELCOME_ACTIONS: [(usize, &str, Option<&str>); 4] = [
    (
        WELCOME_FOLDER,
        "ui.open.folder.action",
        Some("Ctrl+K Ctrl+O"),
    ),
    (WELCOME_OPEN, "ui.open.file", Some("Ctrl+O")),
    (WELCOME_NEW, "ui.new.file", Some("Ctrl+N")),
    (WELCOME_TERMINAL, "terminal.open", None),
];

#[derive(Clone, Copy)]
struct Paint {
    foreground: u32,
    muted: u32,
    accent: u32,
    line_number: u32,
    background: Handle,
    panel: Handle,
    chrome: Handle,
    menu: Handle,
    control: Handle,
    selected: Handle,
    border: Handle,
    accent_brush: Handle,
    thumb: Handle,
    font: Handle,
    preview_font: Handle,
    gutter_font: Handle,
    gutter_cell_width: i32,
    editor_space_points: f32,
    gutter_width: i32,
    gutter_height: i32,
    large_font: Handle,
    icon_font: Handle,
    editor_rgb: u32,
    chrome_rgb: u32,
    panel_rgb: u32,
    menu_rgb: u32,
    control_rgb: u32,
    selected_rgb: u32,
    border_rgb: u32,
    thumb_rgb: u32,
    thumb_hover_rgb: u32,
    terminal_rgb: u32,
    terminal_foreground: u32,
    terminal_ansi: [Option<u32>; 16],
    icons: [u32; 6],
    syntax_colors: [u32; crate::theme::SYNTAX_COLOR_COUNT],
    diff_backgrounds: [u32; 2],
    dpi: i32,
}

impl Paint {
    fn highlight(self, color: Color) -> u32 {
        self.syntax_colors[crate::theme::syntax_index(color)]
    }

    fn new(settings: &Settings, dpi: i32, window: Handle) -> Self {
        let colors = settings.theme.palette(settings.theme_file.as_deref());
        let background = colors.get("background");
        let panel = colors.get("panel");
        let chrome = colors.get("chrome");
        let menu = colors.get("menu");
        let control = colors.get("control");
        let selected = colors.get("selected");
        let border = colors.get("border");
        let accent = colors.get("accent");
        let thumb = colors.get("thumb");
        let thumb_hover = colors.get("thumb_hover");
        let foreground = colors.get("foreground");
        let muted = colors.get("muted");
        let icons = colors.icons();
        let gutter_font = named_font(&settings.font, settings.points * dpi / 72);
        let gutter_cell = cell_size(window, gutter_font);
        Self {
            foreground,
            muted,
            accent,
            line_number: colors.line_number(),
            background: brush(background),
            panel: brush(panel),
            chrome: brush(chrome),
            menu: brush(menu),
            control: brush(control),
            selected: brush(selected),
            border: brush(border),
            accent_brush: brush(accent),
            thumb: brush(thumb),
            font: font(13 * dpi / 96),
            preview_font: italic_font(13 * dpi / 96),
            gutter_font,
            gutter_cell_width: gutter_cell.x,
            editor_space_points: editor_space_width(window, &settings.font, settings.points)
                .unwrap_or(gutter_cell.x.max(1) as f32)
                * 72.0
                / dpi as f32,
            gutter_width: gutter_cell.x * 8 + 14 * dpi / 96,
            gutter_height: gutter_cell.y.max(1),
            large_font: font(22 * dpi / 96),
            icon_font: font(11 * dpi / 96),
            editor_rgb: background,
            chrome_rgb: chrome,
            panel_rgb: panel,
            menu_rgb: menu,
            control_rgb: control,
            selected_rgb: selected,
            border_rgb: border,
            thumb_rgb: thumb,
            thumb_hover_rgb: thumb_hover,
            terminal_rgb: colors.terminal_color("background"),
            terminal_foreground: colors.terminal_color("foreground"),
            terminal_ansi: colors.terminal_ansi(),
            icons,
            syntax_colors: colors.syntax(),
            diff_backgrounds: colors.diff_backgrounds(),
            dpi,
        }
    }

    fn release(self) {
        for object in [
            self.background,
            self.panel,
            self.chrome,
            self.menu,
            self.control,
            self.selected,
            self.border,
            self.accent_brush,
            self.thumb,
            self.font,
            self.preview_font,
            self.gutter_font,
            self.large_font,
            self.icon_font,
        ] {
            unsafe { DeleteObject(object) };
        }
    }
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static PAINT: Cell<Option<Paint>> = const { Cell::new(None) };
}

#[derive(Clone, Copy, Default)]
struct KeyModifiers {
    ctrl: bool,
    shift: bool,
    alt: bool,
}

impl KeyModifiers {
    fn current() -> Self {
        let down = |key| unsafe { GetKeyState(key) < 0 };
        Self {
            ctrl: down(0x11),
            shift: down(0x10),
            alt: down(0x12),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Find,
    Replace,
    Workspace,
    Quick,
    Goto,
    Rename,
}

impl Mode {
    fn floats(self) -> bool {
        matches!(self, Self::Find | Self::Replace | Self::Rename)
    }
}

enum DocumentMedia {
    Image(image_view::View),
    Audio(audio_view::View),
    Video(Box<video_view::View>),
}

struct Document {
    editor: Handle,
    group: usize,
    revision: u64,
    path: Option<PathBuf>,
    label: String,
    encoding: Encoding,
    language: Language,
    dirty: bool,
    saved_text: Option<tab_cache::SavedText>,
    indent: Option<editor_input::Indentation>,
    transient: bool,
    cached_text: Option<tab_cache::Text>,
    highlighting: Option<highlight::Highlighting>,
    highlight_pending: bool,
    colored_view: Option<Selection>,
    git_diff: Option<(PathBuf, bool)>,
    diagnostics: diagnostics::State,
    auto_pairs: Vec<editor_input::Pair>,
    archive_member: Option<(PathBuf, PathBuf)>,
    browser: Option<browser::Browser>,
    response: bool,
    response_url: Option<String>,
    data_view: Option<data_view::View>,
    image: Option<image_view::View>,
    audio: Option<audio_view::View>,
    video: Option<Box<video_view::View>>,
    terminal: Option<terminal::Tab>,
    terminal_move: Option<dock::MovingTerminal>,
    codex: Option<codex::Tab>,
    disk_stamp: Option<file_watch::Stamp>,
    failed_disk_stamp: Option<file_watch::Stamp>,
    external_change: bool,
    build_buttons: build::Buttons,
}

impl Document {
    fn new(
        editor: Handle,
        group: usize,
        path: Option<PathBuf>,
        label: String,
        encoding: Encoding,
        language: Language,
        build_buttons: build::Buttons,
    ) -> Self {
        Self {
            editor,
            group,
            path,
            label,
            encoding,
            language,
            build_buttons,
            revision: 0,
            dirty: false,
            saved_text: None,
            indent: None,
            transient: false,
            cached_text: None,
            highlighting: None,
            highlight_pending: false,
            colored_view: None,
            git_diff: None,
            diagnostics: diagnostics::State::default(),
            auto_pairs: Vec::new(),
            archive_member: None,
            browser: None,
            response: false,
            response_url: None,
            data_view: None,
            image: None,
            audio: None,
            video: None,
            terminal: None,
            terminal_move: None,
            codex: None,
            disk_stamp: None,
            failed_disk_stamp: None,
            external_change: false,
        }
    }

    fn data_mode(&self) -> data_view::ViewMode {
        if self.image.as_ref().is_some_and(|view| view.svg) {
            return data_view::ViewMode::Image;
        }
        self.data_view
            .as_ref()
            .map_or(data_view::ViewMode::Raw, data_view::View::mode)
    }

    fn source_visible(&self) -> bool {
        self.browser.is_none()
            && self.image.is_none()
            && self.audio.is_none()
            && self.video.is_none()
            && self.codex.is_none()
            && !self.is_terminal()
            && self.data_mode() == data_view::ViewMode::Raw
    }

    fn is_terminal(&self) -> bool {
        self.terminal.is_some() || self.terminal_move.is_some()
    }

    fn is_raster(&self) -> bool {
        self.image
            .as_ref()
            .is_some_and(|view| !view.svg && view.pdf.is_none())
    }

    fn pdf(&self) -> Option<&image_view::pdf::Document> {
        self.image.as_ref()?.pdf.as_ref()
    }

    fn modified(&self) -> bool {
        if self.is_terminal() || self.video.is_some() || self.codex.is_some() {
            false
        } else if let Some(view) = &self.audio {
            view.dirty()
        } else if let Some(pdf) = self.pdf() {
            pdf.dirty()
        } else if self.is_raster() {
            self.image
                .as_ref()
                .and_then(|view| view.raster.as_ref())
                .is_some_and(image_view::Raster::dirty)
        } else {
            let content = self.content_editor();
            if content == self.editor {
                send(self.editor, EM_GETMODIFY, 0, 0) != 0
            } else {
                self.source_differs(content)
            }
        }
    }

    fn source_differs(&self, editor: Handle) -> bool {
        self.saved_text
            .as_ref()
            .is_none_or(|saved| !saved.matches(editor))
    }

    fn sync_source_modified(&self) {
        if !self.is_preview()
            && !self.is_raster()
            && self.pdf().is_none()
            && self.audio.is_none()
            && self.video.is_none()
        {
            let dirty = self.source_differs(self.editor);
            if (send(self.editor, EM_GETMODIFY, 0, 0) != 0) != dirty {
                send(self.editor, EM_SETMODIFY, usize::from(dirty), 0);
            }
        }
    }

    fn content_editor(&self) -> Handle {
        self.data_view
            .as_ref()
            .and_then(data_view::View::edited_pretty)
            .unwrap_or(self.editor)
    }

    fn is_preview(&self) -> bool {
        self.git_diff.is_some() || self.archive_member.is_some() || self.response
    }
}

enum ListItem {
    Draft,
    File(PathBuf, Option<usize>),
    Folder {
        path: PathBuf,
        depth: usize,
        open: bool,
    },
    Archive {
        path: PathBuf,
        depth: usize,
        open: bool,
    },
    ArchiveMember {
        archive: PathBuf,
        path: PathBuf,
        depth: usize,
        directory: bool,
        open: bool,
    },
    Match {
        path: PathBuf,
        line: usize,
        column: usize,
        excerpt: String,
    },
    Issue {
        index: usize,
        line: usize,
        kind: text::BracketIssue,
    },
    Git(git::Change),
    Group(String),
}

struct Search {
    receiver: mpsc::Receiver<Vec<ListItem>>,
    cancel: Arc<AtomicBool>,
}
impl Drop for Search {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

struct EditorPane {
    selected: Option<Handle>,
    gutter: Handle,
    gutter_scroll: (Handle, isize, i32),
    data_buttons: [Handle; data_view::BUTTON_LABELS.len()],
    build_buttons: [Handle; build::LABELS.len()],
}

impl EditorPane {
    fn new(window: Handle, group: usize) -> io::Result<Self> {
        Ok(Self {
            selected: None,
            gutter: child(window, GUTTER_FIRST + group, chrome::SURFACE, "", 0)?,
            gutter_scroll: (0, 0, 0),
            data_buttons: data_view::pane_buttons(window, group)?,
            build_buttons: build::pane_buttons(window, group)?,
        })
    }

    fn buttons(&self) -> impl Iterator<Item = Handle> {
        self.data_buttons.into_iter().chain(self.build_buttons)
    }
}

struct App {
    window: Handle,
    toolbar: Vec<(Handle, i32)>,
    open_anything: Handle,
    editor_panes: Vec<EditorPane>,
    build_tools: build::Tools,
    navigation: navigation::Navigation,
    chrome: chrome::Chrome,
    dock: dock::Dock,
    audio_drop: Option<audio_view::DropLocation>,
    secondary_browser: Option<browser::Browser>,
    detached: bool,
    terminal: terminal::Panel,
    explorer: explorer::Explorer,
    git: git::Panel,
    sidebar_title: Handle,
    open_workspace: Handle,
    list: Handle,
    gutter_caret: Cell<Option<(Handle, usize)>>,
    status: Handle,
    location: Handle,
    mode_label: Handle,
    editor_tools: Handle,
    welcome: Handle,
    welcome_actions: [Handle; WELCOME_ACTIONS.len()],
    query: Handle,
    replacement: Handle,
    action: Handle,
    second: Handle,
    third: Handle,
    dismiss: Handle,
    documents: Vec<Document>,
    active: Option<usize>,
    window_title: RefCell<String>,
    untitled: usize,
    recently_closed: Vec<PathBuf>,
    root: Option<PathBuf>,
    files: Vec<PathBuf>,
    files_stale: bool,
    expanded: HashSet<PathBuf>,
    explorer_selection: Option<PathBuf>,
    explorer_top: usize,
    list_items: Vec<ListItem>,
    sidebar: bool,
    layout_resizing: bool,
    showing_issues: bool,
    mode: Option<Mode>,
    symbol_rename: Option<(Handle, text::symbols::Rename)>,
    completion_pending: Option<Handle>,
    last_find: String,
    search: Option<Search>,
    settings: Settings,
    pending_chord: bool,
    fresh_window: bool,
    pending_files: Vec<PathBuf>,
    fullscreen: Option<SavedWindow>,
    video_timer_interval: u32,
    file_watch: file_watch::Watcher,
    preferences_window: Handle,
    recent_file_list: Handle,
    dpi: i32,
}

pub fn run() -> io::Result<()> {
    let mut args = std::env::args_os().skip(1).peekable();
    let fresh_window = args.next_if(|arg| arg == "--new-window").is_some();
    let paths = args.map(PathBuf::from).collect::<Vec<_>>();
    let startup = if !fresh_window && external_open::file_request(&paths) {
        let guard = external_open::Startup::acquire()?;
        if external_open::forward(&paths)? {
            return Ok(());
        }
        Some(guard)
    } else {
        None
    };
    let _ole = Ole::init()?;
    setup(WINDOW_CLASS, window_proc)?;
    chrome::register()?;
    terminal::register()?;
    preferences::register()?;
    let window = main_window(WINDOW_CLASS)?;
    let mut app = App::new(window)?;
    app.fresh_window = fresh_window;
    let maximized = if startup.is_some() {
        // A file-only launch must never overwrite the regular workspace or its drafts.
        app.detached = true;
        app.queue_external_files(paths)?;
        false
    } else if paths.is_empty() && !fresh_window {
        app.restore_session()
    } else {
        app.open_paths(paths);
        false
    };
    let result = run_window(app, maximized, startup);
    dock::wait_for_windows();
    result
}

fn run_window(
    mut app: App,
    maximized: bool,
    startup: Option<external_open::Startup>,
) -> io::Result<()> {
    let window = app.window;
    let _registration = app.dock.register(window);
    let restore_fullscreen = app.fullscreen.is_some();
    app.layout();
    APP.with_borrow_mut(|slot| *slot = Some(app));
    show_main_window(window, maximized);
    external_open::mark_active(window);
    drop(startup);
    if restore_fullscreen {
        fullscreen(window, None);
    }
    unsafe {
        UpdateWindow(window);
    }
    with_app(|app| app.focus_editor());
    let mut message: Msg = unsafe { zeroed() };
    loop {
        match unsafe { GetMessageW(&mut message, 0, 0, 0) } {
            -1 => return Err(io::Error::last_os_error()),
            0 => break,
            _ => {}
        }
        if message.message == WM_MOUSEWHEEL {
            let hovered = window_from_screen_point(Point::packed(message.lparam));
            if unsafe {
                matches!(
                    GetDlgCtrlID(hovered) as usize,
                    image_view::SURFACE | audio_view::SURFACE | terminal::BODY
                ) && GetParent(hovered) == window
                    || matches!(
                        GetDlgCtrlID(hovered) as usize,
                        codex::TRANSCRIPT_ID | codex::INPUT_ID | codex::DRAFT_PREVIEW_ID
                    ) && GetParent(GetParent(hovered)) == window
            } {
                message.window = hovered;
            }
            if matches!(
                unsafe { GetDlgCtrlID(message.window) } as usize,
                EDITOR
                    | data_view::PRETTY_EDITOR
                    | codex::TRANSCRIPT_ID
                    | codex::INPUT_ID
                    | GUTTER_FIRST..=GUTTER_LAST
            ) {
                merge_queued_wheel(&mut message);
            }
        }
        if matches!(
            message.message,
            WM_LBUTTONDOWN | WM_MBUTTONDOWN | WM_RBUTTONDOWN | WM_NCLBUTTONDOWN
        ) {
            with_app(|app| {
                if message.window != app.terminal.rename {
                    app.finish_terminal_rename(false, false);
                }
            });
            with_app(|app| {
                app.dismiss_codex_usage(message.window);
                app.dismiss_menu_at(message.window, message.point);
                if ![
                    app.explorer.input,
                    app.explorer.file,
                    app.explorer.folder,
                    app.list,
                ]
                .contains(&message.window)
                {
                    app.cancel_explorer_edit(false);
                }
            });
        }
        if matches!(
            message.message,
            WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP
        ) && message.wparam == 0x11
        {
            with_app(|app| app.refresh_terminal_cursor());
        }
        let used = if matches!(message.message, WM_KEYDOWN | WM_SYSKEYDOWN) {
            media_picker::key(message.window, message.wparam as i32)
                .or_else(|| image_view::picker_key(message.window, message.wparam as i32))
                .or_else(|| {
                    video_edit::keyboard(
                        message.window,
                        message.wparam as i32,
                        KeyModifiers::current(),
                    )
                })
                .unwrap_or_else(|| {
                    with_app(|app| {
                        if preferences::has_focus(app.preferences_window, message.window) {
                            preferences::keyboard(app.preferences_window, message.wparam as i32)
                        } else {
                            app.keyboard(
                                message.window,
                                message.wparam as i32,
                                KeyModifiers::current(),
                            )
                        }
                    })
                    .unwrap_or(false)
                })
        } else {
            false
        };
        if !used {
            unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            if matches!(
                message.message,
                WM_LBUTTONUP | WM_MBUTTONDOWN | WM_RBUTTONDOWN
            ) && with_app(|app| message.window == app.list && app.explorer_editing())
                .unwrap_or(false)
            {
                unsafe { PostMessageW(window, explorer::CANCEL_EDIT, 0, 0) };
            }
        }
    }
    APP.with_borrow_mut(|slot| {
        slot.take();
    });
    PAINT.with(|paint| {
        if let Some(old) = paint.take() {
            old.release();
        }
    });
    Ok(())
}

fn with_app<T>(f: impl FnOnce(&mut App) -> T) -> Option<T> {
    APP.with(|slot| slot.try_borrow_mut().ok()?.as_mut().map(f))
}

extern "system" fn window_proc(window: Handle, message: u32, wp: usize, lp: isize) -> isize {
    if chrome::handle_parent_message(message, wp, lp) {
        return 0;
    }
    match message {
        external_open::COPY_DATA => return unsafe { external_open::receive(window, lp) },
        diagnostics::READY => {
            with_app(|app| app.complete_syntax_check(wp as Handle));
            return 0;
        }
        navigation::READY => {
            with_app(App::complete_definition);
            return 0;
        }
        swatches::OPEN => {
            swatches::open(window, wp as Handle, Point::packed(lp));
            return 0;
        }
        data_view::READY => {
            with_app(|app| app.complete_data_view(wp as Handle));
            return 0;
        }
        image_view::READY => {
            with_app(|app| app.complete_image(wp as Handle));
            return 0;
        }
        audio_view::READY => {
            with_app(|app| app.complete_audio(wp as Handle));
            return 0;
        }
        video_view::READY => {
            with_app(|app| app.video_event(wp, lp as i32));
            return 0;
        }
        media_volume::CHANGED => {
            with_app(|app| app.refresh_media_volumes());
            return 0;
        }
        data_view::TOGGLE => {
            with_app(|app| app.toggle_data_row(wp as Handle, lp as usize));
            return 0;
        }
        dock::WINDOW_DROP => {
            with_app(App::receive_window_drops);
            return 0;
        }
        dock::WINDOW_RECEIPT => {
            with_app(|app| app.finish_window_move(wp as Handle, lp != 0));
            return 0;
        }
        dock::WINDOW_PREVIEW => {
            with_app(|app| app.receive_tab_preview(wp, Point::packed(lp)));
            return 0;
        }
        browser::SEARCH_READY => {
            with_app(|app| app.complete_browser_search(wp as Handle));
            return 0;
        }
        browser::HTTP_READY => {
            with_app(|app| app.complete_http(wp as Handle));
            return 0;
        }
        browser::SELECT => {
            with_app(|app| {
                if let Err(error) =
                    app.browse_row(wp as Handle, lp as usize >> 2, lp & 2 != 0, lp & 1 != 0)
                {
                    app.show_error(error);
                }
            });
            return 0;
        }
        git::READY => {
            with_app(App::git_tick);
            return 0;
        }
        explorer::CANCEL_EDIT => {
            with_app(|app| app.cancel_explorer_edit(false));
            return 0;
        }
        0x0006 => {
            if wp & 0xffff != 0 {
                external_open::mark_active(window);
            }
            with_app(|app| {
                if wp & 0xffff == 0 {
                    app.close_menu(false);
                    app.dismiss_codex_usage(0);
                    app.release_audio_output();
                } else {
                    app.queue_audio_output();
                }
            });
        }
        WM_DESTROY => {
            external_open::forget(window);
            with_app(|app| {
                app.cancel_tab_drag();
                app.clear_dock();
                app.release_audio_output();
            });
            unsafe { PostQuitMessage(0) };
            return 0;
        }
        WM_CLOSE => {
            if with_app(App::prepare_session_exit).unwrap_or(false) {
                unsafe {
                    DestroyWindow(window);
                }
            }
            return 0;
        }
        WM_SIZE => {
            with_app(|app| {
                if wp != 1 {
                    if app.layout_resizing {
                        app.layout_geometry();
                    } else {
                        app.layout();
                    }
                }
                if !app.layout_resizing {
                    app.queue_session_save();
                }
            });
            return 0;
        }
        WM_ENTERSIZEMOVE => {
            with_app(|app| app.layout_resizing = true);
            return 0;
        }
        WM_EXITSIZEMOVE => {
            with_app(App::finish_layout_resize);
            return 0;
        }
        WM_MOVE => {
            with_app(|app| app.queue_session_save());
            return 0;
        }
        WM_DPICHANGED => {
            let rect = unsafe { &*(lp as *const Rect) };
            unsafe {
                SetWindowPos(
                    window,
                    0,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    0x14,
                );
            }
            with_app(|app| {
                app.dpi = (wp & 0xffff) as i32;
                app.apply_preferences();
            });
            return 0;
        }
        WM_COMMAND => {
            let id = wp & 0xffff;
            let event = (wp >> 16) as u16;
            if matches!(id, EDITOR | data_view::PRETTY_EDITOR) && event == EN_CHANGE {
                swatches::invalidate(lp);
            }
            with_app(|app| app.on_command(id, event, lp));
            return 0;
        }
        WM_NOTIFY => {
            if lp == 0 {
                return 0;
            }
            let notice = unsafe { &*(lp as *const Notify) };
            if notice.code == data_view::markdown::EN_LINK {
                let link = unsafe { &*(lp as *const data_view::markdown::LinkNotice) };
                return with_app(|app| app.markdown_link(link)).map_or(0, isize::from);
            }
            with_app(|app| app.on_notify(notice));
            return 0;
        }
        WM_HSCROLL
            if lp != 0
                && matches!(
                    unsafe { GetDlgCtrlID(lp) } as usize,
                    audio_view::FIRST_SLIDER..=audio_view::LAST_SLIDER | audio_view::VOLUME_SLIDER
                ) =>
        {
            with_app(|app| {
                if unsafe { GetDlgCtrlID(lp) } as usize == audio_view::VOLUME_SLIDER {
                    app.audio_volume_from_slider(lp);
                } else {
                    app.update_audio_parameter(lp, true);
                }
            });
            return 0;
        }
        WM_TIMER => {
            if wp == motion::TIMER {
                motion::tick(window);
                with_app(|app| {
                    app.finish_chrome_motion();
                });
                return 0;
            }
            with_app(|app| match wp {
                external_open::TIMER => app.open_pending_files(),
                COLOR_TIMER => app.repaint_editor(),
                codex::TIMER => app.codex_tick(),
                VIEWPORT_TIMER => app.repaint_viewport(),
                chrome::LAYOUT_RESIZE_TIMER => {
                    app.flush_sidebar_resize();
                    app.flush_splitter_resize();
                }
                chrome::TAB_DRAG_TIMER => app.poll_tab_drag(),
                COMPLETION_TIMER => app.tick_completion(),
                SEARCH_TIMER => app.check_search(),
                browser::TIMER => app.start_browser_searches(),
                terminal::TIMER => app.terminal_tick(),
                audio_view::TIMER => app.audio_tick(),
                audio_view::OUTPUT_TIMER => app.audio_output_tick(),
                video_view::TIMER => app.video_tick(),
                archive::TIMER => app.archive_tick(),
                session::TIMER => {
                    if !app.audio_is_playing() {
                        let _ = app.save_session();
                    }
                }
                git::TIMER => app.git_tick(),
                file_watch::TIMER => app.file_watch_tick(),
                tab_cache::TIMER => app.suspend_hidden_tabs(),
                _ => {}
            });
            return 0;
        }
        WM_DROPFILES => {
            let (paths, point) = dropped_files(wp as Handle);
            with_app(|app| {
                if let Some(result) = point.and_then(|point| app.drop_audio_files(point, &paths)) {
                    if let Err(error) = result {
                        app.show_error(error);
                    }
                } else {
                    app.open_paths(paths);
                }
            });
            return 0;
        }
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            buffered_paint(window, |dc, rect| {
                let Some(palette) = PAINT.get() else {
                    return;
                };
                let px = |n| n * palette.dpi / 96;
                fill(dc, rect, palette.background);
                fill(
                    dc,
                    Rect {
                        bottom: px(34),
                        ..rect
                    },
                    palette.chrome,
                );
                fill(
                    dc,
                    Rect {
                        top: px(33),
                        bottom: px(34),
                        ..rect
                    },
                    palette.border,
                );
                let bottom = (rect.bottom - px(26)).max(0);
                fill(
                    dc,
                    Rect {
                        top: bottom,
                        ..rect
                    },
                    palette.chrome,
                );
                fill(
                    dc,
                    Rect {
                        top: bottom,
                        bottom: bottom + 1,
                        ..rect
                    },
                    palette.border,
                );
                with_app(|app| {
                    if app.sidebar {
                        let side = app.sidebar_size(rect.width());
                        let left = if app.settings.sidebar_right {
                            rect.right - side
                        } else {
                            0
                        };
                        fill(
                            dc,
                            Rect::from_size(left, px(34), side, bottom - px(34)),
                            palette.panel,
                        );
                    }
                });
            });
            return 0;
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORLISTBOX | WM_CTLCOLOREDIT | WM_CTLCOLORBTN => {
            if let Some(palette) = PAINT.get() {
                let id = unsafe { GetDlgCtrlID(lp) } as usize;
                let (brush, background, foreground) = match id {
                    codex::FIRST_CONTROL..=codex::LAST_CONTROL => {
                        (palette.control, palette.control_rgb, palette.foreground)
                    }
                    SIDEBAR_TITLE
                        if with_app(|app| app.explorer_root_selected()).unwrap_or(false) =>
                    {
                        (palette.panel, palette.panel_rgb, palette.accent)
                    }
                    SIDEBAR_TITLE | LIST | git::GRAPH_LIST | browser::RESULTS => {
                        (palette.panel, palette.panel_rgb, palette.foreground)
                    }
                    git::EXPLORER_VIEW | git::CHANGES_VIEW => {
                        (palette.chrome, palette.chrome_rgb, palette.foreground)
                    }
                    explorer::NEW_FILE
                    | explorer::NEW_FOLDER
                    | git::FETCH
                    | git::PULL
                    | git::PUSH => (palette.panel, palette.panel_rgb, palette.foreground),
                    git::MESSAGE => (palette.background, palette.editor_rgb, palette.foreground),
                    _ if message == WM_CTLCOLORBTN => {
                        (palette.control, palette.control_rgb, palette.foreground)
                    }
                    _ if message == WM_CTLCOLOREDIT => {
                        (palette.control, palette.control_rgb, palette.foreground)
                    }
                    browser::QUERY_ID => (palette.control, palette.control_rgb, palette.foreground),
                    STATUS | LOCATION => (palette.chrome, palette.chrome_rgb, palette.muted),
                    _ => (palette.background, palette.editor_rgb, palette.foreground),
                };
                unsafe {
                    SetTextColor(wp as Handle, foreground);
                    SetBkColor(wp as Handle, background);
                }
                return brush;
            }
        }
        WM_DRAWITEM => {
            if let Some(palette) = PAINT.get() {
                let item = unsafe { &*(lp as *const DrawItem) };
                match item.id as usize {
                    codex::FIRST_CONTROL..=codex::LAST_CONTROL => {
                        codex::paint_button(item, palette)
                    }
                    data_view::TREE => with_app(|app| app.paint_data_row(item, palette))
                        .unwrap_or_else(|| fill(item.dc, item.rect, palette.background)),
                    browser::RESULTS => chrome::paint_file_row(item, palette, palette.dpi),
                    browser::FIELD_FRAME | browser::HERO => {
                        with_app(|app| app.paint_browser(item, palette));
                    }
                    explorer::NEW_FILE | explorer::NEW_FOLDER => {
                        explorer::paint_button(item, palette)
                    }
                    git::EXPLORER_VIEW | git::CHANGES_VIEW => {
                        git::paint_sidebar_tab(item, palette);
                    }
                    git::FETCH | git::PULL | git::PUSH => git::paint_remote_button(item, palette),
                    git::COMMIT => git::paint_primary_button(
                        item,
                        palette,
                        with_app(|app| app.git.show_sync()).unwrap_or(false),
                    ),
                    EDITOR_TOOLS => {
                        let shade = motion::value(
                            motion::Key::control(item.window, motion::Effect::Reveal),
                            true,
                        );
                        let opening =
                            with_app(|app| app.mode.is_some_and(Mode::floats)).unwrap_or(true);
                        let border = if opening {
                            motion::mix(palette.accent, palette.border_rgb, shade)
                        } else {
                            palette.border_rgb
                        };
                        fill_color(item.dc, item.rect, border);
                        fill(
                            item.dc,
                            Rect {
                                left: item.rect.left + 1,
                                top: item.rect.top + 1,
                                right: item.rect.right - 1,
                                bottom: item.rect.bottom - 1,
                            },
                            palette.panel,
                        );
                    }
                    WELCOME => {
                        fill(item.dc, item.rect, palette.background);
                        let left = item.rect.left + 2;
                        let px = |n| n * palette.dpi / 96;
                        draw_label(
                            item.dc,
                            Rect::from_size(left, item.rect.top, item.rect.width(), px(36)),
                            "Maker",
                            palette.large_font,
                            palette.foreground,
                            false,
                        );
                        draw_label(
                            item.dc,
                            Rect::from_size(
                                left,
                                item.rect.top + px(40),
                                item.rect.width(),
                                px(24),
                            ),
                            i18n::text("ui.drop.files.or.folders"),
                            palette.font,
                            palette.muted,
                            false,
                        );
                    }
                    LIST => chrome::paint_file_row(item, palette, palette.dpi),
                    OPEN_ANYTHING | EXPLORER_OPEN_ROOT | WELCOME_FOLDER | WELCOME_OPEN
                    | WELCOME_NEW | WELCOME_TERMINAL => {
                        chrome::paint_workbench_action(item, palette);
                    }
                    git::GRAPH_LIST => {
                        with_app(|app| app.paint_graph_row(item, palette))
                            .unwrap_or_else(|| fill(item.dc, item.rect, palette.panel));
                    }
                    audio_view::FIRST_BUTTON..=audio_view::LAST_BUTTON
                    | audio_view::PITCH_LABEL
                    | audio_view::SPEED_LABEL
                    | audio_view::GAIN_LABEL
                    | audio_view::ADD_TRACK
                    | audio_view::BLANK_TRACK
                    | audio_view::TRACK_START_LABEL
                    | audio_view::VOLUME_BUTTON => {
                        audio_view::paint_control(item, palette);
                    }
                    id => {
                        let toolbar = BUTTONS.iter().any(|button| button.0 == id);
                        let mode = (data_view::FIRST_MODE..=data_view::LAST_MODE).contains(&id);
                        let data_button = mode
                            || (data_view::OPEN_WEB_FIRST..=data_view::OPEN_WEB_LAST).contains(&id)
                            || (build::FIRST..=build::LAST).contains(&id);
                        let active = with_app(|app| {
                            if mode {
                                app.data_mode_selected(id)
                            } else {
                                app.menu_owner() == Some(id)
                            }
                        })
                        .unwrap_or(false);
                        let base = if toolbar {
                            palette.chrome_rgb
                        } else {
                            palette.control_rgb
                        };
                        let tint = chrome::button_tint(item, palette, base, active);
                        if matches!(
                            id,
                            browser::WORK_FOLDER
                                | browser::OPEN_FILE
                                | browser::RECENT_FILE
                                | browser::OPEN_TERMINAL
                        ) {
                            fill(item.dc, item.rect, palette.background);
                            fill_rounded(item.dc, item.rect, (5 * palette.dpi / 96).max(1), tint);
                        } else {
                            fill_color(item.dc, item.rect, tint);
                            if data_button {
                                fill(
                                    item.dc,
                                    Rect {
                                        right: item.rect.left + 1,
                                        ..item.rect
                                    },
                                    palette.border,
                                );
                            }
                        }
                        draw_label(
                            item.dc,
                            item.rect,
                            &caption(item.window),
                            palette.font,
                            if active {
                                palette.accent
                            } else {
                                palette.foreground
                            },
                            true,
                        );
                    }
                }
                return 1;
            }
        }
        WM_SETTINGCHANGE => {
            motion::refresh(window);
            with_app(|app| {
                app.finish_chrome_motion();
                app.layout();
            });
        }
        _ => {}
    }
    unsafe { DefWindowProcW(window, message, wp, lp) }
}

impl App {
    fn new(window: Handle) -> io::Result<Self> {
        let settings = Settings::load();
        i18n::select(settings.locale);
        let static_label =
            |id, label| child(window, id, "STATIC", label, SS_CENTERIMAGE | SS_NOPREFIX);
        let button = |id, label| -> io::Result<_> {
            let control = child(window, id, "BUTTON", label, BS_OWNERDRAW | WS_TABSTOP)?;
            chrome::watch_control(control, true);
            Ok(control)
        };
        let input = |id| ui::input(window, id, "", WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL);
        let toolbar = BUTTONS
            .iter()
            .map(|&(id, label, size)| Ok((button(id, i18n::text(label))?, size)))
            .collect::<io::Result<Vec<_>>>()?;
        let [folder, open, new, terminal] = WELCOME_ACTIONS;
        let mut app = Self {
            window,
            toolbar,
            open_anything: button(OPEN_ANYTHING, i18n::text("ui.open.a.file.folder.or.url"))?,
            editor_panes: vec![EditorPane::new(window, 0)?],
            build_tools: build::Tools::new(),
            navigation: navigation::Navigation::default(),
            chrome: chrome::Chrome::new(window)?,
            dock: dock::Dock::new(window)?,
            audio_drop: None,
            secondary_browser: None,
            detached: false,
            terminal: terminal::Panel::new(window)?,
            explorer: explorer::Explorer::new(window)?,
            git: git::Panel::new(window)?,
            sidebar_title: static_label(SIDEBAR_TITLE, crate::i18n::text("ui.explorer"))?,
            open_workspace: button(EXPLORER_OPEN_ROOT, i18n::text("ui.open.folder.action"))?,
            list: child(
                window,
                LIST,
                "LISTBOX",
                "",
                LBS_NOTIFY
                    | LBS_EXTENDEDSEL
                    | LBS_OWNERDRAWFIXED
                    | LBS_HASSTRINGS
                    | LBS_NOINTEGRALHEIGHT
                    | LBS_DISABLENOSCROLL
                    | WS_TABSTOP
                    | WS_VSCROLL,
            )?,
            gutter_caret: Cell::new(None),
            status: static_label(STATUS, "")?,
            location: static_label(LOCATION, "")?,
            mode_label: static_label(0, "")?,
            editor_tools: child(window, EDITOR_TOOLS, "STATIC", "", 0x000d)?,
            welcome: child(window, WELCOME, "STATIC", "Maker", 0x000d)?,
            welcome_actions: [
                button(folder.0, i18n::text(folder.1))?,
                button(open.0, i18n::text(open.1))?,
                button(new.0, i18n::text(new.1))?,
                button(terminal.0, i18n::text(terminal.1))?,
            ],
            query: input(QUERY)?,
            replacement: input(REPLACEMENT)?,
            action: button(ACTION, "")?,
            second: button(SECOND, "")?,
            third: button(THIRD, "")?,
            dismiss: button(DISMISS, crate::i18n::text("ui.close"))?,
            documents: Vec::new(),
            active: None,
            window_title: RefCell::new("Maker".into()),
            untitled: 0,
            recently_closed: Vec::new(),
            root: None,
            files: Vec::new(),
            files_stale: false,
            expanded: HashSet::new(),
            explorer_selection: None,
            explorer_top: 0,
            list_items: Vec::new(),
            sidebar: true,
            layout_resizing: false,
            showing_issues: false,
            mode: None,
            symbol_rename: None,
            completion_pending: None,
            last_find: String::new(),
            search: None,
            settings,
            pending_chord: false,
            fresh_window: false,
            pending_files: Vec::new(),
            fullscreen: None,
            video_timer_interval: 0,
            file_watch: file_watch::Watcher::default(),
            preferences_window: 0,
            recent_file_list: 0,
            dpi: unsafe { GetDpiForWindow(window) }.max(96) as i32,
        };
        unsafe {
            DragAcceptFiles(window, 1);
            SetTimer(window, file_watch::TIMER, 110, 0);
        }
        chrome::watch_control(app.list, false);
        app.refresh_locale_labels();
        app.apply_preferences();
        Ok(app)
    }

    fn px(&self, unit: i32) -> i32 {
        unit * self.dpi / 96
    }

    fn layout(&mut self) {
        self.layout_children();
        repaint(self.window);
    }

    fn layout_children(&mut self) {
        let visible: Vec<_> = self.visible_documents().collect();
        for index in visible {
            if let Err(error) = self.wake_tab(index) {
                self.report(&error.to_string());
            }
        }
        self.layout_geometry();
        self.update_image_status();
        self.update_audio_status();
        self.refresh_tab();
        for group in self.editor_groups() {
            repaint(self.editor_panes[group].gutter);
        }
    }

    fn layout_geometry(&mut self) {
        let rect = bounds(self.window);
        batch_child_layout(self.window, || self.layout_primary_geometry(rect));
        self.layout_videos();
        self.clamp_tab_scroll();
        if !self.layout_resizing {
            self.update_terminal_geometry();
        }

        // These overlays use the actual client coordinates of their anchors.
        batch_child_layout(self.window, || {
            self.sync_scrollbars();
            self.layout_explorer_edit();
            self.layout_tree_edits(None);
            self.layout_terminal_rename();
            self.layout_input(rect.width(), self.px(34) + self.px(6));
            self.position_menu();
        });
    }

    fn finish_layout_resize(&mut self) {
        self.layout_resizing = false;
        self.layout_geometry();
        self.update_image_status();
        for index in self.visible_documents() {
            let doc = &self.documents[index];
            self.schedule_viewport_highlight(doc.editor);
            repaint(self.editor_panes[doc.group].gutter);
        }
        self.queue_session_save();
    }

    fn layout_primary_geometry(&mut self, rect: Rect) {
        let (width, height) = (rect.width(), rect.height());
        let bar = self.px(34);
        let step = self.px(6);
        self.layout_workbench_header(width);
        let mut top = bar;
        if self.mode.is_some_and(|mode| !mode.floats()) {
            top += self.px(30) + 2 * step;
        }
        let bottom = (height - self.px(26)).max(top);
        let side = if self.sidebar {
            self.sidebar_size(width)
        } else {
            0
        };
        let dock_right = self.settings.sidebar_right;
        let side_left = if dock_right { width - side } else { 0 };
        let divider = if self.sidebar { self.px(7) } else { 0 };
        let edge = if dock_right {
            side_left - divider
        } else {
            side
        };
        let editor_left = if dock_right { 0 } else { side + divider };
        let editor_width = (width - side - divider).max(0);
        let activity = if self.sidebar {
            self.px(36).min(side / 3)
        } else {
            0
        };
        let content_left = if dock_right {
            side_left
        } else {
            side_left + activity
        };
        let content_width = (side - activity).max(0);
        let activity_left = if dock_right {
            side_left + content_width
        } else {
            side_left
        };
        self.layout_sidebar_tabs(Rect::from_size(activity_left, top, activity, bottom - top));
        place(
            self.sidebar_title,
            content_left + self.px(9),
            top,
            content_width
                - self.px(if self.git.open {
                    38
                } else if self.root.is_some() && self.is_tree() {
                    72
                } else {
                    18
                }),
            bar,
        );
        let sidebar_content = Rect::from_size(content_left, top, content_width, bottom - top);
        let list_top = self.layout_git_controls(sidebar_content, bar);
        let changes_bottom = self.layout_git_graph(sidebar_content, list_top);
        self.dock.sidebar_area =
            Rect::from_size(content_left, list_top, content_width, bottom - list_top);
        let sidebar_middle = list_top + (bottom - list_top) * self.dock.sidebar_ratio / 100;
        let can_split_sidebar = self.sidebar && !self.git.open && bottom - list_top >= self.px(120);
        self.dock.sidebar = if can_split_sidebar {
            Rect::from_size(
                content_left,
                sidebar_middle,
                content_width,
                bottom - sidebar_middle,
            )
        } else {
            Rect::default()
        };
        let sidebar_split = can_split_sidebar && self.secondary_browser.is_some();
        place(
            self.list,
            content_left,
            list_top,
            content_width,
            if sidebar_split {
                sidebar_middle - list_top
            } else {
                changes_bottom - list_top
            },
        );
        place(
            self.dock.sidebar_splitter,
            content_left,
            sidebar_middle,
            content_width,
            step,
        );
        show(self.dock.sidebar_splitter, sidebar_split);
        show(self.sidebar_title, self.sidebar);
        let empty_workspace = self.sidebar
            && !self.git.open
            && self.is_tree()
            && self.root.is_none()
            && !self.documents.is_empty()
            && content_width >= self.px(100)
            && bottom - list_top >= self.px(44);
        if empty_workspace {
            place(
                self.open_workspace,
                content_left + self.px(12),
                list_top + self.px(10),
                content_width - self.px(24),
                self.px(29),
            );
        }
        show(self.open_workspace, empty_workspace);
        show(self.list, self.sidebar && !empty_workspace);
        self.layout_explorer_buttons(Rect::from_size(content_left, top, content_width, bar));
        if self.sidebar {
            show_overlay(
                self.chrome.divider,
                Rect::from_size(edge, top, divider, bottom - top),
            );
        } else {
            show(self.chrome.divider, false);
        }

        self.dock.area = Rect::from_size(editor_left, top, editor_width, bottom - top);
        self.dock.layout_editor(step);
        for group in 0..self.editor_panes.len() {
            let tabs = self.chrome.tab_handle(group);
            let breadcrumb = self.chrome.breadcrumb_handle(group);
            let controls = &self.editor_panes[group];
            let Some(pane) = self.pane_rect(group) else {
                for control in [tabs, breadcrumb, controls.gutter]
                    .into_iter()
                    .chain(controls.buttons())
                {
                    show(control, false);
                }
                continue;
            };
            let visible = pane.width() > 0 && pane.height() >= bar;
            place(
                tabs,
                pane.left,
                pane.top,
                pane.width(),
                pane.height().min(bar),
            );
            let breadcrumb_height = (pane.height() - bar).clamp(0, self.px(23));
            let show_breadcrumb =
                visible && breadcrumb_height >= self.px(18) && self.group_has_breadcrumb(group);
            let breadcrumb_rect =
                Rect::from_size(pane.left, pane.top + bar, pane.width(), breadcrumb_height);
            let breadcrumb_width =
                self.layout_data_buttons(group, breadcrumb_rect, show_breadcrumb);
            let breadcrumb_width = self.layout_build_buttons(
                group,
                Rect::from_size(
                    breadcrumb_rect.left,
                    breadcrumb_rect.top,
                    breadcrumb_width,
                    breadcrumb_rect.height(),
                ),
                show_breadcrumb,
            );
            place(
                breadcrumb,
                pane.left,
                pane.top + bar,
                breadcrumb_width,
                breadcrumb_height,
            );
            show(tabs, visible);
            show(breadcrumb, show_breadcrumb);
        }
        self.layout_welcome(self.pane_content(self.active_group()));
        let gutter_width = PAINT.get().map_or(self.px(52), |paint| paint.gutter_width);
        let inset = |pane: Rect| gutter_width.min(pane.width() / 2).max(0);
        for &(group, _) in &self.dock.editor_layout.panes {
            let gutter = self.editor_panes[group].gutter;
            let pane = self.pane_content(group);
            let has_editor = self
                .group_document(group)
                .is_some_and(|i| self.documents[i].source_visible());
            place(gutter, pane.left, pane.top, inset(pane), pane.height());
            show(gutter, has_editor && inset(pane) > 0 && pane.height() > 0);
        }
        for (index, document) in self.documents.iter().enumerate() {
            if document.is_terminal() {
                continue;
            }
            let pane = self.pane_content(document.group);
            if let Some(tab) = &document.codex {
                let visible = self.group_document(document.group) == Some(index)
                    && pane.width() > 0
                    && pane.height() > 0;
                tab.layout(pane, self.dpi, visible);
                continue;
            }
            let visible = Some(index) == self.group_document(document.group)
                && document.source_visible()
                && pane.width() > 0
                && pane.height() > 0;
            if visible {
                let inset = inset(pane);
                place(
                    document.editor,
                    pane.left + inset,
                    pane.top,
                    pane.width() - inset,
                    pane.height(),
                );
            }
            show(document.editor, visible);
        }
        self.layout_browsers();
        self.layout_data_panels();
        self.layout_images();
        self.layout_audio();
        self.layout_terminal_bodies();
        let location_width = self.px(335).min(width / 2);
        let margin = self.px(10);
        place(
            self.status,
            margin,
            bottom + 1,
            width - location_width - margin,
            self.px(25),
        );
        place(
            self.location,
            width - location_width,
            bottom + 1,
            location_width - margin,
            self.px(25),
        );
        show(self.status, true);
        show(self.location, true);
    }

    fn group_document(&self, group: usize) -> Option<usize> {
        let pane = self.editor_panes.get(group)?;
        pane.selected
            .and_then(|editor| {
                self.documents
                    .iter()
                    .position(|doc| doc.group == group && doc.editor == editor)
            })
            .or_else(|| self.documents.iter().rposition(|doc| doc.group == group))
    }

    fn active_group(&self) -> usize {
        self.active.map_or_else(
            || self.editor_groups().first().copied().unwrap_or(0),
            |index| self.documents[index].group,
        )
    }

    fn editor_groups(&self) -> Vec<usize> {
        self.dock.tree.groups()
    }

    fn visible_documents(&self) -> impl Iterator<Item = usize> + '_ {
        self.editor_groups()
            .into_iter()
            .filter_map(|group| self.group_document(group))
    }

    fn pane_rect(&self, group: usize) -> Option<Rect> {
        self.dock
            .editor_layout
            .panes
            .iter()
            .find_map(|&(id, rect)| (id == group).then_some(rect))
    }

    fn pane_group_at(&self, point: Point) -> Option<usize> {
        self.dock
            .editor_layout
            .panes
            .iter()
            .find_map(|&(group, rect)| rect.has(point).then_some(group))
    }

    fn ensure_editor_pane(&mut self, group: usize) -> io::Result<()> {
        if group >= MAX_EDITOR_PANES {
            return Err(io::Error::other(i18n::text("ui.editor.pane.limit")));
        }
        while self.editor_panes.len() <= group {
            let id = self.editor_panes.len();
            self.chrome.ensure_pane(self.window, id)?;
            let pane = EditorPane::new(self.window, id)?;
            for (control, key) in pane
                .buttons()
                .zip(data_view::BUTTON_LABELS.into_iter().chain(build::LABELS))
            {
                self.chrome.tips.control(control, i18n::text(key));
            }
            if let Some(paint) = PAINT.get() {
                for control in pane.buttons() {
                    set_font(control, paint.font);
                }
            }
            self.editor_panes.push(pane);
        }
        Ok(())
    }

    fn group_has_breadcrumb(&self, group: usize) -> bool {
        self.group_document(group)
            .is_some_and(|index| self.documents[index].codex.is_none())
    }

    fn pane_content(&self, group: usize) -> Rect {
        let Some(pane) = self.pane_rect(group) else {
            return Rect::default();
        };
        let header = self.px(if self.group_has_breadcrumb(group) {
            57
        } else {
            34
        });
        Rect {
            top: (pane.top + header).min(pane.bottom),
            ..pane
        }
    }

    fn layout_welcome(&self, area: Rect) {
        let width = self.px(336).min((area.width() - self.px(24)).max(0));
        let left = area.left + (area.width() - width) / 2;
        let row = self.px(33);
        let gap = self.px(6);
        let count = WELCOME_ACTIONS.len() as i32;
        let actions_height = count * row + (count - 1) * gap;
        let heading = if area.height() >= actions_height + self.px(85) {
            self.px(76)
        } else {
            0
        };
        let top = area.top + ((area.height() - actions_height - heading) / 2).max(self.px(4));
        let visible = self.documents.is_empty() && width >= self.px(70);
        place(self.welcome, left, top, width, heading);
        show(self.welcome, visible && heading > 0);
        for (index, action) in self.welcome_actions.into_iter().enumerate() {
            let y = top + heading + index as i32 * (row + gap);
            place(action, left, y, width, row);
            show(action, visible && y + row <= area.bottom);
        }
    }

    fn layout_input(&self, width: i32, top: i32) {
        let Some(mode) = self.mode else {
            for handle in [
                self.mode_label,
                self.query,
                self.replacement,
                self.action,
                self.second,
                self.third,
                self.dismiss,
                self.editor_tools,
            ] {
                show(handle, false);
            }
            return;
        };
        if mode.floats() {
            self.layout_editor_tools(mode);
            return;
        }
        show(self.editor_tools, false);
        let replaced = mode == Mode::Replace;
        let find = mode == Mode::Find;
        let step = self.px(6);
        let margin = self.px(10);
        let height = self.px(30);
        let label_width = self.px(95);
        let button_width = self.px(70);
        let button_count = if replaced {
            4
        } else if find {
            3
        } else {
            2
        };
        let available =
            (width - 2 * margin - label_width - button_count * (button_width + step) - step)
                .max(70);
        let query_width = if replaced {
            (available - step) / 2
        } else {
            available
        };
        let mut x = margin;
        place(self.mode_label, x, top, label_width, height);
        x += label_width + step;
        place(self.query, x, top, query_width, height);
        x += query_width + step;
        if replaced {
            place(self.replacement, x, top, query_width, height);
            x += query_width + step;
        }
        place(self.action, x, top, button_width, height);
        x += button_width + step;
        if find || replaced {
            place(self.second, x, top, button_width, height);
            x += button_width + step;
        }
        if replaced {
            place(self.third, x, top, button_width, height);
            x += button_width + step;
        }
        place(self.dismiss, x, top, button_width, height);
        for handle in [self.mode_label, self.query, self.action, self.dismiss] {
            show(handle, true);
        }
        show(self.replacement, replaced);
        show(self.second, find || replaced);
        show(self.third, replaced);
    }

    fn layout_editor_tools(&self, mode: Mode) {
        let anchor = self
            .editor()
            .map(|editor| relative_rect(editor, self.window))
            .unwrap_or_else(|| {
                let mut tabs =
                    relative_rect(self.chrome.tab_handle(self.active_group()), self.window);
                tabs.top = tabs.bottom;
                tabs
            });
        let margin = self.px(9);
        let gap = self.px(4);
        let row = self.px(23);
        let inset = self.px(5);
        let width = self.px(384).min((anchor.width() - margin * 2).max(0));
        let left = anchor.right - margin - width;
        let top = anchor.top + margin;
        let replace = mode == Mode::Replace;
        let lines = if replace { 2 } else { 1 };
        show_overlay(
            self.editor_tools,
            Rect::from_size(
                left,
                top,
                width,
                inset * 2 + row * lines + gap * (lines - 1),
            ),
        );
        let left = left + inset;
        let top = top + inset;
        let right = left + width - 2 * inset;
        let compact = self.px(23);
        let close = right - compact;
        show_overlay(self.dismiss, Rect::from_size(close, top, compact, row));
        let show_at =
            |handle, x, y, w: i32| show_overlay(handle, Rect::from_size(x, y, w.max(0), row));
        if mode == Mode::Rename {
            let label = self.px(67).min(width / 4);
            let change = self.px(43);
            let button = close - gap - change;
            show_at(self.mode_label, left, top, label);
            show_at(self.query, left + label, top, button - left - label - gap);
            show_at(self.action, button, top, change);
            show(self.second, false);
            show(self.third, false);
            show(self.replacement, false);
        } else {
            show(self.mode_label, false);
            let next = close - gap - compact;
            show_at(self.action, next, top, compact);
            if replace {
                show_at(self.query, left, top, next - left - gap);
                let y = top + row + gap;
                let button = self.px(49);
                let all = right - button;
                let one = all - gap - button;
                show_at(self.replacement, left, y, one - left - gap);
                show_at(self.second, one, y, button);
                show_at(self.third, all, y, button);
            } else {
                let previous = next - gap - compact;
                show_at(self.query, left, top, previous - left - gap);
                show_at(self.second, previous, top, compact);
                show(self.third, false);
                show(self.replacement, false);
            }
        }
    }

    fn refresh_locale_labels(&mut self) {
        for tab in self
            .documents
            .iter_mut()
            .filter_map(|doc| doc.codex.as_mut())
        {
            tab.relabel();
        }
        for ((handle, width), &(_, key, minimum)) in self.toolbar.iter_mut().zip(BUTTONS) {
            let text = i18n::text(key);
            title(*handle, text);
            *width = minimum.max(
                13 + text
                    .chars()
                    .map(|ch| if ch.is_ascii() { 7 } else { 13 })
                    .sum::<i32>(),
            );
        }
        for (handle, (_, key, _)) in self.welcome_actions.into_iter().zip(WELCOME_ACTIONS) {
            title(handle, i18n::text(key));
        }
        for (handle, key) in [
            (self.dismiss, "ui.close"),
            (self.explorer.file, "ui.new.file"),
            (self.explorer.folder, "ui.new.folder"),
            (self.git.explorer, "ui.explorer"),
            (self.git.changes, "ui.source.control"),
            (self.open_anything, "ui.open.a.file.folder.or.url"),
            (self.open_workspace, "ui.open.folder.action"),
        ] {
            title(handle, i18n::text(key));
        }
        self.refresh_git_locale();
        for (handle, key) in [
            (self.explorer.file, "ui.new.file"),
            (self.explorer.folder, "ui.new.folder"),
            (self.git.explorer, "ui.explorer"),
            (self.git.changes, "ui.source.control"),
            (self.open_anything, "ui.open.anything.hint"),
        ] {
            self.chrome.tips.control(handle, i18n::text(key));
        }
        for pane in &self.editor_panes {
            for (button, key) in pane.data_buttons.into_iter().zip(data_view::BUTTON_LABELS) {
                title(button, i18n::text(key));
                self.chrome.tips.control(button, i18n::text(key));
            }
            for (button, key) in pane.build_buttons.into_iter().zip(build::LABELS) {
                title(button, i18n::text(key));
                self.chrome.tips.control(button, i18n::text(key));
            }
        }
        for doc in &mut self.documents {
            if doc
                .browser
                .as_ref()
                .is_some_and(|view| view.folder().is_none())
            {
                doc.label = i18n::text("ui.new.tab").to_owned();
            }
        }
        self.report("");
        if self.git.open {
            self.show_git_items();
        } else if self.mode.is_none() && !self.showing_issues {
            self.show_files("");
        }
        self.update_status();
    }

    fn apply_preferences(&mut self) {
        self.terminal.set_font(&self.settings, self.dpi);
        let paint = Paint::new(&self.settings, self.dpi, self.window);
        title_theme(
            self.window,
            self.settings.dark(),
            paint.chrome_rgb,
            paint.foreground,
        );
        send(self.list, LB_SETITEMHEIGHT, 0, self.px(22) as isize);
        let previous = PAINT.replace(Some(paint));
        self.chrome.tips.colors(paint.menu_rgb, paint.foreground);
        self.apply_video_preferences(paint);
        image_view::refresh_picker();
        media_picker::refresh();
        for control in self
            .git
            .controls()
            .into_iter()
            .chain(self.editor_panes.iter().flat_map(EditorPane::buttons))
        {
            set_font(control, paint.font);
            repaint(control);
        }
        self.git.graph.fonts(paint, self.px(23));
        for control in self.welcome_actions {
            set_font(control, paint.font);
        }
        for (control, _) in &self.toolbar {
            set_font(*control, paint.font);
        }
        for control in [
            self.open_anything,
            self.open_workspace,
            self.sidebar_title,
            self.explorer.input,
            self.terminal.rename,
            self.list,
            self.status,
            self.location,
            self.mode_label,
            self.query,
            self.replacement,
            self.action,
            self.second,
            self.third,
            self.dismiss,
        ] {
            set_font(control, paint.font);
            redraw(control);
        }
        if let Some(old) = previous {
            old.release();
        }
        for index in 0..self.documents.len() {
            if let Some(data) = &self.documents[index].data_view {
                data.apply_style(&self.settings);
            }
            if let Some(tab) = &self.documents[index].codex {
                tab.apply_style(paint);
            } else if let Some(view) = &self.documents[index].browser {
                view.apply_font();
            } else {
                self.format(index, true);
            }
        }
        if let Some(view) = &self.secondary_browser {
            view.apply_font();
        }
        self.layout();
        self.repaint_scrollbars();
        self.redraw_terminal();
        redraw(self.window);
    }

    fn report(&self, message: &str) {
        title(self.status, message);
    }
    fn show_error(&self, error: io::Error) {
        report_error(self.window, &error.to_string());
    }
    fn editor(&self) -> Option<Handle> {
        self.active.and_then(|index| {
            let doc = &self.documents[index];
            doc.source_visible().then_some(doc.editor)
        })
    }
    fn focus_editor(&self) {
        let target = self
            .active
            .and_then(|index| {
                self.documents[index]
                    .browser
                    .as_ref()
                    .map(|view| view.query)
            })
            .or_else(|| {
                self.active.and_then(|index| {
                    let doc = &self.documents[index];
                    if let Some(tab) = &doc.codex {
                        return Some(tab.focus());
                    }
                    if let Some(tab) = &doc.terminal {
                        return Some(tab.input_focus(doc.editor));
                    }
                    if let Some(view) = &doc.image {
                        return Some(view.surface);
                    }
                    if let Some(view) = &doc.audio {
                        return Some(view.surface);
                    }
                    if let Some(view) = &doc.video {
                        return Some(view.surface);
                    }
                    let mode = doc.data_mode();
                    if mode == data_view::ViewMode::Raw {
                        return None;
                    }
                    doc.data_view
                        .as_ref()
                        .and_then(data_view::View::focus)
                        .or(Some(
                            self.editor_panes[doc.group].data_buttons[mode as usize],
                        ))
                })
            })
            .or_else(|| self.editor())
            .unwrap_or(self.welcome_actions[0]);
        unsafe {
            SetFocus(target);
        }
    }

    fn blank_name(&mut self) -> String {
        self.untitled += 1;
        crate::i18n::message("ui.untitled", &[(self.untitled).to_string()])
    }

    fn new_document(&mut self) -> io::Result<()> {
        let label = self.blank_name();
        self.add_document_with_media(
            None,
            label,
            "",
            Encoding::default(),
            None,
            self.active_new_tab(),
        )
    }

    fn add_document(
        &mut self,
        path: Option<PathBuf>,
        label: String,
        code: &str,
        encoding: Encoding,
    ) -> io::Result<()> {
        self.add_document_with_image(path, label, code, encoding, None)
    }

    fn add_document_with_image(
        &mut self,
        path: Option<PathBuf>,
        label: String,
        code: &str,
        encoding: Encoding,
        image: Option<image_view::View>,
    ) -> io::Result<()> {
        self.add_document_with_media(
            path,
            label,
            code,
            encoding,
            image.map(DocumentMedia::Image),
            None,
        )
    }

    fn add_document_with_media(
        &mut self,
        path: Option<PathBuf>,
        label: String,
        code: &str,
        encoding: Encoding,
        media: Option<DocumentMedia>,
        replace: Option<usize>,
    ) -> io::Result<()> {
        let (image, audio, video) = match media {
            Some(DocumentMedia::Image(view)) => (Some(view), None, None),
            Some(DocumentMedia::Audio(view)) => (None, Some(view), None),
            Some(DocumentMedia::Video(view)) => (None, None, Some(view)),
            None => (None, None, None),
        };
        let editor = child(
            self.window,
            EDITOR,
            "RICHEDIT50W",
            "",
            WS_TABSTOP
                | WS_VSCROLL
                | WS_HSCROLL
                | ES_MULTILINE
                | ES_NOHIDESEL
                | ES_AUTOHSCROLL
                | ES_AUTOVSCROLL
                | ES_WANTRETURN
                | ES_DISABLENOSCROLL,
        )?;
        chrome::watch_control(editor, false);
        swatches::enable(editor);
        send(editor, EM_EXLIMITTEXT, 0, 64 * 1024 * 1024);
        send(editor, EM_SETUNDOLIMIT, 128, 0);
        set_editor_text(editor, code);
        send(editor, EM_EMPTYUNDOBUFFER, 0, 0);
        send(editor, EM_SETMODIFY, 0, 0);
        if audio.is_some() || video.is_some() || image.as_ref().is_some_and(|view| !view.svg) {
            send(editor, EM_SETREADONLY, 1, 0);
        }
        send(
            editor,
            EM_SETEVENTMASK,
            0,
            ENM_CHANGE | ENM_SCROLL | ENM_SELCHANGE,
        );
        let language = path
            .as_deref()
            .filter(|_| audio.is_none() && video.is_none())
            .map(Language::from_path)
            .unwrap_or(Language::Plain);
        let build_buttons = self.build_tools.buttons(path.as_deref());
        let dirty = audio.as_ref().is_some_and(audio_view::View::dirty)
            || image
                .as_ref()
                .and_then(|view| view.pdf.as_ref())
                .is_some_and(image_view::pdf::Document::dirty)
            || image
                .as_ref()
                .and_then(|view| view.raster.as_ref())
                .is_some_and(image_view::Raster::dirty);
        let mut doc = Document::new(
            editor,
            self.active_group(),
            path,
            label,
            encoding,
            language,
            build_buttons,
        );
        doc.dirty = dirty;
        if audio.is_none() && video.is_none() && image.as_ref().is_none_or(|view| view.svg) {
            doc.saved_text = Some(tab_cache::SavedText::capture(editor));
            doc.indent = editor_input::Indentation::detect(code, self.settings.spaces);
        }
        doc.image = image;
        doc.audio = audio;
        doc.video = video;
        doc.capture_disk_stamp();
        let index = self.install_document(doc, replace);
        self.format(index, true);
        self.activate(index, true);
        if replace.is_none() {
            self.animate_editor_tab_open(index);
        }
        Ok(())
    }

    fn install_document(&mut self, mut doc: Document, replace: Option<usize>) -> usize {
        let index = if let Some(index) = replace {
            let group = self.documents[index].group;
            doc.group = group;
            if self.editor_panes[group].selected == Some(self.documents[index].editor) {
                self.editor_panes[group].selected = Some(doc.editor);
            }
            self.clear_tab_motion();
            let old = std::mem::replace(&mut self.documents[index], doc);
            self.dispose_document(old, false);
            index
        } else {
            let index = self.documents.len();
            self.documents.push(doc);
            index
        };
        self.sync_file_watches();
        index
    }

    fn open_path(&mut self, path: &Path) -> io::Result<()> {
        self.open_path_with_svg_preview(path, true, None)
    }

    fn preview_path(&mut self, path: &Path, svg: bool) -> io::Result<()> {
        if let Some(index) = self.active_new_tab() {
            return self.open_path_with_svg_preview(path, svg, Some(index));
        }
        let path = std::path::absolute(path)?;
        let group = self.active_group();
        let previous = self
            .documents
            .iter()
            .find(|doc| doc.group == group && doc.transient)
            .map(|doc| doc.editor);
        let already_open = self.find_open_path(&path).is_some();
        self.open_path_with_svg_preview(&path, svg, None)?;
        let Some(index) = self.active.filter(|&index| {
            self.documents[index].group == group
                && self.documents[index]
                    .path
                    .as_deref()
                    .is_some_and(|open| same_path(open, &path))
        }) else {
            return Ok(());
        };
        if !already_open {
            self.documents[index].transient = true;
        }
        let current = self.documents[index].editor;
        if let Some(index) = self
            .documents
            .iter()
            .position(|doc| Some(doc.editor) == previous && doc.editor != current)
        {
            let doc = &self.documents[index];
            if doc.modified() || doc.audio.as_ref().is_some_and(audio_view::View::busy) {
                self.pin_tab(index);
            } else {
                self.remove_document(index, false);
            }
        }
        self.refresh_tab();
        Ok(())
    }

    fn pin_tab(&mut self, index: usize) {
        if std::mem::take(&mut self.documents[index].transient) {
            self.refresh_tab();
        }
    }

    fn open_path_with_svg_preview(
        &mut self,
        path: &Path,
        svg_preview: bool,
        replace: Option<usize>,
    ) -> io::Result<()> {
        let path = std::path::absolute(path)?;
        if archive::supported(&path) {
            return self.archive_extract(path);
        }
        if let Some(index) = self.find_open_path(&path) {
            if !svg_preview && self.documents[index].data_mode() == data_view::ViewMode::Image {
                self.change_document_data_mode(index, data_view::ViewMode::Raw)?;
            } else {
                self.activate(index, true);
            }
            if let Some(replace) = replace
                && self.active == Some(index)
            {
                self.pin_tab(index);
                self.remove_document(replace, false);
            }
            return Ok(());
        }
        let label = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned();
        if image_view::is_pdf(&path) {
            let bytes = fs::read(&path)?;
            return self.add_pdf_document(Some(path), label, bytes, false, 0, replace);
        }
        if video_view::opens_as_video(&path) {
            return self.add_video_document(path, label, video_view::Playback::default(), replace);
        }
        if image_view::is_raster(&path) {
            return self.add_raster_document(path, label, replace);
        }
        if audio_view::supported(&path) {
            let wave = audio_view::open(&path)?;
            return self.add_audio_document(
                Some(path),
                label,
                wave,
                false,
                audio_view::TabState::default(),
                replace,
            );
        }
        if audio_view::is_project(&path) {
            let data = audio_view::ProjectData::read(&path)?;
            return self.add_sound_document(
                path,
                label,
                data,
                false,
                audio_view::TabState::default(),
                replace,
            );
        }
        let (code, encoding) = text::read(&path)?;
        if code.len() > 64 * 1024 * 1024 {
            return Err(io::Error::other(crate::i18n::text(
                "ui.maker.opens.text.files.up.to.64",
            )));
        }
        let image = if svg_preview {
            image_view::View::for_svg_file(self.window, &path)?
        } else {
            None
        };
        self.add_document_with_media(
            Some(path),
            label,
            &code,
            encoding,
            image.map(DocumentMedia::Image),
            replace,
        )
    }

    fn find_open_path(&self, path: &Path) -> Option<usize> {
        self.documents.iter().position(|document| {
            document
                .path
                .as_deref()
                .is_some_and(|open| same_path(open, path))
        })
    }

    fn add_pdf_document(
        &mut self,
        path: Option<PathBuf>,
        label: String,
        bytes: Vec<u8>,
        dirty: bool,
        page: i32,
        replace: Option<usize>,
    ) -> io::Result<()> {
        let image = image_view::View::pdf(self.window, bytes, dirty, page)?;
        self.add_document_with_media(
            path,
            label,
            "",
            Encoding::default(),
            Some(DocumentMedia::Image(image)),
            replace,
        )
    }

    fn add_raster_document(
        &mut self,
        path: PathBuf,
        label: String,
        replace: Option<usize>,
    ) -> io::Result<()> {
        if !fs::metadata(&path)?.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                i18n::text("image.error"),
            ));
        }
        let image = image_view::View::raster(self.window)?;
        self.add_document_with_media(
            Some(path),
            label,
            "",
            Encoding::default(),
            Some(DocumentMedia::Image(image)),
            replace,
        )
    }

    fn add_raster_draft(
        &mut self,
        path: Option<PathBuf>,
        label: String,
        raster: image_view::Raster,
    ) -> io::Result<()> {
        let mut image = image_view::View::raster(self.window)?;
        image.raster = Some(raster);
        self.add_document_with_image(path, label, "", Encoding::default(), Some(image))
    }

    fn open_paths(&mut self, paths: Vec<PathBuf>) {
        let single = paths.len() == 1;
        for path in paths {
            if path.is_dir() {
                match self.load_folder(path) {
                    Ok(true) => {}
                    Ok(false) => break,
                    Err(error) => self.show_error(error),
                }
                continue;
            }
            let result = if single {
                self.preview_path(&path, true)
            } else {
                self.open_path_with_svg_preview(&path, true, self.active_new_tab())
                    .map(|()| {
                        if let Some(index) = self.active {
                            self.pin_tab(index);
                        }
                    })
            };
            if let Err(error) = result {
                self.show_error(error);
            }
        }
    }

    fn activate(&mut self, index: usize, focus: bool) {
        if let Err(error) = self.wake_tab(index) {
            self.report(&error.to_string());
            return;
        }
        let previous = self.active;
        if previous.is_none() {
            self.report("");
        }
        if self.active != Some(index) {
            self.dismiss_codex_usage(0);
            self.dismiss_completion();
        }
        if self.showing_issues && self.active != Some(index) {
            self.show_files("");
        }
        let document = &self.documents[index];
        self.editor_panes[document.group].selected = Some(document.editor);
        self.active = Some(index);
        self.layout_children();
        if self.documents[index].highlight_pending {
            self.queue_highlight();
        }
        self.tab_reveal(index);
        self.animate_editor_tabs(previous, Some(index));
        self.update_status();
        if previous != Some(index) {
            self.queue_audio_output();
        }
        if focus {
            self.focus_editor();
        }
        self.queue_session_save();
        self.schedule_tab_cache();
    }

    fn refresh_tab(&self) {
        for group in self.editor_groups() {
            repaint(self.chrome.tab_handle(group));
            repaint(self.chrome.breadcrumb_handle(group));
        }
    }

    fn update_status(&self) {
        let label = if let Some(document) = self.active.map(|index| &self.documents[index]) {
            if let Some(tab) = &document.codex {
                title(self.location, &tab.root().display().to_string());
            } else if let Some(tab) = &document.terminal {
                title(self.location, &tab.directory().display().to_string());
            } else if let Some(view) = &document.browser {
                title(self.location, &view.base().display().to_string());
            } else if let Some(view) = &document.image {
                title(self.location, &view.status(self.dpi));
            } else if document.audio.is_some() {
                self.update_audio_status();
            } else if document.video.is_some() {
                self.update_video_status();
            } else if document.data_mode() != data_view::ViewMode::Raw {
                let mode = match document.data_mode() {
                    data_view::ViewMode::Markdown => i18n::text("image.preview"),
                    data_view::ViewMode::Pretty => i18n::text("data.pretty"),
                    _ => i18n::text("ui.tree"),
                };
                title(
                    self.location,
                    &format!("{} · {mode}", document.language.label()),
                );
            } else {
                self.update_caret_status();
            }
            format!(
                "{}{} - Maker",
                if document.dirty { "● " } else { "" },
                document.label
            )
        } else {
            title(self.location, "");
            "Maker".to_owned()
        };
        let mut current = self.window_title.borrow_mut();
        if *current != label {
            title(self.window, &label);
            *current = label;
        }
    }

    fn update_caret_status(&self) {
        let Some(editor) = self.editor() else {
            return;
        };
        let document = &self.documents[self.active.unwrap()];
        let (line, column) = caret_position(editor, self.settings.wrap);
        let current = Some((editor, line + 1));
        if self.gutter_caret.replace(current) != current {
            for group in self.editor_groups() {
                repaint(self.editor_panes[group].gutter);
            }
        }
        let newline = if document.encoding.crlf { "CRLF" } else { "LF" };
        let position = i18n::message(
            "ui.status.position",
            &[(line + 1).to_string(), column.to_string()],
        );
        let encoding = if document.encoding.bom {
            "UTF-8 BOM"
        } else {
            "UTF-8"
        };
        title(
            self.location,
            &format!(
                "{position}   ·   {}   ·   {encoding}   ·   {newline}",
                document.language.label()
            ),
        );
    }

    fn format(&mut self, index: usize, full: bool) {
        if self.documents[index].is_terminal() || self.documents[index].codex.is_some() {
            return;
        }
        self.refresh_syntax_errors(index);
        if full {
            self.repaint_error_track(self.documents[index].editor);
        }
        let document = &mut self.documents[index];
        let editor = document.editor;
        if full {
            swatches::invalidate(editor);
            let padding = (7 * self.dpi / 96) as isize;
            send(editor, EM_SETMARGINS, 3, padding | padding << 16);
            send(
                editor,
                EM_SETBKGNDCOLOR,
                0,
                PAINT.get().expect("paint initialized").editor_rgb as isize,
            );
            send(
                editor,
                EM_SETTARGETDEVICE,
                0,
                isize::from(!self.settings.wrap),
            );
        }
        if !full && document.language == Language::Plain {
            return;
        }
        let size = editor_size(editor);
        let viewport = size > HIGHLIGHT_LIMIT && document.language != Language::Plain;
        let region = if viewport {
            let area = bounds(editor);
            let start = editor_character_at(editor, Point { x: 0, y: 0 });
            let end = editor_character_at(
                editor,
                Point {
                    x: if self.settings.wrap {
                        0
                    } else {
                        area.right.saturating_sub(12)
                    },
                    y: area.bottom.saturating_sub(1),
                },
            )
            .max(start.saturating_add(1));
            let limit = i32::try_from(size).unwrap_or(i32::MAX);
            if !full
                && !document.highlight_pending
                && document.colored_view.is_some_and(|range| {
                    range.start <= (start - HIGHLIGHT_MARGIN).max(0)
                        && range.end >= end.saturating_add(HIGHLIGHT_MARGIN).min(limit)
                })
            {
                return;
            }
            let line = send(editor, 0x00c9, start as usize, 0).max(0) as usize;
            let end_line = send(editor, 0x00c9, end as usize, 0).max(0) as usize;
            let context_start = send(editor, 0x00bb, line.saturating_sub(60), 0).max(0) as i32;
            let context_end = send(editor, 0x00bb, end_line + 65, 0);
            let from = context_start
                .max(start.saturating_sub(HIGHLIGHT_WINDOW / 3))
                .max(0);
            let to = if context_end < 0 {
                limit
            } else {
                context_end as i32
            };
            Some(Selection {
                start: from,
                end: to.min(from.saturating_add(HIGHLIGHT_WINDOW)).min(limit),
            })
        } else {
            None
        };
        let current_view = document.colored_view;
        if !full && !document.highlight_pending && region == current_view {
            return;
        }
        // A viewport move by itself may leave styled text elsewhere in the editor.
        let same_start = region.map(|range| range.start) == current_view.map(|range| range.start);
        let previous = document
            .highlighting
            .as_ref()
            .filter(|_| !full && same_start && document.highlight_pending);
        let next = (document.language != Language::Plain).then(|| {
            let code = region.map_or_else(
                || editor_text(editor),
                |range| editor_range(editor, range.start, range.end),
            );
            if document
                .path
                .as_deref()
                .and_then(Path::extension)
                .is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("tsx") || ext.eq_ignore_ascii_case("jsx")
                })
            {
                highlight::Highlighting::jsx(code, document.language)
            } else {
                highlight::Highlighting::new(code, document.language)
            }
        });
        let reset = full || previous.is_none();
        let offset = region.map_or(0, |range| range.start);
        let mut runs = next
            .as_ref()
            .into_iter()
            .flat_map(|next| next.runs(previous))
            .filter(|(_, color)| !reset || color.is_some())
            .peekable();
        if !reset && runs.peek().is_none() {
            drop(runs);
            document.highlighting = next;
            document.colored_view = region;
            document.highlight_pending = false;
            return;
        }
        let Some(hold) = pause_formatting(editor) else {
            return;
        };
        let saved_selection = selection(editor);
        let modified = send(editor, EM_GETMODIFY, 0, 0);
        let mut scroll = Point::default();
        send(editor, EM_GETSCROLLPOS, 0, &mut scroll as *mut _ as isize);
        let visible = unsafe { IsWindowVisible(editor) } != 0;
        if visible {
            painting(editor, false);
        }
        let palette = PAINT.get().expect("paint has been initialized");
        if full {
            hold.set_tab_width(
                palette.editor_space_points
                    * document.indentation(self.settings.spaces).width as f32,
            );
        }
        let base = palette.foreground;
        let background = (document.language == Language::Diff).then_some(palette.editor_rgb);
        let range_color = hold.range_color();
        let set_color = |start, end, color, background| {
            if !range_color
                .as_ref()
                .is_some_and(|target| target.set(start, end, color, background))
            {
                select(editor, start, end);
                char_format(editor, 1, color, background, None);
            }
        };
        if full || reset && region.is_none() {
            let font = full.then_some((self.settings.font.as_str(), self.settings.points));
            char_format(editor, 4, base, background, font);
            char_format(editor, 0, base, background, font);
        } else if reset && let Some(range) = region {
            if let Some(old) = current_view {
                let old_end = old.end.min(size as i32);
                let before = old_end.min(range.start);
                let after = old.start.max(range.end);
                if old.start < before {
                    set_color(old.start, before, base, background);
                }
                if after < old_end {
                    set_color(after, old_end, base, background);
                }
            }
            set_color(range.start, range.end, base, background);
        }
        for (range, color) in runs {
            let run_background = match color {
                Some(Color::DiffAdded) => Some(palette.diff_backgrounds[0]),
                Some(Color::DiffRemoved) => Some(palette.diff_backgrounds[1]),
                _ => background,
            };
            set_color(
                offset + range.start,
                offset + range.end,
                color
                    .filter(|&color| !viewport || color != Color::UnmatchedBracket)
                    .map_or(base, |color| palette.highlight(color)),
                run_background,
            );
        }
        drop(range_color);
        // Resetting the selection can scroll the editor back to the caret.
        if selection(editor) != saved_selection {
            select(editor, saved_selection.start, saved_selection.end);
        }
        send(editor, EM_SETMODIFY, usize::from(modified != 0), 0);
        drop(hold);
        if visible {
            painting(editor, true);
        }
        // Restore the viewport after Rich Edit has finished applying the formatting.
        let mut current_scroll = Point::default();
        send(
            editor,
            EM_GETSCROLLPOS,
            0,
            &mut current_scroll as *mut _ as isize,
        );
        if current_scroll.x != scroll.x || current_scroll.y != scroll.y {
            send(editor, EM_SETSCROLLPOS, 0, &scroll as *const _ as isize);
        }
        if visible {
            repaint(editor);
        }
        document.highlighting = next;
        document.colored_view = region;
        document.highlight_pending = false;
    }

    fn repaint_editor(&mut self) {
        unsafe {
            KillTimer(self.window, COLOR_TIMER);
        }
        let indices: Vec<_> = self.visible_documents().collect();
        for index in indices {
            self.format(index, false);
        }
    }

    fn schedule_viewport_highlight(&self, editor: Handle) {
        if self.visible_documents().any(|index| {
            let document = &self.documents[index];
            document.editor == editor && document.colored_view.is_some()
        }) {
            unsafe {
                SetTimer(self.window, VIEWPORT_TIMER, 75, 0);
            }
        }
    }

    fn repaint_viewport(&mut self) {
        unsafe {
            KillTimer(self.window, VIEWPORT_TIMER);
        }
        if self.layout_resizing {
            return;
        }
        let indices: Vec<_> = self.visible_documents().collect();
        for index in indices {
            if self.documents[index].colored_view.is_some() {
                self.format(index, false);
            }
        }
    }

    fn save_pdf(&mut self, index: usize, save_as: bool) -> io::Result<bool> {
        let document = &self.documents[index];
        let pdf = document.pdf().expect("PDF document");
        let path = if let Some(path) = document.path.as_ref().filter(|_| !save_as) {
            if !pdf.dirty() {
                return Ok(true);
            }
            path.clone()
        } else {
            let suggestion = document
                .path
                .as_deref()
                .and_then(Path::file_name)
                .unwrap_or(std::ffi::OsStr::new("untitled.pdf"));
            let Some(mut path) = file_dialog(self.window, true, suggestion)?
                .into_iter()
                .next()
            else {
                return Ok(false);
            };
            if path.extension().is_none() {
                path.set_extension("pdf");
            }
            if !image_view::is_pdf(&path) {
                return Err(io::Error::other(i18n::text("pdf.extension")));
            }
            path
        };
        if self.find_open_path(&path).is_some_and(|open| open != index) {
            return Err(io::Error::other(i18n::text(
                "ui.this.file.is.already.open.in.another",
            )));
        }
        let bytes = pdf.bytes()?;
        text::write_atomically(&path, |file| std::io::Write::write_all(file, &bytes))?;
        let document = &mut self.documents[index];
        document.label = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned();
        document.path = Some(path);
        document
            .image
            .as_mut()
            .and_then(|view| view.pdf.as_mut())
            .unwrap()
            .saved();
        document.capture_disk_stamp();
        self.sync_file_watches();
        self.update_document_dirty(index);
        self.refresh_tab();
        self.update_status();
        self.report(i18n::text("ui.saved"));
        self.queue_session_save();
        self.request_git_refresh();
        Ok(true)
    }

    fn save_document(&mut self, index: usize, save_as: bool) -> io::Result<bool> {
        if self.documents[index].is_terminal() || self.documents[index].codex.is_some() {
            return Ok(false);
        }
        if self.documents[index].video.is_some() {
            self.report(i18n::text("ui.preview.tabs.are.read.only"));
            return Ok(false);
        }
        self.wake_tab(index)?;
        self.pin_tab(index);
        self.commit_tree_edit(index)?;
        self.sync_pretty_to_source(index);
        if self.documents[index].audio.is_some() {
            return self.save_audio(index, save_as);
        }
        if !save_as && !self.confirm_disk_write(index)? {
            return Ok(false);
        }
        if self.documents[index].pdf().is_some() {
            return self.save_pdf(index, save_as);
        }
        let document = &self.documents[index];
        if document.is_preview() || document.browser.is_some() {
            self.report(crate::i18n::text("ui.preview.tabs.are.read.only"));
            return Ok(false);
        }
        let raster = document.is_raster();
        let dirty = document.modified();
        if raster && !dirty && !save_as && document.path.is_some() {
            return Ok(true);
        }
        let convert = raster
            && document
                .path
                .as_deref()
                .is_some_and(|path| image_view::writable_format(path).is_none());
        let path = if let Some(path) = document.path.as_ref().filter(|_| !save_as && !convert) {
            path.clone()
        } else {
            let suggestion = document
                .path
                .as_ref()
                .and_then(|path| path.file_name())
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    PathBuf::from(if raster {
                        "untitled.png"
                    } else {
                        "untitled.txt"
                    })
                });
            let suggestion = if convert {
                suggestion.with_extension("png")
            } else {
                suggestion
            };
            let chosen = if raster {
                let (index, extension) = match image_view::writable_format(&suggestion) {
                    Some(image::ImageFormat::Jpeg) => (2, "jpg"),
                    Some(image::ImageFormat::Bmp) => (3, "bmp"),
                    Some(image::ImageFormat::WebP) => (4, "webp"),
                    _ => (1, "png"),
                };
                let without_extension = suggestion.with_extension("");
                let name = if without_extension.extension().is_none() {
                    &without_extension
                } else {
                    &suggestion
                };
                save_file_dialog(
                    self.window,
                    name.as_os_str(),
                    i18n::text("image.save.filter"),
                    index,
                    extension,
                )?
            } else {
                file_dialog(self.window, true, suggestion.as_os_str())?
                    .into_iter()
                    .next()
            };
            let Some(mut path) = chosen else {
                return Ok(false);
            };
            if raster && path.extension().is_none() {
                path.set_extension("png");
            }
            path
        };
        if self.documents.iter().enumerate().any(|(i, other)| {
            i != index
                && other
                    .path
                    .as_ref()
                    .is_some_and(|open| same_path(open, &path))
        }) {
            return Err(io::Error::other(crate::i18n::text(
                "ui.this.file.is.already.open.in.another",
            )));
        }
        let editor = document.editor;
        let changed_path = document
            .path
            .as_ref()
            .is_none_or(|open| !same_path(open, &path));
        if audio_view::supported(&path) && !raster {
            return self.save_blank_audio(index, path);
        }
        if video_view::supported(&path)
            && document.path.is_none()
            && !raster
            && editor_size(editor) == 0
        {
            return self.save_blank_video(index, path);
        }
        let blank_view = if document.path.is_none() && !raster && editor_size(editor) == 0 {
            if image_view::is_svg(&path) {
                Some(image_view::View::svg(self.window)?)
            } else if image_view::is_raster(&path) {
                Some(image_view::View::raster(self.window)?)
            } else {
                None
            }
        } else {
            None
        };
        if let Some(view) = &blank_view {
            let bytes = image_view::blank_file(&path)?;
            self.save_blank_media_file(&path, &bytes)?;
            if view.svg {
                let (source, _) = text::decode(&bytes)?;
                set_editor_text(editor, &source);
                send(editor, EM_EMPTYUNDOBUFFER, 0, 0);
            } else {
                send(editor, EM_SETREADONLY, 1, 0);
            }
        } else if raster {
            document
                .image
                .as_ref()
                .unwrap()
                .save_raster(document.path.as_deref(), &path)?;
        } else if image_view::is_raster(&path) {
            return Err(io::Error::other(i18n::text("image.save.text")));
        } else if dirty || save_as || changed_path {
            text::save(&path, &editor_text(editor), document.encoding)?;
        }
        let document = &mut self.documents[index];
        document.label = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned();
        if document.language != Language::from_path(&path)
            || !data_view::supports(document.language, Some(&path))
        {
            document.data_view = None;
        }
        if let Some(mut view) = blank_view {
            view.open_tools();
            document.image = Some(view);
        } else if !raster && !image_view::is_svg(&path) {
            document.image = None;
        }
        if let Some(canvas) = document
            .image
            .as_mut()
            .and_then(|view| view.raster.as_mut())
        {
            canvas.saved();
        }
        document.language = Language::from_path(&path);
        if changed_path {
            document.build_buttons = self.build_tools.buttons(Some(&path));
        }
        document.path = Some(path);
        document.dirty = false;
        document.capture_disk_stamp();
        if !document.is_raster() {
            document.saved_text = Some(tab_cache::SavedText::capture(editor));
            send(editor, EM_STOPGROUPTYPING, 0, 0);
            if let Some(pretty) = document
                .data_view
                .as_ref()
                .and_then(data_view::View::pretty_editor)
            {
                send(pretty, EM_STOPGROUPTYPING, 0, 0);
            }
        }
        send(editor, EM_SETMODIFY, 0, 0);
        if changed_path {
            self.format(index, true);
            self.layout();
        }
        self.refresh_tab();
        self.update_status();
        self.report(crate::i18n::text("ui.saved"));
        self.queue_session_save();
        self.request_git_refresh();
        self.sync_file_watches();
        Ok(true)
    }

    fn confirm_document(&mut self, index: usize) -> bool {
        if self.documents[index]
            .codex
            .as_ref()
            .is_some_and(codex::Tab::busy)
        {
            self.report(i18n::text("codex.stop_first"));
            return false;
        }
        if let Err(error) = self.finish_audio(index) {
            self.show_error(error);
            return false;
        }
        if let Err(error) = self.commit_tree_edit(index) {
            self.show_error(error);
            return false;
        }
        let document = &self.documents[index];
        if !document.modified() {
            return true;
        }
        match ui::prompt(
            self.window,
            &crate::i18n::message("ui.save.changes.to", std::slice::from_ref(&document.label)),
            MB_YESNOCANCEL | MB_ICONWARNING,
        ) {
            6 => match self.save_document(index, false) {
                Ok(saved) => saved,
                Err(error) => {
                    self.show_error(error);
                    false
                }
            },
            7 => true,
            _ => false,
        }
    }

    fn confirm_all_documents(&mut self) -> bool {
        (0..self.documents.len()).all(|index| self.confirm_document(index))
    }

    fn close_tab(&mut self) {
        if let Some(index) = self.active {
            self.close_document(index);
        }
    }

    fn close_document(&mut self, index: usize) {
        if !self.confirm_document(index) {
            return;
        }
        self.remove_document(index, true);
    }

    fn remove_document(&mut self, index: usize, remember: bool) {
        let strip = self.chrome.tab_handle(self.documents[index].group);
        let closing_cell = self.tab_cell(index);
        self.clear_tab_motion();
        let document = self.documents.remove(index);
        let (group, editor) = (document.group, document.editor);
        let audio_closed = self.dispose_document(document, remember);
        let adjust = |old: usize| if old > index { old - 1 } else { old };
        let replacement = self.documents.iter().rposition(|doc| doc.group == group);
        self.active = self.active.and_then(|old| {
            if old == index {
                replacement
            } else {
                Some(adjust(old))
            }
        });
        if self.editor_panes[group].selected == Some(editor) {
            self.editor_panes[group].selected = replacement.map(|i| self.documents[i].editor);
        }
        if replacement.is_none() {
            self.dock.tree.remove(group);
        }
        if self.documents.is_empty() {
            self.layout();
            self.update_status();
            self.focus_editor();
            self.queue_session_save();
        } else {
            self.activate(
                self.active
                    .or_else(|| self.visible_documents().next())
                    .unwrap_or_else(|| index.min(self.documents.len() - 1)),
                true,
            );
        }
        if let Some(cell) = closing_cell {
            motion::close_tab(self.window, strip, cell);
        }
        if audio_closed {
            self.queue_audio_output();
        }
    }

    fn dispose_document(&mut self, mut document: Document, remember: bool) -> bool {
        video_edit::close_for(document.editor);
        media_picker::close_for(document.editor);
        let audio_closed = document.audio.take().is_some();
        self.dock.forget_window_move(document.editor);
        if remember && let Some(path) = document.path {
            self.recently_closed.push(path);
        }
        unsafe { DestroyWindow(document.editor) };
        audio_closed
    }

    fn close_workspace_tabs(&mut self) -> bool {
        if !self.confirm_all_documents() {
            return false;
        }
        self.navigation = navigation::Navigation::default();
        self.dismiss_completion();
        self.finish_terminal_rename(false, false);
        self.clear_tab_motion();
        self.active = None;
        for pane in &mut self.editor_panes {
            pane.selected = None;
        }
        self.dock.tree = panes::PaneTree::new(0);
        self.terminal.lower_group = None;
        let mut audio_closed = false;
        for document in std::mem::take(&mut self.documents) {
            audio_closed |= self.dispose_document(document, true);
        }
        if audio_closed {
            self.queue_audio_output();
        }
        self.update_status();
        self.report("");
        true
    }

    fn load_folder(&mut self, path: PathBuf) -> io::Result<bool> {
        let path = std::path::absolute(path)?;
        let files = text::files(&path)?;
        if self
            .root
            .as_deref()
            .is_some_and(|root| !same_path(root, &path))
            && !self.close_workspace_tabs()
        {
            return Ok(false);
        }
        if self.root.as_ref() != Some(&path) {
            self.expanded.clear();
            self.explorer_selection = None;
            self.explorer.selected.clear();
            self.explorer.archive.reset();
            self.explorer_top = 0;
        }
        self.root = Some(path);
        self.sync_file_watches();
        self.files = files;
        self.files_stale = false;
        self.sidebar = true;
        self.clear_mode();
        self.request_git_refresh();
        self.queue_session_save();
        Ok(true)
    }

    fn show_files(&mut self, query: &str) {
        self.showing_issues = false;
        if self.git.open {
            self.show_git_items();
            return;
        }
        if self.mode == Some(Mode::Quick) {
            let search = query.to_lowercase();
            let items = self
                .files
                .iter()
                .filter(|path| {
                    relative(path, self.root.as_deref())
                        .to_lowercase()
                        .contains(&search)
                })
                .cloned()
                .map(|path| ListItem::File(path, None))
                .collect();
            title(self.sidebar_title, crate::i18n::text("ui.quick.open"));
            self.set_list(items);
            return;
        }
        let label = self.root.as_deref().map_or_else(
            || crate::i18n::text("ui.explorer").into(),
            |root| {
                root.file_name()
                    .unwrap_or(root.as_os_str())
                    .to_string_lossy()
            },
        );
        title(self.sidebar_title, &label);
        let mut items = Vec::new();
        if let Some(root) = self.root.as_deref() {
            self.tree_rows(root, 0, &mut items);
        }
        let selected = self.explorer_selection.as_deref().and_then(|selection| {
            items
                .iter()
                .position(|item| explorer::row_path(item) == Some(selection))
        });
        let choices: Vec<_> = if self.explorer.selected.is_empty() {
            Vec::new()
        } else {
            let paths: HashSet<&Path> = self
                .explorer
                .selected
                .iter()
                .map(PathBuf::as_path)
                .collect();
            items
                .iter()
                .enumerate()
                .filter_map(|(index, item)| {
                    paths.contains(explorer::row_path(item)?).then_some(index)
                })
                .collect()
        };
        self.set_list(items);
        if let Some(row) = selected.or_else(|| choices.first().copied()) {
            list_select(self.list, row);
            for item in choices {
                list_mark(self.list, item);
            }
        }
        if !self.list_items.is_empty() {
            send(
                self.list,
                LB_SETTOPINDEX,
                self.explorer_top.min(self.list_items.len() - 1),
                0,
            );
        }
        self.sync_scrollbars();
    }

    fn tree_rows(&self, folder: &Path, depth: usize, rows: &mut Vec<ListItem>) {
        let Ok(entries) = fs::read_dir(folder) else {
            return;
        };
        let mut entries: Vec<_> = entries
            .flatten()
            .filter_map(|entry| {
                let kind = entry.file_type().ok()?;
                let link = kind.is_symlink();
                let path = entry.path();
                let directory = kind.is_dir() || (link && path.is_dir());
                if !directory && !kind.is_file() && !link {
                    return None;
                }
                Some((
                    path,
                    directory,
                    entry.file_name().to_string_lossy().to_lowercase(),
                ))
            })
            .collect();
        entries.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.2.cmp(&b.2)).then(a.0.cmp(&b.0)));
        for (path, directory, _) in entries {
            if directory {
                let open = depth < 128 && self.expanded.contains(&path);
                rows.push(ListItem::Folder {
                    path: path.clone(),
                    depth,
                    open,
                });
                if open {
                    self.tree_rows(&path, depth + 1, rows);
                }
            } else if archive::supported(&path) {
                let open = self.explorer.archive.opened(&path);
                rows.push(ListItem::Archive {
                    path: path.clone(),
                    depth,
                    open,
                });
                if open {
                    self.explorer
                        .archive
                        .rows(&path, Path::new(""), depth + 1, rows);
                }
            } else {
                rows.push(ListItem::File(path, Some(depth)));
            }
        }
    }

    fn set_list(&mut self, items: Vec<ListItem>) {
        self.cancel_explorer_edit(false);
        chrome::reset_file_motion(self.list);
        painting(self.list, false);
        send(self.list, LB_RESETCONTENT, 0, 0);
        for item in &items {
            let (label, depth, icon) = match item {
                ListItem::Draft => unreachable!("draft rows are inserted into the current tree"),
                ListItem::File(path, depth) => {
                    let name = if depth.is_some() {
                        file_name(path)
                    } else {
                        relative(path, self.root.as_deref())
                    };
                    (
                        name.into_owned(),
                        depth.unwrap_or(0),
                        chrome::file_icon(Some(path)),
                    )
                }
                ListItem::Folder { path, depth, open } => (
                    file_name(path).into_owned(),
                    *depth,
                    chrome::folder_icon(path, *open),
                ),
                ListItem::Archive { path, depth, open } => (
                    file_name(path).into_owned(),
                    *depth,
                    50 + usize::from(*open),
                ),
                ListItem::ArchiveMember {
                    path,
                    depth,
                    directory,
                    open,
                    ..
                } => (
                    file_name(path).into_owned(),
                    *depth,
                    if *directory {
                        chrome::folder_icon(path, *open)
                    } else {
                        chrome::file_icon(Some(path))
                    },
                ),
                ListItem::Match {
                    path,
                    line,
                    excerpt,
                    ..
                } => (
                    format!(
                        "{}:{}  {excerpt}",
                        relative(path, self.root.as_deref()),
                        line + 1
                    ),
                    0,
                    chrome::file_icon(Some(path)),
                ),
                ListItem::Issue { line, kind, .. } => {
                    let key = match kind {
                        text::BracketIssue::Unclosed => "ui.unclosed.bracket",
                        text::BracketIssue::UnmatchedClosing => "ui.unmatched.closing.bracket",
                    };
                    (
                        i18n::message(
                            "ui.line",
                            &[(line + 1).to_string(), i18n::text(key).to_owned()],
                        ),
                        0,
                        13,
                    )
                }
                ListItem::Group(label) => (label.clone(), 0, 14),
                ListItem::Git(change) => {
                    let marker = if change.kind == b'?' {
                        'U'
                    } else {
                        char::from(change.kind)
                    };
                    (
                        format!("{marker}  {}", change.path.display()),
                        0,
                        chrome::file_icon(Some(&change.path)),
                    )
                }
            };
            list_entry(
                self.list,
                &label,
                (depth << 8) | icon | self.explorer_badge(item),
            );
        }
        if !items.is_empty() {
            if self.is_tree() {
                list_set_caret(self.list, 0);
            } else {
                list_select(self.list, 0);
            }
        }
        self.list_items = items;
        painting(self.list, true);
        redraw(self.list);
        self.sync_scrollbars();
    }

    fn is_tree(&self) -> bool {
        !self.git.open
            && !self.showing_issues
            && !matches!(self.mode, Some(Mode::Quick | Mode::Workspace))
    }

    fn explorer_badge(&self, item: &ListItem) -> usize {
        let (path, folder) = match item {
            ListItem::File(path, Some(_)) | ListItem::Archive { path, .. } => (path, false),
            ListItem::Folder { path, .. } => (path, true),
            _ => return 0,
        };
        (usize::from(self.git.file_badge(path, folder)) << 16) | (usize::from(folder) << 24)
    }

    fn update_explorer_badges(&self) {
        if !self.is_tree() {
            return;
        }
        // Update the owner-draw data in place so selection and scroll stay put.
        for (row, item) in self.list_items.iter().enumerate() {
            let old = send(self.list, LB_GETITEMDATA, row, 0);
            let next = (old & 0xffff) | self.explorer_badge(item) as isize;
            if old >= 0 && next != old {
                send(self.list, LB_SETITEMDATA, row, next);
                if let Some(rect) = list_item_rect(self.list, row) {
                    repaint_rect(self.list, rect);
                }
            }
        }
    }

    fn remember_tree_focus(&mut self, path: PathBuf) {
        let root_selected = self.explorer_root_selected();
        self.explorer_selection = Some(path);
        if root_selected != self.explorer_root_selected() {
            repaint(self.sidebar_title);
        }
        self.explorer_top = send(self.list, LB_GETTOPINDEX, 0, 0).max(0) as usize;
        self.queue_session_save();
    }

    fn toggle_folder(&mut self, row: usize, path: PathBuf) -> io::Result<()> {
        self.remember_tree_focus(path.clone());
        let open = !self.expanded.remove(&path);
        if open {
            fs::read_dir(&path)?;
            self.expanded.insert(path);
        }
        self.show_files("");
        chrome::animate_folder(self.list, row, open);
        Ok(())
    }

    fn tree_key(&mut self, key: i32) -> bool {
        if !self.is_tree() || !matches!(key, 0x25 | 0x27) {
            return false;
        }
        let row = list_caret(self.list).unwrap_or(usize::MAX);
        match self.list_items.get(row) {
            Some(ListItem::Archive { path, open, .. }) if *open == (key == 0x25) => {
                if let Err(error) = self.archive_toggle(path.clone()) { self.show_error(error); }
            }
            Some(ListItem::Archive { open: true, .. } | ListItem::ArchiveMember { directory: true, open: true, .. })
                if key == 0x27 => {
                if matches!((self.list_items.get(row), self.list_items.get(row + 1)),
                    (Some(ListItem::Archive { depth, .. } | ListItem::ArchiveMember { depth, .. }),
                    Some(ListItem::ArchiveMember { depth: child, .. })) if child > depth)
                {
                    chrome::select_file_row(self.list, row + 1);
                }
            }
            Some(ListItem::ArchiveMember { archive, path, directory: true, open, .. })
                if *open == (key == 0x25) => {
                if let Err(error) = self.archive_member(archive.clone(), path.clone(), true) { self.show_error(error); }
            }
            Some(ListItem::ArchiveMember { archive, path, .. }) if key == 0x25 => {
                if let Some(index) = self.list_items[..row].iter().rposition(|item| match item {
                    ListItem::ArchiveMember { archive: source, path: parent, .. } =>
                        source == archive && Some(parent.as_path()) == path.parent(),
                    ListItem::Archive { path: source, .. } =>
                        source == archive && path.parent() == Some(Path::new("")),
                    _ => false,
                }) {
                    chrome::select_file_row(self.list, index);
                }
            }
            Some(ListItem::Folder { path, open, .. }) if *open == (key == 0x25) => {
                if let Err(error) = self.toggle_folder(row, path.clone()) { self.show_error(error); }
            }
            Some(ListItem::Folder { open: true, depth, .. }) if key == 0x27 => {
                let descendant = self.list_items.get(row + 1);
                if matches!(descendant, Some(ListItem::File(_, Some(next)) | ListItem::Folder { depth: next, .. }) if next > depth) {
                    chrome::select_file_row(self.list, row + 1);
                }
            }
            Some(ListItem::Folder { path, .. } | ListItem::Archive { path, .. } | ListItem::File(path, Some(_))) if key == 0x25 => {
                if let Some(index) = self.list_items[..row].iter().rposition(|item| {
                    matches!(item, ListItem::Folder { path: folder, .. } if Some(folder.as_path()) == path.parent())
                }) {
                    chrome::select_file_row(self.list, index);
                }
            }
            _ => {}
        }
        self.sync_scrollbars();
        self.track_explorer_selection();
        true
    }

    fn open_selected(&mut self) -> io::Result<()> {
        let row = if self.is_tree() {
            let selected = list_selection(self.list);
            let Some(&row) = selected.first() else {
                return Ok(());
            };
            if selected.len() > 1 {
                let files = selected
                    .into_iter()
                    .filter_map(|index| match self.list_items.get(index) {
                        Some(ListItem::File(path, _)) => Some(path.clone()),
                        _ => None,
                    })
                    .collect();
                self.open_paths(files);
                return Ok(());
            }
            row
        } else {
            list_caret(self.list).unwrap_or(usize::MAX)
        };
        let Some(item) = self.list_items.get(row) else {
            return Ok(());
        };
        match item {
            ListItem::Git(change) => self.preview_git(change.clone())?,
            ListItem::Group(_) | ListItem::Draft => {}
            ListItem::Folder { path, .. } => self.toggle_folder(row, path.clone())?,
            ListItem::Archive { path, .. } => self.archive_extract(path.clone())?,
            ListItem::ArchiveMember {
                archive,
                path,
                directory,
                ..
            } => {
                self.archive_member(archive.clone(), path.clone(), *directory)?;
            }
            ListItem::File(path, _) if file_actions::executable(path) => {
                self.report(crate::i18n::text(
                    "ui.double.click.the.executable.to.run.it",
                ));
            }
            ListItem::File(path, depth) => {
                let path = path.clone();
                if depth.is_some() {
                    self.remember_tree_focus(path.clone());
                }
                if self.mode == Some(Mode::Quick) {
                    self.clear_mode();
                }
                self.preview_path(&path, true)?;
            }
            ListItem::Match {
                path, line, column, ..
            } => {
                let (path, line, column) = (path.clone(), *line, *column);
                self.preview_path(&path, false)?;
                self.jump_line(line, column);
            }
            ListItem::Issue { index, .. } => {
                let index = *index;
                if let Some(editor) = self.editor() {
                    let text = editor_text(editor);
                    if let Some(prefix) = text.get(..index) {
                        let position = text::wide_offset(prefix, prefix.len());
                        self.reveal(position, position);
                    }
                }
            }
        }
        Ok(())
    }

    fn refresh_file_index(&mut self) {
        if self.files_stale
            && let Some(root) = &self.root
            && let Ok(files) = text::files(root)
        {
            self.files = files;
            self.files_stale = false;
        }
    }

    fn start_search(&mut self) {
        let query = caption(self.query);
        if query.is_empty() {
            return;
        }
        if self.root.is_none() {
            self.report(crate::i18n::text("ui.open.a.workspace.folder.first"));
            return;
        }
        self.refresh_file_index();
        let paths = self.files.clone();
        let dirty = self
            .documents
            .iter()
            .filter(|doc| doc.dirty)
            .filter_map(|doc| {
                doc.path
                    .clone()
                    .map(|path| (path, editor_text(doc.content_editor())))
            })
            .collect::<Vec<_>>();
        let (sender, receiver) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        self.search = Some(Search { receiver, cancel });
        self.showing_issues = false;
        title(self.sidebar_title, crate::i18n::text("ui.search.workspace"));
        self.set_list(Vec::new());
        self.report(crate::i18n::text("ui.searching"));
        thread::spawn(move || {
            let mut hits = Vec::new();
            for path in paths {
                if flag.load(Ordering::Relaxed) {
                    return;
                }
                let code = if let Some((_, code)) =
                    dirty.iter().find(|(file, _)| same_path(file, &path))
                {
                    std::borrow::Cow::Borrowed(code.as_str())
                } else {
                    if !fs::metadata(&path).is_ok_and(|data| data.len() <= 3 * 1024 * 1024) {
                        continue;
                    }
                    let Ok((code, _)) = text::read(&path) else {
                        continue;
                    };
                    std::borrow::Cow::Owned(code)
                };
                for (line, value) in code.lines().enumerate() {
                    if let Some(column) = value.find(&query) {
                        hits.push(ListItem::Match {
                            path: path.clone(),
                            line,
                            column,
                            excerpt: value.trim().chars().take(96).collect(),
                        });
                        if hits.len() == 160 {
                            break;
                        }
                    }
                }
                if hits.len() == 160 {
                    break;
                }
            }
            let _ = sender.send(hits);
        });
        unsafe {
            SetTimer(self.window, SEARCH_TIMER, 120, 0);
        }
    }

    fn check_search(&mut self) {
        let Some(search) = self.search.as_ref() else {
            unsafe {
                KillTimer(self.window, SEARCH_TIMER);
            }
            return;
        };
        match search.receiver.try_recv() {
            Ok(items) => {
                self.report(&crate::i18n::message(
                    "ui.search.results",
                    &[(items.len()).to_string()],
                ));
                self.set_list(items);
            }
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.report(crate::i18n::text("ui.could.not.complete.the.search"))
            }
        }
        self.search = None;
        unsafe {
            KillTimer(self.window, SEARCH_TIMER);
        }
    }

    fn reveal(&self, start: i32, end: i32) {
        if let Some(editor) = self.editor() {
            select(editor, start, end);
            send(editor, EM_SCROLLCARET, 0, 0);
            self.focus_editor();
            self.update_status();
        }
    }

    fn jump_line(&self, target: usize, column: usize) {
        let Some(editor) = self.editor() else {
            return;
        };
        let text = editor_text(editor);
        let mut index = 0;
        for (line, current) in text.split_inclusive('\n').enumerate() {
            if line == target {
                index += current.get(..column).map_or(0, str::len);
                break;
            }
            index += current.len();
        }
        let position = text::wide_offset(&text, index);
        self.reveal(position, position);
    }

    fn show_mode(&mut self, mode: Mode) {
        let was_floating = self.mode.is_some_and(Mode::floats);
        let reflow = !mode.floats() || self.mode.is_some_and(|old| !old.floats());
        self.search = None;
        self.cancel_explorer_edit(false);
        self.mode = Some(mode);
        if matches!(mode, Mode::Quick | Mode::Workspace) {
            self.git.open = false;
        }
        let (label, button) = match mode {
            Mode::Find => (crate::i18n::text("ui.find"), "↓"),
            Mode::Replace => (crate::i18n::text("ui.find.and.replace"), "↓"),
            Mode::Workspace => (
                crate::i18n::text("ui.search.folder"),
                crate::i18n::text("ui.search"),
            ),
            Mode::Quick => (
                crate::i18n::text("ui.quick.open"),
                crate::i18n::text("ui.open"),
            ),
            Mode::Goto => (
                crate::i18n::text("ui.line.to.go.to"),
                crate::i18n::text("ui.go"),
            ),
            Mode::Rename => (
                crate::i18n::text("ui.symbol.name"),
                crate::i18n::text("ui.rename"),
            ),
        };
        title(self.mode_label, label);
        title(self.action, button);
        title(
            self.second,
            if mode == Mode::Replace {
                crate::i18n::text("ui.replace")
            } else {
                "↑"
            },
        );
        title(self.third, crate::i18n::text("ui.all"));
        title(
            self.dismiss,
            if mode.floats() {
                "×"
            } else {
                crate::i18n::text("ui.close")
            },
        );
        edit_hint(
            self.query,
            match mode {
                Mode::Find | Mode::Replace => crate::i18n::text("ui.find"),
                Mode::Rename => crate::i18n::text("ui.new.name"),
                _ => "",
            },
        );
        edit_hint(self.replacement, crate::i18n::text("ui.replace.with"));
        let initial = match mode {
            Mode::Find | Mode::Replace | Mode::Workspace => self.last_find.clone(),
            _ => String::new(),
        };
        title(self.query, &initial);
        if mode == Mode::Replace {
            title(self.replacement, "");
        }
        if matches!(mode, Mode::Workspace | Mode::Quick) {
            self.sidebar = true;
        }
        if mode == Mode::Quick {
            self.refresh_file_index();
            self.show_files("");
        }
        if reflow {
            self.layout();
        } else {
            self.layout_editor_tools(mode);
        }
        if mode.floats() && !was_floating {
            self.animate_editor_tools(true);
        }
        send(self.query, 0x00b1, 0, -1);
        unsafe {
            SetFocus(self.query);
        }
    }

    fn clear_mode(&mut self) {
        self.cancel_editor_tools_motion();
        self.mode = None;
        self.symbol_rename = None;
        self.cancel_explorer_edit(false);
        self.search = None;
        self.show_files("");
        self.layout();
        self.focus_editor();
    }

    fn dismiss_mode(&mut self) {
        if self.mode.is_some_and(Mode::floats) {
            self.mode = None;
            self.symbol_rename = None;
            self.cancel_explorer_edit(false);
            self.animate_editor_tools(false);
            self.focus_editor();
        } else {
            self.clear_mode();
        }
    }

    fn find(&mut self, backward: bool) {
        let Some(editor) = self.editor() else {
            return;
        };
        let query = if matches!(self.mode, Some(Mode::Find | Mode::Replace)) {
            caption(self.query)
        } else {
            self.last_find.clone()
        };
        if query.is_empty() {
            self.show_mode(Mode::Find);
            return;
        }
        self.last_find = query.clone();
        let code = editor_text(editor);
        let range = selection(editor);
        let begin = text::byte_offset(&code, range.start);
        let end = text::byte_offset(&code, range.end);
        let found = if backward {
            code[..begin].rfind(&query).or_else(|| code.rfind(&query))
        } else {
            code[end..]
                .find(&query)
                .map(|index| index + end)
                .or_else(|| code.find(&query))
        };
        if let Some(index) = found {
            self.reveal(
                text::wide_offset(&code, index),
                text::wide_offset(&code, index + query.len()),
            );
            self.report(crate::i18n::text("ui.selected.a.search.result"));
        } else {
            self.report(crate::i18n::text("ui.no.matching.text.found"));
        }
    }

    fn replace(&mut self, all: bool) {
        if self
            .active
            .is_some_and(|index| self.documents[index].is_preview())
        {
            self.report(crate::i18n::text("ui.preview.tabs.are.read.only"));
            return;
        }
        let Some(editor) = self.editor() else {
            return;
        };
        let query = caption(self.query);
        if query.is_empty() {
            return;
        }
        let code = editor_text(editor);
        let replacement = caption(self.replacement);
        if all {
            let count = code.matches(&query).count();
            if count == 0 {
                self.report(crate::i18n::text("ui.no.matching.text.found"));
                return;
            }
            select(editor, 0, -1);
            self.insert(editor, &code.replace(&query, &replacement));
            self.report(&crate::i18n::message(
                "ui.replaced.matches",
                &[(count).to_string()],
            ));
        } else {
            let range = selection(editor);
            let start = text::byte_offset(&code, range.start);
            let end = text::byte_offset(&code, range.end);
            if code[start..end] == query {
                self.insert(editor, &replacement);
            }
            self.find(false);
        }
    }

    fn show_problems(&mut self) {
        self.git.open = false;
        let Some(handle) = self.editor() else {
            return;
        };
        let code = editor_text(handle);
        let language = self.documents[self.active.expect("active editor")].language;
        if code.len() > HIGHLIGHT_LIMIT {
            self.report(crate::i18n::text(
                "ui.quick.bracket.checking.is.skipped.for.large",
            ));
            return;
        }
        self.mode = None;
        self.search = None;
        self.sidebar = true;
        self.showing_issues = true;
        let items = text::brackets(&code, language)
            .into_iter()
            .map(|(index, kind)| ListItem::Issue {
                index,
                line: code[..index].bytes().filter(|&b| b == b'\n').count(),
                kind,
            })
            .collect::<Vec<_>>();
        self.report(&crate::i18n::message(
            "ui.bracket.issues",
            &[(items.len()).to_string()],
        ));
        title(
            self.sidebar_title,
            crate::i18n::text("ui.problems.bracket.check"),
        );
        self.set_list(items);
        self.layout();
    }

    fn dismiss_completion_request(&mut self) {
        self.completion_pending = None;
        unsafe {
            KillTimer(self.window, COMPLETION_TIMER);
        }
    }

    fn dismiss_completion(&mut self) {
        self.dismiss_completion_request();
        if self.suggestion_editor().is_some() {
            self.close_menu(false);
        }
    }

    fn tick_completion(&mut self) {
        let pending = self.completion_pending;
        self.dismiss_completion_request();
        if pending.is_some()
            && self.editor() == pending
            && unsafe { GetFocus() } == pending.unwrap_or(0)
            && (self.menu_owner().is_none() || self.suggestion_editor().is_some())
        {
            self.complete(false);
        }
    }

    fn complete(&mut self, manual: bool) {
        self.dismiss_completion_request();
        let Some(editor) = self.editor() else {
            return;
        };
        let selected = selection(editor);
        let document = &self.documents[self.active.expect("active editor")];
        if document.is_preview() {
            self.dismiss_completion();
            return;
        }
        let lang = document.language;
        if let Some(suggestions) = self.html_suggestions(editor) {
            self.show_suggestions(suggestions);
            return;
        }
        if selected.start != selected.end
            || editor_size(editor) > HIGHLIGHT_LIMIT
            || !manual && lang == Language::Plain
        {
            self.dismiss_completion();
            return;
        }
        let code = editor_text(editor);
        let cursor = text::byte_offset(&code, selected.end);
        let indent = document.indentation(self.settings.spaces).unit();
        let Some(suggestions) = text::completion::suggest(&code, cursor, lang, manual, indent)
        else {
            self.dismiss_completion();
            if manual {
                self.report(crate::i18n::text("ui.no.completion.suggestions"));
            }
            return;
        };
        let range = Selection {
            start: text::wide_offset(&code, suggestions.replace.start),
            end: text::wide_offset(&code, suggestions.replace.end),
        };
        self.show_suggestions(chrome::Suggestions {
            editor,
            caret: selected.end,
            range,
            candidates: suggestions.candidates,
        });
    }

    fn comment(&mut self) {
        let Some(editor) = self.editor() else {
            return;
        };
        let Some(prefix) = self.documents[self.active.unwrap()].language.line_comment() else {
            self.report(crate::i18n::text(
                "ui.line.comments.are.not.configured.for.this",
            ));
            return;
        };
        let code = editor_text(editor);
        let range = selection(editor);
        let start = text::byte_offset(&code, range.start);
        let end = text::byte_offset(&code, range.end);
        let first = code[..start].rfind('\n').map_or(0, |index| index + 1);
        let last = if end > start && code[..end].ends_with('\n') {
            end - 1
        } else {
            code[end..]
                .find('\n')
                .map_or(code.len(), |index| end + index)
        };
        let lines = code[first..last].split('\n');
        let remove = lines
            .clone()
            .filter(|line| !line.trim().is_empty())
            .all(|line| line.trim_start().starts_with(prefix));
        let mut result = Vec::new();
        for line in lines {
            let content = line.trim_start();
            let indent = &line[..line.len() - content.len()];
            if let Some(rest) = remove.then(|| content.strip_prefix(prefix)).flatten() {
                result.push(format!(
                    "{indent}{}",
                    rest.strip_prefix(' ').unwrap_or(rest)
                ));
            } else if !remove && !content.is_empty() {
                result.push(format!("{indent}{prefix} {content}"));
            } else {
                result.push(line.to_owned());
            }
        }
        select(
            editor,
            text::wide_offset(&code, first),
            text::wide_offset(&code, last),
        );
        self.insert(editor, &result.join("\n"));
    }

    fn insert(&mut self, editor: Handle, value: &str) {
        if self
            .documents
            .iter()
            .any(|doc| doc.editor == editor && doc.is_preview())
        {
            return;
        }
        if !value.is_empty() {
            let range = selection(editor);
            if range.start != range.end {
                self.invalidate_editor_styles(editor);
            }
        }
        send(editor, EM_STOPGROUPTYPING, 0, 0);
        replace_selection(editor, value);
        self.changed(editor);
        self.update_caret_status();
    }

    fn invalidate_editor_styles(&mut self, editor: Handle) {
        if let Some(doc) = self.documents.iter_mut().find(|doc| doc.editor == editor) {
            doc.highlighting = None;
        }
    }

    fn changed(&mut self, editor: Handle) {
        let Some(index) = self.documents.iter().position(|doc| doc.editor == editor) else {
            return;
        };
        self.documents[index].data_view = None;
        if !self.documents[index].is_raster() && self.documents[index].pdf().is_none() {
            self.documents[index].image = None;
        }
        self.record_text_edit(index);
    }

    fn update_document_dirty(&mut self, index: usize) {
        let dirty = self.documents[index].modified();
        if dirty {
            self.pin_tab(index);
        }
        if self.documents[index].dirty != dirty {
            self.documents[index].dirty = dirty;
            self.refresh_tab();
            self.update_status();
        }
    }

    fn record_text_edit(&mut self, index: usize) {
        self.documents[index].revision = self.documents[index].revision.wrapping_add(1);
        let syntax = self.documents[index].language != Language::Plain;
        self.documents[index].highlight_pending = syntax;
        self.documents[index].sync_source_modified();
        self.update_document_dirty(index);
        if self.showing_issues {
            self.show_files("");
        }
        repaint(self.editor_panes[self.documents[index].group].gutter);
        self.queue_session_save();
        if syntax {
            self.repaint_error_track(self.documents[index].editor);
            self.queue_highlight();
        }
    }

    fn queue_highlight(&self) {
        unsafe {
            SetTimer(self.window, COLOR_TIMER, 220, 0);
        }
    }

    fn on_command(&mut self, id: usize, event: u16, sender: Handle) {
        match (id, event) {
            (codex::FIRST_CONTROL..=codex::LAST_CONTROL, _) => {
                self.codex_control(id, event, sender)
            }
            (audio_view::VOLUME_BUTTON, 0) => self.toggle_audio_mute(sender),
            (
                audio_view::FIRST_BUTTON..=audio_view::LAST_BUTTON
                | audio_view::ADD_TRACK
                | audio_view::BLANK_TRACK,
                0,
            ) => self.audio_command(sender, id),
            (audio_view::TRACK_LIST, 1) => self.choose_audio_track(sender), // CBN_SELCHANGE
            (audio_view::TRACK_LIST, 3) => self.focus_audio(sender),        // CBN_SETFOCUS
            (audio_view::TRACK_START, 0x0200) => self.change_audio_track_start(sender), // EN_KILLFOCUS
            (audio_view::TRACK_START, EN_SETFOCUS) => self.focus_audio(sender),
            (audio_view::ADD_TRACK | audio_view::BLANK_TRACK, 6) => self.focus_audio(sender),
            (audio_view::FIRST_BUTTON..=audio_view::LAST_BUTTON | audio_view::VOLUME_BUTTON, 6)
            | (
                audio_view::FIRST_SLIDER..=audio_view::LAST_SLIDER
                | audio_view::PITCH
                | audio_view::SPEED
                | audio_view::GAIN
                | audio_view::VOLUME_SLIDER,
                EN_SETFOCUS,
            ) => self.focus_audio(sender),
            (audio_view::PITCH | audio_view::SPEED | audio_view::GAIN, EN_CHANGE) => {
                self.update_audio_parameter(sender, false)
            }
            (audio_view::PITCH_LABEL | audio_view::SPEED_LABEL | audio_view::GAIN_LABEL, 0) => {
                self.focus_audio_field(sender)
            }
            (data_view::PRETTY_EDITOR, EN_CHANGE) => {
                self.pretty_changed(sender);
                chrome::queue_scroll_sync(self.window, sender);
            }
            (data_view::TREE_INPUT, EN_CHANGE) => self.layout_tree_edits(Some(sender)),
            (data_view::EDIT_VALUE, 0) => self.edit_selected_tree_value(sender),
            (data_view::TREE, 4)
            | (data_view::PRETTY_EDITOR | data_view::TREE_INPUT, EN_SETFOCUS) => {
                self.data_view_focus(sender)
            }
            (data_view::EXPAND_ALL | data_view::COLLAPSE_ALL, 0) => {
                self.expand_data_view(sender, id == data_view::EXPAND_ALL);
            }
            (
                browser::WORK_FOLDER
                | browser::OPEN_FILE
                | browser::RECENT_FILE
                | browser::OPEN_TERMINAL,
                0,
            ) => {
                if let Err(error) = self.browser_action(id, sender) {
                    self.show_error(error);
                }
            }
            (terminal::RENAME, 0x0200) => self.finish_terminal_rename(false, false),
            (browser::QUERY_ID, 0x0200) => self.browser_focus_outline(sender),
            (browser::QUERY_ID, EN_CHANGE) => self.browse_input(sender),
            (LIST, 4) => self.recent_file_list = sender,
            (browser::QUERY_ID, EN_SETFOCUS) | (browser::RESULTS, 4) => {
                if id == browser::RESULTS {
                    self.recent_file_list = sender;
                }
                self.browser_focus(sender);
                self.browser_focus_outline(sender);
            }
            (EDITOR, EN_CHANGE) => {
                self.changed(sender);
                chrome::queue_scroll_sync(self.window, sender);
                if self.editor() == Some(sender)
                    && unsafe { GetFocus() } == sender
                    && (!chrome::deleting_text(sender)
                        || self.documents[self.active.unwrap()].language == Language::Html)
                    && self.documents[self.active.unwrap()].language != Language::Plain
                {
                    self.completion_pending = Some(sender);
                    unsafe {
                        SetTimer(self.window, COMPLETION_TIMER, 125, 0);
                    }
                }
            }
            (EDITOR, 0x0200)
                if self.suggestion_editor() == Some(sender)
                    || self.completion_pending == Some(sender) =>
            {
                self.dismiss_completion();
            }
            (EDITOR | data_view::PRETTY_EDITOR, EN_HSCROLL | EN_VSCROLL) => {
                chrome::queue_scroll_sync(self.window, sender)
            }
            (EDITOR, EN_SETFOCUS) => {
                if let Some(index) = self.documents.iter().position(|doc| doc.editor == sender)
                    && self.active != Some(index)
                {
                    self.activate(index, false);
                }
            }
            (QUERY, EN_CHANGE) if self.mode == Some(Mode::Quick) => {
                self.show_files(&caption(self.query))
            }
            (LIST, 1) => self.track_explorer_selection(),
            (LIST, 2) if !self.is_tree() && !self.git.open => {
                if let Err(error) = self.open_selected() {
                    self.show_error(error);
                }
            }
            (git::GRAPH_LIST, 2) => {
                if let Err(error) = self.open_graph_commit() {
                    self.show_error(error);
                }
            }
            (_, 0) => self.command(id),
            _ => {}
        }
    }

    fn on_notify(&mut self, notice: &Notify) {
        if notice.id == EDITOR
            && notice.code == EN_SELCHANGE
            && self.editor() == Some(notice.window)
        {
            self.update_caret_status();
        }
    }

    fn command(&mut self, id: usize) {
        if let Err(error) = self.perform(id) {
            self.show_error(error);
        } else if self.menu_owner().is_none() {
            self.queue_session_save();
        }
    }

    fn perform(&mut self, id: usize) -> io::Result<()> {
        match id {
            codex::OPEN => self.open_codex(false)?,
            codex::MENU_FIRST..=codex::MENU_LAST => self.pick_codex_menu(id - codex::MENU_FIRST)?,
            build::FIRST..=build::LAST => self.run_build_action(id)?,
            data_view::FIRST_MODE..=data_view::LAST_MODE => self.change_data_mode(id)?,
            data_view::OPEN_WEB_FIRST..=data_view::OPEN_WEB_LAST => {
                self.open_markup_in_browser(id - data_view::OPEN_WEB_FIRST)?
            }
            file_actions::COPY | file_actions::PASTE => {
                self.file_clipboard(id, self.choose_clipboard_list())?;
            }
            browser::NEW_TAB | OPEN_ANYTHING => self.new_browser()?,
            dock::NEW_SECONDARY => {
                let base = self.root.clone().map_or_else(std::env::current_dir, Ok)?;
                if let Some(path) = folder_dialog(
                    self.window,
                    Some(&base),
                    crate::i18n::text("ui.open.a.folder.in.secondary.explorer"),
                )? {
                    self.open_secondary_browser(path)?;
                }
            }
            dock::CLOSE_SECONDARY => {
                self.secondary_browser = None;
                self.layout();
            }
            git::EXPLORER_VIEW
            | git::CHANGES_VIEW
            | git::REFRESH
            | git::COMMIT
            | git::STAGE
            | git::UNSTAGE
            | git::GRAPH_BRANCH
            | git::GRAPH_COMPARE
            | git::FETCH
            | git::PULL
            | git::PUSH
            | git::REF_PICK_START..=git::REF_PICK_END => self.git_action(id)?,
            explorer::NEW_FILE => self.new_explorer_item(false)?,
            explorer::NEW_FOLDER => self.new_explorer_item(true)?,
            explorer::CONTEXT_FIRST..=explorer::CONTEXT_LAST => {
                self.explorer_context_command(id)?
            }
            terminal::TOGGLE
            | terminal::NEW
            | terminal::NEW_CMD
            | terminal::IN_PANE
            | terminal::CLOSE_TAB => self.terminal_command(id)?,
            terminal::CONTEXT_FIRST..=terminal::CONTEXT_LAST => {
                self.terminal_context_command(id)?
            }
            WELCOME_TERMINAL => self.terminal_command(terminal::IN_PANE)?,
            NEW | WELCOME_NEW => self.new_document()?,
            audio_view::NEW_AUDIO => self.new_audio()?,
            audio_view::NEW_PROJECT => self.new_sound_project()?,
            NEW_WINDOW => {
                self.new_window_sender()?
                    .send(dock::Transfer::Empty)
                    .map_err(|_| {
                        io::Error::other(crate::i18n::text("ui.could.not.open.a.new.window"))
                    })?;
            }
            OPEN | WELCOME_OPEN => {
                let paths = file_dialog(self.window, false, OsStr::new(""))?;
                self.open_paths(paths);
            }
            FOLDER | WELCOME_FOLDER | EXPLORER_OPEN_ROOT => {
                if let Some(path) = folder_dialog(
                    self.window,
                    self.root.as_deref(),
                    crate::i18n::text("ui.open.workspace.folder"),
                )? {
                    self.load_folder(path)?;
                }
            }
            SAVE | SAVE_AS => {
                if let Some(index) = self.active {
                    self.save_document(index, id == SAVE_AS)?;
                }
            }
            SAVE_ALL => {
                for index in 0..self.documents.len() {
                    if (self.documents[index].dirty
                        || self.documents[index]
                            .audio
                            .as_ref()
                            .is_some_and(audio_view::View::busy))
                        && !self.save_document(index, false)?
                    {
                        break;
                    }
                }
            }
            CLOSE => self.close_tab(),
            REOPEN => {
                if let Some(path) = self.recently_closed.pop() {
                    self.open_path_with_svg_preview(&path, true, self.active_new_tab())?;
                }
            }
            FIND => self.show_mode(Mode::Find),
            REPLACE => self.show_mode(Mode::Replace),
            WORKSPACE => self.show_mode(Mode::Workspace),
            QUICK => self.show_mode(Mode::Quick),
            GOTO => self.show_mode(Mode::Goto),
            navigation::DEFINITION => self.request_definition()?,
            navigation::BACK => self.return_from_definition()?,
            EXPLORER => {
                self.cancel_explorer_edit(false);
                self.sidebar = !self.sidebar;
                if self.sidebar {
                    self.clear_mode();
                    self.request_git_refresh();
                }
                self.layout();
            }
            REFRESH => {
                if let Some(path) = self.root.clone() {
                    self.load_folder(path)?;
                }
            }
            CLOSE_FOLDER => {
                if self.root.is_none() || !self.close_workspace_tabs() {
                    return Ok(());
                }
                self.root = None;
                self.files.clear();
                self.files_stale = false;
                self.expanded.clear();
                self.explorer_selection = None;
                self.explorer.selected.clear();
                self.explorer.archive.reset();
                self.explorer_top = 0;
                self.clear_mode();
                self.request_git_refresh();
                self.queue_session_save();
            }
            PROBLEMS => self.show_problems(),
            FONT => self.open_font_preferences()?,
            SPLIT => self.split_active(None),
            SPLIT_BELOW => self.split_active(Some(dock::Destination::Bottom)),
            CLOSE_EDITOR_PANE => self.close_editor_pane(),
            THEME | BIGGER | SMALLER | RESET_FONT | WRAP | INDENT_TWO | INDENT_FOUR
            | INDENT_TAB => {
                match id {
                    THEME => {
                        self.settings.theme = Theme::from_dark(!self.settings.dark());
                        self.settings.theme_file = None;
                    }
                    BIGGER => self.settings.points = (self.settings.points + 1).min(36),
                    SMALLER => self.settings.points = (self.settings.points - 1).max(8),
                    RESET_FONT => self.settings.points = Settings::default().points,
                    WRAP => self.settings.wrap = !self.settings.wrap,
                    INDENT_TWO => self.settings.spaces = 2,
                    INDENT_FOUR => self.settings.spaces = 4,
                    INDENT_TAB => self.settings.spaces = 0,
                    _ => unreachable!(),
                }
                self.apply_preferences();
                self.settings.save()?;
                self.focus_editor();
            }
            DOCK_SIDEBAR => {
                self.settings.sidebar_right = !self.settings.sidebar_right;
                self.layout();
                self.save_sidebar_settings();
            }
            COLLAPSE_FOLDERS => {
                self.expanded.clear();
                self.explorer_top = 0;
                self.clear_mode();
            }
            PREFERENCES => self.open_preferences()?,
            FULLSCREEN => self.toggle_fullscreen(),
            FILE_MENU | EDIT_MENU | TOOLS | terminal::MENU => self.show_toolbar_menu(id),
            ACTION => match self.mode {
                Some(Mode::Find | Mode::Replace) => self.find(false),
                Some(Mode::Workspace) => self.start_search(),
                Some(Mode::Quick) => self.open_selected()?,
                Some(Mode::Goto) => {
                    if let Ok(line) = caption(self.query).trim().parse::<usize>() {
                        self.clear_mode();
                        self.jump_line(line.saturating_sub(1), 0);
                    }
                }
                Some(Mode::Rename) => self.commit_symbol_rename()?,
                None => {}
            },
            SECOND => {
                if self.mode == Some(Mode::Replace) {
                    self.replace(false);
                } else {
                    self.find(true);
                }
            }
            THIRD => self.replace(true),
            DISMISS => self.dismiss_mode(),
            _ => {}
        }
        Ok(())
    }

    fn toolbar_handle(&self, id: usize) -> Handle {
        if id == git::GRAPH_BRANCH {
            return self.git.graph.branch;
        }
        if id == git::GRAPH_COMPARE {
            return self.git.graph.compare;
        }
        BUTTONS
            .iter()
            .position(|button| button.0 == id)
            .map_or(self.window, |index| self.toolbar[index].0)
    }

    fn show_toolbar_menu(&mut self, id: usize) {
        let items: &[(usize, &str)] = match id {
            FILE_MENU => &[
                (browser::NEW_TAB, crate::i18n::text("ui.new.tab_2")),
                (NEW, crate::i18n::text("ui.new.file_2")),
                (audio_view::NEW_AUDIO, i18n::text("audio.new")),
                (audio_view::NEW_PROJECT, i18n::text("audio.project.new")),
                (NEW_WINDOW, crate::i18n::text("ui.new.window")),
                (OPEN, crate::i18n::text("ui.open.file_2")),
                (FOLDER, crate::i18n::text("ui.open.folder")),
                (QUICK, crate::i18n::text("ui.quick.open_2")),
                (CLOSE_FOLDER, crate::i18n::text("ui.close.folder")),
                (0, ""),
                (SAVE, crate::i18n::text("ui.save")),
                (SAVE_AS, crate::i18n::text("ui.save.as")),
                (SAVE_ALL, crate::i18n::text("ui.save.all")),
                (0, ""),
                (CLOSE, crate::i18n::text("ui.close.tab")),
                (REOPEN, crate::i18n::text("ui.reopen.closed.tab")),
            ],
            EDIT_MENU => &[
                (
                    file_actions::COPY,
                    crate::i18n::text("ui.copy.files.and.folders"),
                ),
                (
                    file_actions::PASTE,
                    crate::i18n::text("ui.paste.files.and.folders"),
                ),
                (0, ""),
                (FIND, crate::i18n::text("ui.find_2")),
                (REPLACE, crate::i18n::text("ui.find.and.replace_2")),
                (WORKSPACE, crate::i18n::text("ui.search.workspace_2")),
                (GOTO, crate::i18n::text("ui.go.to.line")),
                (navigation::DEFINITION, i18n::text("navigation.definition")),
                (navigation::BACK, i18n::text("navigation.back")),
            ],
            TOOLS => &[
                (
                    dock::NEW_SECONDARY,
                    crate::i18n::text("ui.open.secondary.explorer"),
                ),
                (
                    dock::CLOSE_SECONDARY,
                    crate::i18n::text("ui.close.secondary.explorer"),
                ),
                (EXPLORER, crate::i18n::text("ui.toggle.sidebar")),
                (git::EXPLORER_VIEW, crate::i18n::text("ui.explorer_2")),
                (git::CHANGES_VIEW, crate::i18n::text("ui.source.control_3")),
                (
                    DOCK_SIDEBAR,
                    if self.settings.sidebar_right {
                        crate::i18n::text("ui.move.sidebar.left")
                    } else {
                        crate::i18n::text("ui.move.sidebar.right")
                    },
                ),
                (
                    COLLAPSE_FOLDERS,
                    crate::i18n::text("ui.collapse.all.folders"),
                ),
                (REFRESH, crate::i18n::text("ui.refresh.folder")),
                (0, ""),
                (PROBLEMS, crate::i18n::text("ui.problems.bracket.check_2")),
                (FULLSCREEN, crate::i18n::text("ui.toggle.full.screen")),
                (SPLIT, i18n::text("ui.split.editor")),
                (SPLIT_BELOW, i18n::text("ui.split.editor.below")),
                (CLOSE_EDITOR_PANE, i18n::text("ui.close.editor.pane")),
                (terminal::TOGGLE, i18n::text("terminal.open_below")),
            ],
            terminal::MENU => &[
                (terminal::NEW, i18n::text("terminal.powershell_below")),
                (terminal::NEW_CMD, i18n::text("terminal.cmd_below")),
                (terminal::IN_PANE, i18n::text("terminal.open_here")),
                (
                    terminal::CLOSE_TAB,
                    crate::i18n::text("ui.close.current.terminal.tab"),
                ),
            ],
            _ => &[],
        };
        self.open_menu(id, items);
    }

    fn toggle_fullscreen(&mut self) {
        if let Some(saved) = self.fullscreen.take() {
            fullscreen(self.window, Some(saved));
        } else if let Some(saved) = window_placement(self.window)
            && fullscreen(self.window, None)
        {
            self.fullscreen = Some(saved);
        }
        self.layout();
        self.queue_session_save();
    }

    fn split_active(&mut self, direction: Option<dock::Destination>) {
        if let Some(active) = self.active {
            let group = self.documents[active].group;
            let pane = self.pane_rect(group).unwrap_or(self.dock.area);
            let destination = direction.unwrap_or_else(|| {
                if pane.width() < pane.height() * 6 / 5 {
                    dock::Destination::Bottom
                } else {
                    dock::Destination::Right
                }
            });
            self.split_document(active, destination, None, Some(group));
        }
    }

    fn keyboard(&mut self, target: Handle, key: i32, modifiers: KeyModifiers) -> bool {
        if modifiers.alt && key == 9 {
            return false;
        }
        if key == 0x1b && self.cancel_tab_drag() {
            return true;
        }
        if key == 0x1b && self.dismiss_codex_usage(0) {
            return true;
        }
        if self.keyboard_video(target, key, modifiers) {
            return true;
        }
        let KeyModifiers { ctrl, shift, alt } = modifiers;
        if key == 0x7a && !ctrl && !alt {
            self.command(FULLSCREEN);
            return true;
        }
        if let Some(handled) = self.keyboard_codex(target, key, modifiers) {
            return handled;
        }
        if ctrl
            && !shift
            && !alt
            && matches!(key, 0x43 | 0x56 | 0x58)
            && self.editor_line_clipboard(target, key)
        {
            return true;
        }
        if matches!(key, 0x43 | 0x56) && self.workspace_list(target) && ctrl && !alt {
            if let Err(error) = self.file_clipboard(
                if key == 0x43 {
                    file_actions::COPY
                } else {
                    file_actions::PASTE
                },
                target,
            ) {
                self.show_error(error);
            }
            return true;
        }
        if self.keyboard_data_view(target, key, modifiers) || self.browser_key(target, key, ctrl) {
            return true;
        }
        if target == self.git.message && key == 13 {
            if !self.git.show_sync() {
                self.command(git::COMMIT);
            }
            return true;
        }
        if self.git.open && key == 0x74 {
            self.command(git::REFRESH);
            return true;
        }
        if target == self.explorer.input {
            match key {
                13 => {
                    if let Err(error) = self.commit_explorer_edit() {
                        self.report(&error.to_string());
                    }
                    return true;
                }
                9 | 0x1b => {
                    self.cancel_explorer_edit(true);
                    return true;
                }
                _ => return false,
            }
        }
        if target == self.list && key == 0x1b && self.explorer_editing() {
            self.cancel_explorer_edit(true);
            return true;
        }
        if target == self.list && self.explorer_context_available() {
            if key == 0x5d || key == 0x79 && shift && !ctrl && !alt {
                self.open_explorer_context(None);
                return true;
            }
            if key == 13 && ctrl && !shift && !alt {
                self.command(explorer::CONTEXT_OPEN_SIDE);
                return true;
            }
        }
        if target == self.list && key == 0x71 {
            self.rename_explorer_item();
            return true;
        }
        if target == self.list && key == 0x2e && self.is_tree() {
            if !ctrl
                && !alt
                && let Err(error) = self.delete_explorer_items()
            {
                self.show_error(error);
            }
            return true;
        }
        if key == 9
            && !shift
            && !ctrl
            && !alt
            && (self.skip_auto_pair(target) || self.expand_html(target))
        {
            return true;
        }
        if self.suggestion_editor() == Some(target) {
            let plain = !ctrl && !alt;
            if key == 0x1b {
                self.dismiss_completion();
                return true;
            }
            if plain && matches!(key, 9 | 13 | 0x26 | 0x28) {
                if self.completion_pending == Some(target) {
                    self.complete(false);
                }
                if key == 13 && self.emmet_suggestion() {
                    self.dismiss_completion();
                } else if self.menu_key(key) {
                    return true;
                }
            } else if !plain || matches!(key, 0x20 | 0x21..=0x25 | 0x27 | 0x2d | 0x70..=0x7b) {
                self.dismiss_completion();
            }
        } else if self.menu_owner().is_some() && self.menu_key(key) {
            return true;
        }
        if let Some(handled) = self.terminal_key(target, key, modifiers) {
            return handled;
        }
        if target == self.list && self.tree_key(key) {
            return true;
        }
        if let Some(group) = self.chrome.tab_group(target)
            && matches!(key, 0x25 | 0x27)
        {
            let current = self.group_document(group).unwrap_or(0);
            let mut tabs = self
                .documents
                .iter()
                .enumerate()
                .filter(|(_, doc)| doc.group == group);
            let next = if key == 0x25 {
                tabs.rfind(|(i, _)| *i < current)
            } else {
                tabs.find(|(i, _)| *i > current)
            };
            if let Some((index, _)) = next {
                self.activate(index, false);
            }
            return true;
        }
        if self.keyboard_image(target, key, ctrl, shift, alt) {
            return true;
        }
        if self.keyboard_audio(target, key, ctrl, shift, alt) {
            return true;
        }
        if self.pending_chord && !matches!(key, 0x10..=0x12) {
            self.pending_chord = false;
            let command = match key {
                0x4f if ctrl => FOLDER,
                0x53 if ctrl => PREFERENCES,
                0x53 => SAVE_ALL,
                0x54 if ctrl => THEME,
                0x46 => CLOSE_FOLDER,
                _ => 0,
            };
            if command != 0 {
                self.command(command);
                return true;
            }
        }
        if ctrl && !alt {
            let command = match key {
                0x4e if shift => NEW_WINDOW,
                0x4e => NEW,
                0x4f => OPEN,
                0x53 if shift => SAVE_AS,
                0x53 => SAVE,
                0x73 | 0x57 => CLOSE,
                0x54 if shift => REOPEN,
                0x54 => browser::NEW_TAB,
                0x50 if shift => TOOLS,
                0x50 => QUICK,
                0x46 if shift => WORKSPACE,
                0x46 => FIND,
                0x48 => REPLACE,
                0x47 if shift => git::CHANGES_VIEW,
                0x47 => GOTO,
                0x4d if shift => PROBLEMS,
                0x42 => EXPLORER,
                0x45 if shift => git::EXPLORER_VIEW,
                0xbc => PREFERENCES,
                0xdc if shift => SPLIT_BELOW,
                0xdc => SPLIT,
                0xbb | 0x6b => BIGGER,
                0xbd | 0x6d => SMALLER,
                0x60 => RESET_FONT,
                _ => 0,
            };
            if command != 0 {
                self.command(command);
                return true;
            }
            match key {
                0x4b if !shift => {
                    self.pending_chord = true;
                    self.report("Ctrl+K …");
                    return true;
                }
                9 | 0x21 | 0x22 if !self.documents.is_empty() => {
                    let backward = shift || key == 0x21;
                    let length = self.documents.len();
                    let current = self.active.unwrap_or(0);
                    self.activate(
                        if backward {
                            (current + length - 1) % length
                        } else {
                            (current + 1) % length
                        },
                        true,
                    );
                    return true;
                }
                _ => {}
            }
        }
        if alt && !ctrl && key == 0x5a {
            self.command(WRAP);
            return true;
        }
        match key {
            0x7b if !ctrl && !shift && !alt && self.editor() == Some(target) => {
                self.command(navigation::DEFINITION);
                return true;
            }
            0x25 if alt && !ctrl && !shift && self.editor() == Some(target) => {
                self.command(navigation::BACK);
                return true;
            }
            0x70 if !ctrl && !alt => {
                if !shift
                    && self.editor() == Some(target)
                    && let Some(index) = self.active.filter(|&index| {
                        let doc = &self.documents[index];
                        guide::supported(doc.language) && !doc.is_preview()
                    })
                {
                    if let Err(error) = self.show_language_guide(index) {
                        self.show_error(error);
                    }
                } else {
                    self.command(TOOLS);
                }
                return true;
            }
            0x72 if !ctrl && !alt => {
                self.find(shift);
                return true;
            }
            0x1b if self.mode.is_some() => {
                self.dismiss_mode();
                return true;
            }
            13 if target == self.query || target == self.replacement => {
                self.command(if target == self.replacement {
                    SECOND
                } else {
                    ACTION
                });
                return true;
            }
            13 if target == self.list => {
                if let Err(error) = self.open_selected() {
                    self.show_error(error);
                }
                return true;
            }
            13 if target == self.git.graph.list => {
                if let Err(error) = self.open_graph_commit() {
                    self.show_error(error);
                }
                return true;
            }
            0x28 if target == self.query && self.mode == Some(Mode::Quick) => {
                unsafe {
                    SetFocus(self.list);
                }
                return true;
            }
            9 if target == self.query && self.mode == Some(Mode::Replace) => {
                unsafe {
                    SetFocus(self.replacement);
                }
                return true;
            }
            _ => {}
        }
        let Some(editor) = self.editor().filter(|&editor| editor == target) else {
            if key == 9 && !ctrl && !alt {
                self.focus_next_control(target, shift);
                return true;
            }
            return false;
        };
        if !ctrl && !alt && !shift {
            let deletion = match key {
                8 => Some('\u{8}'),
                0x2e => Some('\u{7f}'),
                _ => None,
            };
            if deletion.is_some_and(|ch| self.pair_character(editor, ch)) {
                return true;
            }
        }
        if key == 0x71 && !ctrl && !shift && !alt {
            if let Err(error) = self.start_symbol_rename(editor) {
                self.report(&error.to_string());
            }
            return true;
        }
        if ctrl && !alt {
            let edit_message = match key {
                0x5a if shift => EM_REDO,
                0x5a => EM_UNDO,
                0x59 => EM_REDO,
                0x56 => 0x0400 + 64,
                _ => 0,
            };
            if edit_message != 0 {
                if matches!(edit_message, EM_UNDO | EM_REDO) {
                    self.documents[self.active.unwrap()].auto_pairs.clear();
                }
                if key == 0x56 {
                    self.invalidate_editor_styles(editor);
                }
                send(editor, edit_message, if key == 0x56 { 13 } else { 0 }, 0);
                self.changed(editor);
                self.update_caret_status();
                return true;
            }
            match key {
                0x41 => {
                    select(editor, 0, -1);
                    self.update_status();
                    return true;
                }
                0x20 => {
                    self.complete(true);
                    return true;
                }
                0xbf => {
                    self.comment();
                    return true;
                }
                _ => {}
            }
        }
        if !ctrl && !alt && (key == 9 || key == 13 && !shift) {
            return self.indent_key(editor, key == 13, shift);
        }
        false
    }

    fn focus_next_control(&self, current: Handle, backward: bool) {
        let mut controls = self
            .toolbar
            .iter()
            .map(|&(handle, _)| handle)
            .collect::<Vec<_>>();
        controls.push(self.open_anything);
        if let Some(mode) = self.mode {
            controls.push(self.query);
            if mode == Mode::Replace {
                controls.push(self.replacement);
            }
            controls.push(self.action);
            if matches!(mode, Mode::Find | Mode::Replace) {
                controls.push(self.second);
            }
            if mode == Mode::Replace {
                controls.push(self.third);
            }
            controls.push(self.dismiss);
        }
        if self.sidebar {
            controls.extend([self.git.explorer, self.git.changes]);
            if self.git.open && self.git.has_repository() {
                controls.extend(self.git.action_controls());
            }
            if self.root.is_some() && self.is_tree() {
                controls.extend([self.explorer.file, self.explorer.folder]);
            }
            controls.push(self.list);
            controls.push(self.open_workspace);
            if self.graph_visible() {
                controls.extend(self.git.graph.remote);
                controls.extend([
                    self.git.graph.branch,
                    self.git.graph.compare,
                    self.git.graph.list,
                ]);
            }
        }
        for group in self.editor_groups() {
            controls.push(self.chrome.tab_handle(group));
            controls.extend(self.editor_panes[group].buttons());
            if let Some(doc) = self.group_document(group).map(|i| &self.documents[i]) {
                if let Some(view) = &doc.browser {
                    controls.extend(view.keyboard_controls());
                } else if let Some(view) = &doc.image {
                    controls.push(view.surface);
                } else if let Some(view) = &doc.audio {
                    controls.extend(view.keyboard_controls());
                } else if let Some(view) = &doc.video {
                    controls.extend(view.keyboard_controls());
                } else if doc.data_mode() != data_view::ViewMode::Raw {
                    if let Some(view) = doc.data_view.as_ref() {
                        controls.extend(view.keyboard_controls());
                    }
                } else {
                    controls.push(doc.editor);
                }
            }
        }
        if self.documents.is_empty() {
            controls.extend(self.welcome_actions);
        }
        controls.retain(|&handle| unsafe {
            IsWindowVisible(handle) != 0 && IsWindowEnabled(handle) != 0
        });
        if controls.is_empty() {
            return;
        }
        let index = controls
            .iter()
            .position(|&handle| handle == current)
            .unwrap_or(0);
        let length = controls.len();
        let next = if backward {
            (index + length - 1) % length
        } else {
            (index + 1) % length
        };
        unsafe {
            SetFocus(controls[next]);
        }
    }

    fn start_symbol_rename(&mut self, editor: Handle) -> io::Result<()> {
        if self
            .active
            .is_some_and(|index| self.documents[index].is_preview())
        {
            return Err(io::Error::other(crate::i18n::text(
                "ui.preview.tabs.are.read.only",
            )));
        }
        if editor_size(editor) > 1_000_000 {
            return Err(io::Error::other(crate::i18n::text(
                "ui.this.file.is.too.large.for.symbol",
            )));
        }
        let language = self.documents[self.active.expect("active editor")].language;
        let source = editor_text(editor);
        let caret = text::byte_offset(&source, selection(editor).start);
        let rename = text::symbols::prepare(&source, caret, language)?;
        self.show_mode(Mode::Rename);
        title(self.query, &rename.name);
        send(self.query, 0x00b1, 0, -1);
        self.symbol_rename = Some((editor, rename));
        Ok(())
    }

    fn commit_symbol_rename(&mut self) -> io::Result<()> {
        let Some((editor, rename)) = self.symbol_rename.as_ref() else {
            return Ok(());
        };
        let editor = *editor;
        let name = caption(self.query);
        if name == rename.name {
            self.clear_mode();
            return Ok(());
        }
        let language = self
            .documents
            .iter()
            .find(|doc| doc.editor == editor)
            .map(|doc| doc.language)
            .ok_or_else(|| io::Error::other(crate::i18n::text("ui.the.editor.tab.closed")))?;
        let source = editor_text(editor);
        let edit = rename.apply(&source, &name, language)?;
        let first = text::wide_offset(&source, edit.range.start);
        let last = text::wide_offset(&source, edit.range.end);
        let start = first + text::wide_offset(&edit.replacement, edit.selected.start);
        let end = first + text::wide_offset(&edit.replacement, edit.selected.end);
        select(editor, first, last);
        self.insert(editor, &edit.replacement);
        select(editor, start, end);
        send(editor, EM_SCROLLCARET, 0, 0);
        self.clear_mode();
        self.update_status();
        self.report(&crate::i18n::message(
            "ui.renamed.the.symbol.in.places",
            &[(edit.count).to_string()],
        ));
        Ok(())
    }
}

fn report_error(window: Handle, error: &str) {
    ui::prompt(window, error, MB_ICONERROR);
}
fn relative<'a>(path: &'a Path, root: Option<&Path>) -> std::borrow::Cow<'a, str> {
    root.and_then(|base| path.strip_prefix(base).ok())
        .unwrap_or(path)
        .to_string_lossy()
}

fn file_name(path: &Path) -> std::borrow::Cow<'_, str> {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
}

fn same_path(a: &Path, b: &Path) -> bool {
    a == b
        || a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
}

fn caret_position(editor: Handle, wrapped: bool) -> (usize, usize) {
    let index = selection(editor).end.max(0);
    if wrapped && let Some((line, start)) = editor_paragraph(editor, index) {
        let units = (index - start) as usize;
        let column = if units <= 8192 {
            editor_range(editor, start, index).chars().count()
        } else {
            units
        };
        return (line, column + 1);
    }
    let line = send(editor, EM_EXLINEFROMCHAR, 0, index as isize).max(0);
    let start = send(editor, EM_LINEINDEX, line as usize, 0).max(0);
    (line as usize, (index as isize - start).max(0) as usize + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_and_redo_clear_changes_only_at_the_saved_text() -> io::Result<()> {
        let _ole = Ole::init()?;
        let class = "MakerSavePointTest";
        setup(class, window_proc)?;
        chrome::register()?;
        terminal::register()?;
        let window = main_window(class)?;
        let mut app = App::new(window)?;
        let path =
            std::env::temp_dir().join(format!("maker-save-point-{}.txt", std::process::id()));
        fs::write(&path, "\u{feff}한😀\r\nA")?;
        app.open_path(&path)?;
        let index = app.active.unwrap();
        let editor = app.editor().unwrap();
        let end = editor_size(editor) as i32;
        select(editor, end - 1, end);
        app.insert(editor, "B");
        assert!(app.documents[index].dirty);
        assert!(app.save_document(index, false)?);
        assert!(!app.documents[index].dirty);
        select(editor, end - 1, end);
        app.insert(editor, "C");
        assert!(app.documents[index].dirty);

        for (message, last, dirty) in [
            (EM_UNDO, 'B', false),
            (EM_UNDO, 'A', true),
            (EM_REDO, 'B', false),
            (EM_REDO, 'C', true),
        ] {
            assert_ne!(send(editor, message, 0, 0), 0);
            app.changed(editor);
            assert!(editor_text(editor).ends_with(last));
            assert_eq!(app.documents[index].dirty, dirty);
            assert_eq!(app.documents[index].modified(), dirty);
            if !dirty {
                assert!(app.confirm_document(index));
            }
        }
        assert_eq!(fs::read_to_string(&path)?, "\u{feff}한😀\r\nB");
        unsafe { DestroyWindow(window) };
        fs::remove_file(path)
    }

    #[test]
    fn opening_files_uses_the_new_tabs_position_in_its_pane() -> io::Result<()> {
        let _ole = Ole::init()?;
        let class = "MakerOpenInNewTabTest";
        setup(class, window_proc)?;
        chrome::register()?;
        terminal::register()?;
        let window = main_window(class)?;
        let mut app = App::new(window)?;
        let prefix = format!("maker-open-in-tab-{}", std::process::id());
        let first = std::env::temp_dir().join(format!("{prefix}-first.txt"));
        let second = std::env::temp_dir().join(format!("{prefix}-second.txt"));
        fs::write(&first, "first")?;
        fs::write(&second, "second")?;

        app.new_document()?;
        let left = app.active_group();
        app.split_active(Some(dock::Destination::Right));
        let right = app.active_group();
        assert_ne!(left, right);
        let left_tab = app.group_document(left).unwrap();
        let left_editor = app.documents[left_tab].editor;
        app.new_browser()?;
        let slot = app.active.unwrap();
        let placeholder = app.documents[slot].editor;
        app.add_document(None, "After".into(), "", Encoding::default())?;
        let after = app.documents[slot + 1].editor;
        let before_open = app.documents.len();
        app.activate(slot, false);
        assert!(
            app.preview_path(&first.with_extension("missing"), true)
                .is_err()
        );
        assert_eq!(app.documents[slot].editor, placeholder);

        app.open_paths(vec![first.clone(), second.clone()]);
        assert_eq!(app.documents.len(), before_open + 1);
        assert_eq!(app.documents[slot].path.as_ref(), Some(&first));
        assert_eq!(app.documents[slot].group, right);
        assert_eq!(app.documents[slot + 1].editor, after);
        assert_eq!(app.documents[left_tab].editor, left_editor);
        let first_editor = app.documents[slot].editor;
        assert_eq!(
            app.documents[app.active.unwrap()].path.as_ref(),
            Some(&second)
        );

        app.new_browser()?;
        app.open_paths(vec![first.clone()]);
        assert_eq!(app.documents.len(), before_open + 1);
        assert_eq!(app.documents[app.active.unwrap()].editor, first_editor);

        app.new_browser()?;
        let slot = app.active.unwrap();
        app.perform(NEW)?;
        assert_eq!(app.documents.len(), before_open + 2);
        assert_eq!(app.active, Some(slot));
        assert!(app.documents[slot].browser.is_none());
        assert_eq!(app.documents[slot].group, right);

        unsafe { DestroyWindow(window) };
        fs::remove_file(first)?;
        fs::remove_file(second)
    }

    #[test]
    fn clean_file_previews_replace_each_other_and_keep_pinned_tabs() -> io::Result<()> {
        let _ole = Ole::init()?;
        let class = "MakerFilePreviewTest";
        setup(class, window_proc)?;
        chrome::register()?;
        terminal::register()?;
        let window = main_window(class)?;
        let mut app = App::new(window)?;
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let paths = ["one", "two", "three", "four"]
            .map(|name| std::env::temp_dir().join(format!("maker-preview-{nonce}-{name}.txt")));
        for path in &paths {
            fs::write(path, "preview")?;
        }
        let [one, two, three, four] = &paths;
        app.preview_path(one, true)?;
        assert!(app.documents[0].transient);
        assert!(
            app.preview_path(&four.with_extension("missing"), true)
                .is_err()
        );
        assert!(app.find_open_path(one).is_some());
        app.preview_path(two, true)?;
        assert!(app.find_open_path(one).is_none());
        assert_eq!(app.documents.len(), 1);
        app.insert(app.documents[0].editor, "edit ");
        assert!(!app.documents[0].transient);
        app.preview_path(three, true)?;
        app.pin_tab(1);
        app.preview_path(four, true)?;
        assert_eq!(app.documents.len(), 3);
        assert!(app.find_open_path(two).is_some() && app.find_open_path(three).is_some());
        assert!(app.documents[2].transient);
        assert_eq!(chrome::file_icon(Some(Path::new("a.MP3"))), 20);
        assert_ne!(
            chrome::file_icon(Some(Path::new("view.tsx"))),
            chrome::file_icon(Some(Path::new("view.ts")))
        );
        unsafe { DestroyWindow(window) };
        for path in paths {
            fs::remove_file(path)?;
        }
        Ok(())
    }

    #[test]
    fn native_editor_keeps_unicode_selection_and_undo_after_recoloring() -> io::Result<()> {
        let _ole = Ole::init()?;
        setup(WINDOW_CLASS, window_proc)?;
        chrome::register()?;
        terminal::register()?;
        let window = main_window(WINDOW_CLASS)?;
        let mut app = App::new(window)?;
        verify_workbench_navigation(&mut app)?;
        let original = "fn main() {\n    call([\"한글😀\"]);\n}\n";
        app.add_document(
            Some(PathBuf::from("sample.rs")),
            "sample.rs".into(),
            original,
            Encoding::default(),
        )?;
        let editor = app.editor().expect("opened tab");
        assert_eq!(editor_text(editor), original);
        assert!(
            app.documents[0].highlighting.is_some(),
            "native syntax formatting initialized"
        );
        let bracket_color = |needle: &str| {
            let at = original.find(needle).expect("test bracket");
            let start = text::wide_offset(original, at);
            select(editor, start, start + 1);
            selection_foreground(editor)
        };
        for dark in [true, false] {
            app.settings.theme = Theme::from_dark(dark);
            app.apply_preferences();
            assert_eq!(
                bracket_color("([\""),
                PAINT.get().unwrap().highlight(Color::Bracket(1))
            );
            assert_eq!(
                bracket_color("[\""),
                PAINT.get().unwrap().highlight(Color::Bracket(2))
            );
            assert_eq!(
                bracket_color("]);"),
                PAINT.get().unwrap().highlight(Color::Bracket(2))
            );
            assert_eq!(
                bracket_color("\"한"),
                PAINT.get().unwrap().highlight(Color::String)
            );
        }

        let offset = original.find("한글😀").expect("test word");
        let start = text::wide_offset(original, offset);
        let end = start + "한글😀".encode_utf16().count() as i32;
        select(editor, start, end);
        app.insert(editor, "다른😀");
        let edited = original.replace("한글😀", "다른😀");
        assert_eq!(editor_text(editor), edited);
        let caret = selection(editor);
        app.repaint_editor();
        assert_eq!(selection(editor), caret);
        assert!(app.documents[0].dirty);

        send(editor, EM_UNDO, 0, 0);
        assert_eq!(editor_text(editor), original);
        send(editor, EM_REDO, 0, 0);
        assert_eq!(editor_text(editor), edited);

        app.settings.wrap = true;
        app.apply_preferences();
        let second_line = edited.find('\n').unwrap() + 1;
        let content = edited[second_line..].find('\n').unwrap();
        let end = text::wide_offset(&edited, second_line + content);
        select(editor, end, end);
        assert_eq!(
            caret_position(editor, true),
            (
                1,
                edited[second_line..second_line + content].chars().count() + 1
            )
        );
        let end = text::wide_offset(&edited, second_line);
        select(editor, end, end);
        assert_eq!(caret_position(editor, true), (1, 1));

        app.settings.wrap = false;
        app.apply_preferences();
        select(editor, 0, -1);
        app.insert(editor, &edited);
        app.repaint_editor();
        select(editor, 0, 2);
        assert_eq!(
            selection_foreground(editor),
            PAINT.get().unwrap().highlight(Color::Keyword)
        );

        let symbol = text::wide_offset(&edited, edited.find("fn ").unwrap() + 1);
        select(editor, symbol, symbol + 1);
        app.insert(editor, "");
        app.repaint_editor();
        select(editor, symbol - 1, symbol);
        assert_eq!(
            selection_foreground(editor),
            PAINT.get().unwrap().foreground,
            "deleting part of a keyword restores its ordinary color",
        );

        let large = "fn sample() { let text = \"한글😀\"; }\n".repeat(9_000);
        app.add_document(
            Some(PathBuf::from("large.rs")),
            "large.rs".into(),
            &large,
            Encoding::default(),
        )?;
        let editor = app.editor().expect("large tab");
        let first_line_end = text::wide_offset(&large, large.find('\n').unwrap() + 1);
        assert_eq!(
            editor_range(editor, 0, first_line_end * 2),
            large.lines().take(2).collect::<Vec<_>>().join("\n") + "\n"
        );
        send(editor, EM_LINESCROLL, 0, 7_000);
        let line = send(editor, 0x00ce, 0, 0);
        assert!(line >= 6_000, "large viewport moved to line {line}");
        app.repaint_viewport();
        assert_eq!(send(editor, EM_GETFIRSTVISIBLELINE, 0, 0), line);
        let start = send(editor, 0x00bb, line as usize, 0) as i32;
        let range = app.documents[app.active.unwrap()]
            .colored_view
            .expect("highlighted viewport");
        assert!(range.start > 0 && range.start <= start && start + 2 <= range.end);
        select(editor, start, start + 2);
        assert_eq!(
            selection_foreground(editor),
            PAINT.get().unwrap().highlight(Color::Keyword)
        );
        send(editor, EM_LINESCROLL, 0, 1);
        app.repaint_viewport();
        assert_eq!(app.documents[app.active.unwrap()].colored_view, Some(range));

        let diff = "diff --git a/sample b/sample\n--- a/sample\n+++ b/sample\n@@ -1,2 +1,2 @@\n--- old\n+++ 새 😀\n context\n";
        app.add_document(None, "Git diff".into(), diff, Encoding::default())?;
        let index = app.active.unwrap();
        let editor = app.documents[index].editor;
        app.documents[index].language = Language::Diff;
        send(editor, EM_SETREADONLY, 1, 0);
        for theme in [Theme::Dark, Theme::Light, Theme::VscDark, Theme::VscLight] {
            app.settings.theme = theme;
            app.apply_preferences();
            let paint = PAINT.get().unwrap();
            for (prefix, foreground, background) in [
                ("--- a/", paint.highlight(Color::Markup), paint.editor_rgb),
                (
                    "--- old",
                    paint.highlight(Color::DiffRemoved),
                    paint.diff_backgrounds[1],
                ),
                (
                    "+++ 새",
                    paint.highlight(Color::DiffAdded),
                    paint.diff_backgrounds[0],
                ),
                (" context", paint.foreground, paint.editor_rgb),
            ] {
                let start = text::wide_offset(diff, diff.find(prefix).unwrap());
                select(editor, start, start + prefix.encode_utf16().count() as i32);
                assert_eq!(
                    selection_colors(editor),
                    (foreground, background),
                    "{prefix}"
                );
            }
        }
        assert_eq!(editor_text(editor), diff);
        web_preview_keeps_tabs_and_terminal(&mut app)?;
        app.verify_editable_data_views()?;
        markdown_preview_keeps_unsaved_source(&mut app)?;
        image_tabs_keep_source_and_files(&mut app)?;
        app.verify_audio_editing()?;
        app.verify_sound_project()?;
        app.verify_preferences_controls()?;
        app.verify_audio_drag()?;
        app.verify_media_picker()?;
        tab_and_drop_motion_preserve_layout(&mut app)?;
        app.verify_editor_tab_drag()?;
        app.verify_terminal_file_links()?;
        python_run_prints_output(&mut app)?;
        editor_split_keeps_all_tabs(&mut app);

        unsafe {
            DestroyWindow(window);
        }
        let restored_window = main_window(WINDOW_CLASS)?;
        let mut restored = App::new(restored_window)?;
        let svg = std::env::temp_dir().join(format!("maker-restored-{}.svg", std::process::id()));
        fs::write(
            &svg,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24"/>"#,
        )?;
        restored.restore_split_test_session(svg.clone())?;
        assert_eq!(restored.editor_groups(), [0, 2, 1, 3]);
        assert_eq!(restored.active_group(), 2);
        assert_eq!(restored.documents.len(), 8);
        assert_eq!(
            restored.documents[restored.active.unwrap()].data_mode(),
            data_view::ViewMode::Image
        );
        assert_eq!(
            restored
                .documents
                .iter()
                .filter(|doc| doc.is_terminal())
                .count(),
            4
        );
        assert!(
            restored.documents[4..]
                .iter()
                .all(|doc| doc.group == 2 && !is_shown(doc.editor))
        );
        fs::remove_file(svg)?;
        unsafe {
            DestroyWindow(restored_window);
        }
        PAINT.with(|paint| {
            if let Some(old) = paint.take() {
                old.release();
            }
        });
        Ok(())
    }

    fn verify_workbench_navigation(app: &mut App) -> io::Result<()> {
        let settings = app.toolbar.last().unwrap().0;
        let header_size = |app: &App, width| {
            let search = relative_rect(app.open_anything, app.window);
            let settings = relative_rect(settings, app.window);
            let menu = relative_rect(app.toolbar[app.toolbar.len() - 2].0, app.window);
            assert!(
                settings.left > menu.right && search.left > settings.right && search.right <= width
            );
            search.width()
        };
        let regular = bounds(app.window).width();
        let original_settings_left = app.px(8)
            + app.toolbar[..app.toolbar.len() - 1]
                .iter()
                .map(|&(_, size)| app.px(size + 2))
                .sum::<i32>();
        assert_eq!(
            relative_rect(settings, app.window).left,
            original_settings_left
        );
        let wide = header_size(app, regular);
        let compact = app.px(420);
        app.layout_workbench_header(compact);
        assert!(is_shown(app.open_anything));
        assert!(header_size(app, compact) < wide);
        app.layout();
        let [folder, open, new, terminal] = app.welcome_actions;
        let row = |window| relative_rect(window, app.window).top;
        assert!(row(folder) < row(open) && row(open) < row(new) && row(new) < row(terminal));
        app.perform(WELCOME_NEW)?;
        assert!(app.editor().is_some());
        assert!(is_shown(app.open_workspace));
        assert!(caption(app.location).contains("UTF-8"));
        app.perform(OPEN_ANYTHING)?;
        assert!(app.documents[app.active.unwrap()].browser.is_some());
        app.remove_document(1, false);
        app.remove_document(0, false);
        Ok(())
    }

    fn image_tabs_keep_source_and_files(app: &mut App) -> io::Result<()> {
        let wait_for_image = |app: &mut App, index: usize, size: &str| {
            let surface = app.documents[index].image.as_ref().unwrap().surface;
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
            while !caption(app.location).starts_with(size) {
                assert!(
                    std::time::Instant::now() < deadline,
                    "image preview did not load"
                );
                app.complete_image(surface);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert!(is_shown(surface));
            assert!(
                relative_rect(surface, app.window) == app.pane_content(app.documents[index].group)
            );
            surface
        };

        let png = std::env::temp_dir().join(format!("maker-image-{}-한글.PNG", std::process::id()));
        image::RgbaImage::from_pixel(640, 400, image::Rgba([30, 90, 210, 125]))
            .save(&png)
            .map_err(io::Error::other)?;
        let original = fs::read(&png)?;
        app.open_path(&png)?;
        let raster = app.active.unwrap();
        let surface = wait_for_image(app, raster, "640 × 400");
        assert!(app.editor().is_none());
        let cached_side =
            |app: &App, index: usize| app.documents[index].image.as_ref().unwrap().cached_side();
        assert_eq!(cached_side(app, raster), Some(640));
        assert!(app.save_document(raster, false)?);
        assert_eq!(fs::read(&png)?, original);
        assert!(app.keyboard_image(surface, 0x45, false, false, false));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while app.documents[raster]
            .image
            .as_ref()
            .unwrap()
            .raster
            .is_none()
        {
            assert!(
                std::time::Instant::now() < deadline,
                "raster editing pixels did not load"
            );
            app.complete_image(surface);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let area = bounds(surface);
        let from = Point {
            x: area.width() / 2,
            y: area.height() * 2 / 3,
        };
        let to = Point {
            x: from.x + 20,
            y: from.y + 10,
        };
        assert!(app.image_down(surface, from, Default::default())?);
        app.image_move(surface, to, Default::default());
        app.image_up(surface)?;
        assert!(app.documents[raster].modified());
        assert!(app.keyboard_image(surface, 0x5a, true, false, false));
        assert!(!app.documents[raster].modified());
        assert!(app.keyboard_image(surface, 0x59, true, false, false));
        assert!(app.documents[raster].modified());
        assert!(app.save_document(raster, false)?);
        assert!(!app.documents[raster].modified());
        assert_ne!(fs::read(&png)?, original);
        assert!(app.keyboard_image(surface, 0x4d, false, false, false));
        let start = Point {
            x: from.x - 12,
            y: from.y - 12,
        };
        let end = Point {
            x: to.x + 15,
            y: to.y + 15,
        };
        assert!(app.image_down(surface, start, Default::default())?);
        app.image_move(surface, end, Default::default());
        app.image_up(surface)?;
        assert!(!app.documents[raster].modified());
        assert!(app.image_down(surface, from, Default::default())?);
        app.image_move(
            surface,
            Point {
                x: from.x + 27,
                y: from.y - 15,
            },
            Default::default(),
        );
        app.image_up(surface)?;
        assert!(app.documents[raster].modified());
        assert!(app.keyboard_image(surface, 0x5a, true, false, false));
        assert!(!app.documents[raster].modified());

        assert!(app.image_down(surface, start, Default::default())?);
        app.image_move(surface, end, Default::default());
        app.image_up(surface)?;
        app.verify_selection_resize(surface)?;

        let attachment = image::RgbaImage::from_pixel(8, 4, image::Rgba([200, 40, 80, 160]));
        app.begin_image_insert(raster, attachment.clone())?;
        assert!(!app.image_down(surface, from, Default::default())?);
        app.image_up(surface)?;
        assert!(!app.documents[raster].modified());
        assert!(app.cancel_image_insert(surface));
        assert!(!app.cancel_image_insert(surface));
        assert!(!app.documents[raster].modified());

        app.begin_image_insert(raster, attachment.clone())?;
        assert!(!app.image_down(surface, from, Default::default())?);
        assert!(!app.documents[raster].modified());
        assert!(!app.image_down(surface, to, Default::default())?);
        assert!(app.documents[raster].modified());
        assert!(app.keyboard_image(surface, 0x5a, true, false, false));
        assert!(!app.documents[raster].modified());

        let image_text = || ui::ImageText {
            value: "Maker & 한글".to_owned(),
            family: "Arial".to_owned(),
            size: 20,
            weight: 700,
        };
        app.begin_image_text(raster, image_text())?;
        assert!(app.keyboard_image(surface, 0x1b, false, false, false));
        assert!(!app.documents[raster].modified());
        app.begin_image_text(raster, image_text())?;
        assert!(!app.image_down(surface, to, Default::default())?);
        assert!(app.documents[raster].modified());
        assert!(app.keyboard_image(surface, 0x5a, true, false, false));
        assert!(!app.documents[raster].modified());

        let source = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 40"><rect width="64" height="40"/></svg>"#;
        let svg = png.with_extension("SVG");
        fs::write(&svg, source)?;
        app.open_path(&svg)?;
        assert!(!is_shown(surface));
        assert_eq!(cached_side(app, raster), None);
        let index = app.active.unwrap();
        let group = app.active_group();
        let buttons = app.editor_panes[group].data_buttons;
        let mode_id =
            |mode: data_view::ViewMode| unsafe { GetDlgCtrlID(buttons[mode as usize]) } as usize;
        let preview_id = mode_id(data_view::ViewMode::Image);
        assert!(app.data_mode_selected(preview_id));
        assert!(is_shown(buttons[data_view::ViewMode::Image as usize]));
        assert!(app.editor().is_none());
        let initial_svg = wait_for_image(app, index, "64 × 40");
        assert!(app.keyboard_image(initial_svg, 0x45, false, false, false));
        app.verify_image_shape_menu(initial_svg)?;
        let area = bounds(initial_svg);
        let start = Point {
            x: area.width() / 2,
            y: area.height() / 2 + 30,
        };
        assert!(app.image_down(initial_svg, start, Default::default())?);
        app.image_move(
            initial_svg,
            Point {
                x: start.x + 15,
                y: start.y,
            },
            Default::default(),
        );
        app.image_up(initial_svg)?;
        let svg_editor = app.documents[index].editor;
        assert!(editor_text(svg_editor).contains("<path d="));
        assert!(app.documents[index].modified());
        let drawn = editor_text(svg_editor);
        assert!(app.keyboard_image(initial_svg, 0x4d, false, false, false));
        assert!(app.image_down(initial_svg, start, Default::default())?);
        app.image_up(initial_svg)?;
        assert!(app.keyboard_image(initial_svg, 0x22, false, false, false));
        let behind = editor_text(svg_editor);
        assert!(behind.find("<path").unwrap() < behind.find("<rect").unwrap());
        assert!(app.keyboard_image(initial_svg, 0x21, false, false, false));
        assert_eq!(editor_text(svg_editor), drawn);
        assert!(app.keyboard_image(initial_svg, 0x5a, true, false, false));
        assert!(app.keyboard_image(initial_svg, 0x5a, true, false, false));
        assert!(app.keyboard_image(initial_svg, 0x5a, true, false, false));
        assert_eq!(editor_text(svg_editor), source);
        assert!(app.keyboard_image(initial_svg, 0x4d, false, false, false));
        assert!(app.image_down(initial_svg, start, Default::default())?);
        app.image_up(initial_svg)?;
        assert_eq!(editor_text(svg_editor), source);
        assert!(app.keyboard_image(initial_svg, 0x27, false, false, false));
        assert!(editor_text(svg_editor).contains("translate(1.000000 0.000000)"));
        assert!(app.keyboard_image(initial_svg, 0x2e, false, false, false));
        assert!(!editor_text(svg_editor).contains("<rect"));
        assert!(app.keyboard_image(initial_svg, 0x5a, true, false, false));
        assert!(app.keyboard_image(initial_svg, 0x5a, true, false, false));
        assert_eq!(editor_text(svg_editor), source);
        assert!(app.image_down(initial_svg, start, Default::default())?);
        app.image_move(
            initial_svg,
            Point {
                x: start.x + 22,
                y: start.y - 25,
            },
            Default::default(),
        );
        app.image_up(initial_svg)?;
        assert!(editor_text(svg_editor).contains("transform="));
        assert!(app.keyboard_image(initial_svg, 0x5a, true, false, false));
        assert_eq!(editor_text(svg_editor), source);
        assert!(app.image_down(initial_svg, start, Default::default())?);
        app.image_up(initial_svg)?;
        app.verify_selection_resize(initial_svg)?;

        app.begin_image_insert(index, attachment)?;
        assert!(!app.image_down(initial_svg, start, Default::default())?);
        assert_eq!(editor_text(svg_editor), source);
        assert!(!app.image_down(
            initial_svg,
            Point {
                x: start.x + 15,
                y: start.y + 15,
            },
            Default::default(),
        )?);
        assert!(editor_text(svg_editor).contains("<image "));
        assert!(app.keyboard_image(initial_svg, 0x5a, true, false, false));
        assert_eq!(editor_text(svg_editor), source);

        assert!(app.keyboard_image(initial_svg, 0x56, false, false, false));
        let points = [
            start,
            Point {
                x: start.x + 15,
                y: start.y - 10,
            },
            Point {
                x: start.x + 30,
                y: start.y + 5,
            },
        ];
        for point in points {
            assert!(!app.image_down(initial_svg, point, Default::default())?);
            app.image_up(initial_svg)?;
        }
        assert_eq!(editor_text(svg_editor), source);
        assert!(app.keyboard_image(initial_svg, 0x08, false, false, false));
        assert!(!app.image_down(initial_svg, points[2], Default::default())?);
        assert!(app.keyboard_image(initial_svg, 0x0d, false, false, false));
        let drawn = editor_text(svg_editor);
        assert_eq!(drawn.matches(" C").count(), 2);
        assert!(app.keyboard_image(initial_svg, 0x5a, true, false, false));
        assert_eq!(editor_text(svg_editor), source);
        assert!(!app.image_down(initial_svg, start, Default::default())?);
        assert!(app.keyboard_image(initial_svg, 0x1b, false, false, false));
        assert_eq!(editor_text(svg_editor), source);
        app.begin_image_text(index, image_text())?;
        assert_eq!(editor_text(svg_editor), source);
        assert!(!app.image_down(initial_svg, start, Default::default())?);
        assert!(editor_text(svg_editor).contains("font-weight=\"700\""));
        assert!(editor_text(svg_editor).contains("Maker &amp; 한글"));
        assert!(app.keyboard_image(initial_svg, 0x5a, true, false, false));
        assert_eq!(editor_text(svg_editor), source);
        assert!(app.save_document(index, false)?);

        app.change_data_mode(mode_id(data_view::ViewMode::Raw))?;
        let editor = app.editor().expect("SVG source is editable");
        let draft = source.replace("64", "32");
        select(editor, 0, -1);
        app.insert(editor, &draft);
        app.change_data_mode(preview_id)?;
        let vector_surface = wait_for_image(app, index, "32 × 40");
        assert!(!is_shown(editor));
        assert!(app.data_mode_selected(preview_id));
        assert!(cached_side(app, index).is_some_and(|side| side <= 320));

        app.activate(raster, false);
        wait_for_image(app, raster, "640 × 400");
        assert_eq!(cached_side(app, raster), Some(640));
        assert_eq!(cached_side(app, index), None);
        app.activate(index, false);
        assert_eq!(wait_for_image(app, index, "32 × 40"), vector_surface);
        assert_eq!(cached_side(app, raster), None);

        app.change_document_data_mode(index, data_view::ViewMode::Raw)?;
        assert_eq!(app.editor(), Some(editor));
        assert_eq!(editor_text(editor), draft);
        assert!(app.documents[index].dirty);
        assert!(!is_shown(vector_surface));
        app.open_path(&svg)?;
        assert_eq!(app.editor(), Some(editor));
        app.change_data_mode(preview_id)?;
        app.open_path_with_svg_preview(&svg, false, None)?;
        assert_eq!(app.editor(), Some(editor));

        app.activate(raster, false);
        assert!(is_shown(surface));
        app.close_document(raster);
        app.remove_document(index - 1, false);
        fs::remove_file(svg)?;
        fs::remove_file(png)
    }

    fn markdown_preview_keeps_unsaved_source(app: &mut App) -> io::Result<()> {
        use data_view::ViewMode;
        let path =
            std::env::temp_dir().join(format!("maker-markdown-{}.markdown", std::process::id()));
        let original = "# 원문 😀\n\n- **굵게**\n- `code { x }`\n";
        fs::write(&path, original)?;
        app.open_path(&path)?;
        let index = app.active.unwrap();
        let editor = app.editor().expect("Markdown opens in source mode");
        let buttons = app.editor_panes[app.active_group()].data_buttons;
        let command = |mode: ViewMode| unsafe { GetDlgCtrlID(buttons[mode as usize]) as usize };
        assert!(app.data_mode_selected(command(ViewMode::Raw)));
        assert!(is_shown(buttons[ViewMode::Markdown as usize]));
        assert!(!is_shown(buttons[ViewMode::Pretty as usize]));
        assert!(!is_shown(buttons[ViewMode::Tree as usize]));

        let draft = original.replace("원문", "미저장");
        select(editor, 0, -1);
        app.insert(editor, &draft);
        select(editor, 2, 5);
        let caret = selection(editor);
        app.change_data_mode(command(ViewMode::Markdown))?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let preview = loop {
            app.complete_data_view(editor);
            if let Some(preview) = app.documents[index]
                .data_view
                .as_ref()
                .and_then(data_view::View::pretty_editor)
            {
                break preview;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "Markdown preview did not load: {}",
                caption(app.status)
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert!(is_shown(preview));
        assert!(!is_shown(editor));
        let rendered = editor_text(preview);
        assert!(rendered.contains("미저장 😀"), "{rendered:?}");
        assert!(rendered.contains("굵게"));
        assert!(rendered.contains("code { x }"));
        assert!(!rendered.contains("**"));
        select(preview, 0, 3);
        assert_eq!(selection_foreground(preview), PAINT.get().unwrap().accent);
        app.change_data_mode(command(ViewMode::Raw))?;
        assert_eq!(app.editor(), Some(editor));
        assert_eq!(selection(editor), caret);
        assert_eq!(editor_text(editor), draft);
        assert!(app.documents[index].dirty);
        assert_eq!(fs::read_to_string(&path)?, original);
        app.remove_document(index, false);
        fs::remove_file(path)
    }

    fn web_preview_keeps_tabs_and_terminal(app: &mut App) -> io::Result<()> {
        app.simulate_http_response("<!doctype html><html><body><p>Preview</p></body></html>")?;
        let index = app.active.unwrap();
        assert!(app.documents[index].response);
        app.terminal_command(terminal::NEW)?;
        let terminal_index = app.active.unwrap();
        let terminal_header = app.chrome.tab_handle(app.active_group());
        let terminal_body = app.documents[terminal_index].editor;
        app.activate(index, false);
        let tabs = app.chrome.tab_handle(app.documents[index].group);
        let chrome = [tabs, terminal_header, terminal_body];
        let original = chrome.map(|window| relative_rect(window, app.window));
        let assert_chrome = |app: &App| {
            assert!(chrome.into_iter().all(is_shown));
            assert!(
                original
                    .iter()
                    .all(|rect| rect.width() > 0 && rect.height() > 0)
            );
            assert!(chrome.map(|window| relative_rect(window, app.window)) == original);
        };

        app.change_document_data_mode(index, data_view::ViewMode::Pretty)?;
        assert_chrome(app);
        let editor = app.documents[index].editor;
        let mut pretty = None;
        for _ in 0..100 {
            app.complete_data_view(editor);
            pretty = app.documents[index]
                .data_view
                .as_ref()
                .and_then(data_view::View::pretty_editor);
            if pretty.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let pretty = pretty.expect("Pretty Print finished loading the response");
        assert!(is_shown(pretty));
        assert!(editor_text(pretty).contains("<p>Preview</p>"));
        assert_chrome(app);

        for header in [original[0], original[1]] {
            app.receive_tab_preview(
                dock::TabKind::File as usize,
                Point {
                    x: header.left,
                    y: header.top,
                },
            );
            let guide = relative_rect(app.dock.guide, app.window);
            assert!(is_shown(app.dock.guide));
            assert!(header.has(Point {
                x: guide.left,
                y: guide.top
            }));
            assert!(header.has(Point {
                x: guide.right - 1,
                y: guide.bottom - 1
            }));
        }
        app.receive_tab_preview(0, Point::default());
        assert!(!is_shown(app.dock.guide));
        assert_chrome(app);
        app.close_document(terminal_index);
        Ok(())
    }

    fn tab_and_drop_motion_preserve_layout(app: &mut App) -> io::Result<()> {
        motion::set_enabled(app.window, true);
        let count = app.documents.len();
        app.new_document()?;
        let strip = app.chrome.tab_handle(app.active_group());
        let key = motion::Key::item(strip, count, motion::Effect::TabOpen);
        assert!(motion::active(key));
        let cell = app.tab_cell(count).expect("new tab is already laid out");
        app.close_document(count);
        assert_eq!(app.documents.len(), count);
        assert!(!motion::active(key));
        assert!(motion::closing_tab(strip).is_some_and(|(closing, _)| closing == cell));

        let group = app.active_group();
        let key = motion::Key::control(app.dock.guide, motion::Effect::DropGuide);
        app.show_tab_dock(dock::Destination::Left, Some(group), None);
        let left = relative_rect(app.dock.guide, app.window);
        assert!(is_shown(app.dock.guide));
        assert!(motion::active(key));
        app.show_tab_dock(dock::Destination::Right, Some(group), None);
        let right = relative_rect(app.dock.guide, app.window);
        assert!(motion::active(key));
        assert!(left.right < right.left);

        motion::set_enabled(app.window, false);
        app.finish_chrome_motion();
        assert!(!motion::active(key));
        assert!(motion::closing_tab(strip).is_none());
        assert!(is_shown(app.dock.guide));
        assert!(relative_rect(app.dock.guide, app.window) == right);
        app.clear_dock();
        assert!(!is_shown(app.dock.guide));
        motion::refresh(app.window);
        Ok(())
    }

    fn editor_split_keeps_all_tabs(app: &mut App) {
        app.sidebar = false;
        app.layout();
        for _ in 0..3 {
            app.split_active(None);
        }
        assert_eq!(app.editor_groups().len(), 4);
        let largest = app
            .dock
            .editor_layout
            .panes
            .iter()
            .max_by_key(|(_, pane)| pane.width() * pane.height())
            .unwrap()
            .0;
        app.activate(app.group_document(largest).unwrap(), false);
        app.split_active(None);
        let ids = app.editor_groups();
        assert_eq!(ids.len(), 5);
        let rectangles: Vec<_> = ids.iter().map(|&id| app.pane_rect(id).unwrap()).collect();
        assert_disjoint(&rectangles);
        for id in ids {
            let doc = app.group_document(id).unwrap();
            app.activate(doc, false);
            assert_eq!(app.active_group(), id);
            assert!(is_shown(app.chrome.tab_handle(id)));
        }
        let tabs = app.documents.len();
        let editor = app.documents[app.active.unwrap()].editor;
        app.close_editor_pane();
        assert_eq!(app.editor_groups().len(), 4);
        assert_eq!(app.documents.len(), tabs);
        assert_eq!(app.documents[app.active.unwrap()].editor, editor);
    }

    fn assert_disjoint(rectangles: &[Rect]) {
        for (index, &rect) in rectangles.iter().enumerate() {
            assert!(rect.width() > 0 && rect.height() > 0);
            for &other in &rectangles[..index] {
                assert!(
                    rect.right <= other.left
                        || other.right <= rect.left
                        || rect.bottom <= other.top
                        || other.bottom <= rect.top
                );
            }
        }
    }

    fn python_run_prints_output(app: &mut App) -> io::Result<()> {
        let path = std::env::temp_dir().join(format!(
            "maker-run-{} ‘name’ & file's.py",
            std::process::id()
        ));
        if !app.build_tools.buttons(Some(&path)).can_run() {
            return Ok(());
        }
        fs::write(&path, "print('MAKER_PYTHON_OUTPUT')\n")?;
        app.open_path(&path)?;
        app.run_build_action(build::FIRST + 1)?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(7);
        while !app.task_output_contains("MAKER_PYTHON_OUTPUT") {
            assert!(
                std::time::Instant::now() < deadline,
                "Python task did not print output"
            );
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert_eq!(
            app.documents.iter().filter(|doc| doc.is_terminal()).count(),
            1
        );
        app.close_tab();
        fs::remove_file(path)
    }
}
