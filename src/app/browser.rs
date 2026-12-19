use super::*;
use std::{
    io::Read,
    os::windows::process::CommandExt,
    process::{Command, Stdio},
};

pub(super) const NEW_TAB: usize = 376;
pub(super) const QUERY_ID: usize = 377;
pub(super) const RESULTS: usize = 378;
pub(super) const SELECT: u32 = 0x8020;
pub(super) const HTTP_READY: u32 = 0x8021;
pub(super) const SEARCH_READY: u32 = 0x8022;
pub(super) const TIMER: usize = 11;
struct Response {
    body: String,
    status: u16,
    language: Language,
    url: String,
}

pub(super) const FIELD_FRAME: usize = 388;
pub(super) const HERO: usize = 389;
pub(super) const WORK_FOLDER: usize = 390;
pub(super) const OPEN_FILE: usize = 391;
pub(super) const RECENT_FILE: usize = 392;
pub(super) const OPEN_TERMINAL: usize = 396;

const MAX_ENTRIES: usize = 3000;
const MAX_RESPONSE: u64 = 4 * 1024 * 1024;

struct FileRow {
    path: PathBuf,
    depth: usize,
    directory: bool,
    open: bool,
}

enum Row {
    File(FileRow),
    Command(SearchCommand),
}

impl Row {
    fn file(&self) -> Option<&FileRow> {
        match self {
            Self::File(file) => Some(file),
            Self::Command(_) => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SearchCommand {
    Codex,
    Terminal(terminal::Shell),
}

impl SearchCommand {
    const ALL: [Self; 4] = [
        Self::Codex,
        Self::Terminal(terminal::Shell::PowerShell),
        Self::Terminal(terminal::Shell::CommandPrompt),
        Self::Terminal(terminal::Shell::GitBash),
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Terminal(shell) => shell.label(),
        }
    }

    fn aliases(self) -> &'static [&'static str] {
        match self {
            Self::Codex => &["codex"],
            Self::Terminal(terminal::Shell::PowerShell) => {
                &["powershell", "powershell.exe", "pwsh", "terminal", "터미널"]
            }
            Self::Terminal(terminal::Shell::CommandPrompt) => {
                &["cmd", "cmd.exe", "command prompt", "terminal", "터미널"]
            }
            Self::Terminal(terminal::Shell::GitBash) => &[
                "git bash",
                "gitbash",
                "bash",
                "bash.exe",
                "terminal",
                "터미널",
            ],
        }
    }
}

fn command_matches(query: &str) -> impl Iterator<Item = SearchCommand> {
    let query = query.to_lowercase();
    SearchCommand::ALL.into_iter().filter(move |command| {
        !query.is_empty()
            && command
                .aliases()
                .iter()
                .any(|alias| alias.starts_with(&query))
    })
}

pub(super) struct Browser {
    pub query: Handle,
    frame: Handle,
    hero: Handle,
    actions: [Handle; 4],
    input_height: Cell<i32>,
    pub list: Handle,
    base: PathBuf,
    folder: bool,
    expanded: HashSet<PathBuf>,
    rows: Vec<Row>,
    request: Option<(String, mpsc::Receiver<io::Result<Response>>)>,
    search_due: bool,
    search: Option<mpsc::Receiver<Vec<FileRow>>>,
    open_on_match: Option<bool>,
}

impl Browser {
    pub fn new(parent: Handle, base: PathBuf, folder: bool) -> io::Result<Self> {
        let mut controls = Vec::new();
        let mut make = |id, class: &str, label: &str, style| {
            let handle = child(parent, id, class, label, style)?;
            controls.push(handle);
            Ok::<Handle, io::Error>(handle)
        };
        let result = (|| {
            let frame = make(FIELD_FRAME, "STATIC", "", 0x000d)?;
            let hero = if folder {
                0
            } else {
                make(HERO, "STATIC", "", 0x000d)?
            };
            let mut actions = [0; 4];
            if !folder {
                for (index, (id, label)) in [
                    (WORK_FOLDER, crate::i18n::text("ui.workspace")),
                    (OPEN_FILE, crate::i18n::text("ui.open.file")),
                    (RECENT_FILE, crate::i18n::text("ui.recently.closed")),
                    (OPEN_TERMINAL, i18n::text("terminal.open")),
                ]
                .into_iter()
                .enumerate()
                {
                    actions[index] = make(id, "BUTTON", label, 0x000b | WS_TABSTOP)?;
                    chrome::watch_control(actions[index], true);
                }
            }
            let query = make(QUERY_ID, "EDIT", "", WS_TABSTOP | ES_AUTOHSCROLL)?;
            ui::center_input(query, false);
            chrome::watch_control(query, false);
            let list = make(
                RESULTS,
                "LISTBOX",
                "",
                LBS_NOTIFY
                    | LBS_EXTENDEDSEL
                    | LBS_OWNERDRAWFIXED
                    | LBS_HASSTRINGS
                    | LBS_NOINTEGRALHEIGHT
                    | WS_TABSTOP
                    | WS_VSCROLL,
            )?;
            chrome::watch_control(list, false);
            send(query, 0x00c5, 32767, 0);
            Ok::<Self, io::Error>(Self {
                query,
                frame,
                hero,
                actions,
                input_height: Cell::new(20),
                list,
                base,
                folder,
                expanded: HashSet::new(),
                rows: Vec::new(),
                request: None,
                search_due: false,
                search: None,
                open_on_match: None,
            })
        })();
        let mut result = match result {
            Ok(result) => result,
            Err(error) => {
                for control in controls {
                    unsafe {
                        DestroyWindow(control);
                    }
                }
                return Err(error);
            }
        };
        result.apply_font();
        result.reload_tree();
        Ok(result)
    }

