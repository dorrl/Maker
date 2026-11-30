mod links;
mod pty;
mod screen;

use super::*;
use crate::text::TerminalDock;
use motion::{Area, Effect, Key};
use panes::PaneTree;
use pty::{Event, Session, Shell, Size};
use screen::{Ink, Screen, Style};

pub(super) const TOGGLE: usize = 140;
pub(super) const NEW: usize = 141;
pub(super) const NEW_CMD: usize = 142;
pub(super) const DOCK_BOTTOM: usize = 143;
pub(super) const DOCK_LEFT: usize = 144;
pub(super) const DOCK_RIGHT: usize = 145;
pub(super) const CLOSE_TAB: usize = 146;
pub(super) const DOCK_SIDEBAR: usize = 410;
pub(super) const SPLIT_TAB: usize = 434;
pub(super) const CLOSE_SPLIT: usize = 436;
pub(super) const MENU: usize = 147;
pub(super) const TIMER: usize = 3;
pub(super) const RESIZE_TIMER: usize = 13;
pub(super) const HEADER: usize = 340;
pub(super) const BODY: usize = 341;
pub(super) const SECOND_BODY: usize = 435;
const DIVIDER: usize = 342;
const EXTRA_BODY: usize = 20_000;
pub(super) const MAX_SPLIT_PANES: usize = 128;
const HEADER_ACTIONS: i32 = 5;
const CLASS: &str = "MakerTerminalPanel";
const WM_CHAR: u32 = 0x0102;
const WM_SETFOCUS: u32 = 7;
const WM_KILLFOCUS: u32 = 8;
const WM_RBUTTONUP: u32 = 0x0205;
const IDC_IBEAM: usize = 32513;
const IDC_HAND: usize = 32649;

type CellPos = (usize, usize);

pub(super) struct Tab {
    label: String,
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
}

#[derive(Default)]
pub(super) struct SavedPanel {
    pub(super) visible: bool,
    pub(super) active: usize,
    pub(super) tabs: Vec<(u8, PathBuf)>,
    pub(super) panes: Vec<usize>,
    pub(super) layout: Option<PaneTree>,
}

impl Tab {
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

    fn send(&mut self, bytes: Vec<u8>) {
        if let Some(session) = &self.session {
            session.clear_prompt();
            session.send(bytes);
            self.scroll = 0;
            self.selection = None;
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
struct PanelDrag {
    anchor: Point,
    dock: TerminalDock,
    value: i32,
}

#[derive(Clone, Copy)]
enum BodyDrag {
    Text(CellPos),
    History,
}

pub(super) struct Panel {
    header: Handle,
    bodies: Vec<Handle>,
    divider: Handle,
    pub(super) visible: bool,
    area: Rect,
    body_area: Rect,
    font: Handle,
    cell: Point,
    tabs: Vec<Tab>,
    active: usize,
    pane_tabs: Vec<usize>,
    split_layout: Option<PaneTree>,
    next_number: u64,
    first_tab: usize,
    hover: Option<Point>,
    tab_drag: Option<(usize, Point, bool)>,
    divider_hover: bool,
    panel_drag: Option<PanelDrag>,
    pending_resize: Option<Point>,
    body_drag: Option<BodyDrag>,
    body_hover: Option<(Handle, Point)>,
    high_surrogate: Option<u16>,
}

impl Drop for Panel {
    fn drop(&mut self) {
        if self.font != 0 {
            unsafe {
                DeleteObject(self.font);
            }
        }
    }
}

impl Panel {
    pub(super) fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub(super) fn is_split(&self) -> bool {
        self.pane_tabs.len() > 1
    }

    pub(super) fn saved(&self) -> SavedPanel {
        SavedPanel {
            visible: self.visible,
            active: self.active,
            tabs: self
                .tabs
                .iter()
                .take(500)
                .map(|tab| {
                    (
                        u8::from(matches!(tab.shell, Shell::CommandPrompt)),
                        tab.directory.clone(),
                    )
                })
                .collect(),
            panes: self
                .pane_tabs
                .iter()
                .copied()
                .filter(|&index| index < 500)
                .collect(),
            layout: self
                .split_layout
                .clone()
                .filter(|_| self.pane_tabs.iter().all(|&index| index < 500)),
        }
    }
    pub(super) fn new(window: Handle) -> io::Result<Self> {
        Ok(Self {
            header: child(
                window,
                HEADER,
                CLASS,
                crate::i18n::text("ui.terminal.tab"),
                0,
            )?,
            bodies: vec![Self::create_body(window, 0)?],
            divider: child(
                window,
                DIVIDER,
                CLASS,
                crate::i18n::text("ui.terminal.divider"),
                0,
            )?,
            visible: false,
            area: Rect::default(),
            body_area: Rect::default(),
            font: 0,
            cell: Point { x: 8, y: 18 },
            tabs: Vec::new(),
            active: 0,
            pane_tabs: Vec::new(),
            split_layout: None,
            next_number: 0,
            first_tab: 0,
            hover: None,
            tab_drag: None,
            divider_hover: false,
            panel_drag: None,
            pending_resize: None,
            body_drag: None,
            body_hover: None,
            high_surrogate: None,
        })
    }

    pub(super) fn font(&mut self, dpi: i32) {
        let font = named_font("Consolas", 15 * dpi / 96);
        if self.font != 0 {
            unsafe {
                DeleteObject(self.font);
            }
        }
        self.font = font;
        let measured = cell_size(self.bodies[0], font);
        self.cell = Point {
            x: measured.x.max(1),
            y: (measured.y + dpi / 96).max(1),
        };
    }

    pub(super) fn body(&self) -> Handle {
        self.bodies[self.active_pane()]
    }

    pub(super) fn pane_bodies(&self) -> impl Iterator<Item = Handle> + '_ {
        self.bodies
            .iter()
            .copied()
            .take(self.pane_tabs.len().max(1))
    }

    fn active_pane(&self) -> usize {
        self.pane_tabs
            .iter()
            .position(|&index| index == self.active)
            .unwrap_or(0)
    }

    fn tab_at_body(&self, body: Handle) -> Option<usize> {
        self.bodies
            .iter()
            .zip(&self.pane_tabs)
            .find_map(|(&handle, &tab)| (handle == body).then_some(tab))
    }

    fn create_body(window: Handle, slot: usize) -> io::Result<Handle> {
        let id = match slot {
            0 => BODY,
            1 => SECOND_BODY,
            _ => EXTRA_BODY + slot,
        };
        child(window, id, CLASS, i18n::text("ui.terminal"), WS_TABSTOP)
    }

    fn add_pane(&mut self, window: Handle, after: usize, tab: usize) -> io::Result<()> {
        self.ensure_body(window)?;
        self.pane_tabs.insert(after + 1, tab);
        Ok(())
    }

    fn ensure_body(&mut self, window: Handle) -> io::Result<()> {
        if self.pane_tabs.len() == self.bodies.len() {
            self.bodies
                .push(Self::create_body(window, self.bodies.len())?);
        }
        Ok(())
    }

    fn pane_width(&self, dpi: i32) -> i32 {
        (if self.pane_tabs.len() > 2 { 220 } else { 180 }) * dpi / 96
    }

    fn pane_geometry(&self, dpi: i32) -> Vec<Rect> {
        let gap = 3 * dpi / 96;
        if let Some(layout) = &self.split_layout {
            let mut slots = vec![Rect::default(); self.pane_tabs.len()];
            for (slot, rect) in layout.layout(self.body_area, gap).panes {
                slots[slot] = rect;
            }
            slots
        } else {
            pane_rectangles(
                self.body_area,
                self.pane_tabs.len().max(1),
                self.pane_width(dpi),
                gap,
            )
        }
    }

    fn split_pane(
        &mut self,
        window: Handle,
        slot: usize,
        tab: usize,
        side: dock::Destination,
        dpi: i32,
    ) -> io::Result<()> {
        if self.pane_tabs.len() >= MAX_SPLIT_PANES {
            return Err(io::Error::other(i18n::text("terminal.pane_limit")));
        }
        self.ensure_body(window)?;
        let preferred_width = self.pane_width(dpi);
        let slots = self.pane_tabs.len();
        let width = self.body_area.width();
        let layout = self
            .split_layout
            .get_or_insert_with(|| grid_pane_tree(width, slots, preferred_width, 3 * dpi / 96));
        let divider = (0..MAX_SPLIT_PANES)
            .find(|&id| !layout.has_divider(id))
            .expect("a divider is available for the new pane");
        let stacked = matches!(side, dock::Destination::Top | dock::Destination::Bottom);
        let after = matches!(side, dock::Destination::Right | dock::Destination::Bottom);
        assert!(layout.split(slot, slots, divider, stacked, after));
        self.pane_tabs.push(tab);
        Ok(())
    }

    fn remove_pane(&mut self, slot: usize) {
        self.pane_tabs.remove(slot);
        if self.pane_tabs.len() < 2 {
            self.split_layout = None;
        } else if let Some(layout) = &mut self.split_layout {
            layout.remove(slot);
            layout.remap_panes(&|index| index - usize::from(index > slot));
        }
    }

    fn select_tab(&mut self, index: usize) {
        if self.pane_tabs.is_empty() {
            self.pane_tabs.push(index);
        } else if !self.pane_tabs.contains(&index) {
            let slot = self.active_pane();
            self.pane_tabs[slot] = index;
        }
        self.active = index;
    }

    fn active(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }
    fn active_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active)
    }

