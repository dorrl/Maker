mod links;
pub(super) use links::{decode_url_path, file_url, source_position};
mod pty;
mod screen;

use super::*;
pub(super) use pty::Shell;
use pty::{Event, Session, Size};
use screen::{Ink, Screen, Style};

pub(super) const TOGGLE: usize = 140;
pub(super) const NEW: usize = 141;
pub(super) const NEW_CMD: usize = 142;
pub(super) const IN_PANE: usize = 143;
pub(super) const CLOSE_TAB: usize = 146;
pub(super) const MENU: usize = 147;
const CONTEXT_COPY: usize = 531;
const CONTEXT_PASTE: usize = 532;
const CONTEXT_RENAME: usize = 533;
const CONTEXT_SPLIT_RIGHT: usize = 534;
const CONTEXT_SPLIT_BELOW: usize = 535;
pub(super) const CONTEXT_FIRST: usize = CONTEXT_COPY;
pub(super) const CONTEXT_LAST: usize = CONTEXT_SPLIT_BELOW;
pub(super) const TIMER: usize = 3;
pub(super) const BODY: usize = 341;
pub(super) const RENAME: usize = 342;
const COMPOSER: usize = 343;
const WS_CLIPCHILDREN: u32 = 0x0200_0000;
pub(super) const MAX_SPLIT_PANES: usize = 128;
const CLASS: &str = "MakerTerminalPanel";
const WM_CHAR: u32 = 0x0102;
const WM_SETFOCUS: u32 = 7;
const WM_KILLFOCUS: u32 = 8;
const IDC_IBEAM: usize = 32513;
const IDC_HAND: usize = 32649;

type CellPos = (usize, usize);

pub(super) struct Tab {
    shell: Shell,
    directory: PathBuf,
    pending: bool,
    screen: Screen,
    session: Option<Session>,
    can_reuse: bool,
    scroll: usize,
    selection: Option<(CellPos, CellPos)>,
    link_revision: u64,
    links: RefCell<links::Cache>,
    high_surrogate: Option<u16>,
    drag: Option<BodyDrag>,
    hover: Option<Point>,
    composer: Handle,
    shell_prompt: bool,
}

#[derive(Default)]
pub(super) struct SavedPanel {
    pub(super) visible: bool,
    pub(super) active: usize,
    pub(super) tabs: Vec<(u8, PathBuf)>,
    pub(super) panes: Vec<usize>,
    pub(super) layout: Option<panes::PaneTree>,
}

impl Tab {
    fn new(shell: Shell, directory: PathBuf, script: Option<String>) -> io::Result<Self> {
        let size = Size::new(100, 25);
        let mut screen = Screen::new(size.cols as usize, size.rows as usize);
        screen.set_directory(directory.clone());
        let session = script
            .map(|script| Session::start(shell, directory.clone(), size, Some(script)))
            .transpose()?;
        Ok(Self {
            shell,
            directory,
            pending: session.is_none(),
            screen,
            session,
            can_reuse: true,
            scroll: 0,
            selection: None,
            link_revision: 0,
            links: RefCell::default(),
            high_surrogate: None,
            drag: None,
            hover: None,
            composer: 0,
            shell_prompt: false,
        })
    }

    pub(super) fn saved(&self) -> (u8, PathBuf) {
        (self.shell.saved(), self.directory.clone())
    }

    pub(super) fn directory(&self) -> &Path {
        &self.directory
    }

    fn resize(&mut self, size: Size) {
        if self.screen.shape() == (size.cols as usize, size.rows as usize) {
            return;
        }
        self.screen.resize(size.cols as usize, size.rows as usize);
        self.link_revision = self.link_revision.wrapping_add(1);
        self.scroll = self.scroll.min(self.screen.history());
        self.selection = None;
        if let Some(session) = &self.session {
            session.resize(size);
        }
    }

    fn send(&mut self, bytes: Vec<u8>) -> bool {
        let Some(session) = &self.session else {
            return false;
        };
        session.clear_prompt();
        if !session.send(bytes) {
            return false;
        }
        self.scroll = 0;
        self.selection = None;
        true
    }

    fn send_key(&mut self, bytes: Vec<u8>) {
        if bytes.last() == Some(&b'\r') || matches!(bytes.as_slice(), [3] | [4] | [10]) {
            self.shell_prompt = false;
        }
        self.send(bytes);
    }

    fn native_multiline(&self) -> bool {
        !self.screen.alternate() && (self.screen.bracketed_paste || self.powershell_multiline())
    }

    fn powershell_multiline(&self) -> bool {
        self.shell_prompt
            && self
                .session
                .as_ref()
                .is_some_and(Session::multiline_editing)
    }

    pub(super) fn input_focus(&self, body: Handle) -> Handle {
        if self.composer != 0 {
            self.composer
        } else {
            body
        }
    }

    fn drain(&mut self) -> bool {
        let mut updated = false;
        // Bound the work per tab so sustained output does not block native input or painting.
        for _ in 0..12 {
            let Some(session) = &self.session else {
                break;
            };
            match session.output.try_recv() {
                Ok(Event::Data(bytes)) => {
                    let before = self.screen.history();
                    let response = self.screen.feed(&bytes);
                    if !response.is_empty() {
                        session.send(response);
                    }
                    let current = self.screen.history();
                    if self.scroll > 0 {
                        self.scroll = (self.scroll + current.saturating_sub(before)).min(current);
                    }
                    updated = true;
                }
                Ok(Event::Exit(code)) => {
                    self.screen.note(&crate::i18n::message(
                        "ui.the.shell.exited.code",
                        &[(code).to_string()],
                    ));
                    self.session = None;
                    updated = true;
                }
                Ok(Event::Error(error)) => {
                    self.screen.note(&crate::i18n::message(
                        "ui.could.not.start.the.shell",
                        std::slice::from_ref(&error),
                    ));
                    self.session = None;
                    updated = true;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.screen
                        .note(crate::i18n::text("ui.the.shell.disconnected"));
                    self.session = None;
                    updated = true;
                }
            }
        }
        if updated {
            self.link_revision = self.link_revision.wrapping_add(1);
        }
        self.shell_prompt |= self.session.as_ref().is_some_and(Session::at_prompt);
        updated
    }

    fn links(&self) -> std::cell::RefMut<'_, [links::Link]> {
        let first = self.screen.history().saturating_sub(self.scroll);
        let rows = self.screen.shape().1;
        std::cell::RefMut::map(self.links.borrow_mut(), |cache| {
            cache.visible(
                &self.screen,
                self.link_revision,
                first,
                rows,
                &self.directory,
            )
        })
    }

    fn selected_text(&self) -> Option<String> {
        let (start, end) = self.selection?;
        if start == end {
            return None;
        }
        let (start, end) = (start.min(end), start.max(end));
        let mut content = Vec::new();
        for row in start.0..=end.0 {
            let Some(line) = self.screen.line(row) else {
                continue;
            };
            let left = if row == start.0 { start.1 } else { 0 }.min(line.len());
            let right = if row == end.0 { end.1 + 1 } else { line.len() }.min(line.len());
            let segment = if left < right {
                let left = if line[left].width == 0 {
                    left.saturating_sub(1)
                } else {
                    left
                };
                &line[left..right]
            } else {
                &[]
            };
            let mut text = String::new();
            for cell in segment.iter().filter(|cell| cell.width > 0) {
                text.push(cell.ch);
                text.push_str(&cell.marks);
            }
            content.push(text.trim_end_matches(' ').to_owned());
        }
        Some(content.join("\r\n"))
    }
}

#[derive(Clone, Copy)]
enum BodyDrag {
    Text(CellPos),
    History,
}

pub(super) struct Panel {
    font: Handle,
    cell: Point,
    fixed_pitch: bool,
    next_number: u64,
    pub(super) lower_group: Option<usize>,
    pub(super) rename: Handle,
    renaming: Option<Handle>,
}