    pub fn apply_font(&self) {
        if let Some(palette) = PAINT.get() {
            set_font(self.query, palette.font);
            self.input_height
                .set(cell_size(self.query, palette.font).y + 2);
            for button in self.actions.into_iter().filter(|&button| button != 0) {
                set_font(button, palette.font);
            }
            set_font(self.list, palette.font);
            send(
                self.list,
                LB_SETITEMHEIGHT,
                0,
                (24 * palette.dpi / 96) as isize,
            );
        }
        for (button, key) in self.actions.into_iter().zip([
            "ui.workspace",
            "ui.open.file",
            "ui.recently.closed",
            "terminal.open",
        ]) {
            if button != 0 {
                title(button, i18n::text(key));
            }
        }
        let hint = if self.folder {
            crate::i18n::message(
                "ui.search.in.path.or.url",
                &[(file_name(&self.base)).to_string()],
            )
        } else {
            crate::i18n::text("ui.search.for.a.file.folder.path.or").to_owned()
        };
        edit_hint(self.query, &hint);
    }

    pub fn keyboard_controls(&self) -> impl Iterator<Item = Handle> {
        [self.query, self.list]
            .into_iter()
            .chain(self.actions)
            .filter(|handle| *handle != 0)
    }

    pub fn folder(&self) -> Option<&Path> {
        self.folder.then_some(self.base.as_path())
    }

    pub fn loading(&self) -> bool {
        self.request.is_some()
    }

    pub fn base(&self) -> &Path {
        &self.base
    }

    pub fn layout(&self, area: Option<Rect>, dpi: i32) {
        let px = |size: i32| size * dpi / 96;
        let Some(area) = area.filter(|area| area.width() > px(70) && area.height() >= px(42))
        else {
            for control in [self.query, self.list, self.frame, self.hero]
                .into_iter()
                .chain(self.actions)
            {
                if control != 0 {
                    show(control, false);
                }
            }
            return;
        };
        let width = (area.width() - px(24)).min(px(if self.folder { 1600 } else { 592 }));
        let x = area.left + (area.width() - width) / 2;
        let hero = !self.folder && area.height() >= px(195);
        let y = area.top
            + if self.folder {
                px(8)
            } else if hero {
                (area.height() / 3).clamp(px(83), px(185))
            } else {
                px(12)
            };
        let height = px(if self.folder { 32 } else { 44 });
        let input_height = self.input_height.get().min(height - px(6));
        place(self.frame, x, y, width, height);
        show(self.frame, true);
        let query = Rect::from_size(
            x + px(38),
            y + (height - input_height) / 2,
            width - px(50),
            input_height,
        );
        let visible = unsafe { IsWindowVisible(self.query) } != 0;
        if !visible || relative_rect(self.query, unsafe { GetParent(self.query) }) != query {
            show_overlay(self.query, query);
        }
        if self.hero != 0 {
            show(self.hero, hero);
            if hero {
                place(self.hero, x, y - px(77), width, px(66));
            }
        }
        let empty_query = !self.folder && caption(self.query).is_empty();
        let action_y = y + height + px(13);
        let fits_actions = action_y + px(30) <= area.bottom;
        let actions = hero && width >= px(302) && empty_query && fits_actions;
        let columns = if width >= px(420) || action_y + px(64) > area.bottom {
            4
        } else {
            2
        };
        let button_width = (width / columns).min(px(134));
        let left = x + (width - button_width * columns) / 2;
        for (i, control) in self
            .actions
            .into_iter()
            .filter(|&control| control != 0)
            .enumerate()
        {
            if actions {
                place(
                    control,
                    left + (i as i32 % columns) * button_width + px(4),
                    action_y + (i as i32 / columns) * px(34),
                    button_width - px(8),
                    px(30),
                );
            }
            let compact_terminal = !actions
                && i == self.actions.len() - 1
                && empty_query
                && fits_actions
                && width >= px(102);
            if compact_terminal {
                let button = width.min(px(140));
                place(control, x + (width - button) / 2, action_y, button, px(30));
            }
            show(control, actions || compact_terminal);
        }
        let bottom = (area.bottom - y - height - px(10)).max(0);
        let results_height = if self.folder {
            bottom
        } else {
            bottom.min(self.rows.len().min(9) as i32 * px(24) + 4)
        };
        place(self.list, x, y + height + px(5), width, results_height);
        show(
            self.list,
            results_height > 0 && (self.folder || !self.rows.is_empty()),
        );
    }

    fn reload_tree(&mut self) {
        let mut rows = Vec::new();
        if self.folder {
            self.tree(&self.base, 0, &mut rows);
        }
        self.set_rows(rows.into_iter().map(Row::File).collect(), false);
    }

    fn set_rows(&mut self, rows: Vec<Row>, search: bool) {
        chrome::reset_file_motion(self.list);
        let visible = unsafe { IsWindowVisible(self.list) } != 0;
        if visible {
            painting(self.list, false);
        }
        send(self.list, LB_RESETCONTENT, 0, 0);
        for row in &rows {
            let row = match row {
                Row::File(row) => row,
                Row::Command(command) => {
                    let icon = match command {
                        SearchCommand::Codex => chrome::CODEX_TAB_ICON,
                        SearchCommand::Terminal(_) => 11,
                    };
                    list_entry(self.list, command.label(), icon);
                    continue;
                }
            };
            let icon = if row.directory {
                chrome::folder_icon(&row.path, row.open)
            } else {
                chrome::file_icon(Some(&row.path))
            };
            let label = if search {
                row.path
                    .strip_prefix(&self.base)
                    .ok()
                    .filter(|name| !name.as_os_str().is_empty())
                    .map_or_else(
                        || file_name(&row.path),
                        |name| name.as_os_str().to_string_lossy(),
                    )
            } else {
                file_name(&row.path)
            };
            list_entry(self.list, &label, (row.depth << 8) | icon);
        }
        if search && !rows.is_empty() {
            list_select(self.list, 0);
        }
        self.rows = rows;
        if visible {
            painting(self.list, true);
        }
        repaint(self.list);
    }