    fn inner_size(&self, dpi: i32) -> Size {
        self.pane_size(self.body(), dpi)
    }

    fn pane_size(&self, body: Handle, dpi: i32) -> Size {
        let rect = bounds(body);
        Size::new(
            (rect.width() - 26 * dpi / 96) / self.cell.x,
            (rect.height() - 12 * dpi / 96 - self.pane_title_height(rect, dpi)) / self.cell.y,
        )
    }

    fn pane_title_height(&self, rect: Rect, dpi: i32) -> i32 {
        if self.is_split() && rect.height() >= 78 * dpi / 96 {
            17 * dpi / 96
        } else {
            0
        }
    }

    fn controls(&self, rect: Rect, dpi: i32) -> (i32, i32, i32) {
        let action = (29 * dpi / 96).min(rect.width() / HEADER_ACTIONS).max(1);
        let name = if rect.width() >= 359 * dpi / 96 {
            68 * dpi / 96
        } else {
            0
        };
        let tabs = rect
            .width()
            .saturating_sub(HEADER_ACTIONS * action + name)
            .max(0);
        (name, tabs, action)
    }

    fn tab_width(&self, rect: Rect, dpi: i32) -> (i32, usize) {
        let (_, room, _) = self.controls(rect, dpi);
        let width = (room / self.tabs.len().max(1) as i32).clamp(94 * dpi / 96, 146 * dpi / 96);
        (width, (room / width).max(1) as usize)
    }

    fn reveal_tab(&mut self, dpi: i32) {
        let (_, visible) = self.tab_width(bounds(self.header), dpi);
        if self.active < self.first_tab {
            self.first_tab = self.active;
        }
        if self.active >= self.first_tab + visible {
            self.first_tab = self.active + 1 - visible;
        }
        self.first_tab = self.first_tab.min(self.tabs.len().saturating_sub(visible));
    }
}

fn pane_rows(
    width: i32,
    count: usize,
    preferred_width: i32,
    gap: i32,
) -> impl ExactSizeIterator<Item = usize> {
    let columns = ((width + gap) / (preferred_width + gap)).max(1) as usize;
    let rows = count.div_ceil(columns);
    (0..rows).map(move |row| count / rows + usize::from(row < count % rows))
}

fn grid_pane_tree(width: i32, count: usize, preferred_width: i32, gap: i32) -> PaneTree {
    fn even_tree(
        nodes: &mut impl Iterator<Item = PaneTree>,
        count: usize,
        stacked: bool,
        divider: &mut usize,
    ) -> PaneTree {
        if count == 1 {
            return nodes.next().expect("one node per pane or row");
        }
        let first_count = count / 2;
        let first = even_tree(nodes, first_count, stacked, divider);
        let second = even_tree(nodes, count - first_count, stacked, divider);
        let id = *divider;
        *divider += 1;
        PaneTree::Split {
            divider: id,
            stacked,
            ratio: (100 * first_count / count) as i32,
            first: Box::new(first),
            second: Box::new(second),
        }
    }

    let mut panes = (0..count).map(PaneTree::new);
    let mut divider = 0;
    let rows: Vec<_> = pane_rows(width, count, preferred_width, gap)
        .map(|columns| even_tree(&mut panes, columns, false, &mut divider))
        .collect();
    let count = rows.len();
    even_tree(&mut rows.into_iter(), count, true, &mut divider)
}