impl Drop for Panel {
    fn drop(&mut self) {
        if self.font != 0 {
            unsafe { DeleteObject(self.font) };
        }
    }
}

impl Panel {
    pub(super) fn new(window: Handle) -> io::Result<Self> {
        Ok(Self {
            font: 0,
            cell: Point { x: 8, y: 18 },
            fixed_pitch: true,
            next_number: 0,
            lower_group: None,
            rename: ui::input(window, RENAME, "", WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL)?,
            renaming: None,
        })
    }

    pub(super) fn set_font(&mut self, settings: &Settings, dpi: i32) {
        let font = named_font(&settings.font, settings.points * dpi / 72);
        if font == 0 {
            return;
        }
        let (measured, fixed_pitch) = terminal_cell_metrics(self.rename, font);
        if self.font != 0 {
            unsafe { DeleteObject(self.font) };
        }
        self.font = font;
        self.fixed_pitch = fixed_pitch;
        self.cell = Point {
            x: measured.x.max(1),
            y: (measured.y + dpi / 96).max(1),
        };
    }

    fn pane_size(&self, body: Handle, dpi: i32, composing: bool) -> Size {
        let rect = bounds(body);
        let height = if composing {
            self.composer_rect(rect, dpi).top
        } else {
            rect.height()
        };
        Size::new(
            (rect.width() - 26 * dpi / 96) / self.cell.x,
            (height - 12 * dpi / 96) / self.cell.y,
        )
    }

    fn composer_rect(&self, area: Rect, dpi: i32) -> Rect {
        let inset = 6 * dpi / 96;
        let height = (5 * self.cell.y + 2 * inset).min((area.height() - inset).max(0) / 2);
        Rect::from_size(
            area.left + inset,
            area.bottom - height - inset,
            (area.width() - 2 * inset).max(0),
            height,
        )
    }
}

pub(super) fn register() -> io::Result<()> {
    static REGISTERED: std::sync::LazyLock<io::Result<()>> =
        std::sync::LazyLock::new(|| register_class(CLASS, proc));
    REGISTERED
        .as_ref()
        .map_err(|error| io::Error::other(error.to_string()))
        .copied()
}

extern "system" fn proc(window: Handle, msg: u32, wp: usize, lp: isize) -> isize {
    match msg {
        WM_PAINT | WM_PRINTCLIENT => {
            let draw = |dc, rect| {
                if let Some(palette) = PAINT.get() {
                    let drawn = with_app(|app| {
                        if let Some(tab) = app
                            .terminal_document(window)
                            .and_then(|index| app.documents[index].terminal.as_ref())
                        {
                            app.paint_terminal_body(window, tab, dc, rect, palette);
                            true
                        } else {
                            false
                        }
                    })
                    .unwrap_or(false);
                    if !drawn {
                        fill_color(dc, rect, palette.terminal_rgb);
                    }
                }
            };
            if msg == WM_PAINT {
                buffered_paint(window, draw);
            } else {
                draw(wp as Handle, bounds(window));
            }
            return 0;
        }
        WM_ERASEBKGND => return 1,
        WM_SETCURSOR => {
            let link = unsafe { GetKeyState(0x11) < 0 }
                && cursor_position().is_some_and(|point| {
                    with_app(|app| {
                        app.terminal_link_at(window, map_point(0, window, point))
                            .is_some()
                    })
                    .unwrap_or(false)
                });
            cursor(if link { IDC_HAND } else { IDC_IBEAM });
            return 1;
        }
        WM_CHAR => {
            with_app(|app| app.terminal_char(window, wp as u16));
            return 0;
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            if msg == WM_SETFOCUS {
                with_app(|app| {
                    if let Some(index) = app.terminal_document(window)
                        && app.active != Some(index)
                    {
                        app.activate(index, false);
                    }
                });
            }
            repaint(window);
        }
        WM_RBUTTONUP | WM_CONTEXTMENU => {
            let point = match (msg, lp) {
                (WM_CONTEXTMENU, -1) => None,
                (WM_CONTEXTMENU, _) => Some(map_point(0, window, Point::packed(lp))),
                _ => Some(Point::packed(lp)),
            };
            with_app(|app| {
                if let Some(index) = app.terminal_document(window) {
                    app.open_terminal_context(index, point, false);
                }
            });
            return 0;
        }
        WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEWHEEL
        | WM_CAPTURECHANGED => {
            let point = Point::packed(lp);
            let point = if msg == WM_MOUSEWHEEL {
                map_point(0, window, point)
            } else {
                point
            };
            with_app(|app| app.terminal_mouse(window, msg, wp, point));
            return 0;
        }
        _ => {}
    }
    unsafe { DefWindowProcW(window, msg, wp, lp) }
}

impl App {
    pub(super) fn refresh_terminal_cursor(&self) {
        if let Some(point) = cursor_position() {
            let body = window_from_screen_point(point);
            if self.terminal_document(body).is_some() {
                let ctrl = unsafe { GetKeyState(0x11) < 0 };
                let link = ctrl
                    && self
                        .terminal_link_at(body, map_point(0, body, point))
                        .is_some();
                cursor(if link { IDC_HAND } else { IDC_IBEAM });
            }
        }
    }

    fn terminal_document(&self, body: Handle) -> Option<usize> {
        self.documents
            .iter()
            .position(|doc| doc.editor == body && doc.terminal.is_some())
    }

    pub(super) fn rebase_terminal_paths(&mut self, rebase: impl Fn(&Path) -> Option<PathBuf>) {
        for tab in self
            .documents
            .iter_mut()
            .filter_map(|doc| doc.terminal.as_mut())
        {
            if let Some(path) = rebase(&tab.directory) {
                tab.directory = path;
            }
        }
    }

    pub(super) fn terminal_command(&mut self, id: usize) -> io::Result<()> {
        match id {
            CLOSE_TAB => {
                if let Some(index) = self
                    .active
                    .filter(|&index| self.documents[index].terminal.is_some())
                {
                    self.close_document(index);
                }
                return Ok(());
            }
            TOGGLE => {
                if let Some(index) = self.terminal.lower_group.and_then(|group| {
                    self.documents
                        .iter()
                        .rposition(|doc| doc.group == group && doc.terminal.is_some())
                }) {
                    self.activate(index, true);
                    return Ok(());
                }
            }
            _ => {}
        }
        let directory = self
            .root
            .clone()
            .or_else(|| {
                self.active.and_then(|index| {
                    let doc = &self.documents[index];
                    doc.browser
                        .as_ref()
                        .map(browser::Browser::base)
                        .or_else(|| doc.terminal.as_ref().map(Tab::directory))
                        .or_else(|| doc.path.as_deref().and_then(Path::parent))
                        .map(Path::to_owned)
                })
            })
            .map_or_else(std::env::current_dir, Ok)?;
        let shell = if id == NEW_CMD {
            Shell::CommandPrompt
        } else {
            Shell::PowerShell
        };
        self.open_terminal_tab(shell, directory, None, None, id != IN_PANE)
    }

    pub(super) fn open_terminal_context(
        &mut self,
        index: usize,
        point: Option<Point>,
        on_tab: bool,
    ) {
        let Some(tab) = self.documents[index].terminal.as_ref() else {
            return;
        };
        let tr = i18n::text;
        let mut rows = Vec::new();
        if !on_tab {
            if tab.selection.is_some_and(|(first, last)| first != last) {
                rows.push((CONTEXT_COPY, tr("terminal.context.copy")));
            }
            rows.extend([(CONTEXT_PASTE, tr("terminal.context.paste")), (0, "")]);
        }
        rows.extend([
            (CONTEXT_RENAME, tr("terminal.context.rename")),
            (CONTEXT_SPLIT_RIGHT, tr("terminal.context.split_right")),
            (CONTEXT_SPLIT_BELOW, tr("terminal.context.split_below")),
            (0, ""),
            (CLOSE_TAB, tr("terminal.context.close")),
        ]);
        self.dismiss_completion();
        self.close_menu(false);
        self.activate(index, true);
        let doc = &self.documents[index];
        let (control, fallback) = if on_tab {
            let Some(cell) = self.tab_cell(index) else {
                return;
            };
            (
                self.chrome.tab_handle(doc.group),
                Point {
                    x: cell.left,
                    y: cell.bottom,
                },
            )
        } else {
            (doc.editor, self.terminal_text_origin(bounds(doc.editor)))
        };
        self.open_context_menu(
            &rows,
            map_point(control, self.window, point.unwrap_or(fallback)),
            point.is_none(),
        );
    }