    fn tree(&self, folder: &Path, depth: usize, rows: &mut Vec<FileRow>) {
        for (path, directory) in children(folder) {
            if rows.len() >= MAX_ENTRIES {
                break;
            }
            let open = directory && depth < 24 && self.expanded.contains(&path);
            rows.push(FileRow {
                path: path.clone(),
                depth,
                directory,
                open,
            });
            if open {
                self.tree(&path, depth + 1, rows);
            }
        }
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        for control in [self.query, self.list, self.frame, self.hero]
            .into_iter()
            .chain(self.actions)
        {
            if control != 0 {
                unsafe {
                    DestroyWindow(control);
                }
            }
        }
    }
}

fn children(folder: &Path) -> Vec<(PathBuf, bool)> {
    let mut entries: Vec<_> = local_entries(folder)
        .into_iter()
        .flatten()
        .take(MAX_ENTRIES)
        .collect();
    entries.sort_by_cached_key(|(path, dir)| (!dir, file_name(path).to_lowercase()));
    entries
}

pub(super) fn local_entries(folder: &Path) -> io::Result<impl Iterator<Item = (PathBuf, bool)>> {
    Ok(fs::read_dir(folder)?.flatten().filter_map(|entry| {
        let kind = entry.file_type().ok()?;
        let path = entry.path();
        let directory = kind.is_dir() || kind.is_symlink() && path.is_dir();
        (directory || kind.is_file() || kind.is_symlink() && path.is_file())
            .then_some((path, directory))
    }))
}

pub(super) fn is_url(text: &str) -> bool {
    text.get(..7)
        .is_some_and(|start| start.eq_ignore_ascii_case("http://"))
        || text
            .get(..8)
            .is_some_and(|start| start.eq_ignore_ascii_case("https://"))
}

pub(super) fn inferred_https_url(text: &str) -> Option<String> {
    if text.contains('\\') || text.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
        return None;
    }
    let authority = text.split(['/', '?', '#']).next()?;
    let host = if let Some((host, port)) = authority.split_once(':') {
        if port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        port.parse::<u16>().ok()?;
        host
    } else {
        authority
    };
    let host = host.strip_suffix('.').unwrap_or(host);
    if host.parse::<std::net::Ipv4Addr>().is_err() {
        let (_, suffix) = host.rsplit_once('.')?;
        let dns_suffix = suffix.len() >= 2
            && (suffix.bytes().all(|byte| byte.is_ascii_alphabetic())
                || suffix
                    .get(..4)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("xn--")));
        if !dns_suffix
            || host.len() > 253
            || !host.split('.').all(|label| {
                !label.is_empty()
                    && label.len() <= 63
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            })
        {
            return None;
        }
    }
    Some(format!("https://{text}"))
}

pub(super) fn target_path(base: &Path, text: &str) -> io::Result<PathBuf> {
    let path = Path::new(text);
    if path.is_absolute() {
        return Ok(path.to_owned());
    }
    if path.has_root()
        || matches!(
            path.components().next(),
            Some(std::path::Component::Prefix(_))
        )
    {
        return Err(io::Error::other(crate::i18n::text(
            "ui.enter.the.full.path.including.the.drive",
        )));
    }
    Ok(base.join(path))
}

fn search_paths(base: &Path, query: &str) -> Vec<FileRow> {
    let Ok(path) = target_path(base, query) else {
        return Vec::new();
    };
    if let Ok(info) = fs::metadata(&path)
        && (info.is_dir() || info.is_file())
    {
        return vec![FileRow {
            path,
            depth: 0,
            directory: info.is_dir(),
            open: false,
        }];
    }
    let Some(parent) = path.parent() else {
        return Vec::new();
    };
    let Some(name) = path.file_name() else {
        return Vec::new();
    };
    let name = name.to_string_lossy().to_lowercase();
    let recursive = parent == base && !Path::new(query).has_root();
    let mut pending = std::collections::VecDeque::from([parent.to_owned()]);
    let mut matches = Vec::new();
    let mut visited = 0;
    while let Some(directory) = pending.pop_front() {
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > MAX_ENTRIES || matches.len() == 256 {
                return rank_matches(matches, &name);
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            let directory = kind.is_dir() || kind.is_symlink() && path.is_dir();
            if directory && recursive && !kind.is_symlink() && entry.file_name() != ".git" {
                pending.push_back(path.clone());
            }
            if (directory || kind.is_file() || kind.is_symlink() && path.is_file())
                && entry
                    .file_name()
                    .to_string_lossy()
                    .to_lowercase()
                    .contains(&name)
            {
                matches.push(FileRow {
                    path,
                    depth: 0,
                    directory,
                    open: false,
                });
            }
        }
    }
    rank_matches(matches, &name)
}

fn rank_matches(mut matches: Vec<FileRow>, name: &str) -> Vec<FileRow> {
    matches.sort_by_cached_key(|row| {
        let filename = file_name(&row.path).to_lowercase();
        (
            filename != name,
            !filename.starts_with(name),
            row.path.components().count(),
            filename,
            row.path.clone(),
        )
    });
    matches
}

impl App {
    pub(super) fn active_new_tab(&self) -> Option<usize> {
        self.active.filter(|&index| {
            self.documents[index]
                .browser
                .as_ref()
                .is_some_and(|view| view.folder().is_none())
        })
    }