fn pane_rectangles(area: Rect, count: usize, preferred_width: i32, gap: i32) -> Vec<Rect> {
    let columns_in_row = pane_rows(area.width(), count, preferred_width, gap);
    let rows = columns_in_row.len();
    let segment = |start: i32, extent: i32, divisions: usize, index: usize| {
        let divisions = divisions as i64;
        let index = index as i64;
        let gap = i64::from(gap).min(i64::from(extent) / divisions);
        let content = i64::from(extent) - gap * (divisions - 1);
        let offset = content * index / divisions;
        let length = content * (index + 1) / divisions - offset;
        (start + (offset + gap * index) as i32, length as i32)
    };
    let mut panes = Vec::with_capacity(count);
    for (row, columns) in columns_in_row.enumerate() {
        let (top, height) = segment(area.top, area.height(), rows, row);
        for column in 0..columns {
            let (left, width) = segment(area.left, area.width(), columns, column);
            panes.push(Rect::from_size(left, top, width, height));
        }
    }
    panes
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
    let id = unsafe { GetDlgCtrlID(window) } as usize;
    let is_body = id != DIVIDER && id != HEADER;
    match msg {
        WM_PAINT | WM_PRINTCLIENT => {
            let draw = |dc, rect| {
                if let Some(palette) = PAINT.get() {
                    if with_app(|app| app.paint_terminal(id, window, dc, rect, palette)).is_none() {
                        fill_color(
                            dc,
                            rect,
                            if is_body {
                                palette.terminal_rgb
                            } else {
                                palette.chrome_rgb
                            },
                        );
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
        WM_SETCURSOR if id != HEADER => {
            if is_body {
                let ctrl = unsafe { GetKeyState(0x11) < 0 };
                let id = if ctrl && let Some(point) = cursor_position() {
                    with_app(|app| {
                        app.terminal_text_cursor(window, map_point(0, window, point), ctrl)
                    })
                    .unwrap_or(IDC_IBEAM)
                } else {
                    IDC_IBEAM
                };
                cursor(id);
            } else {
                let dock =
                    with_app(|app| app.settings.terminal_dock).unwrap_or(TerminalDock::Bottom);
                cursor(if dock == TerminalDock::Bottom {
                    32645
                } else {
                    32644
                });
            }
            return 1;
        }
        WM_CHAR if is_body => {
            with_app(|app| {
                if app.select_terminal_body(window) {
                    app.terminal_char(wp as u16);
                }
            });
            return 0;
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            if msg == WM_SETFOCUS && is_body {
                with_app(|app| app.select_terminal_body(window));
            }
            repaint(window);
        }
        WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK
        | WM_MBUTTONDOWN | WM_MOUSEWHEEL | WM_CAPTURECHANGED | WM_RBUTTONUP => {
            with_app(|app| app.terminal_mouse(id, window, msg, wp, Point::packed(lp)));
            return 0;
        }
        _ => {}
    }
    unsafe { DefWindowProcW(window, msg, wp, lp) }
}

impl App {
    fn terminal_text_cursor(&self, body: Handle, point: Point, ctrl: bool) -> usize {
        if ctrl && self.terminal.body_drag.is_none() && self.terminal_link_at(body, point).is_some()
        {
            IDC_HAND
        } else {
            IDC_IBEAM
        }
    }

    pub(super) fn refresh_terminal_cursor(&self) {
        if let Some(point) = cursor_position() {
            let body = window_from_screen_point(point);
            if self.terminal.pane_bodies().any(|pane| pane == body) && is_shown(body) {
                let ctrl = unsafe { GetKeyState(0x11) < 0 };
                cursor(self.terminal_text_cursor(body, map_point(0, body, point), ctrl));
            }
        }
    }

    pub(super) fn rebase_terminal_paths(&mut self, rebase: impl Fn(&Path) -> Option<PathBuf>) {
        for tab in &mut self.terminal.tabs {
            if let Some(path) = rebase(&tab.directory) {
                tab.directory = path;
            }
        }
    }
    pub(super) fn restore_terminal(&mut self, state: SavedPanel) {
        let mut restored = Vec::with_capacity(state.tabs.len());
        for (shell, directory) in state.tabs {
            let shell = if shell == 1 {
                Shell::CommandPrompt
            } else {
                Shell::PowerShell
            };
            if directory.is_dir() {
                restored.push(Some(self.terminal.tabs.len()));
                self.push_terminal(shell, directory, true);
            } else {
                restored.push(None);
            }
        }
        if self.terminal.tabs.is_empty() {
            return;
        }
        self.terminal.visible = state.visible;
        let active = restored
            .get(state.active)
            .copied()
            .flatten()
            .unwrap_or_else(|| state.active.min(self.terminal.tabs.len() - 1));
        let mut slots = vec![None; state.panes.len()];
        for (slot, index) in state.panes.into_iter().enumerate() {
            let Some(index) = restored.get(index).copied().flatten() else {
                continue;
            };
            if self.terminal.pane_tabs.contains(&index) {
                continue;
            }
            if self.terminal.ensure_body(self.window).is_err() {
                break;
            }
            slots[slot] = Some(self.terminal.pane_tabs.len());
            self.terminal.pane_tabs.push(index);
        }
        if let Some(mut tree) = state.layout
            && self.terminal.is_split()
        {
            for (slot, current) in slots.iter().enumerate() {
                if current.is_none() {
                    tree.remove(slot);
                }
            }
            tree.remap_panes(&|slot| slots[slot].expect("missing terminal panes were removed"));
            self.terminal.split_layout = Some(tree);
        }
        self.terminal.select_tab(active);
        self.layout();
        self.activate_terminal(active);
    }

    fn terminal_edge(&self, dock: TerminalDock) -> TerminalDock {
        if dock == TerminalDock::Sidebar {
            if self.settings.sidebar_right {
                TerminalDock::Right
            } else {
                TerminalDock::Left
            }
        } else {
            dock
        }
    }

    pub(super) fn terminal_sidebar_panel(&self) -> Rect {
        self.terminal_panel_geometry(self.terminal.area, TerminalDock::Sidebar)
            .0
    }

    pub(super) fn editor_drop_header(&self) -> Rect {
        let area = if self.terminal.visible {
            self.terminal_panel_geometry(self.terminal.area, self.settings.terminal_dock)
                .2
        } else {
            self.terminal.area
        };
        Rect {
            bottom: (area.top + self.px(34)).min(area.bottom),
            ..area
        }
    }

    pub(super) fn terminal_drop_header(&self) -> Rect {
        let mut area = self.terminal.area;
        let panel = if self.detached && self.documents.is_empty() {
            area
        } else {
            if self.settings.terminal_dock == TerminalDock::Sidebar && !self.sidebar {
                let sidebar = self.sidebar_size(bounds(self.window).width()) + self.px(7);
                if self.settings.sidebar_right {
                    area.right = (area.right - sidebar).max(area.left);
                } else {
                    area.left = (area.left + sidebar).min(area.right);
                }
            }
            self.terminal_panel_geometry(area, self.settings.terminal_dock)
                .0
        };
        Rect {
            bottom: (panel.top + self.px(31)).min(panel.bottom),
            ..panel
        }
    }

    fn dock_terminal_beside_sidebar(&mut self) -> io::Result<()> {
        self.sidebar = true;
        self.settings.terminal_dock = TerminalDock::Sidebar;
        if self.terminal.is_empty() {
            self.add_terminal(Shell::PowerShell)?;
        } else {
            self.terminal.visible = true;
            self.layout();
            self.activate_terminal(self.terminal.active);
        }
        self.settings.save()
    }

    fn terminal_panel_geometry(&self, area: Rect, dock: TerminalDock) -> (Rect, Rect, Rect) {
        let edge = self.terminal_edge(dock);
        let extent = if edge == TerminalDock::Bottom {
            area.height()
        } else {
            area.width()
        };
        let divider = self.px(6).min(extent);
        let size = self.terminal_extent(edge, area).min(extent - divider);
        match edge {
            TerminalDock::Bottom => {
                let split = area.bottom - size;
                (
                    Rect { top: split, ..area },
                    Rect::from_size(area.left, split - divider, area.width(), divider),
                    Rect {
                        bottom: split - divider,
                        ..area
                    },
                )
            }
            TerminalDock::Left => {
                let split = area.left + size;
                (
                    Rect {
                        right: split,
                        ..area
                    },
                    Rect::from_size(split, area.top, divider, area.height()),
                    Rect {
                        left: split + divider,
                        ..area
                    },
                )
            }
            TerminalDock::Right => {
                let split = area.right - size;
                (
                    Rect {
                        left: split,
                        ..area
                    },
                    Rect::from_size(split - divider, area.top, divider, area.height()),
                    Rect {
                        right: split - divider,
                        ..area
                    },
                )
            }
            TerminalDock::Sidebar => unreachable!("sidebar dock resolves to a window edge"),
        }
    }

    pub(super) fn terminal_layout(&mut self, area: Rect) -> Rect {
        self.terminal.area = area;
        if !self.terminal.visible {
            for handle in [self.terminal.header, self.terminal.divider]
                .into_iter()
                .chain(self.terminal.bodies.iter().copied())
            {
                show(handle, false);
            }
            return area;
        }
        let fills_window = self.detached && self.documents.is_empty();
        let (panel, edge, editor) = if fills_window {
            (
                area,
                Rect::default(),
                Rect::from_size(area.left, area.top, 0, 0),
            )
        } else {
            self.terminal_panel_geometry(area, self.settings.terminal_dock)
        };
        let header = self.px(31).min(panel.height());
        place(
            self.terminal.header,
            panel.left,
            panel.top,
            panel.width(),
            header,
        );
        self.terminal.body_area = Rect {
            top: panel.top + header,
            ..panel
        };
        let panes = self.terminal.pane_geometry(self.dpi);
        show(self.terminal.header, panel.width() > 0 && header > 0);
        for (slot, &body) in self.terminal.bodies.iter().enumerate() {
            let pane = panes
                .get(slot)
                .copied()
                .filter(|pane| pane.width() > 0 && pane.height() > 0);
            if let Some(pane) = pane {
                place(body, pane.left, pane.top, pane.width(), pane.height());
            }
            show(body, pane.is_some());
        }
        if edge.width() > 0 && edge.height() > 0 {
            show_overlay(self.terminal.divider, edge);
        } else {
            show(self.terminal.divider, false);
        }
        editor
    }

    pub(super) fn update_terminal_geometry(&mut self) {
        if !self.terminal.visible {
            return;
        }
        let rect = bounds(self.terminal.header);
        let (_, _, width) = self.terminal.controls(rect, self.dpi);
        for (slot, key) in [
            "ui.new.powershell.tab",
            "terminal.split",
            "terminal.close_split",
            match self.settings.terminal_dock {
                TerminalDock::Bottom => "ui.dock.on.the.right",
                TerminalDock::Right => "ui.dock.on.the.left",
                TerminalDock::Left => "terminal.dock_sidebar",
                TerminalDock::Sidebar => "ui.dock.at.bottom",
            },
            "ui.hide.terminal",
        ]
        .into_iter()
        .enumerate()
        {
            let cell = Rect::from_size(
                rect.right - (HEADER_ACTIONS - slot as i32) * width,
                0,
                width,
                rect.height(),
            );
            self.chrome
                .tips
                .region(self.terminal.header, slot, cell, i18n::text(key));
        }
        self.terminal.reveal_tab(self.dpi);
        if self.terminal.panel_drag.is_none() {
            for slot in 0..self.terminal.pane_tabs.len() {
                let body = self.terminal.bodies[slot];
                if !is_shown(body) {
                    continue;
                }
                let index = self.terminal.pane_tabs[slot];
                let size = self.terminal.pane_size(body, self.dpi);
                if self.terminal.tabs[index].screen.shape()
                    != (size.cols as usize, size.rows as usize)
                {
                    repaint(body);
                }
                self.resize_terminal_tab(index, size);
            }
        }
    }

    fn terminal_extent(&self, dock: TerminalDock, area: Rect) -> i32 {
        let height = dock == TerminalDock::Bottom;
        let extent = if height { area.height() } else { area.width() };
        let preferred = self.px(if height {
            self.settings.terminal_height
        } else {
            self.settings.terminal_width
        });
        let min = self.px(if height { 112 } else { 196 });
        let remaining = self.px(if height { 105 } else { 170 });
        let max = (extent - remaining).max(0).max(extent / 2);
        preferred.clamp(min.min(max), max)
    }

    pub(super) fn terminal_command(&mut self, id: usize) -> io::Result<()> {
        match id {
            TOGGLE if self.terminal.visible => self.hide_terminal(),
            TOGGLE if self.settings.terminal_dock == TerminalDock::Sidebar => {
                self.dock_terminal_beside_sidebar()?
            }
            DOCK_SIDEBAR => self.dock_terminal_beside_sidebar()?,

            TOGGLE if !self.terminal.tabs.is_empty() => {
                self.terminal.visible = true;
                self.layout();
                self.activate_terminal(self.terminal.active);
            }
            TOGGLE | NEW => self.add_terminal(Shell::PowerShell)?,
            NEW_CMD => self.add_terminal(Shell::CommandPrompt)?,
            CLOSE_TAB => self.close_terminal_tab(self.terminal.active),
            SPLIT_TAB => self.split_terminal()?,
            CLOSE_SPLIT => self.close_terminal_pane(),
            DOCK_BOTTOM | DOCK_LEFT | DOCK_RIGHT => {
                self.settings.terminal_dock = match id {
                    DOCK_LEFT => TerminalDock::Left,
                    DOCK_RIGHT => TerminalDock::Right,
                    _ => TerminalDock::Bottom,
                };
                self.layout();
                self.settings.save()?;
            }
            _ => {}
        }
        Ok(())
    }

    fn split_terminal(&mut self) -> io::Result<()> {
        if self.terminal.tabs.is_empty() {
            self.add_terminal(Shell::PowerShell)?;
        }
        let tab = self
            .terminal
            .active()
            .expect("terminal split has a source tab");
        let (shell, directory) = (tab.shell, tab.directory.clone());
        let after = self.terminal.active_pane();
        let index = self.terminal.tabs.len();
        if self.terminal.split_layout.is_some() {
            let rect = bounds(self.terminal.body());
            let side = if rect.width() >= rect.height() {
                dock::Destination::Right
            } else {
                dock::Destination::Bottom
            };
            self.terminal
                .split_pane(self.window, after, index, side, self.dpi)?;
        } else {
            self.terminal.add_pane(self.window, after, index)?;
        }
        self.push_terminal(shell, directory, true);
        self.terminal.select_tab(index);
        self.terminal.visible = true;
        self.layout();
        self.activate_new_terminal();
        Ok(())
    }

    fn close_terminal_pane(&mut self) {
        if self.terminal.is_split() {
            let slot = self.terminal.active_pane();
            self.terminal.remove_pane(slot);
            let index = self.terminal.pane_tabs[slot.min(self.terminal.pane_tabs.len() - 1)];
            self.terminal.select_tab(index);
            self.layout();
            self.activate_terminal(index);
        }
    }

    fn add_terminal(&mut self, shell: Shell) -> io::Result<()> {
        let directory = self
            .root
            .clone()
            .or_else(|| {
                self.active
                    .and_then(|index| self.documents[index].path.as_deref())
                    .and_then(Path::parent)
                    .map(Path::to_owned)
            })
            .map_or_else(std::env::current_dir, Ok)?;
        if self.settings.terminal_dock == TerminalDock::Sidebar {
            self.sidebar = true;
        }
        self.terminal.visible = true;
        self.layout();
        self.push_terminal(shell, directory, true);
        self.activate_new_terminal();
        Ok(())
    }

    pub(super) fn open_task_terminal(
        &mut self,
        directory: PathBuf,
        label: &str,
        script: String,
    ) -> io::Result<()> {
        let command = build::in_directory(&directory, &script)?;
        let ready =
            |tab: &Tab| tab.can_reuse && tab.session.as_ref().is_some_and(Session::at_prompt);
        let existing = self
            .terminal
            .active()
            .filter(|tab| ready(tab))
            .map(|_| self.terminal.active)
            .or_else(|| self.terminal.tabs.iter().position(ready));
        if let Some(index) = existing {
            let tab = &mut self.terminal.tabs[index];
            let session = tab.session.as_ref().expect("ready PowerShell session");
            session.clear_prompt();
            if session.send(format!("{command}\r").into_bytes()) {
                tab.scroll = 0;
                tab.selection = None;
                self.terminal.visible = true;
                self.layout();
                self.activate_terminal(index);
                return Ok(());
            }
        }
        if self.settings.terminal_dock == TerminalDock::Sidebar {
            self.sidebar = true;
        }
        self.terminal.visible = true;
        self.layout();
        let shell = Shell::PowerShell;
        let size = self.terminal.inner_size(self.dpi);
        let session = Session::start(shell, directory.clone(), size, Some(command))?;
        self.push_terminal(shell, directory, false);
        let index = self.terminal.tabs.len() - 1;
        let tab = &mut self.terminal.tabs[index];
        tab.label = format!("{label} {}", self.terminal.next_number);
        tab.session = Some(session);
        unsafe {
            SetTimer(self.window, TIMER, 42, 0);
        }
        self.activate_new_terminal();
        Ok(())
    }

    fn push_terminal(&mut self, shell: Shell, directory: PathBuf, pending: bool) {
        let size = self.terminal.inner_size(self.dpi);
        self.terminal.next_number += 1;
        let mut screen = Screen::new(size.cols as usize, size.rows as usize);
        screen.set_directory(directory.clone());
        self.terminal.tabs.push(Tab {
            label: format!("{} {}", shell.label(), self.terminal.next_number),
            shell,
            directory,
            pending,
            screen,
            session: None,
            can_reuse: true,
            selection: None,
            scroll: 0,
            link_revision: 0,
            links: RefCell::default(),
        });
    }

    fn activate_new_terminal(&mut self) {
        let index = self.terminal.tabs.len() - 1;
        self.activate_terminal(index);
        motion::open_tab(self.window, self.terminal.header, index);
    }

    fn activate_terminal(&mut self, index: usize) {
        let previous = self.terminal.active;
        self.terminal.select_tab(index);
        self.terminal.high_surrogate = None;
        self.terminal.body_drag = None;
        self.terminal.reveal_tab(self.dpi);
        if previous != index {
            for tab in [previous, index] {
                if let Some(rect) = self.terminal_tab_cell(tab) {
                    motion::animate(
                        self.window,
                        Key::item(self.terminal.header, tab, Effect::Selected),
                        Area::Rect(rect),
                        tab == previous,
                        tab == index,
                    );
                }
            }
        }
        let size = self.terminal.inner_size(self.dpi);
        self.resize_terminal_tab(index, size);
        self.focus_terminal();
        self.redraw_terminal();
        self.queue_session_save();
    }

    fn resize_terminal_tab(&mut self, index: usize, size: Size) {
        let visible = self.terminal.visible;
        if let Some(tab) = self.terminal.tabs.get_mut(index) {
            tab.resize(size);
            if visible && tab.pending {
                tab.pending = false;
                match Session::start(tab.shell, tab.directory.clone(), size, None) {
                    Ok(session) => {
                        tab.session = Some(session);
                        unsafe {
                            SetTimer(self.window, TIMER, 42, 0);
                        }
                    }
                    Err(error) => tab.screen.note(&error.to_string()),
                }
            }
        }
    }

    fn close_terminal_tab(&mut self, index: usize) {
        if index >= self.terminal.tabs.len() {
            return;
        }
        let closing_cell = self.terminal_tab_cell(index);
        self.terminal.tabs.remove(index);
        self.after_terminal_removed(index);
        if let Some(cell) = closing_cell {
            motion::close_tab(self.window, self.terminal.header, cell);
        }
    }

    fn detach_terminal(
        &mut self,
        index: usize,
        destination: Option<dock::DropTarget>,
    ) -> io::Result<()> {
        let sender = if destination.is_none() {
            Some(self.new_window_sender()?)
        } else {
            None
        };
        let tab = self.terminal.tabs.remove(index);
        let transfer = dock::Transfer::Terminal(Box::new(tab));
        let result = if let Some(target) = destination {
            target.send(transfer, None)
        } else {
            sender.unwrap().send(transfer).map_err(|error| error.0)
        };
        match result {
            Ok(()) => {
                self.after_terminal_removed(index);
                self.close_empty_after_move();
                Ok(())
            }
            Err(dock::Transfer::Terminal(tab)) => {
                self.terminal.tabs.insert(index, *tab);
                Err(io::Error::other(crate::i18n::text(
                    "ui.could.not.move.the.terminal.to.the",
                )))
            }
            Err(_) => unreachable!("only terminal transfers sent here"),
        }
    }

    pub(super) fn accept_terminal(&mut self, tab: Tab) {
        if self.settings.terminal_dock == TerminalDock::Sidebar {
            if self.detached && self.documents.is_empty() {
                self.settings.terminal_dock = TerminalDock::Bottom;
            } else {
                self.sidebar = true;
            }
        }
        self.terminal.visible = true;
        self.terminal.next_number += 1;
        self.terminal.tabs.push(tab);
        self.layout();
        self.activate_new_terminal();
        unsafe {
            SetTimer(self.window, TIMER, 30, 0);
        }
    }

    fn after_terminal_removed(&mut self, index: usize) {
        motion::clear(self.terminal.header);
        let active = self.terminal.active;
        let slot = self.terminal.active_pane();
        if let Some(closing) = self.terminal.pane_tabs.iter().position(|&tab| tab == index) {
            self.terminal.remove_pane(closing);
        }
        for tab in &mut self.terminal.pane_tabs {
            *tab -= usize::from(*tab > index);
        }
        if self.terminal.tabs.is_empty() {
            self.terminal.active = 0;
            self.terminal.first_tab = 0;
            self.hide_terminal();
            unsafe {
                KillTimer(self.window, TIMER);
            }
        } else {
            let active = if active == index && !self.terminal.pane_tabs.is_empty() {
                self.terminal.pane_tabs[slot.min(self.terminal.pane_tabs.len() - 1)]
            } else {
                (active - usize::from(active > index)).min(self.terminal.tabs.len() - 1)
            };
            self.terminal.select_tab(active);
            self.layout();
            self.activate_terminal(active);
        }
        self.queue_session_save();
    }

    fn hide_terminal(&mut self) {
        self.terminal.visible = false;
        self.terminal.high_surrogate = None;
        self.layout();
        self.focus_editor();
        self.queue_session_save();
    }

    pub(super) fn focus_terminal(&self) {
        if self.terminal.visible {
            unsafe {
                SetFocus(self.terminal.body());
            }
        }
    }

    pub(super) fn redraw_terminal(&self) {
        if self.terminal.visible {
            repaint(self.terminal.header);
            for body in self.terminal.pane_bodies() {
                repaint(body);
            }
            repaint(self.terminal.divider);
        }
    }

    #[cfg(test)]
    pub(super) fn task_output_contains(&mut self, text: &str) -> bool {
        self.terminal_tick();
        let Some(tab) = self.terminal.active() else {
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

    #[cfg(test)]
    pub(super) fn verify_terminal_file_links(&mut self) -> io::Result<()> {
        let directory =
            std::env::temp_dir().join(format!("maker-terminal-link-{}", std::process::id()));
        fs::create_dir_all(&directory)?;
        let path = directory.join("한글.txt");
        fs::write(&path, "first\n한글 abc\n")?;
        self.terminal.visible = true;
        self.layout();
        self.push_terminal(Shell::PowerShell, directory.clone(), false);
        self.activate_new_terminal();
        self.terminal
            .active_mut()
            .unwrap()
            .screen
            .feed("한글.txt:2:4".as_bytes());
        let body = self.terminal.body();
        let point = self.terminal_text_origin(bounds(body));
        assert!(matches!(
            self.terminal_link_at(body, point),
            Some(links::Target::File {
                position: Some((2, 4)),
                ..
            })
        ));
        assert_eq!(self.terminal_text_cursor(body, point, true), IDC_HAND);
        assert_eq!(self.terminal_text_cursor(body, point, false), IDC_IBEAM);
        let non_link = Point {
            y: point.y + self.terminal.cell.y,
            ..point
        };
        assert_eq!(self.terminal_text_cursor(body, non_link, true), IDC_IBEAM);
        let palette = PAINT.get().unwrap();
        let underline_pixel = |app: &App| {
            let rect = bounds(body);
            let probe = Point {
                x: point.x,
                y: point.y + app.terminal.cell.y - 2,
            };
            rendered_pixel(probe, |dc| {
                app.paint_terminal_body(body, app.terminal.tab_at_body(body), dc, rect, palette);
            })
        };
        assert_ne!(underline_pixel(self)?, palette.accent);
        self.terminal_body_mouse(body, WM_MOUSEMOVE, 0, point);
        assert!(self.terminal.body_hover.is_some());
        assert_eq!(underline_pixel(self)?, palette.accent);
        self.terminal_body_mouse(body, WM_LBUTTONDOWN, 0x0008, point);
        assert!(!self.terminal.body_drag.is_some());
        let opened = self.active.unwrap();
        assert_eq!(self.find_open_path(&path), Some(opened));
        assert_eq!(selection(self.editor().unwrap()).start, 9);
        self.terminal_body_mouse(body, WM_MOUSELEAVE, 0, point);
        assert!(self.terminal.body_hover.is_none());
        assert_ne!(underline_pixel(self)?, palette.accent);
        self.close_terminal_tab(self.terminal.active);
        self.remove_document(opened, false);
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
                .terminal
                .active()
                .and_then(|tab| tab.session.as_ref())
                .is_some_and(Session::at_prompt)
        {
            assert!(
                std::time::Instant::now() < deadline,
                "EXE did not print in the task terminal"
            );
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        assert_eq!(self.terminal.tabs.len(), 1);
        assert!(
            self.terminal
                .active()
                .unwrap()
                .session
                .as_ref()
                .unwrap()
                .send(b"exit\r".to_vec())
        );
        while self.terminal.active().unwrap().session.is_some() {
            assert!(
                std::time::Instant::now() < deadline,
                "test PowerShell did not exit"
            );
            self.terminal_tick();
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        self.close_terminal_tab(self.terminal.active);
        self.show_files("");
        fs::remove_file(program)?;
        fs::remove_dir(directory)?;
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn verify_terminal_tab_drag(&mut self) -> io::Result<()> {
        assert!(self.terminal.is_empty());
        let (dock, height) = (self.settings.terminal_dock, self.settings.terminal_height);
        self.settings.terminal_dock = TerminalDock::Bottom;
        self.settings.terminal_height = 242;
        self.terminal.visible = true;
        for shell in [Shell::PowerShell, Shell::CommandPrompt, Shell::PowerShell] {
            self.push_terminal(shell, std::env::current_dir()?, false);
        }
        self.terminal.tabs[2]
            .screen
            .feed(b"original session output");
        let moved_label = self.terminal.tabs[2].label.clone();
        self.terminal.select_tab(0);
        self.layout();
        let header = self.terminal.header;
        let drag = |app: &mut App, index: usize, to: Point| {
            let cell = app.terminal_tab_cell(index).expect("visible terminal tab");
            let from = Point {
                x: cell.left + 10,
                y: cell.top + cell.height() / 2,
            };
            app.terminal_header_mouse(WM_LBUTTONDOWN, 0, from);
            app.terminal_header_mouse(WM_MOUSEMOVE, 0, to);
            assert!(is_shown(app.dock.guide));
            app.terminal_header_mouse(WM_LBUTTONUP, 0, to);
            assert!(!is_shown(app.dock.guide));
        };
        let first = self.terminal_tab_cell(0).unwrap();
        drag(
            self,
            2,
            Point {
                x: first.left + 2,
                y: 12,
            },
        );
        assert_eq!(self.terminal.tabs[0].label, moved_label);
        assert_eq!(self.terminal.active, 1);
        assert_eq!(self.terminal.pane_tabs, [1]);

        let pane = relative_rect(self.terminal.body(), header);
        drag(
            self,
            0,
            Point {
                x: pane.right - 4,
                y: pane.top + pane.height() / 2,
            },
        );
        assert_eq!(self.terminal.pane_tabs, [1, 0]);
        assert_eq!(self.terminal.active, 0);
        assert_eq!(self.terminal.tabs.len(), 3);
        let left = relative_rect(self.terminal.bodies[0], header);
        let right = relative_rect(self.terminal.bodies[1], header);
        assert!(left.right <= right.left && left.top == right.top);

        drag(
            self,
            2,
            Point {
                x: right.left + right.width() / 2,
                y: right.bottom - 4,
            },
        );
        assert_eq!(self.terminal.pane_tabs, [1, 0, 2]);
        let upper = relative_rect(self.terminal.bodies[1], header);
        let lower = relative_rect(self.terminal.bodies[2], header);
        assert!(upper.bottom <= lower.top && upper.left == lower.left);
        assert!(
            self.terminal.tabs[0]
                .screen
                .line(0)
                .unwrap()
                .iter()
                .map(|cell| cell.ch)
                .collect::<String>()
                .starts_with("original session output")
        );
        self.close_terminal_pane();
        assert_eq!(self.terminal.pane_tabs, [1, 0]);
        assert_eq!(self.terminal.tabs.len(), 3);
        for index in (0..3).rev() {
            self.close_terminal_tab(index);
        }
        self.settings.terminal_dock = dock;
        self.settings.terminal_height = height;
        Ok(())
    }

    pub(super) fn terminal_tick(&mut self) {
        let mut header_changed = false;
        let mut running = false;
        for (index, tab) in self.terminal.tabs.iter_mut().enumerate() {
            let was_running = tab.session.is_some();
            let changed = tab.drain();
            if changed && self.terminal.visible {
                if let Some(pane) = self
                    .terminal
                    .pane_tabs
                    .iter()
                    .position(|&visible| visible == index)
                {
                    repaint(self.terminal.bodies[pane]);
                }
            }
            header_changed |= was_running != tab.session.is_some();
            running |= tab.session.is_some();
        }
        if self.terminal.visible {
            if header_changed {
                repaint(self.terminal.header);
            }
        }
        if !running {
            unsafe {
                KillTimer(self.window, TIMER);
            }
        }
    }

    pub(super) fn terminal_key(&mut self, target: Handle, key: i32) -> bool {
        let down = |vk| unsafe { GetKeyState(vk) < 0 };
        let ctrl = down(0x11);
        let shift = down(0x10);
        let alt = down(0x12);
        if ctrl && !alt && key == 0xc0 {
            self.command(if shift { NEW } else { TOGGLE });
            return true;
        }
        if !self.select_terminal_body(target) {
            return false;
        }
        if ctrl && !alt {
            match key {
                0x73 => {
                    self.command(CLOSE_TAB);
                    return true;
                }
                9 if !self.terminal.tabs.is_empty() => {
                    let len = self.terminal.tabs.len();
                    let index = if shift {
                        self.terminal.active + len - 1
                    } else {
                        self.terminal.active + 1
                    };
                    self.activate_terminal(index % len);
                    return true;
                }
                0x43 if shift => {
                    self.copy_terminal();
                    return true;
                }
                0x56 => {
                    self.paste_terminal();
                    return true;
                }
                _ => {}
            }
        }
        if shift && matches!(key, 0x21 | 0x22) {
            let direction = if key == 0x21 { 1 } else { -1 };
            self.terminal_scroll(direction * 12);
            return true;
        }
        let Some(tab) = self.terminal.active_mut() else {
            return false;
        };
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
            0x2d if shift => {
                self.paste_terminal();
                return true;
            }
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
            repaint(self.terminal.body());
            return true;
        }
        false
    }

    fn select_terminal_body(&mut self, body: Handle) -> bool {
        let Some(index) = self.terminal.tab_at_body(body) else {
            return false;
        };
        if index != self.terminal.active {
            self.activate_terminal(index);
        }
        true
    }

    fn terminal_char(&mut self, unit: u16) {
        if (0xd800..=0xdbff).contains(&unit) {
            self.terminal.high_surrogate = Some(unit);
            return;
        }
        let high = self.terminal.high_surrogate.take();
        let value = if let Some(high) = high.filter(|_| (0xdc00..=0xdfff).contains(&unit)) {
            char::from_u32(
                0x10000 + ((u32::from(high) - 0xd800) << 10) + (u32::from(unit) - 0xdc00),
            )
        } else {
            char::from_u32(u32::from(unit))
        };
        if let Some(tab) = self.terminal.active_mut()
            && let Some(ch) = value
        {
            let ch = if ch == '\x08' { '\x7f' } else { ch };
            tab.send(ch.encode_utf8(&mut [0; 4]).as_bytes().to_vec());
            repaint(self.terminal.body());
        }
    }

    fn copy_terminal(&self) -> bool {
        let Some(text) = self.terminal.active().and_then(Tab::selected_text) else {
            return false;
        };
        copy_text(self.window, &text);
        true
    }

    fn paste_terminal(&mut self) {
        let Some(text) = clipboard_text(self.window) else {
            return;
        };
        let Some(tab) = self.terminal.active_mut() else {
            return;
        };
        let normalized = text
            .replace("\r\n", "\r")
            .replace('\n', "\r")
            .replace(['\x00', '\x1b'], "");
        if normalized.trim_end_matches('\r').contains('\r') {
            tab.can_reuse = false;
        }
        let paste = if tab.screen.bracketed_paste {
            let normalized = normalized.replace('\r', "\n");
            format!("\x1b[200~{normalized}\x1b[201~")
        } else {
            normalized
        };
        tab.send(paste.into_bytes());
        repaint(self.terminal.body());
    }

    fn terminal_scroll(&mut self, delta: i32) {
        if let Some(tab) = self.terminal.active_mut() {
            tab.scroll = (tab.scroll as i32 + delta).clamp(0, tab.screen.history() as i32) as usize;
            repaint(self.terminal.body());
        }
    }

    fn terminal_mouse(&mut self, id: usize, window: Handle, msg: u32, wp: usize, point: Point) {
        if msg == WM_MOUSEMOVE {
            watch_mouse(window);
        }
        match id {
            DIVIDER => self.terminal_divider_mouse(window, msg, point),
            HEADER => self.terminal_header_mouse(msg, wp, point),
            _ => self.terminal_body_mouse(window, msg, wp, point),
        }
    }

    fn terminal_divider_mouse(&mut self, window: Handle, msg: u32, point: Point) {
        let previous = self.terminal.divider_hover || self.terminal.panel_drag.is_some();
        let point = map_point(window, self.window, point);
        match msg {
            WM_LBUTTONDOWN => {
                let dock = self.settings.terminal_dock;
                self.terminal.panel_drag = Some(PanelDrag {
                    anchor: point,
                    dock,
                    value: self.terminal_extent(self.terminal_edge(dock), self.terminal.area),
                });
                unsafe { SetCapture(window) };
            }
            WM_MOUSEMOVE => {
                self.terminal.divider_hover = true;
                if self.terminal.panel_drag.is_some()
                    && self.terminal.pending_resize.replace(point).is_none()
                    && unsafe { SetTimer(self.window, RESIZE_TIMER, 16, 0) } == 0
                {
                    self.flush_terminal_resize();
                }
            }
            WM_LBUTTONUP | WM_CAPTURECHANGED if self.terminal.panel_drag.is_some() => {
                if msg == WM_LBUTTONUP {
                    self.terminal.pending_resize = Some(point);
                }
                self.flush_terminal_resize();
                self.terminal.panel_drag = None;
                self.update_terminal_geometry();
                if msg == WM_LBUTTONUP {
                    unsafe { ReleaseCapture() };
                }
                self.save_sidebar_settings();
            }
            WM_LBUTTONDBLCLK => {
                let defaults = Settings::default();
                self.settings.terminal_height = defaults.terminal_height;
                self.settings.terminal_width = defaults.terminal_width;
                self.layout();
                self.save_sidebar_settings();
            }
            WM_MOUSELEAVE => self.terminal.divider_hover = false,
            _ => {}
        }
        let next = self.terminal.divider_hover || self.terminal.panel_drag.is_some();
        if previous != next {
            motion::animate(
                self.window,
                Key::control(window, Effect::Hover),
                Area::Control,
                previous,
                next,
            );
        }
    }

    pub(super) fn flush_terminal_resize(&mut self) {
        let Some(point) = self.terminal.pending_resize.take() else {
            return;
        };
        unsafe { KillTimer(self.window, RESIZE_TIMER) };
        let Some(drag) = self.terminal.panel_drag else {
            return;
        };
        let area = self.terminal.area;
        let x = point.x - area.left;
        let y = point.y - area.top;
        let dx = point.x - drag.anchor.x;
        let dy = point.y - drag.anchor.y;
        let target = if drag.dock == TerminalDock::Sidebar {
            TerminalDock::Sidebar
        } else if drag.dock != TerminalDock::Bottom && dy > self.px(72) && y > area.height() * 4 / 5
        {
            TerminalDock::Bottom
        } else if drag.dock != TerminalDock::Left && x < area.width() / 6 && dx < -self.px(72) {
            TerminalDock::Left
        } else if drag.dock != TerminalDock::Right && x > area.width() * 5 / 6 && dx > self.px(72) {
            TerminalDock::Right
        } else {
            drag.dock
        };
        let mut changed = target != self.settings.terminal_dock;
        self.settings.terminal_dock = target;
        if target == drag.dock {
            let edge = self.terminal_edge(target);
            let delta = match edge {
                TerminalDock::Bottom => -dy,
                TerminalDock::Left => dx,
                TerminalDock::Right => -dx,
                TerminalDock::Sidebar => unreachable!(),
            };
            let size = (drag.value + delta).max(0) * 96 / self.dpi;
            let (setting, next) = if edge == TerminalDock::Bottom {
                (&mut self.settings.terminal_height, size.clamp(112, 1600))
            } else {
                (&mut self.settings.terminal_width, size.clamp(196, 2400))
            };
            changed |= *setting != next;
            *setting = next;
        }
        if changed {
            self.layout_geometry();
        }
    }

    fn terminal_tab_cell(&self, index: usize) -> Option<Rect> {
        let area = bounds(self.terminal.header);
        let (left, room, _) = self.terminal.controls(area, self.dpi);
        let (width, visible) = self.terminal.tab_width(area, self.dpi);
        let slot = index.checked_sub(self.terminal.first_tab)?;
        if slot >= visible || index >= self.terminal.tabs.len() {
            return None;
        }
        let x = left + slot as i32 * width;
        Some(Rect::from_size(
            x,
            0,
            width.min((left + room - x).max(0)),
            area.height(),
        ))
    }

    fn terminal_tab_insertion(&self, rect: Rect, point: Point) -> Option<dock::TabInsertion> {
        let panel = &self.terminal;
        let (left, room, _) = panel.controls(rect, self.dpi);
        if !rect.has(point) || !(left..left + room).contains(&point.x) {
            return None;
        }
        let (width, visible) = panel.tab_width(rect, self.dpi);
        let last = panel
            .tabs
            .len()
            .min(panel.first_tab + visible)
            .checked_sub(1)?;
        let index = (panel.first_tab + ((point.x - left) / width) as usize).min(last);
        Some(dock::TabInsertion::at(
            index,
            self.terminal_tab_cell(index)?,
            point.x,
        ))
    }

    fn move_terminal_tab(&mut self, from: usize, to: usize) {
        if from == to {
            return;
        }
        let panel = &mut self.terminal;
        let tab = panel.tabs.remove(from);
        panel.tabs.insert(to, tab);
        let index = |index| dock::moved_tab_index(index, from, to);
        panel.active = index(panel.active);
        for tab in &mut panel.pane_tabs {
            *tab = index(*tab);
        }
        motion::clear(panel.header);
        repaint(panel.header);
        self.queue_session_save();
    }

    fn terminal_pane_drop(
        &self,
        header: Handle,
        point: Point,
    ) -> Option<(usize, dock::Destination, Rect)> {
        if self.terminal.pane_tabs.len() >= MAX_SPLIT_PANES {
            return None;
        }
        let point = map_point(header, self.window, point);
        self.terminal
            .pane_bodies()
            .enumerate()
            .find_map(|(slot, body)| {
                let area = relative_rect(body, self.window);
                let side = dock::pane_drop_direction(area, point)?;
                use dock::Destination::*;
                let zone = match side {
                    Left if area.width() >= self.px(180) => Rect {
                        right: area.left + area.width() / 2,
                        ..area
                    },
                    Right if area.width() >= self.px(180) => Rect {
                        left: area.left + area.width() / 2,
                        ..area
                    },
                    Top if area.height() >= self.px(96) => Rect {
                        bottom: area.top + area.height() / 2,
                        ..area
                    },
                    Bottom if area.height() >= self.px(96) => Rect {
                        top: area.top + area.height() / 2,
                        ..area
                    },
                    _ => return None,
                };
                let inset = self.px(4);
                Some((
                    slot,
                    side,
                    Rect::from_size(
                        zone.left + inset,
                        zone.top + inset,
                        zone.width() - 2 * inset,
                        zone.height() - 2 * inset,
                    ),
                ))
            })
    }

    fn move_terminal_to_split(
        &mut self,
        index: usize,
        target: usize,
        side: dock::Destination,
    ) -> io::Result<()> {
        let source = self.terminal.pane_tabs.iter().position(|&tab| tab == index);
        let replacement = (source == Some(target)).then(|| {
            (0..self.terminal.tabs.len()).find(|tab| !self.terminal.pane_tabs.contains(tab))
        });
        self.terminal
            .split_pane(self.window, target, index, side, self.dpi)?;
        if let Some(slot) = source {
            if let Some(replacement) = replacement {
                let next = replacement.unwrap_or_else(|| {
                    let tab = &self.terminal.tabs[index];
                    let next = self.terminal.tabs.len();
                    self.push_terminal(tab.shell, tab.directory.clone(), true);
                    next
                });
                self.terminal.pane_tabs[slot] = next;
            } else {
                self.terminal.remove_pane(slot);
            }
        }
        self.terminal.select_tab(index);
        self.layout();
        self.activate_terminal(index);
        Ok(())
    }

    fn sidebar_drop_from(&self, header: Handle, point: Point) -> bool {
        self.sidebar
            && self
                .dock
                .terminal_sidebar
                .has(map_point(header, self.window, point))
    }

    fn terminal_header_mouse(&mut self, msg: u32, wp: usize, point: Point) {
        let header = self.terminal.header;
        let rect = bounds(header);
        if let Some((index, origin, dragging)) = self.terminal.tab_drag {
            let moved = dragging
                || (point.x - origin.x).abs().max((point.y - origin.y).abs()) >= self.px(7);
            match msg {
                WM_MOUSEMOVE if moved => {
                    self.terminal.tab_drag = Some((index, origin, true));
                    if rect.has(point) {
                        if let Some(insertion) = self.terminal_tab_insertion(rect, point) {
                            self.show_tab_insertion(header, insertion.edge);
                        } else {
                            self.clear_dock();
                        }
                    } else if !self.preview_tab_transfer(header, point, dock::TabKind::Terminal) {
                        if let Some((_, side, zone)) = self.terminal_pane_drop(header, point) {
                            self.show_dock_zone(side, zone);
                        } else if self
                            .terminal
                            .body_area
                            .has(map_point(header, self.window, point))
                        {
                            self.clear_dock();
                        } else if self.sidebar_drop_from(header, point) {
                            self.show_dock(dock::Destination::TerminalSidebar);
                        } else {
                            self.show_dock(dock::Destination::Window);
                        }
                    }
                    return;
                }
                WM_LBUTTONUP => {
                    self.terminal.tab_drag = None;
                    self.clear_dock();
                    unsafe {
                        ReleaseCapture();
                    }
                    if index < self.terminal.tabs.len() {
                        let result = self.drop_terminal_tab(index, rect, point, moved);
                        if let Err(error) = result {
                            self.show_error(error);
                        }
                    }
                    return;
                }
                WM_CAPTURECHANGED => {
                    self.terminal.tab_drag = None;
                    self.clear_dock();
                }
                WM_MOUSEWHEEL => self.clear_dock(),
                _ => {}
            }
        }
        let (left, room, action) = self.terminal.controls(rect, self.dpi);
        let (width, visible) = self.terminal.tab_width(rect, self.dpi);
        match msg {
            WM_MOUSEMOVE | WM_MOUSELEAVE => {
                let hit = |point: Point| {
                    if !rect.has(point) {
                        return None;
                    }
                    if point.x >= rect.width() - HEADER_ACTIONS * action {
                        let slot = (point.x - (rect.width() - HEADER_ACTIONS * action)) / action;
                        let area = Rect::from_size(
                            rect.right - (HEADER_ACTIONS - slot) * action,
                            0,
                            action,
                            rect.height(),
                        );
                        Some((usize::MAX - slot as usize, area))
                    } else if (left..left + room).contains(&point.x) {
                        let index = self.terminal.first_tab + ((point.x - left) / width) as usize;
                        self.terminal_tab_cell(index).map(|area| (index, area))
                    } else {
                        None
                    }
                };
                let previous = self.terminal.hover.and_then(hit);
                let next_point = (msg == WM_MOUSEMOVE).then_some(point);
                let next = next_point.and_then(hit);
                self.terminal.hover = next_point;
                if previous != next {
                    for (part, rect) in previous.into_iter().chain(next) {
                        let on = next.is_some_and(|(index, _)| index == part);
                        motion::animate(
                            self.window,
                            Key::item(self.terminal.header, part, Effect::Hover),
                            Area::Rect(rect),
                            !on,
                            on,
                        );
                    }
                }
                return;
            }
            WM_MOUSEWHEEL => {
                motion::clear(self.terminal.header);
                let direction = ((wp >> 16) as i16).signum() as isize;
                let max = self.terminal.tabs.len().saturating_sub(visible);
                self.terminal.first_tab = self
                    .terminal
                    .first_tab
                    .saturating_add_signed(-direction)
                    .min(max);
            }
            WM_LBUTTONDOWN | WM_MBUTTONDOWN => {
                if point.x >= rect.width() - HEADER_ACTIONS * action && msg == WM_LBUTTONDOWN {
                    let hit = (point.x - (rect.width() - HEADER_ACTIONS * action)) / action;
                    let id = match hit {
                        0 => NEW,
                        1 => SPLIT_TAB,
                        2 => CLOSE_SPLIT,
                        3 => match self.settings.terminal_dock {
                            TerminalDock::Bottom => DOCK_RIGHT,
                            TerminalDock::Right => DOCK_LEFT,
                            TerminalDock::Left => DOCK_SIDEBAR,
                            TerminalDock::Sidebar => DOCK_BOTTOM,
                        },
                        _ => TOGGLE,
                    };
                    self.command(id);
                } else if (left..left + room).contains(&point.x) {
                    let relative = point.x - left;
                    let index = self.terminal.first_tab + (relative / width) as usize;
                    if index < self.terminal.tabs.len() {
                        if msg == WM_MBUTTONDOWN || relative % width >= width - self.px(25) {
                            self.close_terminal_tab(index);
                        } else {
                            self.terminal.tab_drag = Some((index, point, false));
                            unsafe {
                                SetCapture(header);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        repaint(self.terminal.header);
    }

    fn drop_terminal_tab(
        &mut self,
        index: usize,
        rect: Rect,
        point: Point,
        moved: bool,
    ) -> io::Result<()> {
        let header = self.terminal.header;
        if !moved {
            if rect.has(point) {
                self.activate_terminal(index);
            }
        } else if rect.has(point) {
            if let Some(insertion) = self.terminal_tab_insertion(rect, point) {
                self.move_terminal_tab(index, insertion.index(index));
            }
        } else if let Some(target) = self.transfer_target(header, point) {
            self.detach_terminal(index, Some(target))?;
        } else if let Some((slot, side, _)) = self.terminal_pane_drop(header, point) {
            self.move_terminal_to_split(index, slot, side)?;
        } else if !self
            .terminal
            .body_area
            .has(map_point(header, self.window, point))
        {
            if self.sidebar_drop_from(header, point) {
                self.dock_terminal_beside_sidebar()?;
                self.activate_terminal(index);
            } else {
                self.detach_terminal(index, None)?;
            }
        }
        Ok(())
    }

    fn terminal_body_mouse(&mut self, body: Handle, msg: u32, wp: usize, point: Point) {
        if msg == WM_MOUSELEAVE {
            if self
                .terminal
                .body_hover
                .is_some_and(|(window, _)| window == body)
            {
                self.terminal.body_hover = None;
                repaint(body);
            }
            return;
        }
        if msg == WM_MOUSEMOVE {
            if let Some((previous, _)) = self.terminal.body_hover.replace((body, point))
                && previous != body
            {
                repaint(previous);
            }
            if self.terminal.body_drag.is_none() {
                repaint(body);
                return;
            }
        }
        if body != self.terminal.body() {
            if !matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONUP | WM_MOUSEWHEEL)
                || !self.select_terminal_body(body)
            {
                return;
            }
        }
        match msg {
            WM_MOUSEWHEEL => {
                self.terminal_scroll(((wp >> 16) as i16 as i32) * 3 / 120);
            }
            WM_RBUTTONUP => {
                if let Some(tab) = self.terminal.active_mut()
                    && tab.selection.is_some_and(|(a, b)| a != b)
                {
                    self.copy_terminal();
                } else {
                    self.paste_terminal();
                }
            }
            WM_LBUTTONDOWN => {
                if wp & 0x0008 != 0
                    && let Some(target) = self.terminal_link_at(body, point)
                {
                    if let Err(error) = self.open_terminal_link(target) {
                        self.show_error(error);
                    }
                    return;
                }
                self.focus_terminal();
                let scroll = point.x >= bounds(body).width() - self.px(13);
                if let Some(tab) = self.terminal.active_mut() {
                    tab.selection = None;
                }
                self.terminal.body_drag = if scroll {
                    Some(BodyDrag::History)
                } else {
                    self.terminal_cell(point).map(BodyDrag::Text)
                };
                unsafe {
                    SetCapture(body);
                }
                self.update_terminal_selection(point);
            }
            WM_MOUSEMOVE => self.update_terminal_selection(point),
            WM_LBUTTONUP | WM_CAPTURECHANGED
                if self.terminal.body_drag.take().is_some() && msg == WM_LBUTTONUP =>
            unsafe {
                ReleaseCapture();
            },
            _ => {}
        }
        repaint(body);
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
        let tab = self.terminal.tabs.get(self.terminal.tab_at_body(body)?)?;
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
                let metadata = fs::metadata(&path)?;
                if metadata.is_file() && file_actions::executable(&path) {
                    self.run_executable(&path)?;
                } else if let Some((line, column)) = position.filter(|_| metadata.is_file()) {
                    self.open_path_with_svg_preview(&path, false)?;
                    if let Some(index) = self.active
                        && self.documents[index].data_mode() != data_view::ViewMode::Raw
                    {
                        self.change_document_data_mode(index, data_view::ViewMode::Raw)?;
                    }
                    if let Some(editor) = self.editor()
                        && self.find_open_path(&path) == self.active
                    {
                        let line = line - 1;
                        let column = editor_text(editor).lines().nth(line).map_or(0, |text| {
                            text.char_indices()
                                .nth(column - 1)
                                .map_or(text.len(), |(byte, _)| byte)
                        });
                        self.jump_line(line, column);
                    }
                } else {
                    self.browse_path(&path)?;
                }
                Ok(())
            }
        }
    }

    fn terminal_text_origin(&self, rect: Rect) -> Point {
        Point {
            x: rect.left + self.px(10),
            y: rect.top + self.px(6) + self.terminal.pane_title_height(rect, self.dpi),
        }
    }

    fn terminal_cell(&self, point: Point) -> Option<CellPos> {
        let tab = self.terminal.active()?;
        let (cols, rows) = tab.screen.shape();
        let title = self
            .terminal
            .pane_title_height(bounds(self.terminal.body()), self.dpi);
        let row = ((point.y - self.px(6) - title) / self.terminal.cell.y).clamp(0, rows as i32 - 1)
            as usize;
        let col =
            ((point.x - self.px(10)) / self.terminal.cell.x).clamp(0, cols as i32 - 1) as usize;
        Some((tab.screen.history().saturating_sub(tab.scroll) + row, col))
    }

    fn update_terminal_selection(&mut self, point: Point) {
        match self.terminal.body_drag {
            Some(BodyDrag::Text(first)) => {
                if let Some(last) = self.terminal_cell(point)
                    && let Some(tab) = self.terminal.active_mut()
                {
                    tab.selection = Some((first, last));
                }
            }
            Some(BodyDrag::History) => {
                let height = bounds(self.terminal.body()).height().max(1);
                if let Some(tab) = self.terminal.active_mut() {
                    let history = tab.screen.history();
                    tab.scroll =
                        history - (point.y.clamp(0, height) as usize * history / height as usize);
                }
            }
            None => {}
        }
    }

    fn paint_terminal(&self, id: usize, body: Handle, dc: Handle, rect: Rect, palette: Paint) {
        match id {
            HEADER => self.paint_terminal_header(dc, rect, palette),
            DIVIDER => {
                fill(dc, rect, palette.chrome);
                let tone = motion::value(
                    Key::control(self.terminal.divider, Effect::Hover),
                    self.terminal.divider_hover || self.terminal.panel_drag.is_some(),
                );
                let line = if self.settings.terminal_dock == TerminalDock::Bottom {
                    Rect::from_size(0, rect.height() / 2, rect.width(), 1)
                } else {
                    Rect::from_size(rect.width() / 2, 0, 1, rect.height())
                };
                fill_color(
                    dc,
                    line,
                    motion::mix(palette.border_rgb, palette.accent, tone),
                );
            }
            _ => self.paint_terminal_body(body, self.terminal.tab_at_body(body), dc, rect, palette),
        }
    }

    fn paint_terminal_header(&self, dc: Handle, rect: Rect, palette: Paint) {
        fill(dc, rect, palette.chrome);
        let (left, room, action) = self.terminal.controls(rect, self.dpi);
        if left > 0 {
            draw_label(
                dc,
                Rect::from_size(self.px(10), 0, left - self.px(10), rect.height()),
                crate::i18n::text("ui.terminal"),
                palette.font,
                palette.muted,
                false,
            );
        }
        let (width, count) = self.terminal.tab_width(rect, self.dpi);
        for (offset, tab) in self
            .terminal
            .tabs
            .iter()
            .skip(self.terminal.first_tab)
            .take(count)
            .enumerate()
        {
            let index = offset + self.terminal.first_tab;
            let x = left + offset as i32 * width;
            let cell = Rect::from_size(x, 0, width.min((left + room - x).max(0)), rect.height());
            if cell.width() == 0 {
                continue;
            }
            let active = index == self.terminal.active;
            let hover = motion::value(
                Key::item(self.terminal.header, index, Effect::Hover),
                self.terminal.hover.is_some_and(|point| cell.has(point)),
            );
            let selection = motion::value(
                Key::item(self.terminal.header, index, Effect::Selected),
                active,
            );
            let opened = motion::value(
                Key::item(self.terminal.header, index, Effect::TabOpen),
                true,
            );
            let slide = ((1.0 - opened) * self.px(6) as f32).round() as i32;
            let base = motion::mix(palette.chrome_rgb, palette.control_rgb, hover);
            let background = motion::mix(base, palette.terminal_rgb, selection * opened);
            let tint = |color| motion::mix(background, color, opened);
            fill_color(dc, cell, background);
            let indicator = selection.max(if self.terminal.pane_tabs.contains(&index) && !active {
                0.46
            } else {
                0.0
            });
            if indicator > 0.0 {
                fill_color(
                    dc,
                    Rect {
                        bottom: self.px(2),
                        right: cell.left + (cell.width() as f32 * opened).round() as i32,
                        ..cell
                    },
                    motion::mix(background, palette.accent, indicator * opened),
                );
            }
            draw_label(
                dc,
                Rect {
                    left: x + self.px(8),
                    top: cell.top + slide,
                    right: cell.right - self.px(23),
                    ..cell
                },
                &tab.label,
                palette.font,
                tint(if tab.session.is_some() {
                    palette.foreground
                } else {
                    palette.muted
                }),
                false,
            );
            draw_label(
                dc,
                Rect {
                    left: cell.right - self.px(23),
                    ..cell
                },
                "×",
                palette.font,
                tint(palette.muted),
                true,
            );
        }
        chrome::paint_closed_tab(
            dc,
            self.terminal.header,
            Rect {
                left,
                right: left + room,
                ..rect
            },
            palette,
            self.px(4),
        );
        for (index, label) in ["+", "◫", "⊟", "⇄", "−"].iter().enumerate() {
            let cell = Rect::from_size(
                rect.right - (HEADER_ACTIONS - index as i32) * action,
                0,
                action,
                rect.height(),
            );
            let hover = motion::value(
                Key::item(self.terminal.header, usize::MAX - index, Effect::Hover),
                self.terminal.hover.is_some_and(|point| cell.has(point)),
            );
            if hover > 0.0 {
                fill_color(
                    dc,
                    cell,
                    motion::mix(palette.chrome_rgb, palette.control_rgb, hover),
                );
            }
            draw_label(
                dc,
                cell,
                label,
                palette.large_font,
                if index == 2 && !self.terminal.is_split() {
                    palette.muted
                } else {
                    palette.foreground
                },
                true,
            );
        }
        fill(
            dc,
            Rect {
                top: rect.bottom - 1,
                ..rect
            },
            palette.border,
        );
    }

    fn paint_terminal_body(
        &self,
        body: Handle,
        index: Option<usize>,
        dc: Handle,
        rect: Rect,
        palette: Paint,
    ) {
        fill_color(dc, rect, palette.terminal_rgb);
        if self.terminal.is_split() {
            fill(
                dc,
                Rect {
                    bottom: rect.top + 1,
                    ..rect
                },
                if body == self.terminal.body() {
                    palette.accent_brush
                } else {
                    palette.border
                },
            );
        }
        let Some(tab) = index.and_then(|index| self.terminal.tabs.get(index)) else {
            return;
        };
        let title_height = self.terminal.pane_title_height(rect, self.dpi);
        if title_height > 0 {
            draw_label(
                dc,
                Rect::from_size(
                    self.px(10),
                    rect.top + 1,
                    (rect.width() - self.px(20)).max(0),
                    title_height,
                ),
                &tab.label,
                palette.font,
                if body == self.terminal.body() {
                    palette.foreground
                } else {
                    palette.muted
                },
                false,
            );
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
        let hover = self
            .terminal
            .body_hover
            .filter(|(window, _)| *window == body)
            .and_then(|(_, point)| self.terminal_link_cell(rect, tab, point));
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
                let simple =
                    current.width == 1 && current.ch.is_ascii() && current.marks.is_empty();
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
                    draw_label(dc, cell_rect, &text, self.terminal.font, fg, false);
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
        if history > 0 {
            let track = rect.height() - origin.y * 2;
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

    #[test]
    fn terminal_panes_fit_the_panel_without_overlapping() {
        for area in [
            Rect::from_size(45, 75, 870, 300),
            Rect::from_size(45, 75, 300, 870),
        ] {
            for count in 1..=12 {
                let panes = pane_rectangles(area, count, 220, 3);
                assert_eq!(panes.len(), count);
                for (index, pane) in panes.iter().enumerate() {
                    assert!(pane.width() > 0 && pane.height() > 0);
                    assert!(area.left <= pane.left && pane.right <= area.right);
                    assert!(area.top <= pane.top && pane.bottom <= area.bottom);
                    for previous in &panes[..index] {
                        assert!(
                            previous.right <= pane.left
                                || pane.right <= previous.left
                                || previous.bottom <= pane.top
                                || pane.bottom <= previous.top
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn four_terminal_panes_balance_two_rows_in_a_standard_window() {
        let area = Rect::from_size(0, 0, 870, 300);
        let panes = pane_rectangles(area, 4, 220, 3);
        assert_eq!(panes[0].top, panes[1].top);
        assert_eq!(panes[2].top, panes[3].top);
        assert_eq!(panes[0].left, panes[2].left);
        assert_eq!(panes[1].left, panes[3].left);
        assert!(panes[0].bottom < panes[2].top);
    }
}