    pub(super) fn terminal_context_command(&mut self, id: usize) -> io::Result<()> {
        let Some(index) = self
            .active
            .filter(|&index| self.documents[index].is_terminal())
        else {
            return Ok(());
        };
        match id {
            CONTEXT_COPY => {
                self.copy_terminal(index);
            }
            CONTEXT_PASTE => self.paste_terminal(index),
            CONTEXT_RENAME => self.start_terminal_rename(index),
            CONTEXT_SPLIT_RIGHT | CONTEXT_SPLIT_BELOW => {
                let doc = &self.documents[index];
                let source = doc.group;
                let tab = doc.terminal.as_ref().unwrap();
                let shell = tab.shell;
                let tab = Tab::new(shell, tab.directory.clone(), None)?;
                let body = self.new_terminal_body()?;
                let group = match self.create_editor_split(source, id == CONTEXT_SPLIT_BELOW, true)
                {
                    Ok((group, _)) => group,
                    Err(error) => {
                        unsafe { DestroyWindow(body) };
                        return Err(error);
                    }
                };
                let label = self.number_terminal(shell.label());
                let index = self.attach_terminal(body, tab, label, group, None);
                self.activate(index, true);
                self.animate_editor_tab_open(index);
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) fn open_terminal_at(&mut self, directory: PathBuf) -> io::Result<()> {
        self.open_terminal_tab(Shell::PowerShell, directory, None, None, true)
    }

    pub(super) fn open_search_terminal(
        &mut self,
        shell: Shell,
        directory: PathBuf,
        new_tab: bool,
    ) -> io::Result<()> {
        shell.command()?;
        if new_tab {
            self.new_browser()?;
        }
        self.open_terminal_tab(shell, directory, None, None, false)
    }

    fn open_terminal_tab(
        &mut self,
        shell: Shell,
        directory: PathBuf,
        script: Option<String>,
        label: Option<&str>,
        split: bool,
    ) -> io::Result<()> {
        let tab = Tab::new(shell, directory, script)?;
        let body = self.new_terminal_body()?;
        if split && self.documents.is_empty() {
            if let Err(error) = self.new_browser() {
                unsafe { DestroyWindow(body) };
                return Err(error);
            }
        }
        let group = if split {
            self.lower_terminal_group()
        } else {
            self.active_group()
        };
        let label = self.number_terminal(label.unwrap_or_else(|| shell.label()));
        let replace = if split { None } else { self.active_new_tab() };
        let index = self.attach_terminal(body, tab, label, group, replace);
        self.activate(index, true);
        if replace.is_none() {
            self.animate_editor_tab_open(index);
        }
        Ok(())
    }

    fn lower_terminal_group(&mut self) -> usize {
        if let Some(group) = self
            .terminal
            .lower_group
            .filter(|&group| self.dock.tree.contains(group))
        {
            return group;
        }
        let source = self.active_group();
        if let Ok(group) = self.split_workbench_below() {
            self.terminal.lower_group = Some(group);
            group
        } else {
            source
        }
    }

    fn number_terminal(&mut self, label: &str) -> String {
        loop {
            self.terminal.next_number += 1;
            let label = format!("{label} {}", self.terminal.next_number);
            if self.documents.iter().all(|doc| doc.label != label) {
                return label;
            }
        }
    }

    pub(super) fn new_terminal_body(&self) -> io::Result<Handle> {
        child(self.window, BODY, CLASS, "", WS_TABSTOP | WS_CLIPCHILDREN)
    }

    pub(super) fn attach_terminal(
        &mut self,
        body: Handle,
        tab: Tab,
        label: String,
        group: usize,
        replace: Option<usize>,
    ) -> usize {
        if tab.composer != 0 {
            unsafe { SetParent(tab.composer, body) };
        }
        let mut doc = Document::new(
            body,
            group,
            None,
            label,
            Encoding::default(),
            Language::Plain,
            self.build_tools.buttons(None),
        );
        if tab.session.is_some() {
            unsafe { SetTimer(self.window, TIMER, 42, 0) };
        }
        doc.terminal = Some(tab);
        self.install_document(doc, replace)
    }

    pub(super) fn restore_terminal_tab(
        &mut self,
        shell: u8,
        directory: PathBuf,
        label: Option<String>,
        group: usize,
    ) -> io::Result<usize> {
        let shell = Shell::from_saved(shell);
        let tab = Tab::new(shell, directory, None)?;
        let body = self.new_terminal_body()?;
        let label = label.unwrap_or_else(|| self.number_terminal(shell.label()));
        Ok(self.attach_terminal(body, tab, label, group, None))
    }

    pub(super) fn open_task_terminal(
        &mut self,
        directory: PathBuf,
        label: &str,
        script: String,
    ) -> io::Result<()> {
        let command = build::in_directory(&directory, &script)?;
        let ready = |doc: &Document| {
            doc.terminal.as_ref().is_some_and(|tab| {
                tab.composer == 0
                    && tab.can_reuse
                    && tab.session.as_ref().is_some_and(Session::at_prompt)
            })
        };
        let existing = self
            .active
            .filter(|&index| ready(&self.documents[index]))
            .or_else(|| self.documents.iter().position(ready));
        if let Some(index) = existing {
            let tab = self.documents[index].terminal.as_mut().unwrap();
            let session = tab.session.as_ref().unwrap();
            session.clear_prompt();
            if session.send(format!("{command}\r").into_bytes()) {
                tab.scroll = 0;
                tab.selection = None;
                tab.shell_prompt = false;
                self.activate(index, true);
                repaint(self.documents[index].editor);
                return Ok(());
            }
        }
        self.open_terminal_tab(
            Shell::PowerShell,
            directory,
            Some(command),
            Some(label),
            true,
        )
    }

    pub(super) fn layout_terminal_bodies(&self) {
        for (index, doc) in self
            .documents
            .iter()
            .enumerate()
            .filter(|(_, doc)| doc.is_terminal())
        {
            let pane = self.pane_content(doc.group);
            let visible = self.group_document(doc.group) == Some(index)
                && pane.width() > 0
                && pane.height() > 0;
            if visible {
                place(doc.editor, pane.left, pane.top, pane.width(), pane.height());
                if let Some(tab) = &doc.terminal
                    && tab.composer != 0
                {
                    let area = self.terminal.composer_rect(bounds(doc.editor), self.dpi);
                    place(
                        tab.composer,
                        area.left,
                        area.top,
                        area.width(),
                        area.height(),
                    );
                    set_font(tab.composer, self.terminal.font);
                }
            }
            show(doc.editor, visible);
        }
    }

    pub(super) fn update_terminal_geometry(&mut self) {
        self.terminal.lower_group = self.terminal.lower_group.filter(|&group| {
            matches!(self.dock.tree, panes::PaneTree::Split { .. })
                && self.dock.tree.contains(group)
        });
        for doc in &mut self.documents {
            if let Some(tab) = doc.terminal.as_mut().filter(|_| is_shown(doc.editor)) {
                let size = self
                    .terminal
                    .pane_size(doc.editor, self.dpi, tab.composer != 0);
                if tab.screen.shape() != (size.cols as usize, size.rows as usize) {
                    tab.resize(size);
                    repaint(doc.editor);
                }
                if std::mem::take(&mut tab.pending) {
                    match Session::start(tab.shell, tab.directory.clone(), size, None) {
                        Ok(session) => {
                            tab.session = Some(session);
                            unsafe { SetTimer(self.window, TIMER, 42, 0) };
                        }
                        Err(error) => tab.screen.note(&error.to_string()),
                    }
                    repaint(doc.editor);
                }
            }
        }
    }

    pub(super) fn redraw_terminal(&self) {
        for doc in &self.documents {
            if doc.terminal.is_some() && is_shown(doc.editor) {
                repaint(doc.editor);
            }
        }
    }

    pub(super) fn terminal_tick(&mut self) {
        let mut running = false;
        for doc in &mut self.documents {
            if let Some(tab) = &mut doc.terminal {
                if tab.drain() && is_shown(doc.editor) {
                    repaint(doc.editor);
                }
                running |= tab.session.is_some();
            }
        }
        if !running {
            unsafe { KillTimer(self.window, TIMER) };
        }
    }

    fn start_terminal_rename(&mut self, index: usize) {
        self.activate(index, false);
        let doc = &self.documents[index];
        let input = self.terminal.rename;
        title(input, &doc.label);
        self.terminal.renaming = Some(doc.editor);
        self.layout_terminal_rename();
        if is_shown(input) {
            unsafe { SetFocus(input) };
            send(input, 0x00b1, 0, -1);
        }
    }

    pub(super) fn layout_terminal_rename(&mut self) {
        let input = self.terminal.rename;
        if let Some(index) = self.active.filter(|&index| {
            Some(self.documents[index].editor) == self.terminal.renaming
                && self.documents[index].terminal.is_some()
        }) && let Some(cell) = self
            .tab_cell(index)
            .filter(|cell| cell.width() >= self.px(44))
        {
            let strip = self.chrome.tab_handle(self.documents[index].group);
            let origin = map_point(
                strip,
                self.window,
                Point {
                    x: cell.left,
                    y: cell.top,
                },
            );
            let area = Rect::from_size(
                origin.x + self.px(4),
                origin.y + self.px(3),
                cell.width() - self.px(8),
                cell.height() - self.px(6),
            );
            if !is_shown(input) || relative_rect(input, self.window) != area {
                show_overlay(input, area);
            }
        } else {
            self.terminal.renaming = None;
            show(input, false);
        }
    }

    pub(super) fn finish_terminal_rename(&mut self, apply: bool, focus: bool) {
        let Some(body) = self.terminal.renaming.take() else {
            return;
        };
        if apply && let Some(index) = self.terminal_document(body) {
            let name = caption(self.terminal.rename);
            let name: String = name.trim().chars().take(120).collect();
            if !name.is_empty() {
                self.documents[index].label = name;
                self.clear_tab_motion();
                self.tab_reveal(index);
                self.refresh_tab();
                self.update_status();
                self.queue_session_save();
            }
        }
        show(self.terminal.rename, false);
        if focus {
            self.focus_editor();
        }
    }

    pub(super) fn terminal_key(
        &mut self,
        target: Handle,
        key: i32,
        modifiers: KeyModifiers,
    ) -> Option<bool> {
        if target == self.terminal.rename {
            if matches!(key, 13 | 0x1b) {
                self.finish_terminal_rename(key == 13, true);
                return Some(true);
            }
            return Some(false);
        }
        let KeyModifiers { ctrl, shift, alt } = modifiers;
        if ctrl && !alt && key == 0xc0 {
            self.command(if shift { NEW } else { TOGGLE });
            return Some(true);
        }
        let workbench_key = ctrl
            && !alt
            && matches!(
                key,
                9 | 0x21
                    | 0x22
                    | 0x54
                    | 0x57
                    | 0x73
                    | 0xbc
                    | 0xdc
                    | 0xbb
                    | 0x6b
                    | 0xbd
                    | 0x6d
                    | 0x60
            );
        if let Some(index) = self.documents.iter().position(|doc| {
            target != 0
                && doc
                    .terminal
                    .as_ref()
                    .is_some_and(|tab| tab.composer == target)
        }) {
            match key {
                13 if !alt && !ctrl && !shift => self.finish_terminal_composition(index, true),
                13 if !alt && !ctrl => replace_selection(target, "\n"),
                0x1b if !alt => self.finish_terminal_composition(index, false),
                0x56 if ctrl && !alt => self.paste_terminal(index),
                0x2d if shift && !alt => self.paste_terminal(index),
                0x71 if !ctrl && !shift && !alt => self.start_terminal_rename(index),
                _ if workbench_key => return None,
                _ => return Some(false),
            }
            return Some(true);
        }
        if !ctrl && !alt && (key == 0x5d || shift && key == 0x79) {
            if let Some(index) = self.terminal_document(target) {
                self.open_terminal_context(index, None, false);
                return Some(true);
            }
            if let Some(index) = self
                .chrome
                .tab_group(target)
                .and_then(|group| self.group_document(group))
                && self.documents[index].is_terminal()
            {
                self.open_terminal_context(index, None, true);
                return Some(true);
            }
        }
        if !ctrl && !shift && !alt && key == 0x71 {
            let index = self.terminal_document(target).or_else(|| {
                self.chrome
                    .tab_group(target)
                    .and_then(|group| self.group_document(group))
            });
            if let Some(index) = index.filter(|&index| self.documents[index].terminal.is_some()) {
                self.start_terminal_rename(index);
                return Some(true);
            }
        }
        let index = self.terminal_document(target)?;
        if key == 13
            && shift
            && !ctrl
            && !alt
            && !self.documents[index]
                .terminal
                .as_ref()
                .unwrap()
                .screen
                .alternate()
        {
            self.extend_terminal_input(index, "\n");
            return Some(true);
        }
        if key == 13
            && !shift
            && !ctrl
            && !alt
            && self.documents[index].terminal.as_ref().unwrap().composer != 0
        {
            self.finish_terminal_composition(index, true);
            return Some(true);
        }
        if ctrl && !alt {
            match key {
                0x43 if shift => {
                    self.copy_terminal(index);
                    return Some(true);
                }
                0x56 => {
                    self.paste_terminal(index);
                    return Some(true);
                }
                _ if workbench_key => return None,
                _ => {}
            }
        }
        if shift && matches!(key, 0x21 | 0x22) {
            let direction = if key == 0x21 { 1 } else { -1 };
            self.terminal_scroll(index, direction * 12);
            return Some(true);
        }
        if shift && key == 0x2d {
            self.paste_terminal(index);
            return Some(true);
        }
        let tab = self.documents[index].terminal.as_mut().unwrap();
        let app = tab.screen.application_cursor;
        let sequence: Option<&[u8]> = match key {
            0x25 => Some(if app { b"\x1bOD" } else { b"\x1b[D" }),
            0x26 => Some(if app { b"\x1bOA" } else { b"\x1b[A" }),
            0x27 => Some(if app { b"\x1bOC" } else { b"\x1b[C" }),
            0x28 => Some(if app { b"\x1bOB" } else { b"\x1b[B" }),
            0x24 => Some(b"\x1b[H"),
            0x23 => Some(b"\x1b[F"),
            0x21 => Some(b"\x1b[5~"),
            0x22 => Some(b"\x1b[6~"),
            0x2d => Some(b"\x1b[2~"),
            0x2e => Some(b"\x1b[3~"),
            0x70 => Some(b"\x1bOP"),
            0x71 => Some(b"\x1bOQ"),
            0x72 => Some(b"\x1bOR"),
            0x73 => Some(b"\x1bOS"),
            0x74 => Some(b"\x1b[15~"),
            0x75 => Some(b"\x1b[17~"),
            0x76 => Some(b"\x1b[18~"),
            0x77 => Some(b"\x1b[19~"),
            0x78 => Some(b"\x1b[20~"),
            0x79 => Some(b"\x1b[21~"),
            0x7a => Some(b"\x1b[23~"),
            0x7b => Some(b"\x1b[24~"),
            9 if shift => Some(b"\x1b[Z"),
            _ => None,
        };
        if let Some(bytes) = sequence {
            tab.send(bytes.to_vec());
            repaint(target);
            return Some(true);
        }
        Some(false)
    }

    fn terminal_char(&mut self, body: Handle, unit: u16) {
        let Some(index) = self.terminal_document(body) else {
            return;
        };
        let tab = self.documents[index].terminal.as_mut().unwrap();
        if tab.composer != 0 {
            send(tab.composer, WM_CHAR, unit as usize, 0);
            return;
        }
        if (0xd800..=0xdbff).contains(&unit) {
            tab.high_surrogate = Some(unit);
            return;
        }
        let high = tab.high_surrogate.take();
        let value = if let Some(high) = high.filter(|_| (0xdc00..=0xdfff).contains(&unit)) {
            char::from_u32(
                0x10000 + ((u32::from(high) - 0xd800) << 10) + (u32::from(unit) - 0xdc00),
            )
        } else {
            char::from_u32(u32::from(unit))
        };
        if let Some(ch) = value {
            let ch = if ch == '\x08' { '\x7f' } else { ch };
            tab.send_key(ch.encode_utf8(&mut [0; 4]).as_bytes().to_vec());
            repaint(body);
        }
    }

    fn copy_terminal(&self, index: usize) -> bool {
        let Some(text) = self.documents[index]
            .terminal
            .as_ref()
            .and_then(Tab::selected_text)
        else {
            return false;
        };
        copy_text(self.window, &text);
        true
    }

    fn paste_terminal(&mut self, index: usize) {
        let Some(text) = clipboard_text(self.window) else {
            return;
        };
        self.paste_terminal_text(index, &text);
    }

    fn paste_terminal_text(&mut self, index: usize, text: &str) {
        let Some(tab) = self.documents[index].terminal.as_mut() else {
            return;
        };
        let normalized = text
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .replace(|ch: char| ch.is_control() && ch != '\n' && ch != '\t', "");
        if tab.composer != 0 || (normalized.contains('\n') && !tab.screen.alternate()) {
            self.extend_terminal_input(index, &normalized);
            return;
        }
        let paste = pty::pending_input(
            &normalized,
            tab.screen.bracketed_paste,
            tab.powershell_multiline(),
        );
        tab.send(paste.into_bytes());
        repaint(self.documents[index].editor);
    }

    fn extend_terminal_input(&mut self, index: usize, text: &str) {
        let doc = &mut self.documents[index];
        let tab = doc.terminal.as_mut().unwrap();
        if tab.composer == 0 && tab.native_multiline() {
            let bytes =
                pty::pending_input(text, tab.screen.bracketed_paste, tab.powershell_multiline());
            if tab.send(bytes.into_bytes()) {
                repaint(doc.editor);
                return;
            }
        }
        self.compose_terminal_input(index, text);
    }

    fn compose_terminal_input(&mut self, index: usize, text: &str) {
        let doc = &mut self.documents[index];
        let tab = doc.terminal.as_mut().unwrap();
        if tab.session.is_none() {
            return;
        }
        let body = doc.editor;
        if tab.composer == 0 {
            let Ok(input) = child(
                body,
                COMPOSER,
                "RICHEDIT50W",
                "",
                WS_TABSTOP | WS_BORDER | WS_VSCROLL | ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN,
            ) else {
                return;
            };
            tab.composer = input;
            send(input, EM_EXLIMITTEXT, 0, 4 * 1024 * 1024);
            if let Some(paint) = PAINT.get() {
                send(input, EM_SETBKGNDCOLOR, 0, paint.terminal_rgb as isize);
                char_format(input, 0, paint.terminal_foreground, None, None);
            }
        }
        let input = tab.composer;
        replace_selection(input, text);
        self.layout_terminal_bodies();
        self.update_terminal_geometry();
        show(input, true);
        unsafe { SetFocus(input) };
        repaint(body);
    }

    fn finish_terminal_composition(&mut self, index: usize, submit: bool) {
        let doc = &mut self.documents[index];
        let tab = doc.terminal.as_mut().unwrap();
        if submit {
            let text = editor_text(tab.composer);
            let mut bytes = pty::pending_input(
                &text,
                tab.screen.bracketed_paste,
                tab.powershell_multiline(),
            )
            .into_bytes();
            bytes.push(b'\r');
            if !tab.send(bytes) {
                return;
            }
            tab.shell_prompt = false;
        }
        let input = std::mem::take(&mut tab.composer);
        let body = doc.editor;
        unsafe {
            SetFocus(body);
            DestroyWindow(input);
        }
        self.update_terminal_geometry();
        repaint(body);
    }

    fn terminal_scroll(&mut self, index: usize, delta: i32) {
        if let Some(tab) = &mut self.documents[index].terminal {
            tab.scroll = (tab.scroll as i32 + delta).clamp(0, tab.screen.history() as i32) as usize;
            repaint(self.documents[index].editor);
        }
    }

    fn terminal_mouse(&mut self, body: Handle, msg: u32, wp: usize, point: Point) {
        let Some(index) = self.terminal_document(body) else {
            return;
        };
        if msg == WM_LBUTTONDOWN && self.active != Some(index) {
            self.activate(index, true);
        }
        let area = bounds(body);
        match msg {
            WM_MOUSEWHEEL => self.terminal_scroll(index, ((wp >> 16) as i16 as i32) * 3 / 120),
            WM_LBUTTONDOWN => {
                if wp & 0x0008 != 0
                    && let Some(target) = self.terminal_link_at(body, point)
                {
                    if let Err(error) = self.open_terminal_link(target) {
                        self.show_error(error);
                    }
                    return;
                }
                self.focus_editor();
                let tab = self.documents[index].terminal.as_ref().unwrap();
                let drag = if point.x >= area.width() - self.px(13) {
                    BodyDrag::History
                } else {
                    BodyDrag::Text(self.terminal_cell(area, tab, point))
                };
                let tab = self.documents[index].terminal.as_mut().unwrap();
                tab.selection = None;
                tab.drag = Some(drag);
                unsafe { SetCapture(body) };
                self.update_terminal_selection(index, area, point);
            }
            WM_MOUSEMOVE => {
                watch_mouse(body);
                self.documents[index].terminal.as_mut().unwrap().hover = Some(point);
                self.update_terminal_selection(index, area, point);
            }
            WM_MOUSELEAVE => self.documents[index].terminal.as_mut().unwrap().hover = None,
            WM_LBUTTONUP | WM_CAPTURECHANGED => {
                if self.documents[index]
                    .terminal
                    .as_mut()
                    .unwrap()
                    .drag
                    .take()
                    .is_some()
                    && msg == WM_LBUTTONUP
                {
                    unsafe { ReleaseCapture() };
                }
            }
            _ => {}
        }
        repaint(body);
    }

    fn terminal_text_origin(&self, rect: Rect) -> Point {
        Point {
            x: rect.left + self.px(10),
            y: rect.top + self.px(6),
        }
    }

    fn terminal_cell(&self, rect: Rect, tab: &Tab, point: Point) -> CellPos {
        let (cols, rows) = tab.screen.shape();
        let origin = self.terminal_text_origin(rect);
        let row = ((point.y - origin.y) / self.terminal.cell.y).clamp(0, rows as i32 - 1) as usize;
        let col = ((point.x - origin.x) / self.terminal.cell.x).clamp(0, cols as i32 - 1) as usize;
        (tab.screen.history().saturating_sub(tab.scroll) + row, col)
    }

    fn update_terminal_selection(&mut self, index: usize, area: Rect, point: Point) {
        let tab = self.documents[index].terminal.as_ref().unwrap();
        match tab.drag {
            Some(BodyDrag::Text(first)) => {
                let last = self.terminal_cell(area, tab, point);
                self.documents[index].terminal.as_mut().unwrap().selection = Some((first, last));
            }
            Some(BodyDrag::History) => {
                let height = area.height().max(1);
                let history = tab.screen.history();
                self.documents[index].terminal.as_mut().unwrap().scroll =
                    history - (point.y.clamp(0, height) as usize * history / height as usize);
            }
            None => {}
        }
    }

    #[cfg(test)]
    pub(super) fn verify_terminal_file_links(&mut self) -> io::Result<()> {
        let directory =
            std::env::temp_dir().join(format!("maker-terminal-link-{}", std::process::id()));
        fs::create_dir_all(&directory)?;
        let path = directory.join("한글.txt");
        fs::write(&path, "first\n한글 abc\n")?;
        let mut tab = Tab::new(Shell::PowerShell, directory.clone(), None)?;
        tab.pending = false;
        tab.screen.feed("한글.txt:2:4".as_bytes());
        let body = self.new_terminal_body()?;
        let terminal = self.attach_terminal(body, tab, "Links".into(), self.active_group(), None);
        self.activate(terminal, true);
        let point = self.terminal_text_origin(bounds(body));
        assert!(matches!(
            self.terminal_link_at(body, point),
            Some(links::Target::File {
                position: Some((2, 4)),
                ..
            })
        ));
        let palette = PAINT.get().unwrap();
        let underline_pixel = |app: &App| {
            let rect = bounds(body);
            let probe = Point {
                x: point.x,
                y: point.y + app.terminal.cell.y - 2,
            };
            rendered_pixel(probe, |dc| {
                app.paint_terminal_body(
                    body,
                    app.documents[terminal].terminal.as_ref().unwrap(),
                    dc,
                    rect,
                    palette,
                );
            })
        };
        assert_ne!(underline_pixel(self)?, palette.accent);
        self.terminal_mouse(body, WM_MOUSEMOVE, 0, point);
        assert!(
            self.documents[terminal]
                .terminal
                .as_ref()
                .unwrap()
                .hover
                .is_some()
        );
        assert_eq!(underline_pixel(self)?, palette.accent);
        self.terminal_mouse(body, WM_LBUTTONDOWN, 0x0008, point);
        assert!(
            !self.documents[terminal]
                .terminal
                .as_ref()
                .unwrap()
                .drag
                .is_some()
        );
        let opened = self.active.unwrap();
        assert_eq!(self.find_open_path(&path), Some(opened));
        assert_eq!(selection(self.editor().unwrap()).start, 9);
        self.terminal_mouse(body, WM_MOUSELEAVE, 0, point);
        assert!(
            self.documents[terminal]
                .terminal
                .as_ref()
                .unwrap()
                .hover
                .is_none()
        );
        assert_ne!(underline_pixel(self)?, palette.accent);
        self.remove_document(opened, false);
        self.close_document(terminal);
        fs::remove_file(path)?;

        let system = PathBuf::from(std::env::var_os("SystemRoot").expect("Windows system root"));
        let hostname = system.join("System32").join("hostname.exe");
        let output = std::process::Command::new(&hostname).output()?;
        assert!(output.status.success());
        let expected = String::from_utf8_lossy(&output.stdout);
        let expected = expected.trim();
        assert!(!expected.is_empty());
        let program = directory.join("process 'name'.exe");
        fs::copy(hostname, &program)?;
        self.set_list(vec![ListItem::File(program.clone(), Some(0))]);
        assert!(self.run_file_row(self.list, 0));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while !self.task_output_contains(expected)
            || !self
                .active
                .and_then(|index| self.documents[index].terminal.as_ref())
                .and_then(|tab| tab.session.as_ref())
                .is_some_and(Session::at_prompt)
        {
            assert!(
                std::time::Instant::now() < deadline,
                "EXE did not print in the task terminal"
            );
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        assert_eq!(
            self.documents
                .iter()
                .filter(|doc| doc.is_terminal())
                .count(),
            1
        );
        assert!(
            self.active
                .and_then(|index| self.documents[index].terminal.as_ref())
                .unwrap()
                .session
                .as_ref()
                .unwrap()
                .send(b"exit\r".to_vec())
        );
        while self.documents[self.active.unwrap()]
            .terminal
            .as_ref()
            .unwrap()
            .session
            .is_some()
        {
            assert!(
                std::time::Instant::now() < deadline,
                "test PowerShell did not exit"
            );
            self.terminal_tick();
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        self.close_tab();
        self.show_files("");
        fs::remove_file(program)?;
        fs::remove_dir(directory)?;
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn task_output_contains(&mut self, text: &str) -> bool {
        self.terminal_tick();
        let Some(tab) = self
            .active
            .and_then(|index| self.documents[index].terminal.as_ref())
        else {
            return false;
        };
        let (_, rows) = tab.screen.shape();
        (0..tab.screen.history() + rows).any(|row| {
            tab.screen.line(row).is_some_and(|line| {
                line.iter()
                    .map(|cell| cell.ch)
                    .collect::<String>()
                    .contains(text)
            })
        })
    }

    fn terminal_link_cell(&self, rect: Rect, tab: &Tab, point: Point) -> Option<CellPos> {
        let origin = self.terminal_text_origin(rect);
        let cell = self.terminal.cell;
        let (cols, rows) = tab.screen.shape();
        let cols = cols.min(((rect.width() - self.px(26)) / cell.x).max(0) as usize);
        let rows = rows.min(((rect.bottom - origin.y) / cell.y).max(0) as usize);
        let area = Rect::from_size(
            origin.x,
            origin.y,
            cols as i32 * cell.x,
            rows as i32 * cell.y,
        );
        if !area.has(point) {
            return None;
        }
        let first = tab.screen.history().saturating_sub(tab.scroll);
        Some((
            first + ((point.y - origin.y) / cell.y) as usize,
            ((point.x - origin.x) / cell.x) as usize,
        ))
    }

    fn terminal_link_at(&self, body: Handle, point: Point) -> Option<links::Target> {
        let tab = self.documents[self.terminal_document(body)?]
            .terminal
            .as_ref()?;
        let cell = self.terminal_link_cell(bounds(body), tab, point)?;
        tab.links()
            .iter()
            .find(|link| link.has(cell))
            .map(|link| link.target.clone())
    }

    fn open_terminal_link(&mut self, target: links::Target) -> io::Result<()> {
        match target {
            links::Target::Web(url) => shell_open(self.window, OsStr::new(&url)),
            links::Target::File { path, position } => {
                if file_actions::executable(&path) {
                    self.run_executable(&path)
                } else {
                    self.open_linked_file(&path, position)
                }
            }
        }
    }

    pub(super) fn open_linked_file(
        &mut self,
        path: &Path,
        position: Option<(usize, usize)>,
    ) -> io::Result<()> {
        let metadata = fs::metadata(path)?;
        let Some((line, column)) = position.filter(|_| metadata.is_file()) else {
            return self.browse_path(path);
        };
        self.open_path_with_svg_preview(path, false, None)?;
        if let Some(index) = self.active
            && self.documents[index].data_mode() != data_view::ViewMode::Raw
        {
            self.change_document_data_mode(index, data_view::ViewMode::Raw)?;
        }
        if let Some(editor) = self.editor()
            && self.find_open_path(path) == self.active
        {
            let line = line - 1;
            let column = editor_text(editor).lines().nth(line).map_or(0, |text| {
                text.char_indices()
                    .nth(column - 1)
                    .map_or(text.len(), |(byte, _)| byte)
            });
            self.jump_line(line, column);
        }
        Ok(())
    }

    fn paint_terminal_body(&self, body: Handle, tab: &Tab, dc: Handle, rect: Rect, palette: Paint) {
        fill_color(dc, rect, palette.terminal_rgb);
        let mut rect = rect;
        if tab.composer != 0 {
            rect.bottom = self.terminal.composer_rect(rect, self.dpi).top;
        }
        let cell = self.terminal.cell;
        let origin = self.terminal_text_origin(rect);
        let (cols, rows) = tab.screen.shape();
        let cols = cols.min(((rect.width() - self.px(26)) / cell.x).max(0) as usize);
        let history = tab.screen.history();
        let first = history.saturating_sub(tab.scroll);
        let selection = tab
            .selection
            .filter(|(a, b)| a != b)
            .map(|(a, b)| (a.min(b), a.max(b)));
        let hover = tab
            .hover
            .and_then(|point| self.terminal_link_cell(rect, tab, point));
        let mut text = String::with_capacity(cols);
        for row in 0..rows {
            let y = origin.y + row as i32 * cell.y;
            if y + cell.y > rect.bottom {
                break;
            }
            let Some(line) = tab.screen.line(first + row) else {
                break;
            };
            let mut col = 0;
            while col < line.len().min(cols) {
                let current = &line[col];
                if current.width == 0 {
                    col += 1;
                    continue;
                }
                let picked = |column| {
                    selection.is_some_and(|(a, b)| (a..=b).contains(&(first + row, column)))
                };
                let selected = picked(col) || (current.width == 2 && picked(col + 1));
                let simple = self.terminal.fixed_pitch
                    && current.width == 1
                    && current.ch.is_ascii()
                    && current.marks.is_empty();
                let mut end = col + current.width as usize;
                text.clear();
                text.push(current.ch);
                text.push_str(&current.marks);
                if simple {
                    while let Some(next) = line.get(end).filter(|_| end < cols) {
                        if next.width != 1
                            || !next.ch.is_ascii()
                            || !next.marks.is_empty()
                            || next.style != current.style
                            || picked(end) != selected
                        {
                            break;
                        }
                        text.push(next.ch);
                        end += 1;
                    }
                }
                let cell_rect = Rect::from_size(
                    origin.x + col as i32 * cell.x,
                    y,
                    (end - col) as i32 * cell.x,
                    cell.y,
                );
                let (fg, bg) = colors(current.style, palette, self.settings.dark());
                if selected {
                    fill(dc, cell_rect, palette.selected);
                } else if bg != palette.terminal_rgb {
                    fill_color(dc, cell_rect, bg);
                }
                if text.bytes().any(|byte| byte != b' ') {
                    draw_terminal_text(dc, cell_rect, &text, self.terminal.font, fg);
                }
                if current.style.underline {
                    fill_color(
                        dc,
                        Rect::from_size(cell_rect.left, cell_rect.bottom - 2, cell_rect.width(), 1),
                        fg,
                    );
                }
                col = end;
            }
        }
        if let Some(point) = hover {
            let links = tab.links();
            for (row, columns) in links
                .iter()
                .find(|link| link.has(point))
                .into_iter()
                .flat_map(|link| &link.spans)
            {
                if !(first..first + rows).contains(row) || columns.start >= cols {
                    continue;
                }
                let y = origin.y + (row - first + 1) as i32 * cell.y;
                if y <= rect.bottom {
                    let end = columns.end.min(cols);
                    fill_color(
                        dc,
                        Rect::from_size(
                            origin.x + columns.start as i32 * cell.x,
                            y - 2,
                            (end - columns.start) as i32 * cell.x,
                            1,
                        ),
                        palette.accent,
                    );
                }
            }
        }
        let track = rect.height() - (origin.y - rect.top) * 2;
        if history > 0 && track > 0 {
            let thumb = (track * rows as i32 / (rows + history) as i32)
                .max(self.px(16))
                .min(track);
            let y = origin.y + (track - thumb) * first as i32 / history as i32;
            fill(
                dc,
                Rect::from_size(rect.right - self.px(7), y, self.px(4), thumb),
                palette.thumb,
            );
        }
        if tab.screen.cursor
            && tab.session.is_some()
            && tab.scroll == 0
            && unsafe { GetFocus() } == body
        {
            let (row, col) = tab.screen.position();
            let point = Point {
                x: origin.x + col as i32 * cell.x,
                y: origin.y + row as i32 * cell.y,
            };
            fill(
                dc,
                Rect::from_size(point.x, point.y + 1, self.px(2), cell.y - 2),
                palette.accent_brush,
            );
        }
    }
}

fn colors(style: Style, palette: Paint, dark: bool) -> (u32, u32) {
    let indexed = |i| {
        palette
            .terminal_ansi
            .get(usize::from(i))
            .copied()
            .flatten()
            .unwrap_or_else(|| ansi(i, dark))
    };
    let ink_rgb = |ink, fallback| match ink {
        Ink::Default => fallback,
        Ink::Indexed(i) => indexed(i),
        Ink::Rgb(r, g, b) => rgb(r, g, b),
    };
    let foreground = match style.fg {
        Ink::Indexed(i @ 0..=7) if style.bright => indexed(i + 8),
        ink => ink_rgb(ink, palette.terminal_foreground),
    };
    let background = ink_rgb(style.bg, palette.terminal_rgb);
    if style.reverse {
        (background, foreground)
    } else {
        (foreground, background)
    }
}

fn ansi(index: u8, dark: bool) -> u32 {
    const DARK: [(u8, u8, u8); 16] = [
        (31, 38, 45),
        (226, 123, 120),
        (130, 199, 155),
        (227, 187, 112),
        (128, 175, 237),
        (198, 151, 221),
        (101, 195, 194),
        (210, 220, 225),
        (125, 145, 151),
        (250, 151, 146),
        (160, 226, 180),
        (248, 213, 140),
        (154, 204, 255),
        (223, 182, 250),
        (138, 227, 223),
        (241, 246, 248),
    ];
    const LIGHT: [(u8, u8, u8); 16] = [
        (28, 39, 44),
        (169, 54, 57),
        (29, 111, 71),
        (130, 89, 24),
        (38, 93, 159),
        (123, 66, 147),
        (26, 109, 108),
        (214, 226, 226),
        (98, 117, 126),
        (151, 39, 47),
        (17, 101, 59),
        (114, 73, 7),
        (22, 79, 155),
        (101, 46, 145),
        (17, 99, 98),
        (247, 251, 250),
    ];
    let (r, g, b) = match index {
        0..=15 => {
            if dark {
                DARK[index as usize]
            } else {
                LIGHT[index as usize]
            }
        }
        16..=231 => {
            let n = index - 16;
            let component = |n| if n == 0 { 0 } else { n * 40 + 55 };
            (component(n / 36), component(n / 6 % 6), component(n % 6))
        }
        _ => {
            let gray = (index - 232) * 10 + 8;
            (gray, gray, gray)
        }
    };
    rgb(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn workbench(class: &str) -> io::Result<App> {
        setup(class, window_proc)?;
        chrome::register()?;
        register()?;
        App::new(main_window(class)?)
    }

    #[test]
    fn cmd_keeps_shift_enter_and_pasted_lines_until_submission() -> io::Result<()> {
        let _ole = Ole::init()?;
        let mut app = workbench("MakerTerminalMultilineTest")?;
        let result = (|| {
            app.open_terminal_tab(Shell::CommandPrompt, std::env::temp_dir(), None, None, true)?;
            let index = app.active.unwrap();
            let body = app.documents[index].editor;
            let plain = KeyModifiers {
                ctrl: false,
                shift: false,
                alt: false,
            };
            let shift = KeyModifiers {
                shift: true,
                ..plain
            };
            for ch in "set MAKER_FLAVOR=DELAYCHECK".encode_utf16() {
                app.terminal_char(body, ch);
            }
            assert_eq!(app.terminal_key(body, 13, shift), Some(true));
            let input = app.documents[index].terminal.as_ref().unwrap().composer;
            assert_ne!(input, 0);
            app.paste_terminal_text(index, "echo ignored\r\necho MAKER_%MAKER_FLAVOR%");
            assert_eq!(
                editor_text(input),
                "\necho ignored\necho MAKER_%MAKER_FLAVOR%"
            );
            for _ in 0..10 {
                assert!(!app.task_output_contains("MAKER_DELAYCHECK"));
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            assert_eq!(app.terminal_key(input, 13, plain), Some(true));
            assert_eq!(app.documents[index].terminal.as_ref().unwrap().composer, 0);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
            while !app.task_output_contains("MAKER_DELAYCHECK") {
                assert!(
                    std::time::Instant::now() < deadline,
                    "CMD did not execute the submitted lines"
                );
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            Ok(())
        })();
        let window = app.window;
        drop(app);
        unsafe { DestroyWindow(window) };
        result
    }

    #[test]
    fn new_tab_and_menu_open_terminals_in_shared_editor_panes() -> io::Result<()> {
        let _ole = Ole::init()?;
        let mut app = workbench("MakerUnifiedTerminalTest")?;
        let folder = std::env::temp_dir();
        app.add_document(
            Some(folder.join("context.txt")),
            "context.txt".into(),
            "",
            Encoding::default(),
        )?;
        app.perform(OPEN_ANYTHING)?;
        let search_tab = app.active.unwrap();
        let upper = app.active_group();
        let before = app.documents.len();
        let button = unsafe { GetDlgItem(app.window, browser::OPEN_TERMINAL as i32) };
        assert!(is_shown(button));
        app.on_command(browser::OPEN_TERMINAL, 0, button);
        let inline = app.active.unwrap();
        let inline_body = app.documents[inline].editor;
        assert_eq!(app.documents[inline].group, upper);
        assert_eq!(
            app.documents[inline].terminal.as_ref().unwrap().directory(),
            folder
        );
        assert_eq!(inline, search_tab);
        assert_eq!(app.documents.len(), before);
        assert!(app.documents[search_tab].browser.is_none());

        app.terminal_command(NEW_CMD)?;
        let lower = app.active_group();
        let menu = app.active.unwrap();
        let menu_body = app.documents[menu].editor;
        assert_ne!(lower, upper);
        assert!(app.pane_rect(upper).unwrap().bottom < app.pane_rect(lower).unwrap().top);
        assert_eq!(app.documents[menu].terminal.as_ref().unwrap().saved().0, 1);
        assert!(is_shown(inline_body) && is_shown(menu_body));

        assert!(app.keyboard(menu_body, 0x71, KeyModifiers::default()));
        title(app.terminal.rename, "Local shell");
        assert!(app.keyboard(app.terminal.rename, 13, KeyModifiers::default()));
        assert_eq!(app.documents[menu].label, "Local shell");
        assert!(app.keyboard(menu_body, 0x71, KeyModifiers::default()));
        title(app.terminal.rename, "Discarded");
        assert!(app.keyboard(app.terminal.rename, 0x1b, KeyModifiers::default()));
        assert_eq!(app.documents[menu].label, "Local shell");

        app.new_document()?;
        let file = app.active.unwrap();
        let label = app.documents[file].label.clone();
        assert_eq!(app.documents[file].group, lower);
        assert!(!is_shown(menu_body));
        assert_eq!(
            app.terminal_key(app.chrome.tab_handle(lower), 0x71, KeyModifiers::default()),
            None
        );
        assert_eq!(app.documents[file].label, label);
        app.perform(OPEN_ANYTHING)?;
        assert_eq!(app.active_group(), lower);
        assert!(app.documents[app.active.unwrap()].browser.is_some());

        app.move_to_group(menu, upper, None);
        assert_eq!(app.documents[menu].editor, menu_body);
        assert!(
            app.documents[menu]
                .terminal
                .as_ref()
                .unwrap()
                .session
                .is_some()
        );
        assert!(
            app.documents[inline]
                .terminal
                .as_ref()
                .unwrap()
                .session
                .is_some()
        );
        assert_eq!(app.documents[menu].group, upper);
        assert!(app.dock.tree.contains(lower));

        app.settings.font = "Consolas".into();
        app.settings.points = 11;
        app.apply_preferences();
        assert!(app.terminal.fixed_pitch);
        let before = app.documents[menu]
            .terminal
            .as_ref()
            .unwrap()
            .screen
            .shape();
        app.settings.font = "Arial".into();
        app.settings.points = 22;
        app.apply_preferences();
        assert!(!app.terminal.fixed_pitch);
        let after = app.documents[menu]
            .terminal
            .as_ref()
            .unwrap()
            .screen
            .shape();
        assert!(after.0 < before.0 && after.1 < before.1);

        for (input, shell) in [
            ("PowerShell", Shell::PowerShell),
            ("CMD", Shell::CommandPrompt),
        ] {
            app.add_browser(folder.clone(), false)?;
            let search = app.active.unwrap();
            let browser = app.documents[search].browser.as_ref().unwrap();
            let (query, list) = (browser.query, browser.list);
            title(query, input);
            app.browse_input(query);
            assert_eq!(send(list, LB_GETCOUNT, 0, 0), 1);
            if shell == Shell::PowerShell {
                assert!(app.browser_key(query, 13, false));
            } else {
                app.browse_row(list, 0, false, false)?;
            }
            assert_eq!(app.active, Some(search));
            assert_eq!(
                app.documents[search].terminal.as_ref().unwrap().saved(),
                (shell.saved(), folder.clone())
            );
        }

        unsafe { DestroyWindow(app.window) };
        Ok(())
    }

    #[test]
    fn switching_and_closing_workspace_clear_all_tabs() -> io::Result<()> {
        let _ole = Ole::init()?;
        let mut app = workbench("MakerWorkspaceTerminalTest")?;
        let directory =
            std::env::temp_dir().join(format!("maker-workspace-{}", std::process::id()));
        let first = directory.join("workspace one");
        let second = directory.join("workspace two");
        for path in [&first, &second] {
            fs::create_dir_all(path)?;
        }
        let files = [first.join("first.txt"), second.join("second.txt")];
        for path in &files {
            fs::write(path, "workspace file")?;
        }
        let open_tabs = |app: &mut App, path: &Path| -> io::Result<Vec<Handle>> {
            app.open_path(path)?;
            app.new_browser()?;
            app.terminal_command(NEW)?;
            assert_eq!(app.documents.len(), 3);
            assert_eq!(app.editor_groups().len(), 2);
            Ok(app.documents.iter().map(|doc| doc.editor).collect())
        };

        app.load_folder(first.clone())?;
        let original = open_tabs(&mut app, &files[0])?;
        app.perform(REFRESH)?;
        assert!(app.load_folder(first.join("missing")).is_err());
        assert_eq!(app.root.as_deref(), Some(first.as_path()));
        assert!(app.documents.iter().map(|doc| doc.editor).eq(original));

        app.load_folder(second.clone())?;
        assert_eq!(app.root.as_deref(), Some(second.as_path()));
        assert_eq!(app.files, [files[1].clone()]);
        assert!(app.documents.is_empty());
        assert!(app.active.is_none());
        assert_eq!(app.editor_groups(), [0]);

        open_tabs(&mut app, &files[1])?;
        let tab = app.documents[app.active.unwrap()]
            .terminal
            .as_ref()
            .unwrap();
        assert_eq!(tab.directory(), second.as_path());
        let session = tab.session.as_ref().expect("workspace shell started");
        let expected = format!("\x1b]9;9;{}\x07", second.display());
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut output = Vec::new();
        while !String::from_utf8_lossy(&output).contains(&expected) {
            match session
                .output
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                Ok(Event::Data(bytes)) => output.extend(bytes),
                Ok(Event::Error(error)) => panic!("PowerShell: {error}"),
                Ok(Event::Exit(code)) => panic!("PowerShell exited with {code}"),
                Err(error) => panic!("PowerShell did not report {}: {error}", second.display()),
            }
        }
        app.perform(CLOSE_FOLDER)?;
        assert!(app.root.is_none());
        assert!(app.files.is_empty());
        assert!(app.documents.is_empty());
        assert!(app.active.is_none());
        assert_eq!(app.editor_groups(), [0]);
        unsafe { DestroyWindow(app.window) };
        drop(app);
        for path in files {
            fs::remove_file(path)?;
        }
        let deadline = Instant::now() + Duration::from_secs(8);
        for path in [first, second, directory] {
            loop {
                match fs::remove_dir(&path) {
                    Ok(()) => break,
                    Err(error) if error.raw_os_error() == Some(32) && Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(())
    }
}