    pub(super) fn new_browser(&mut self) -> io::Result<()> {
        let base = self
            .active
            .and_then(|index| {
                let document = &self.documents[index];
                document
                    .browser
                    .as_ref()
                    .map(|view| view.base().to_owned())
                    .or_else(|| {
                        document
                            .path
                            .as_deref()
                            .and_then(Path::parent)
                            .map(Path::to_owned)
                    })
            })
            .or_else(|| self.root.clone())
            .map_or_else(std::env::current_dir, Ok)?;
        self.add_browser(base, false)
    }

    pub(super) fn add_browser(&mut self, base: PathBuf, folder: bool) -> io::Result<()> {
        let browser = Browser::new(self.window, base, folder)?;
        let label = if folder {
            file_name(browser.base()).into_owned()
        } else {
            crate::i18n::text("ui.new.tab").to_owned()
        };
        self.add_document(None, label, "", Encoding::default())?;
        let index = self.active.expect("new browser document");
        self.documents[index].browser = Some(browser);
        self.layout();
        self.focus_editor();
        self.update_status();
        Ok(())
    }

    pub(super) fn browse_path(&mut self, path: &Path) -> io::Result<()> {
        if path.is_dir() {
            self.add_browser(path.to_owned(), true)
        } else {
            self.open_path(path)
        }
    }

    fn browser_for(&self, window: Handle) -> Option<&Browser> {
        self.documents
            .iter()
            .filter_map(|doc| doc.browser.as_ref())
            .chain(self.secondary_browser.iter())
            .find(|view| view.query == window || view.list == window)
    }

    fn browser_for_mut(&mut self, window: Handle) -> Option<&mut Browser> {
        self.documents
            .iter_mut()
            .filter_map(|doc| doc.browser.as_mut())
            .chain(self.secondary_browser.iter_mut())
            .find(|view| view.query == window || view.list == window)
    }

    pub(super) fn paint_browser(&self, item: &DrawItem, palette: Paint) {
        let Some(view) = self
            .documents
            .iter()
            .filter_map(|doc| doc.browser.as_ref())
            .chain(self.secondary_browser.iter())
            .find(|view| view.frame == item.window || view.hero == item.window)
        else {
            return;
        };
        let sidebar = self
            .secondary_browser
            .as_ref()
            .is_some_and(|view| view.frame == item.window);
        let rect = item.rect;
        fill(
            item.dc,
            rect,
            if sidebar {
                palette.panel
            } else {
                palette.background
            },
        );
        if view.hero == item.window {
            draw_label(
                item.dc,
                Rect {
                    bottom: rect.top + self.px(37),
                    ..rect
                },
                crate::i18n::text("ui.open.a.file.folder.or.url"),
                palette.large_font,
                palette.foreground,
                true,
            );
            let base =
                crate::i18n::message("ui.search.location", &[(view.base.display()).to_string()]);
            draw_label(
                item.dc,
                Rect {
                    top: rect.top + self.px(39),
                    ..rect
                },
                &base,
                palette.font,
                palette.muted,
                true,
            );
        } else {
            let focused = unsafe { GetFocus() } == view.query;
            fill_rounded(
                item.dc,
                rect,
                self.px(7),
                if focused {
                    palette.accent
                } else {
                    palette.border_rgb
                },
            );
            fill_rounded(
                item.dc,
                Rect {
                    left: rect.left + 1,
                    top: rect.top + 1,
                    right: rect.right - 1,
                    bottom: rect.bottom - 1,
                },
                self.px(6),
                palette.control_rgb,
            );
            let cy = rect.height() / 2;
            let icon = Rect::from_size(self.px(12), cy - self.px(7), self.px(12), self.px(12));
            fill_rounded(item.dc, icon, self.px(6), palette.muted);
            fill_rounded(
                item.dc,
                Rect {
                    left: icon.left + 1,
                    top: icon.top + 1,
                    right: icon.right - 1,
                    bottom: icon.bottom - 1,
                },
                self.px(5),
                palette.control_rgb,
            );
            stroke_line(
                item.dc,
                Point {
                    x: icon.right - self.px(2),
                    y: icon.bottom - self.px(2),
                },
                Point {
                    x: icon.right + self.px(4),
                    y: icon.bottom + self.px(4),
                },
                palette.muted,
            );
        }
    }

    pub(super) fn browser_focus_outline(&self, window: Handle) {
        if let Some(view) = self.browser_for(window) {
            repaint(view.frame);
        }
    }

    pub(super) fn browser_results_at(&self, query: Handle, screen: Point) -> Option<Handle> {
        self.browser_for(query)
            .filter(|view| view.query == query && unsafe { IsWindowVisible(view.list) } != 0)
            .filter(|view| {
                relative_rect(view.list, 0).has(screen) || relative_rect(query, 0).has(screen)
            })
            .map(|view| view.list)
    }

    pub(super) fn browser_action(&mut self, id: usize, sender: Handle) -> io::Result<()> {
        let Some(index) = self.documents.iter().position(|doc| {
            doc.browser
                .as_ref()
                .is_some_and(|view| view.actions.contains(&sender))
        }) else {
            return Ok(());
        };
        self.activate(index, false);
        let view = self.documents[index].browser.as_ref().unwrap();
        match id {
            WORK_FOLDER => {
                let query = view.query;
                let path = self
                    .root
                    .as_deref()
                    .unwrap_or_else(|| view.base())
                    .to_owned();
                self.follow_browser_path(query, path, false)
            }
            OPEN_FILE => self.perform(OPEN),
            OPEN_TERMINAL => self.terminal_command(terminal::IN_PANE),
            _ => {
                if self.recently_closed.is_empty() {
                    self.report(crate::i18n::text("ui.there.are.no.recently.closed.files"));
                } else {
                    self.perform(REOPEN)?;
                }
                Ok(())
            }
        }
    }

    pub(super) fn browser_focus(&mut self, window: Handle) {
        if let Some(index) = self.documents.iter().position(|doc| {
            doc.browser
                .as_ref()
                .is_some_and(|view| view.query == window || view.list == window)
        }) && self.active != Some(index)
        {
            self.activate(index, false);
        }
    }

    pub(super) fn browser_list_base(&self, control: Handle) -> Option<&Path> {
        self.browser_for(control)
            .filter(|view| view.list == control && view.folder)
            .map(Browser::base)
    }

    pub(super) fn reload_open_folders(&mut self) {
        for view in self
            .documents
            .iter_mut()
            .filter_map(|doc| doc.browser.as_mut())
            .chain(self.secondary_browser.iter_mut())
        {
            if view.folder && caption(view.query).is_empty() {
                view.reload_tree();
            }
        }
        self.layout_browsers();
        self.sync_scrollbars();
    }

    pub(super) fn rebase_watched_browsers(&mut self, rebase: impl Fn(&Path) -> Option<PathBuf>) {
        for doc in &mut self.documents {
            if let Some(view) = &mut doc.browser
                && let Some(folder) = view.folder().and_then(&rebase)
            {
                view.base = folder.clone();
                doc.label = file_name(&folder).into_owned();
            }
        }
        for view in self
            .documents
            .iter_mut()
            .filter_map(|doc| doc.browser.as_mut())
            .chain(self.secondary_browser.iter_mut())
        {
            if !view.folder {
                continue;
            }
            if let Some(folder) = rebase(&view.base) {
                view.base = folder;
            }
            view.expanded = view
                .expanded
                .drain()
                .map(|path| rebase(&path).unwrap_or(path))
                .collect();
        }
    }

    pub(super) fn refresh_watched_browsers(&mut self, changed: &HashSet<PathBuf>, all: bool) {
        let mut refreshed = false;
        for view in self
            .documents
            .iter_mut()
            .filter_map(|doc| doc.browser.as_mut())
            .chain(self.secondary_browser.iter_mut())
        {
            if !view.folder
                || !(all
                    || changed.iter().any(|path| {
                        path.starts_with(&view.base)
                            && (path == &view.base
                                || path.parent().is_some_and(|parent| {
                                    parent == view.base || view.expanded.contains(parent)
                                }))
                    }))
            {
                continue;
            }
            refreshed = true;
            let query = caption(view.query);
            if query.is_empty() {
                let selected = list_selection(view.list).first().copied().and_then(|row| {
                    view.rows
                        .get(row)
                        .and_then(Row::file)
                        .map(|row| row.path.clone())
                });
                let top = send(view.list, LB_GETTOPINDEX, 0, 0).max(0) as usize;
                view.reload_tree();
                if let Some(path) = selected
                    && let Some(index) = view
                        .rows
                        .iter()
                        .position(|row| row.file().is_some_and(|row| same_path(&row.path, &path)))
                {
                    list_select(view.list, index);
                }
                if !view.rows.is_empty() {
                    send(view.list, LB_SETTOPINDEX, top.min(view.rows.len() - 1), 0);
                }
            } else {
                view.search = None;
                view.search_due = !is_url(query.trim().trim_matches('"'));
                if view.search_due {
                    unsafe { SetTimer(self.window, TIMER, 125, 0) };
                }
            }
        }
        if refreshed {
            self.layout_browsers();
            self.sync_scrollbars();
        }
    }

    pub(super) fn browser_row_path(&self, window: Handle, row: usize) -> Option<PathBuf> {
        self.browser_for(window)?
            .rows
            .get(row)
            .and_then(Row::file)
            .map(|item| item.path.clone())
    }

    pub(super) fn post_browser_click(
        &self,
        window: Handle,
        row: usize,
        point: Point,
        new_tab: bool,
    ) {
        let Some(item) = self.browser_for(window).and_then(|view| view.rows.get(row)) else {
            return;
        };
        let arrow = item
            .file()
            .is_some_and(|item| point.x < self.px(20) + (item.depth as i32) * self.px(14));
        let flags = (row as isize) << 2 | isize::from(arrow) | (isize::from(new_tab) << 1);
        unsafe {
            PostMessageW(self.window, SELECT, window as usize, flags);
        }
    }

    pub(super) fn browse_input(&mut self, window: Handle) {
        let Some(view) = self.browser_for_mut(window) else {
            return;
        };
        let input = caption(view.query);
        let query = input.trim().trim_matches('"');
        view.open_on_match = None;
        view.search = None;
        if view.request.as_ref().is_some_and(|(url, _)| url != query) {
            view.request = None;
        }
        view.search_due = !query.is_empty() && !is_url(query);
        if query.is_empty() {
            view.reload_tree();
        } else if !view.folder {
            let rows: Vec<_> = command_matches(query).map(Row::Command).collect();
            if !view.rows.is_empty() || !rows.is_empty() {
                view.set_rows(rows, true);
            }
        } else if !view.rows.is_empty() {
            view.set_rows(Vec::new(), false);
        }
        if view.search_due {
            unsafe {
                SetTimer(self.window, TIMER, 125, 0);
            }
        }
        self.layout_browsers();
        self.sync_scrollbars();
    }

    pub(super) fn start_browser_searches(&mut self) {
        let window = self.window;
        unsafe {
            KillTimer(window, TIMER);
        }
        let views = self
            .documents
            .iter_mut()
            .filter_map(|doc| doc.browser.as_mut())
            .chain(self.secondary_browser.iter_mut());
        for view in views {
            if !std::mem::take(&mut view.search_due) {
                continue;
            }
            let query = view.query;
            let input = caption(query);
            let base = view.base.clone();
            let (ready, results) = mpsc::channel();
            match thread::Builder::new()
                .name("maker-path-search".into())
                .spawn(move || {
                    let matches = search_paths(&base, input.trim().trim_matches('"'));
                    if ready.send(matches).is_ok() {
                        unsafe {
                            PostMessageW(window, SEARCH_READY, query as usize, 0);
                        }
                    }
                }) {
                Ok(_) => view.search = Some(results),
                Err(_) => view.open_on_match = None,
            }
        }
    }

    pub(super) fn complete_browser_search(&mut self, window: Handle) {
        let Some(view) = self.browser_for_mut(window) else {
            return;
        };
        let Some(rows) = view
            .search
            .as_ref()
            .and_then(|result| result.try_recv().ok())
        else {
            return;
        };
        view.search = None;
        let open = view.open_on_match.take();
        let input = caption(view.query);
        let query = input.trim().trim_matches('"');
        let commands = command_matches(query)
            .filter(|_| !view.folder)
            .map(Row::Command);
        view.set_rows(
            commands.chain(rows.into_iter().map(Row::File)).collect(),
            true,
        );
        self.layout_browsers();
        self.sync_scrollbars();
        if let Some(new_tab) = open
            && let Err(error) = self.submit_browser(window, new_tab)
        {
            self.report(&error.to_string());
        }
    }

    pub(super) fn layout_browsers(&self) {
        for (index, doc) in self.documents.iter().enumerate() {
            if let Some(view) = &doc.browser {
                let visible = self.group_document(doc.group) == Some(index);
                view.layout(visible.then(|| self.pane_content(doc.group)), self.dpi);
            }
        }
        if let Some(view) = &self.secondary_browser {
            let area = self.dock.sidebar;
            view.layout((area.width() > 0).then_some(area), self.dpi);
        }
    }

    pub(super) fn browser_key(&mut self, window: Handle, key: i32, ctrl: bool) -> bool {
        let Some(view) = self.browser_for(window) else {
            return false;
        };
        match key {
            13 => {
                let result = if window == view.query {
                    self.submit_browser(window, ctrl)
                } else if let Some(row) = list_caret(window) {
                    self.browse_row(window, row, ctrl, false)
                } else {
                    Ok(())
                };
                if let Err(error) = result {
                    self.show_error(error);
                }
            }
            0x28 if window == view.query && !view.rows.is_empty() => {
                let list = view.list;
                list_select(list, 0);
                unsafe {
                    SetFocus(list);
                }
            }
            0x25 | 0x27 if window == view.list => {
                if let Some(row) = list_caret(window).filter(|&row| {
                    view.rows
                        .get(row)
                        .and_then(Row::file)
                        .is_some_and(|row| row.directory && row.open == (key == 0x25))
                }) && let Err(error) = self.browse_row(window, row, false, true)
                {
                    self.show_error(error);
                }
            }
            _ => return false,
        }
        true
    }

    fn submit_browser(&mut self, window: Handle, new_tab: bool) -> io::Result<()> {
        let query = caption(window);
        let query = query.trim().trim_matches('"');
        if query.is_empty() {
            return Ok(());
        }
        let url = if is_url(query) {
            query.to_owned()
        } else {
            let view = self.browser_for_mut(window).expect("active browser");
            if !view.folder
                && let Some(command) = SearchCommand::ALL.into_iter().find(|command| {
                    command
                        .aliases()
                        .iter()
                        .any(|alias| alias.eq_ignore_ascii_case(query))
                })
            {
                return self.open_search_command(window, command, new_tab);
            }
            if view.search_due || view.search.is_some() {
                view.open_on_match = Some(new_tab);
                return Ok(());
            }
            let web = inferred_https_url(query);
            let name = Path::new(query).file_name();
            let file = view.rows.iter().position(|row| {
                row.file().is_some_and(|row| {
                    web.is_none()
                        || name
                            .zip(row.path.file_name())
                            .is_some_and(|(input, found)| input.eq_ignore_ascii_case(found))
                })
            });
            let command = || {
                view.rows
                    .iter()
                    .position(|row| matches!(row, Row::Command(_)))
            };
            if let Some(row) = file.or_else(|| if web.is_none() { command() } else { None }) {
                return self.browse_row(window, row, new_tab, false);
            }
            web.ok_or_else(|| io::Error::other("해당 파일이나 폴더를 찾을 수 없습니다."))?
        };
        let owner = if new_tab
            || self
                .secondary_browser
                .as_ref()
                .is_some_and(|view| view.query == window)
        {
            self.new_browser()?;
            self.documents[self.active.unwrap()]
                .browser
                .as_ref()
                .unwrap()
                .query
        } else {
            window
        };
        title(owner, &url);
        self.start_http(owner, url)
    }

    pub(super) fn browse_row(
        &mut self,
        window: Handle,
        row: usize,
        new_tab: bool,
        arrow: bool,
    ) -> io::Result<()> {
        let Some(view) = self.browser_for_mut(window) else {
            return Ok(());
        };
        let item = match view.rows.get(row) {
            Some(Row::File(item)) => item,
            Some(Row::Command(command)) => {
                let command = *command;
                return self.open_search_command(window, command, new_tab);
            }
            None => return Ok(()),
        };
        let path = item.path.clone();
        if arrow && item.directory && view.folder && caption(view.query).is_empty() && !new_tab {
            if !view.expanded.remove(&path) {
                view.expanded.insert(path);
            }
            let top = send(window, LB_GETTOPINDEX, 0, 0).max(0) as usize;
            view.reload_tree();
            list_select(window, row);
            send(window, LB_SETTOPINDEX, top, 0);
            self.sync_scrollbars();
            return Ok(());
        }
        self.follow_browser_path(window, path, new_tab)
    }

    fn open_search_command(
        &mut self,
        window: Handle,
        command: SearchCommand,
        new_tab: bool,
    ) -> io::Result<()> {
        self.browser_focus(window);
        match command {
            SearchCommand::Codex => self.open_codex(!new_tab),
            SearchCommand::Terminal(shell) => {
                let directory = self.browser_for(window).expect("search tab").base.clone();
                self.open_search_terminal(shell, directory, new_tab)
            }
        }
    }

    fn follow_browser_path(
        &mut self,
        window: Handle,
        path: PathBuf,
        new_tab: bool,
    ) -> io::Result<()> {
        if file_actions::executable(&path) {
            self.report(i18n::text("ui.double.click.the.executable.to.run.it"));
            return Ok(());
        }
        if !new_tab {
            if self
                .secondary_browser
                .as_ref()
                .is_some_and(|view| view.query == window || view.list == window)
                && path.is_dir()
            {
                return self.open_secondary_browser(path);
            }
            if let Some(index) = self.documents.iter().position(|doc| {
                doc.browser
                    .as_ref()
                    .is_some_and(|view| view.query == window || view.list == window)
            }) {
                if path.is_dir() {
                    self.documents[index].browser =
                        Some(Browser::new(self.window, path.clone(), true)?);
                    self.documents[index].label = file_name(&path).into_owned();
                    self.activate(index, true);
                    return Ok(());
                }
                return self.open_path_with_svg_preview(&path, true, Some(index));
            }
        }
        self.browse_path(&path)
    }

    pub(super) fn open_secondary_browser(&mut self, folder: PathBuf) -> io::Result<()> {
        self.secondary_browser = Some(Browser::new(self.window, folder, true)?);
        self.sidebar = true;
        self.layout();
        self.queue_session_save();
        Ok(())
    }

    fn start_http(&mut self, query: Handle, url: String) -> io::Result<()> {
        let window = self.window;
        let result = self.browser_for_mut(query).expect("HTTP browser");
        if result.loading() {
            return Ok(());
        }
        let (sender, receiver) = mpsc::channel();
        let request_url = url.clone();
        thread::Builder::new()
            .name("maker-http".into())
            .spawn(move || {
                let _ = sender.send(get(&request_url));
                unsafe {
                    PostMessageW(window, HTTP_READY, query as usize, 0);
                }
            })?;
        result.request = Some((url, receiver));
        self.report("GET 요청 중…");
        Ok(())
    }

    pub(super) fn complete_http(&mut self, query: Handle) {
        let Some(index) = self
            .documents
            .iter()
            .position(|doc| doc.browser.as_ref().is_some_and(|view| view.query == query))
        else {
            return;
        };
        let view = self.documents[index].browser.as_mut().unwrap();
        let Some((_, receiver)) = &view.request else {
            return;
        };
        let Ok(result) = receiver.try_recv() else {
            return;
        };
        let (url, _) = view.request.take().unwrap();
        match result {
            Ok(Response {
                body,
                status,
                language,
                url: effective_url,
            }) => {
                let doc = &mut self.documents[index];
                doc.label = url.chars().take(100).collect();
                doc.browser = None;
                doc.response = true;
                doc.language = language;
                doc.response_url = Some(effective_url);
                set_editor_text(doc.editor, &body);
                send(doc.editor, EM_SETREADONLY, 1, 0);
                send(doc.editor, EM_SETMODIFY, 0, 0);
                self.format(index, true);
                self.layout();
                if self.active == Some(index) {
                    self.focus_editor();
                    self.update_status();
                }
                self.redraw_terminal();
                self.report(&i18n::message("http.status", &[status.to_string()]));
            }
            Err(error) => self.report(&error.to_string()),
        }
    }

    #[cfg(test)]
    pub(super) fn simulate_http_response(&mut self, body: &str) -> io::Result<()> {
        self.new_browser()?;
        let view = self.documents[self.active.unwrap()]
            .browser
            .as_mut()
            .unwrap();
        let query = view.query;
        let (sender, response) = mpsc::channel();
        let url = "https://example.com/".to_owned();
        assert!(
            sender
                .send(Ok(Response {
                    body: body.to_owned(),
                    status: 200,
                    language: Language::Html,
                    url: url.clone(),
                }))
                .is_ok()
        );
        view.request = Some((url, response));
        self.complete_http(query);
        Ok(())
    }
}

fn get(url: &str) -> io::Result<Response> {
    let (bytes, status, media, effective_url) = download(url, "=http,https")?;
    let (body, _) = text::decode(&bytes)
        .map_err(|_| io::Error::other("본문을 UTF-8 텍스트로 읽을 수 없습니다."))?;
    let language = response_language(&media, &body);
    Ok(Response {
        body,
        status,
        language,
        url: if is_url(&effective_url) {
            effective_url
        } else {
            url.to_owned()
        },
    })
}

pub(super) fn markdown_image(url: &str) -> Option<Vec<u8>> {
    let (bytes, status, _, _) = download(url, "=https").ok()?;
    (200..300).contains(&status).then_some(bytes)
}

fn download(url: &str, protocols: &str) -> io::Result<(Vec<u8>, u16, String, String)> {
    let curl = system_program("curl.exe")?;
    let mut process = Command::new(curl)
        .args([
            "--disable",
            "--silent",
            "--globoff",
            "--proto",
            protocols,
            "--proto-redir",
            protocols,
            "--location",
            "--max-redirs",
            "5",
            "--connect-timeout",
            "6",
            "--max-time",
            "15",
            "--max-filesize",
            "4194304",
            "--write-out",
            "\n%{http_code}\n%{content_type}\n%{url_effective}",
            "--url",
            url,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(0x08000000)
        .spawn()?;
    const MAX_METADATA: u64 = 256 * 1024;
    let mut bytes = Vec::new();
    let result = process
        .stdout
        .take()
        .expect("curl stdout")
        .take(MAX_RESPONSE + MAX_METADATA + 1)
        .read_to_end(&mut bytes);
    if result.is_err() || bytes.len() as u64 > MAX_RESPONSE + MAX_METADATA {
        let _ = process.kill();
    }
    let status = process.wait()?;
    result?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "GET 요청을 완료하지 못했습니다. (curl {})",
            status.code().unwrap_or(-1)
        )));
    }
    let mut fields = bytes.rsplitn(4, |&byte| byte == b'\n');
    let invalid = || io::Error::other("HTTP 응답 형식이 올바르지 않습니다.");
    let effective_url =
        std::str::from_utf8(fields.next().ok_or_else(invalid)?).map_err(io::Error::other)?;
    let media =
        std::str::from_utf8(fields.next().ok_or_else(invalid)?).map_err(io::Error::other)?;
    let status = std::str::from_utf8(fields.next().ok_or_else(invalid)?)
        .ok()
        .and_then(|status| status.parse().ok())
        .ok_or_else(invalid)?;
    let body = fields.next().ok_or_else(invalid)?;
    if body.len() as u64 > MAX_RESPONSE {
        return Err(io::Error::other("HTTP 응답이 4 MiB를 초과했습니다."));
    }
    let length = body.len();
    let media = media.to_owned();
    let effective_url = effective_url.to_owned();
    bytes.truncate(length);
    Ok((bytes, status, media, effective_url))
}

fn response_language(content_type: &str, body: &str) -> Language {
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    match mime.as_str() {
        "text/html" | "application/xhtml+xml" => Language::Html,
        "image/svg+xml" | "application/xml" | "text/xml" => Language::Xml,
        "application/yaml" | "application/x-yaml" | "text/yaml" | "text/x-yaml" => Language::Yaml,
        "application/json" => Language::Json,
        _ if mime.ends_with("+json") => Language::Json,
        _ => {
            let start: String = body
                .trim_start()
                .chars()
                .take(24)
                .collect::<String>()
                .to_ascii_lowercase();
            if ["<!doctype html", "<html", "<head", "<body"]
                .iter()
                .any(|prefix| start.starts_with(prefix))
            {
                Language::Html
            } else if start.starts_with(['{', '[']) {
                Language::Json
            } else {
                Language::Plain
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_results_use_themed_scrollbar_and_scroll_to_the_last_page() -> io::Result<()> {
        let _ole = Ole::init()?;
        let class = "MakerSearchScrollbarTest";
        setup(class, window_proc)?;
        chrome::register()?;
        let window = main_window(class)?;
        let mut app = App::new(window)?;
        app.new_browser()?;
        let group = app.active_group();
        let view = app.documents[app.active.unwrap()].browser.as_mut().unwrap();
        let (query, list) = (view.query, view.list);
        title(query, "report");
        let (send_results, receive_results) = mpsc::channel();
        let rows = (0..45)
            .map(|row| FileRow {
                path: view.base.join(format!("report-{row}.txt")),
                directory: false,
                depth: 0,
                open: false,
            })
            .collect::<Vec<_>>();
        send_results.send(rows).unwrap();
        view.search = Some(receive_results);
        app.complete_browser_search(query);
        let track = app.search_scrollbar(group);
        assert!(is_shown(track));
        let scroll = scrollbar(list, false).unwrap();
        assert!(scroll.max >= scroll.page as i32);
        let initial_top = send(list, LB_GETTOPINDEX, 0, 0);
        assert!(initial_top < scroll.page as isize);

        APP.with_borrow_mut(|slot| *slot = Some(app));
        let palette = PAINT.get().unwrap();
        let shade = rendered_pixel(Point { x: 1, y: 1 }, |dc| {
            send(track, WM_PRINTCLIENT, dc as usize, 4);
        })?;
        assert_eq!(shade, palette.panel_rgb);
        let last = (((bounds(track).bottom - 2) << 16) | 4) as isize;
        send(track, WM_LBUTTONDOWN, 1, last);
        send(track, WM_LBUTTONUP, 0, last);
        assert!(send(list, LB_GETTOPINDEX, 0, 0) > initial_top + 20);
        let mut app = APP.with_borrow_mut(Option::take).unwrap();
        app.close_document(app.active.unwrap());
        assert!(!is_shown(track));
        unsafe { DestroyWindow(window) };
        Ok(())
    }

    #[test]
    fn new_tab_search_matches_commands_without_matching_paths() {
        use terminal::Shell;
        for (query, command) in [
            ("CoDeX", SearchCommand::Codex),
            ("power", SearchCommand::Terminal(Shell::PowerShell)),
            ("pwsh", SearchCommand::Terminal(Shell::PowerShell)),
            ("cmd", SearchCommand::Terminal(Shell::CommandPrompt)),
            ("Git Bash", SearchCommand::Terminal(Shell::GitBash)),
        ] {
            assert_eq!(command_matches(query).collect::<Vec<_>>(), [command]);
        }
        assert_eq!(command_matches("터미널").count(), 3);
        assert_eq!(command_matches("terminal").count(), 3);
        assert_eq!(command_matches("").count(), 0);
        assert_eq!(command_matches("src/codex").count(), 0);
    }

    #[test]
    fn bare_hosts_default_to_https() {
        for input in [
            "example.com",
            "docs.example.com:443/path?view=full#intro",
            "www.example.com.",
            "xn--bcher-kva.example",
            "127.0.0.1:8443",
        ] {
            assert_eq!(inferred_https_url(input), Some(format!("https://{input}")));
        }
    }

    #[test]
    fn url_inference_ignores_paths_and_invalid_hosts() {
        for input in [
            r"C:\work\notes.txt",
            r"example.com\notes.txt",
            "./example.com",
            "src/main.rs",
            "notes",
            "two words.com",
            "example..com",
            "example.com:65536",
            "user@example.com",
            "ftp://example.com",
        ] {
            assert_eq!(inferred_https_url(input), None, "{input}");
        }
    }
}
