use super::*;
use motion::{Area, Effect, Key};

pub(super) fn paint_workbench_action(item: &DrawItem, palette: Paint) {
    let id = item.id as usize;
    let px = |n| n * palette.dpi / 96;
    let search = id == OPEN_ANYTHING;
    let primary = id == WELCOME_FOLDER;
    let focused = item.state & 0x10 != 0;
    let rect = item.rect;
    let base = if search {
        palette.chrome
    } else if id == EXPLORER_OPEN_ROOT {
        palette.panel
    } else {
        palette.background
    };
    fill(item.dc, rect, base);
    let border = if focused || primary {
        palette.accent
    } else {
        palette.border_rgb
    };
    fill_rounded(item.dc, rect, px(6), border);
    let face = Rect {
        left: rect.left + 1,
        top: rect.top + 1,
        right: rect.right - 1,
        bottom: rect.bottom - 1,
    };
    let tint = button_tint(item, palette, palette.control_rgb, false);
    fill_rounded(item.dc, face, px(5), tint);

    let compact = search && rect.width() < px(206);
    let mut text = Rect {
        left: rect.left + px(12),
        right: rect.right - px(10),
        ..rect
    };
    if search {
        let x = if compact {
            rect.left + (rect.width() - px(13)) / 2
        } else {
            text.left
        };
        let y = rect.top + (rect.height() - px(13)) / 2;
        let glass = Rect::from_size(x, y, px(11), px(11));
        fill_rounded(item.dc, glass, px(6), palette.muted);
        fill_rounded(
            item.dc,
            Rect {
                left: glass.left + 1,
                top: glass.top + 1,
                right: glass.right - 1,
                bottom: glass.bottom - 1,
            },
            px(5),
            tint,
        );
        stroke_line(
            item.dc,
            Point {
                x: glass.right - px(2),
                y: glass.bottom - px(2),
            },
            Point {
                x: x + px(14),
                y: y + px(14),
            },
            palette.muted,
        );
        if compact {
            return;
        }
        text.left = x + px(23);
    }
    let shortcut = if search {
        Some("Ctrl+T")
    } else {
        WELCOME_ACTIONS
            .iter()
            .find(|(action, _, _)| *action == id)
            .and_then(|&(_, _, key)| key)
    };
    if let Some(shortcut) = shortcut.filter(|_| rect.width() >= px(if search { 270 } else { 238 }))
    {
        let width = px(shortcut.len() as i32 * 7 + 12);
        let key_box = Rect::from_size(
            text.right - width,
            rect.top + (rect.height() - px(19)) / 2,
            width,
            px(19),
        );
        fill_rounded(item.dc, key_box, px(4), palette.editor_rgb);
        draw_label(
            item.dc,
            key_box,
            shortcut,
            palette.font,
            palette.muted,
            true,
        );
        text.right = key_box.left - px(8);
    }
    draw_label(
        item.dc,
        text,
        &caption(item.window),
        palette.font,
        palette.foreground,
        id == EXPLORER_OPEN_ROOT,
    );
}

pub(super) fn paint_closed_tab(
    dc: Handle,
    strip: Handle,
    viewport: Rect,
    palette: Paint,
    height: i32,
) {
    let Some((cell, remaining)) = motion::closing_tab(strip) else {
        return;
    };
    let left = cell.left.max(viewport.left);
    let right = cell.right.min(viewport.right);
    let scale = remaining.sqrt();
    let width = ((right - left) as f32 * scale).round() as i32;
    let height = height.min(viewport.height());
    if width > 0 && height > 1 {
        fill_color(
            dc,
            Rect::from_size(
                (left + right - width) / 2,
                viewport.bottom - height,
                width,
                height - 1,
            ),
            motion::mix(palette.chrome_rgb, palette.accent, scale * 0.85),
        );
    }
}

pub(super) const SURFACE: &str = "MakerSurface";
pub(super) const DIVIDER: usize = 310;
pub(super) const POPUP: usize = 311;
pub(super) const LAYOUT_RESIZE_TIMER: usize = 12;
pub(super) const TAB_DRAG_TIMER: usize = 18;
const FILE_SCROLL: usize = 320;
const GRAPH_SCROLL: usize = 325;
const BROWSER_SCROLL: usize = 326;
const TABS_FIRST: usize = 1000;
const TABS_LAST: usize = 1127;
const BREADCRUMB_FIRST: usize = 1200;
const BREADCRUMB_LAST: usize = 1327;
const EDITOR_SCROLL_FIRST: usize = 1600;
const EDITOR_SCROLL_LAST: usize = 1855;
const CODEX_INPUT_SCROLL_FIRST: usize = 61_000;
const CODEX_INPUT_SCROLL_LAST: usize = CODEX_INPUT_SCROLL_FIRST + TABS_LAST - TABS_FIRST;
const SCROLL_SYNC: u32 = 0x8001;
const EXPLORER_CLICK: u32 = 0x8002;
const TREE_ARROW: isize = 0x10;

thread_local! {
    static HOVERED_BUTTON: Cell<Handle> = const { Cell::new(0) };
    static PRESSED_BUTTON: Cell<Handle> = const { Cell::new(0) };
    static MODIFIED_LIST_CLICK: Cell<bool> = const { Cell::new(false) };
    static HOVERED_ROW: Cell<Option<(Handle, usize)>> = const { Cell::new(None) };
    static SCROLL_DIRTY: RefCell<Vec<Handle>> = const { RefCell::new(Vec::new()) };
    static WHEEL_REMAINDER: Cell<(Handle, i32)> = const { Cell::new((0, 0)) };
}

pub(super) fn row_is_hovered(window: Handle, row: usize) -> bool {
    HOVERED_ROW.get() == Some((window, row))
}

fn hover_row(window: Handle, next: Option<usize>) {
    let next = next.map(|row| (window, row));
    let old = HOVERED_ROW.replace(next);
    if old != next {
        for (list, row) in old.into_iter().chain(next) {
            if let Some(rect) = list_item_rect(list, row) {
                repaint_rect(list, rect);
            }
        }
    }
}

pub(super) fn clear_file_hover(window: Handle) {
    if HOVERED_ROW.get().is_some_and(|(list, _)| list == window) {
        hover_row(window, None);
    }
}

pub(super) fn reset_file_motion(window: Handle) {
    clear_file_hover(window);
    motion::clear(window);
}

fn visible_selection(list: Handle) -> Vec<(usize, bool)> {
    let first = send(list, LB_GETTOPINDEX, 0, 0).max(0) as usize;
    let total = send(list, 0x018b, 0, 0).max(0) as usize;
    let row_height = send(list, 0x01a1, 0, 0).max(1) as i32;
    let visible = (bounds(list).height().max(0) / row_height + 1) as usize;
    (first..(first + visible).min(total))
        .map(|row| (row, send(list, 0x0187, row, 0) > 0))
        .collect()
}

fn transition_selection(list: Handle, parent: Handle, before: Vec<(usize, bool)>) {
    for (row, old) in before {
        let selected = send(list, 0x0187, row, 0) > 0;
        if old != selected {
            motion::animate(
                parent,
                Key::item(list, row, Effect::Selected),
                Area::Item,
                old,
                selected,
            );
        }
    }
}

pub(super) fn select_file_row(list: Handle, row: usize) {
    let previous = if motion::enabled() {
        visible_selection(list)
    } else {
        Vec::new()
    };
    list_select(list, row);
    transition_selection(list, unsafe { GetParent(list) }, previous);
}

pub(super) fn animate_folder(list: Handle, row: usize, open: bool) {
    motion::animate(
        unsafe { GetParent(list) },
        Key::item(list, row, Effect::Arrow),
        Area::Item,
        !open,
        open,
    );
}

#[derive(Clone, Copy, Default)]
pub(super) struct ScrollBar {
    handle: Handle,
    target: Handle,
    info: Option<ScrollInfo>,
    horizontal: bool,
    explorer: bool,
    visible: bool,
    clipped: Option<(Handle, Rect)>,
}

impl ScrollBar {
    fn is_list(self) -> bool {
        self.explorer || unsafe { GetDlgCtrlID(self.target) } as usize == data_view::TREE
    }

    fn new(window: Handle, id: usize, horizontal: bool, explorer: bool) -> io::Result<Self> {
        Ok(Self {
            handle: child(window, id, SURFACE, "", 0)?,
            horizontal,
            explorer,
            ..Self::default()
        })
    }

    fn scroll_info(self) -> Option<ScrollInfo> {
        if self.horizontal {
            horizontal_editor_info(self.target)
        } else {
            scrollbar(self.target, false)
        }
    }

    fn sync(&mut self, parent: Handle, target: Option<Handle>) {
        let previous = self.target;
        let was_visible = self.visible;
        self.target = target.unwrap_or(0);
        self.visible = false;
        if let Some(target) = target {
            let outer = relative_rect(target, parent);
            let inner = bounds(target);
            let origin = map_point(target, parent, Point::default());
            if !self.horizontal {
                let clip = Rect::from_size(
                    origin.x - outer.left,
                    origin.y - outer.top,
                    inner.width(),
                    inner.height(),
                );
                if self.clipped != Some((target, clip)) && clip.width() > 0 && clip.height() > 0 {
                    clip_client(target, clip);
                    self.clipped = Some((target, clip));
                }
            }
            let right = origin.x + inner.right;
            let bottom = origin.y + inner.bottom;
            let rect = if self.horizontal {
                Rect::from_size(
                    origin.x,
                    bottom,
                    outer.right - origin.x,
                    outer.bottom - bottom,
                )
            } else {
                Rect::from_size(right, origin.y, outer.right - right, bottom - origin.y)
            };
            if rect.width() > 2 && rect.height() > 2 {
                let moved = !was_visible || relative_rect(self.handle, parent) != rect;
                if moved {
                    show_overlay(self.handle, rect);
                }
                let info = self.scroll_info();
                if moved || previous != target || self.info != info {
                    repaint(self.handle);
                }
                self.info = info;
                self.visible = true;
            }
        }
        if was_visible && !self.visible {
            show(self.handle, false);
        }
    }

    fn redraw_position(&mut self, target: Handle) {
        if self.visible && self.target == target {
            let info = self.scroll_info();
            if self.info != info {
                self.info = info;
                repaint(self.handle);
            }
        }
    }
}

fn horizontal_editor_info(editor: Handle) -> Option<ScrollInfo> {
    // The Win32 scrollbar can retain an old range after the contents or wrapping change.
    let mut info = rich_edit_horizontal_scroll(editor).or_else(|| scrollbar(editor, true))?;
    let mut format = Rect::default();
    send(editor, EM_GETRECT, 0, &mut format as *mut _ as isize);
    // Rich Edit can report a zero page size even though its range is in pixels.
    info.page = format.width().max(1) as u32;
    Some(info)
}

fn set_editor_horizontal_position(editor: Handle, x: i32) {
    let mut position = Point::default();
    send(editor, EM_GETSCROLLPOS, 0, &mut position as *mut _ as isize);
    if position.x != x {
        position.x = x;
        send(editor, EM_SETSCROLLPOS, 0, &position as *const _ as isize);
    }
}

fn sync_editor_horizontal_scroll(editor: Handle, enabled: bool) -> Option<Handle> {
    let info = horizontal_editor_info(editor)?;
    let end = (info.max - (info.page - 1) as i32).max(info.min);
    let limit = if enabled { end } else { info.min };
    if info.position >= limit {
        let mut position = Point::default();
        send(editor, EM_GETSCROLLPOS, 0, &mut position as *mut _ as isize);
        if position.x > limit {
            position.x = limit;
            send(editor, EM_SETSCROLLPOS, 0, &position as *const _ as isize);
        }
    }
    let visible = limit > info.min;
    show_native_horizontal_scroll(editor, visible);
    visible.then_some(editor)
}

#[derive(Clone, Copy)]
enum Drag {
    Sidebar { x: i32, width: i32, right: bool },
    Scroll { id: usize, grab: i32 },
}

pub(super) struct Menu {
    owner: usize,
    anchor: Option<Point>,
    dropdown: Option<Handle>,
    rows: Vec<(usize, String)>,
    active: Option<usize>,
    scroll: i32,
    completion: Option<Suggestions>,
    previous_focus: Handle,
}

impl Menu {
    fn emmet(&self) -> bool {
        self.completion
            .as_ref()
            .and_then(|suggestions| suggestions.candidates.first())
            .is_some_and(|candidate| candidate.kind == text::completion::Kind::Emmet)
    }
}

pub(super) struct Suggestions {
    pub editor: Handle,
    pub caret: i32,
    pub range: Selection,
    pub candidates: Vec<text::completion::Candidate>,
}

struct PaneChrome {
    tabs: Handle,
    breadcrumb: Handle,
    tab_offset: i32,
    tab_hover: Option<Point>,
    bars: [ScrollBar; 2],
    codex_input_scroll: ScrollBar,
}

struct TabStrip {
    viewport: i32,
    max_scroll: i32,
    arrow_width: i32,
    new_tab: Rect,
}

#[derive(Clone, Copy)]
struct TabDrag {
    group: usize,
    editor: Handle,
    origin: Point,
    previous: Option<Handle>,
    started: bool,
    sample: Option<(i32, i32, Handle)>,
}

impl PaneChrome {
    fn new(window: Handle, group: usize) -> io::Result<Self> {
        let mut created = Vec::new();
        let mut child_surface = |id, style| {
            let handle = child(window, id, SURFACE, "", style)?;
            created.push(handle);
            Ok::<_, io::Error>(handle)
        };
        let pane = (|| {
            let tabs = child_surface(TABS_FIRST + group, WS_TABSTOP)?;
            let breadcrumb = child_surface(BREADCRUMB_FIRST + group, 0)?;
            let vertical = child_surface(EDITOR_SCROLL_FIRST + 2 * group, 0)?;
            let horizontal = child_surface(EDITOR_SCROLL_FIRST + 2 * group + 1, 0)?;
            let input_scroll = child_surface(CODEX_INPUT_SCROLL_FIRST + group, 0)?;
            Ok(Self {
                tabs,
                breadcrumb,
                tab_offset: 0,
                tab_hover: None,
                bars: [
                    ScrollBar {
                        handle: vertical,
                        ..ScrollBar::default()
                    },
                    ScrollBar {
                        handle: horizontal,
                        horizontal: true,
                        ..ScrollBar::default()
                    },
                ],
                codex_input_scroll: ScrollBar {
                    handle: input_scroll,
                    ..ScrollBar::default()
                },
            })
        })();
        if pane.is_err() {
            for handle in created {
                unsafe { DestroyWindow(handle) };
            }
        }
        pane
    }
}

pub(super) struct Chrome {
    pub(super) divider: Handle,
    pub(super) popup: Handle,
    pub(super) tips: Tooltips,
    panes: Vec<PaneChrome>,
    tab_drag: Option<TabDrag>,
    divider_hover: bool,
    scroll_hover: Option<usize>,
    drag: Option<Drag>,
    pending_sidebar_x: Option<i32>,
    pub(super) menu: Option<Menu>,
    closing_menu: Option<Menu>,
    closing_editor_tools: bool,
    popup_bounds: Cell<Option<Rect>>,
    file_scroll: ScrollBar,
    graph_scroll: ScrollBar,
    browser_scroll: ScrollBar,
}

impl Chrome {
    pub(super) fn new(window: Handle) -> io::Result<Self> {
        let surface = |id, style| child(window, id, SURFACE, "", style);
        let divider = surface(DIVIDER, 0)?;
        Ok(Self {
            panes: vec![PaneChrome::new(window, 0)?],
            divider,
            popup: surface(POPUP, 0)?,
            tips: Tooltips::new(window),
            tab_drag: None,
            divider_hover: false,
            scroll_hover: None,
            drag: None,
            pending_sidebar_x: None,
            menu: None,
            closing_menu: None,
            closing_editor_tools: false,
            popup_bounds: Cell::new(None),
            file_scroll: ScrollBar::new(window, FILE_SCROLL, false, true)?,
            graph_scroll: ScrollBar::new(window, GRAPH_SCROLL, false, true)?,
            browser_scroll: ScrollBar::new(window, BROWSER_SCROLL, false, true)?,
        })
    }

    pub(super) fn ensure_pane(&mut self, window: Handle, group: usize) -> io::Result<()> {
        if group > TABS_LAST - TABS_FIRST {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        while self.panes.len() <= group {
            self.panes.push(PaneChrome::new(window, self.panes.len())?);
        }
        Ok(())
    }

    pub(super) fn tab_handle(&self, group: usize) -> Handle {
        self.panes[group].tabs
    }

    pub(super) fn breadcrumb_handle(&self, group: usize) -> Handle {
        self.panes[group].breadcrumb
    }

    pub(super) fn tab_group(&self, handle: Handle) -> Option<usize> {
        self.panes.iter().position(|pane| pane.tabs == handle)
    }

    fn scrollbar(&self, id: usize) -> ScrollBar {
        match id {
            FILE_SCROLL => self.file_scroll,
            GRAPH_SCROLL => self.graph_scroll,
            BROWSER_SCROLL => self.browser_scroll,
            CODEX_INPUT_SCROLL_FIRST..=CODEX_INPUT_SCROLL_LAST => {
                self.panes[id - CODEX_INPUT_SCROLL_FIRST].codex_input_scroll
            }
            _ => {
                let slot = id - EDITOR_SCROLL_FIRST;
                self.panes[slot / 2].bars[slot % 2]
            }
        }
    }

    fn scroll_lit(&self, id: usize) -> bool {
        self.scroll_hover == Some(id)
            || matches!(self.drag, Some(Drag::Scroll { id: held, .. }) if held == id)
    }

    fn divider_lit(&self) -> bool {
        self.divider_hover || matches!(self.drag, Some(Drag::Sidebar { .. }))
    }
}

pub(super) fn register() -> io::Result<()> {
    static REGISTERED: std::sync::LazyLock<io::Result<()>> =
        std::sync::LazyLock::new(|| register_class(SURFACE, surface_proc));
    REGISTERED
        .as_ref()
        .map_err(|error| io::Error::other(error.to_string()))
        .copied()
}

extern "system" fn surface_proc(window: Handle, message: u32, wp: usize, lp: isize) -> isize {
    let id = unsafe { GetDlgCtrlID(window) } as usize;
    match message {
        WM_PAINT
            if matches!(id, FILE_SCROLL | GRAPH_SCROLL | BROWSER_SCROLL
                | EDITOR_SCROLL_FIRST..=EDITOR_SCROLL_LAST
                | CODEX_INPUT_SCROLL_FIRST..=CODEX_INPUT_SCROLL_LAST)
                && APP.with(|app| app.try_borrow_mut().is_err()) =>
        {
            // A synchronous paint during scrolling must not replace the thumb with a blank track.
            // Leave the update region pending for the next paint after input handling returns.
            return 0;
        }
        WM_PAINT => {
            buffered_paint(window, |dc, rect| draw_surface(id, dc, rect));
            return 0;
        }
        WM_PRINTCLIENT => {
            draw_surface(id, wp as Handle, bounds(window));
            return 0;
        }
        WM_ERASEBKGND => return 1,
        0x0084 if id == POPUP && with_app(|app| app.chrome.menu.is_none()).unwrap_or(false) => {
            return -1; // HTTRANSPARENT while a dismissed menu finishes its transition.
        }
        0x0084 if id == dock::GUIDE => return -1,
        WM_SETCURSOR
            if matches!(
                id,
                DIVIDER | dock::SIDEBAR_SPLITTER | dock::SPLITTER_FIRST..=dock::SPLITTER_LAST
            ) =>
        {
            let stacked = id == dock::SIDEBAR_SPLITTER
                || with_app(|app| app.editor_split_stacked(window))
                    .flatten()
                    .unwrap_or(false);
            cursor(if stacked { 32645 } else { 32644 });
            return 1;
        }
        WM_RBUTTONUP | WM_CONTEXTMENU if (TABS_FIRST..=TABS_LAST).contains(&id) => {
            let point = match (message, lp) {
                (WM_CONTEXTMENU, -1) => None,
                (WM_CONTEXTMENU, _) => Some(map_point(0, window, Point::packed(lp))),
                _ => Some(Point::packed(lp)),
            };
            with_app(|app| {
                let group = id - TABS_FIRST;
                let index = if let Some(point) = point {
                    let viewport = app.tab_strip(group, bounds(window)).viewport;
                    app.tab_target(group, point, viewport)
                        .map(|(index, _)| index)
                } else {
                    app.group_document(group)
                };
                if let Some(index) = index {
                    app.open_terminal_context(index, point, true);
                }
            });
            return 0;
        }
        WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK
        | WM_MBUTTONDOWN | WM_MOUSEWHEEL | WM_CAPTURECHANGED => {
            with_app(|app| app.surface_mouse(window, id, message, wp, Point::packed(lp)));
            return 0;
        }
        _ => {}
    }
    unsafe { DefWindowProcW(window, message, wp, lp) }
}

fn draw_surface(id: usize, dc: Handle, rect: Rect) {
    if let Some(palette) = PAINT.get() {
        if id != POPUP {
            fill(dc, rect, palette.background);
        }
        let painted = with_app(|app| app.paint_surface(id, dc, rect, palette));
        if id == POPUP && painted.is_none() {
            fill(dc, rect, palette.menu);
        }
    }
}

thread_local! {
    static DELETING_TEXT: Cell<Handle> = const { Cell::new(0) };
}

pub(super) fn deleting_text(editor: Handle) -> bool {
    DELETING_TEXT.get() == editor
}

pub(super) fn watch_control(window: Handle, toolbar: bool) {
    subclass(window, control_proc, usize::from(toolbar));
}

pub(super) fn watch_child_button(window: Handle, owner: Handle) {
    extern "system" fn proc(
        window: Handle,
        message: u32,
        wp: usize,
        lp: isize,
        _: usize,
        owner: usize,
    ) -> isize {
        button_input(owner as Handle, window, message, wp);
        unsafe { DefSubclassProc(window, message, wp, lp) }
    }
    subclass(window, proc, owner as usize);
}

fn wheel_steps(delta: i32, lines: u32, remainder: i32) -> (i32, i32) {
    const WHEEL_DELTA: i64 = 120;
    let scale = if lines == u32::MAX { 1 } else { lines };
    let amount = i64::from(remainder) + i64::from(delta) * i64::from(scale);
    let steps = (amount / WHEEL_DELTA).clamp(i64::from(-i32::MAX), i64::from(i32::MAX));
    (steps as i32, (amount % WHEEL_DELTA) as i32)
}

pub(super) fn wheel_movement(window: Handle, wp: usize) -> (i32, bool) {
    let lines = wheel_scroll_lines();
    if lines == 0 {
        return (0, false);
    }
    let (previous, remainder) = WHEEL_REMAINDER.get();
    let (steps, remainder) = wheel_steps(
        (wp >> 16) as i16 as i32,
        lines,
        if previous == window { remainder } else { 0 },
    );
    WHEEL_REMAINDER.set((window, remainder));
    (steps, lines == u32::MAX)
}

pub(super) fn scroll_editor_wheel(window: Handle, wp: usize) {
    let (steps, page) = wheel_movement(window, wp);
    if steps == 0 {
        return;
    }
    if page {
        let command = if steps > 0 { 2 } else { 3 }; // SB_PAGEUP / SB_PAGEDOWN
        for _ in 0..steps.unsigned_abs() {
            send(window, EM_SCROLL, command, 0);
        }
    } else {
        send(window, EM_LINESCROLL, 0, -steps as isize);
    }
}

fn scroll_list_wheel(window: Handle, parent: Handle, wp: usize) {
    let (steps, page) = wheel_movement(window, wp);
    if steps == 0 {
        return;
    }
    let top = send(window, LB_GETTOPINDEX, 0, 0) as i32;
    let count = send(window, LB_GETCOUNT, 0, 0) as i32;
    if top < 0 || count <= 0 {
        return;
    }
    let distance = if page {
        let height = send(window, LB_GETITEMHEIGHT, 0, 0).max(1) as i32;
        steps.saturating_mul((bounds(window).height() / height).max(1))
    } else {
        steps
    };
    let next = top.saturating_sub(distance).clamp(0, count - 1);
    if next != top {
        reset_file_motion(window);
        send(window, LB_SETTOPINDEX, next as usize, 0);
        queue_scroll_sync(parent, window);
    }
}

fn paint_button_control(window: Handle, parent: Handle, id: usize, dc: Handle, rect: Rect) {
    let button_state = send(window, BM_GETSTATE, 0, 0);
    let item = DrawItem {
        kind: 4, // ODT_BUTTON
        id: id as u32,
        item: 0,
        action: 1, // ODA_DRAWENTIRE
        state: u32::from(button_state & 4 != 0) | (u32::from(button_state & 8 != 0) << 4),
        window,
        dc,
        rect,
        data: 0,
    };
    send(parent, WM_DRAWITEM, id, &item as *const _ as isize);
}

fn sidebar_button(id: usize) -> bool {
    matches!(
        id,
        git::EXPLORER_VIEW
            | git::CHANGES_VIEW
            | explorer::NEW_FILE
            | explorer::NEW_FOLDER
            | git::COMMIT
            | git::STAGE
            | git::UNSTAGE
            | git::REFRESH
            | git::GRAPH_BRANCH
            | git::GRAPH_COMPARE
            | git::FETCH
            | git::PULL
            | git::PUSH
    )
}

pub(super) fn queue_scroll_sync(parent: Handle, window: Handle) {
    let first = SCROLL_DIRTY.with_borrow_mut(|pending| {
        let first = pending.is_empty();
        if !pending.contains(&window) {
            pending.push(window);
        }
        first
    });
    if first && unsafe { PostMessageW(parent, SCROLL_SYNC, 0, 0) } == 0 {
        SCROLL_DIRTY.with_borrow_mut(Vec::clear);
    }
}

extern "system" fn control_proc(
    window: Handle,
    message: u32,
    wp: usize,
    lp: isize,
    _id: usize,
    toolbar: usize,
) -> isize {
    let parent = unsafe { GetParent(window) };
    let id = unsafe { GetDlgCtrlID(window) } as usize;
    if toolbar != 0 {
        if sidebar_button(id) && PAINT.get().is_some() {
            match message {
                WM_ERASEBKGND => return 1,
                WM_PAINT => {
                    buffered_paint(window, |dc, rect| {
                        paint_button_control(window, parent, id, dc, rect)
                    });
                    return 0;
                }
                WM_PRINTCLIENT => {
                    paint_button_control(window, parent, id, wp as Handle, bounds(window));
                    return 0;
                }
                _ => {}
            }
        }
        button_input(parent, window, message, wp);
        if matches!(message, WM_MOUSEMOVE | WM_MOUSELEAVE) && wp & 1 == 0 {
            return 0;
        }
    }
    let rich_edit = matches!(id, EDITOR | data_view::PRETTY_EDITOR);
    if rich_edit && swatches::before_input(window, message, lp) {
        return isize::from(message == WM_SETCURSOR);
    }
    if id == EDITOR
        && message == 0x0102
        && unsafe { GetKeyState(0x11) >= 0 && GetKeyState(0x12) >= 0 }
        && char::from_u32(wp as u32)
            .is_some_and(|ch| with_app(|app| app.pair_character(window, ch)).unwrap_or(false))
    {
        queue_scroll_sync(parent, window);
        return 0;
    }
    if rich_edit && message == WM_MOUSEWHEEL && wp & 0x0c == 0 {
        scroll_editor_wheel(window, wp);
        return 0;
    }
    let list = id == LIST;
    let browser_list = id == browser::RESULTS;
    let data_list = id == data_view::TREE;
    let row_list = list || browser_list || data_list || id == git::GRAPH_LIST;
    if list
        && matches!(message, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK)
        && wp & 0x0c == 0
        && bounds(window).has(Point::packed(lp))
        && list_at(window, lp).is_none()
        && with_app(|app| {
            if !app.explorer_context_available() {
                return false;
            }
            app.select_explorer_root();
            true
        })
        .unwrap_or(false)
    {
        MODIFIED_LIST_CLICK.set(false);
        unsafe { SetFocus(window) };
        return 0;
    }
    if list
        && matches!(message, WM_RBUTTONDOWN | WM_RBUTTONUP | WM_CONTEXTMENU)
        && with_app(|app| {
            if !app.explorer_context_available() {
                return false;
            }
            match message {
                WM_RBUTTONUP => app.open_explorer_context(Some(Point::packed(lp))),
                WM_CONTEXTMENU if lp == -1 => app.open_explorer_context(None),
                WM_CONTEXTMENU => {
                    app.open_explorer_context(Some(map_point(0, window, Point::packed(lp))));
                }
                _ => {}
            }
            true
        })
        .unwrap_or(false)
    {
        return 0;
    }
    if message == WM_MOUSEWHEEL && wp & 0x0c == 0 {
        if row_list {
            scroll_list_wheel(window, parent, wp);
            return 0;
        }
        if id == browser::QUERY_ID
            && let Some(list) =
                with_app(|app| app.browser_results_at(window, Point::packed(lp))).flatten()
        {
            scroll_list_wheel(list, parent, wp);
            return 0;
        }
    }
    if row_list && message == WM_MOUSEMOVE {
        if HOVERED_ROW.get().is_none_or(|(list, _)| list != window) {
            watch_mouse(window);
        }
        let next = bounds(window)
            .has(Point::packed(lp))
            .then(|| list_at(window, lp))
            .flatten();
        hover_row(window, next);
        const MOUSE_BUTTONS: usize = 0x73;
        if wp & MOUSE_BUTTONS == 0 {
            return 0;
        }
    }
    if row_list && message == WM_MOUSELEAVE {
        clear_file_hover(window);
        return 0;
    }
    if row_list && message == WM_NCDESTROY {
        reset_file_motion(window);
    }
    if row_list && matches!(message, WM_MOUSEWHEEL | WM_VSCROLL) {
        reset_file_motion(window);
    }
    let previous = if row_list
        && motion::enabled()
        && matches!(message, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_KEYDOWN)
    {
        visible_selection(window)
    } else {
        Vec::new()
    };
    if (list || browser_list)
        && message == WM_LBUTTONDBLCLK
        && let Some(row) = list_at(window, lp)
        && with_app(|app| app.run_file_row(window, row)).unwrap_or(false)
    {
        return 0;
    }
    if browser_list && (message == WM_MBUTTONDOWN || message == WM_LBUTTONDOWN && wp & 8 != 0) {
        if let Some(row) = list_at(window, lp) {
            select_file_row(window, row);
            unsafe {
                SetFocus(window);
            }
            with_app(|app| app.post_browser_click(window, row, Point::packed(lp), true));
        }
        return 0;
    }
    if (list || browser_list)
        && matches!(
            message,
            WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEMOVE | WM_CAPTURECHANGED
        )
        && with_app(|app| app.list_drag(window, message, wp, lp)).unwrap_or(false)
    {
        transition_selection(window, parent, previous);
        return 0;
    }
    if list && matches!(message, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK) {
        let modifiers = wp & 0x0c;
        MODIFIED_LIST_CLICK.set(modifiers != 0);
        if modifiers != 0 {
            if let Some(row) = list_at(window, lp) {
                unsafe {
                    SetFocus(window);
                }
                list_modified_click(window, row, modifiers & 4 != 0, modifiers & 8 != 0);
                transition_selection(window, parent, previous);
                unsafe {
                    PostMessageW(parent, EXPLORER_CLICK, row, modifiers as isize);
                }
            }
            return 0;
        }
    }
    if list && message == WM_LBUTTONUP && MODIFIED_LIST_CLICK.replace(false) {
        return 0;
    }
    if data_list
        && message == WM_LBUTTONDBLCLK
        && let Some(row) = list_at(window, lp)
        && with_app(|app| app.start_tree_edit(window, row, false)).unwrap_or(false)
    {
        return 0;
    }
    let deletes = id == EDITOR
        && matches!(
            (message, wp),
            (WM_KEYDOWN, 8 | 0x2e) | (0x0102, 8 | 0x7f) | (0x0300 | 0x0303, _)
        );
    if id == EDITOR && matches!(message, 0x0302 | 0x0440) {
        with_app(|app| app.invalidate_editor_styles(window));
    }
    let previous_delete = if deletes {
        with_app(App::dismiss_completion);
        DELETING_TEXT.replace(window)
    } else {
        0
    };
    if rich_edit && matches!(message, WM_PAINT | WM_PRINTCLIENT) {
        swatches::prepare(window);
    }
    let result = unsafe { DefSubclassProc(window, message, wp, lp) };
    if rich_edit {
        match message {
            WM_PAINT if wp == 0 => {
                with_client_dc(window, |dc| paint_editor_decorations(window, dc))
            }
            WM_PAINT | WM_PRINTCLIENT => paint_editor_decorations(window, wp as Handle),
            WM_SETTEXT | WM_SIZE => swatches::invalidate(window),
            _ => {}
        }
    }
    if deletes {
        DELETING_TEXT.set(previous_delete);
    }
    if data_list
        && message == WM_LBUTTONUP
        && let Some(row) = list_at(window, lp)
    {
        unsafe {
            PostMessageW(parent, data_view::TOGGLE, window as usize, row as isize);
        }
    }
    transition_selection(window, parent, previous);
    if list
        && message == WM_LBUTTONUP
        && let Some(item) = list_at(window, lp)
    {
        post_explorer_click(parent, window, item, Point::packed(lp));
    }
    if rich_edit && matches!(message, WM_SIZE | WM_SETTEXT | EM_SETTARGETDEVICE)
        || (rich_edit || row_list)
            && matches!(
                message,
                WM_MOUSEWHEEL
                    | WM_HSCROLL
                    | WM_VSCROLL
                    | WM_KEYDOWN
                    | WM_LBUTTONUP
                    | 0x0102
                    | EM_SCROLL
                    | EM_LINESCROLL
                    | EM_SETSCROLLPOS
                    | EM_SCROLLCARET
            )
    {
        queue_scroll_sync(parent, window);
    }
    result
}

fn paint_editor_decorations(editor: Handle, dc: Handle) {
    swatches::paint(editor, dc);
    with_app(|app| app.paint_syntax_errors(editor, dc));
}

pub(super) fn post_explorer_click(parent: Handle, window: Handle, row: usize, point: Point) {
    let data = send(window, LB_GETITEMDATA, row, 0) as usize;
    let dpi = PAINT.get().map_or(96, |paint| paint.dpi);
    let icon_left = file_row_icon_left((data >> 8) & 255, bounds(window).width(), dpi);
    let flag = if point.x < icon_left { TREE_ARROW } else { 0 };
    unsafe {
        PostMessageW(parent, EXPLORER_CLICK, row, flag);
    }
}

pub(super) fn handle_parent_message(message: u32, wp: usize, modifiers: isize) -> bool {
    match message {
        SCROLL_SYNC => {
            let dirty = SCROLL_DIRTY.with_borrow_mut(std::mem::take);
            with_app(|app| {
                for target in dirty {
                    app.redraw_scroll_position(target);
                }
            });
        }
        EXPLORER_CLICK => {
            with_app(|app| {
                if (app.is_tree() || app.git.open)
                    && modifiers & 0x0c == 0
                    && list_caret(app.list) == Some(wp)
                    && send(app.list, 0x0187, wp, 0) > 0
                {
                    app.track_explorer_selection();
                    let opened = match app.list_items.get(wp) {
                        Some(ListItem::Archive { path, .. }) if modifiers == TREE_ARROW => {
                            app.archive_toggle(path.clone())
                        }
                        _ => app.open_selected(),
                    };
                    if let Err(error) = opened {
                        app.show_error(error);
                    } else {
                        unsafe {
                            SetFocus(app.list);
                        }
                    }
                } else if app.is_tree() {
                    app.track_explorer_selection();
                }
            });
        }
        _ => return false,
    }
    true
}

fn set_button_hover(parent: Handle, window: Handle) {
    let previous = HOVERED_BUTTON.replace(window);
    if previous != window {
        if previous != 0 {
            motion::animate(
                parent,
                Key::control(previous, Effect::Hover),
                Area::Control,
                true,
                false,
            );
        }
        if window != 0 {
            watch_mouse(window);
            motion::animate(
                parent,
                Key::control(window, Effect::Hover),
                Area::Control,
                false,
                true,
            );
        }
    }
}

fn button_input(parent: Handle, window: Handle, message: u32, wp: usize) {
    let control = |effect, from, to| {
        motion::animate(
            parent,
            Key::control(window, effect),
            Area::Control,
            from,
            to,
        );
    };
    match message {
        WM_MOUSEMOVE => set_button_hover(parent, window),
        WM_MOUSELEAVE if HOVERED_BUTTON.get() == window => set_button_hover(parent, 0),
        0x0007 => control(Effect::Focus, false, true),
        0x0008 => {
            control(Effect::Focus, true, false);
            if PRESSED_BUTTON.get() == window {
                PRESSED_BUTTON.set(0);
                control(Effect::Press, true, false);
            }
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | 0x00f5 => {
            PRESSED_BUTTON.set(window);
            control(Effect::Press, false, true);
        }
        WM_KEYDOWN if matches!(wp, 13 | 32) && PRESSED_BUTTON.get() != window => {
            PRESSED_BUTTON.set(window);
            control(Effect::Press, false, true);
        }
        WM_CAPTURECHANGED | WM_LBUTTONUP | 0x0101 if PRESSED_BUTTON.get() == window => {
            PRESSED_BUTTON.set(0);
            control(Effect::Press, true, false);
        }
        _ => {}
    }
}

pub(super) fn button_tint(item: &DrawItem, palette: Paint, base: u32, active: bool) -> u32 {
    let level = |effect, steady| motion::value(Key::control(item.window, effect), steady);
    let hover = level(Effect::Hover, HOVERED_BUTTON.get() == item.window);
    let focus = level(Effect::Focus, item.state & 0x10 != 0);
    let pressed = level(Effect::Press, item.state & 1 != 0);
    let selection = level(Effect::Selected, active);
    let highlight = selection.max(hover * 0.85).max(focus * 0.7);
    let color = motion::mix(base, palette.selected_rgb, highlight);
    motion::mix(color, palette.accent, pressed * 0.24)
}

pub(super) fn file_row_tint(item: &DrawItem, palette: Paint) -> u32 {
    let index = item.item as usize;
    let key = |effect| Key::item(item.window, index, effect);
    let hover = f32::from(row_is_hovered(item.window, index));
    let selected = motion::value(key(Effect::Selected), item.state & 1 != 0);
    let color = motion::mix(palette.panel_rgb, palette.control_rgb, hover * 0.67);
    motion::mix(color, palette.selected_rgb, selected)
}

pub(super) struct Thumb {
    pub start: i32,
    pub length: i32,
    travel: i32,
    min: i32,
    range: i32,
}

impl Thumb {
    pub(super) fn measure(info: ScrollInfo, track: i32, minimum: i32) -> Option<Self> {
        let total = i64::from(info.max) - i64::from(info.min) + 1;
        let page = i64::from(info.page.max(1));
        if total <= page || track <= minimum {
            return None;
        }
        let range = (total - page).min(i64::from(i32::MAX)) as i32;
        let length = (i64::from(track) * page / total) as i32;
        let length = length.clamp(minimum, track);
        let travel = track - length;
        let offset = (i64::from(info.position) - i64::from(info.min)).clamp(0, i64::from(range));
        let start = (offset * i64::from(travel) / i64::from(range)) as i32;
        Some(Self {
            start,
            length,
            travel,
            min: info.min,
            range,
        })
    }

    pub(super) fn position(&self, offset: i32) -> i32 {
        let value = i64::from(offset.clamp(0, self.travel)) * i64::from(self.range);
        self.min
            .saturating_add(((value + i64::from(self.travel) / 2) / i64::from(self.travel)) as i32)
    }
}

impl App {
    pub(super) fn layout_workbench_header(&self, width: i32) {
        let margin = self.px(8);
        let spacing = |size| self.px(size + 2) - self.px(size);
        let gaps = self
            .toolbar
            .iter()
            .map(|&(_, size)| spacing(size))
            .sum::<i32>();
        let available = (width - 2 * margin - gaps).max(0);
        let wanted = self
            .toolbar
            .iter()
            .map(|&(_, size)| self.px(size))
            .sum::<i32>()
            .max(1);
        let mut x = margin;
        for &(button, size) in &self.toolbar {
            let button_width = self.px(size) * available.min(wanted) / wanted;
            place(button, x, self.px(4), button_width, self.px(25));
            show(button, button_width > 0);
            x += button_width + spacing(size);
        }
        let left = x + self.px(8);
        let right = width - margin;
        let room = right - left;
        let visible = room >= self.px(40);
        if visible {
            let width_hint = room.min(self.px(350));
            let x = ((width - width_hint) / 2).clamp(left, right - width_hint);
            place(self.open_anything, x, self.px(4), width_hint, self.px(26));
        }
        show(self.open_anything, visible);
    }

    pub(super) fn sync_scrollbars(&mut self) {
        let graph = self.graph_visible().then_some(self.git.graph.list);
        self.chrome
            .file_scroll
            .sync(self.window, self.sidebar.then_some(self.list));
        self.chrome.graph_scroll.sync(self.window, graph);
        let secondary = self
            .secondary_browser
            .as_ref()
            .map(|view| view.list)
            .filter(|&list| is_shown(list));
        self.chrome.browser_scroll.sync(self.window, secondary);
        for group in 0..self.chrome.panes.len() {
            self.sync_pane_scrollbars(group);
        }
    }

    fn sync_pane_scrollbars(&mut self, group: usize) {
        let document = self
            .group_document(group)
            .map(|index| &self.documents[index]);
        let input = document
            .and_then(|doc| doc.codex.as_ref().map(|tab| tab.input_window()))
            .filter(|&input| is_shown(input));
        let target = document.and_then(|document| {
            if document.source_visible() {
                Some((document.editor, !self.settings.wrap))
            } else if let Some(tab) = &document.codex {
                Some((tab.transcript_window(), false))
            } else if let Some(browser) = &document.browser {
                Some((browser.list, false))
            } else {
                let view = document.data_view.as_ref()?;
                view.tree_list().map(|list| (list, false)).or_else(|| {
                    view.pretty_editor().map(|editor| {
                        (
                            editor,
                            !self.settings.wrap && view.mode() != data_view::ViewMode::Markdown,
                        )
                    })
                })
            }
            .filter(|(editor, _)| is_shown(*editor))
        });
        let horizontal_target = target.and_then(|(editor, enabled)| {
            if matches!(
                unsafe { GetDlgCtrlID(editor) } as usize,
                EDITOR | data_view::PRETTY_EDITOR
            ) {
                sync_editor_horizontal_scroll(editor, enabled)
            } else {
                None
            }
        });
        let pane = &mut self.chrome.panes[group];
        let [vertical, horizontal] = &mut pane.bars;
        vertical.explorer = target.is_some_and(
            |(window, _)| unsafe { GetDlgCtrlID(window) } as usize == browser::RESULTS,
        );
        vertical.sync(self.window, target.map(|(editor, _)| editor));
        horizontal.sync(self.window, horizontal_target);
        pane.codex_input_scroll.sync(self.window, input);
    }

    #[cfg(test)]
    pub(super) fn codex_scrollbars(&self, group: usize) -> (Handle, Handle) {
        let pane = &self.chrome.panes[group];
        (pane.bars[0].handle, pane.codex_input_scroll.handle)
    }

    #[cfg(test)]
    pub(super) fn search_scrollbar(&self, group: usize) -> Handle {
        self.chrome.panes[group].bars[0].handle
    }

    pub(super) fn redraw_scroll_position(&mut self, target: Handle) {
        let id = unsafe { GetDlgCtrlID(target) } as usize;
        if matches!(id, codex::INPUT_ID | codex::TRANSCRIPT_ID) {
            if let Some(group) = self.chrome.panes.iter().position(|pane| {
                pane.bars[0].target == target || pane.codex_input_scroll.target == target
            }) {
                self.sync_pane_scrollbars(group);
            }
            return;
        }
        swatches::scrolled(target);
        if matches!(id, EDITOR | data_view::PRETTY_EDITOR)
            && let Some(group) = self
                .chrome
                .panes
                .iter()
                .position(|pane| pane.bars[0].target == target)
        {
            self.sync_pane_scrollbars(group);
        } else {
            self.chrome.file_scroll.redraw_position(target);
            self.chrome.graph_scroll.redraw_position(target);
            self.chrome.browser_scroll.redraw_position(target);
            for pane in &mut self.chrome.panes {
                for bar in &mut pane.bars {
                    bar.redraw_position(target);
                }
                pane.codex_input_scroll.redraw_position(target);
            }
        }
        if target == self.list && self.explorer_editing() {
            self.layout_explorer_edit();
        }
        if id == data_view::TREE {
            self.layout_tree_edits(Some(target));
        }
        if let Some((index, doc)) = self
            .documents
            .iter()
            .enumerate()
            .find(|(_, doc)| doc.editor == target)
            && doc.source_visible()
            && self.group_document(doc.group) == Some(index)
        {
            let mut pixel = Point::default();
            send(target, EM_GETSCROLLPOS, 0, &mut pixel as *mut _ as isize);
            let first = send(target, EM_GETFIRSTVISIBLELINE, 0, 0);
            let position = (target, first, pixel.y);
            let pane = &mut self.editor_panes[doc.group];
            if pane.gutter_scroll != position {
                pane.gutter_scroll = position;
                repaint(pane.gutter);
            }
        }
        self.schedule_viewport_highlight(target);
    }

    pub(super) fn repaint_scrollbars(&self) {
        for bar in [
            &self.chrome.file_scroll,
            &self.chrome.graph_scroll,
            &self.chrome.browser_scroll,
        ]
        .into_iter()
        .chain(
            self.chrome
                .panes
                .iter()
                .flat_map(|pane| pane.bars.iter().chain([&pane.codex_input_scroll])),
        )
        .filter(|bar| bar.visible)
        {
            repaint(bar.handle);
        }
    }

    pub(super) fn repaint_error_track(&self, target: Handle) {
        for pane in &self.chrome.panes {
            let bar = &pane.bars[0];
            if bar.visible && bar.target == target {
                repaint(bar.handle);
            }
        }
    }

    fn thumb(&self, bar: ScrollBar, rect: Rect) -> Option<Thumb> {
        let info = bar.scroll_info()?;
        Thumb::measure(
            info,
            if bar.horizontal {
                rect.width().min(bounds(bar.target).width())
            } else {
                rect.height()
            },
            self.px(20),
        )
    }

    fn scroll_to(&mut self, id: usize, coord: i32, grab: i32) {
        let bar = self.chrome.scrollbar(id);
        if !bar.visible {
            return;
        }
        let Some(thumb) = self.thumb(bar, bounds(bar.handle)) else {
            return;
        };
        let position = thumb.position(coord.saturating_sub(grab));
        if bar.is_list() {
            send(bar.target, LB_SETTOPINDEX, position as usize, 0);
        } else if bar.horizontal {
            set_editor_horizontal_position(bar.target, position);
        } else if thumb.range > u16::MAX.into()
            || matches!(
                unsafe { GetDlgCtrlID(bar.target) } as usize,
                codex::TRANSCRIPT_ID | codex::INPUT_ID
            )
        {
            let scroll = Point {
                x: scrollbar(bar.target, true).map_or(0, |bar| bar.position),
                y: position,
            };
            send(bar.target, EM_SETSCROLLPOS, 0, &scroll as *const _ as isize);
        } else {
            set_scroll_thumb(bar.target, false, position);
            send(
                bar.target,
                WM_VSCROLL,
                5 | ((position as u16 as usize) << 16),
                0,
            );
        }
        if bar.is_list() {
            reset_file_motion(bar.target);
        }
        queue_scroll_sync(self.window, bar.target);
    }

    fn paint_surface(&self, id: usize, dc: Handle, rect: Rect, palette: Paint) {
        match id {
            TABS_FIRST..=TABS_LAST => self.paint_tabs(id - TABS_FIRST, dc, rect, palette),
            BREADCRUMB_FIRST..=BREADCRUMB_LAST => {
                self.paint_breadcrumb(id - BREADCRUMB_FIRST, dc, rect, palette)
            }
            GUTTER_FIRST..=GUTTER_LAST => self.paint_gutter(id - GUTTER_FIRST, dc, rect, palette),
            dock::GUIDE | dock::SIDEBAR_SPLITTER | dock::SPLITTER_FIRST..=dock::SPLITTER_LAST => {
                self.paint_dock(id, dc, rect, palette)
            }
            DIVIDER => {
                let emphasis = motion::value(
                    Key::control(self.chrome.divider, Effect::Hover),
                    self.chrome.divider_lit(),
                );
                fill(dc, rect, palette.panel);
                let thickness = if emphasis > 0.55 {
                    self.px(2)
                } else {
                    self.px(1)
                };
                fill_color(
                    dc,
                    Rect::from_size((rect.width() - thickness) / 2, 0, thickness, rect.height()),
                    motion::mix(palette.border_rgb, palette.accent, emphasis),
                );
            }
            POPUP => self.paint_menu(dc, rect, palette),
            FILE_SCROLL
            | GRAPH_SCROLL
            | BROWSER_SCROLL
            | EDITOR_SCROLL_FIRST..=EDITOR_SCROLL_LAST
            | CODEX_INPUT_SCROLL_FIRST..=CODEX_INPUT_SCROLL_LAST => {
                let bar = self.chrome.scrollbar(id);
                let target = unsafe { GetDlgCtrlID(bar.target) } as usize;
                let rounded = matches!(
                    target,
                    codex::INPUT_ID | codex::TRANSCRIPT_ID | browser::RESULTS
                );
                let background = match target {
                    codex::INPUT_ID => codex::composer_color(palette),
                    codex::TRANSCRIPT_ID => palette.editor_rgb,
                    _ if bar.explorer => palette.panel_rgb,
                    _ => palette.editor_rgb,
                };
                fill_color(dc, rect, background);
                if let Some(thumb) = self.thumb(bar, rect) {
                    let inset = self.px(3).min(
                        if bar.horizontal {
                            rect.height()
                        } else {
                            rect.width()
                        } / 3,
                    );
                    let thumb_rect = if bar.horizontal {
                        Rect::from_size(thumb.start, inset, thumb.length, rect.height() - 2 * inset)
                    } else {
                        Rect::from_size(inset, thumb.start, rect.width() - 2 * inset, thumb.length)
                    };
                    let emphasis = motion::value(
                        Key::control(bar.handle, Effect::Hover),
                        self.chrome.scroll_lit(id),
                    );
                    let color = motion::mix(palette.thumb_rgb, palette.thumb_hover_rgb, emphasis);
                    if rounded {
                        fill_rounded(dc, thumb_rect, self.px(3).max(2), color);
                    } else {
                        fill_color(dc, thumb_rect, color);
                    }
                }
                if !bar.is_list() && !bar.horizontal {
                    self.paint_syntax_track(bar.target, dc, rect, palette);
                }
            }
            _ => {}
        }
    }

    fn surface_mouse(&mut self, window: Handle, id: usize, message: u32, wp: usize, point: Point) {
        if message == WM_MOUSEMOVE {
            watch_mouse(window);
        }
        match id {
            DIVIDER => self.sidebar_mouse(window, message, point),
            GUTTER_FIRST..=GUTTER_LAST if message == WM_MOUSEWHEEL => {
                if let Some(index) = self.group_document(id - GUTTER_FIRST) {
                    scroll_editor_wheel(self.documents[index].editor, wp);
                }
            }
            TABS_FIRST..=TABS_LAST => self.tabs_mouse(id - TABS_FIRST, message, wp, point),
            dock::SIDEBAR_SPLITTER | dock::SPLITTER_FIRST..=dock::SPLITTER_LAST => {
                self.splitter_mouse(window, message, point)
            }
            POPUP => self.menu_mouse(message, wp, point),
            FILE_SCROLL
            | GRAPH_SCROLL
            | BROWSER_SCROLL
            | EDITOR_SCROLL_FIRST..=EDITOR_SCROLL_LAST
            | CODEX_INPUT_SCROLL_FIRST..=CODEX_INPUT_SCROLL_LAST => {
                let old = self.chrome.scroll_lit(id);
                let bar = self.chrome.scrollbar(id);
                let coord = if bar.horizontal { point.x } else { point.y };
                match message {
                    WM_MOUSEMOVE => {
                        self.chrome.scroll_hover = Some(id);
                        if let Some(Drag::Scroll { id: held, grab }) = self.chrome.drag
                            && held == id
                        {
                            self.scroll_to(id, coord, grab);
                        }
                    }
                    WM_MOUSELEAVE => self.chrome.scroll_hover = None,
                    WM_LBUTTONDOWN => {
                        if let Some(thumb) = self.thumb(bar, bounds(window)) {
                            let grab = if (thumb.start..thumb.start + thumb.length).contains(&coord)
                            {
                                coord - thumb.start
                            } else {
                                thumb.length / 2
                            };
                            self.chrome.drag = Some(Drag::Scroll { id, grab });
                            unsafe {
                                SetCapture(window);
                            }
                            self.scroll_to(id, coord, grab);
                        }
                    }
                    WM_LBUTTONUP | WM_CAPTURECHANGED => {
                        if matches!(self.chrome.drag, Some(Drag::Scroll { id: held, .. }) if held == id)
                        {
                            self.chrome.drag = None;
                            if message == WM_LBUTTONUP {
                                unsafe {
                                    ReleaseCapture();
                                }
                            }
                        }
                    }
                    WM_MOUSEWHEEL if bar.target != 0 => {
                        send(bar.target, WM_MOUSEWHEEL, wp, 0);
                    }
                    _ => {}
                }
                let next = self.chrome.scroll_lit(id);
                if old != next {
                    motion::animate(
                        self.window,
                        Key::control(window, Effect::Hover),
                        Area::Control,
                        old,
                        next,
                    );
                }
            }
            _ => {}
        }
    }

    pub(super) fn sidebar_size(&self, width: i32) -> i32 {
        self.clamp_sidebar(self.px(self.settings.sidebar_width), width)
    }

    fn clamp_sidebar(&self, desired: i32, width: i32) -> i32 {
        let max = (width - self.px(220)).max(0).min(width * 2 / 3);
        desired.clamp(self.px(144).min(max), max)
    }

    fn sidebar_mouse(&mut self, window: Handle, message: u32, point: Point) {
        let old = self.chrome.divider_lit();
        let width = bounds(self.window).width();
        let x = map_point(window, self.window, point).x;
        match message {
            WM_LBUTTONDOWN => {
                self.layout_resizing = true;
                self.chrome.drag = Some(Drag::Sidebar {
                    x,
                    width: self.sidebar_size(width),
                    right: self.settings.sidebar_right,
                });
                unsafe {
                    SetCapture(window);
                }
            }
            WM_MOUSEMOVE => {
                self.chrome.divider_hover = true;
                if matches!(self.chrome.drag, Some(Drag::Sidebar { .. }))
                    && self.chrome.pending_sidebar_x.replace(x).is_none()
                    && unsafe { SetTimer(self.window, LAYOUT_RESIZE_TIMER, 16, 0) } == 0
                {
                    self.flush_sidebar_resize();
                }
            }
            WM_MOUSELEAVE => self.chrome.divider_hover = false,
            WM_LBUTTONUP | WM_CAPTURECHANGED => {
                if matches!(self.chrome.drag, Some(Drag::Sidebar { .. })) {
                    if message == WM_LBUTTONUP {
                        self.chrome.pending_sidebar_x = Some(x);
                    }
                    self.flush_sidebar_resize();
                    self.chrome.drag = None;
                    self.finish_layout_resize();
                    if message == WM_LBUTTONUP {
                        unsafe {
                            ReleaseCapture();
                        }
                    }
                    self.save_sidebar_settings();
                }
            }
            WM_LBUTTONDBLCLK => {
                self.settings.sidebar_width = Settings::default().sidebar_width;
                self.layout();
                self.save_sidebar_settings();
            }
            _ => {}
        }
        let next = self.chrome.divider_lit();
        if old != next {
            motion::animate(
                self.window,
                Key::control(window, Effect::Hover),
                Area::Control,
                old,
                next,
            );
        }
    }

    pub(super) fn flush_sidebar_resize(&mut self) {
        let Some(x) = self.chrome.pending_sidebar_x.take() else {
            return;
        };
        unsafe { KillTimer(self.window, LAYOUT_RESIZE_TIMER) };
        let Some(Drag::Sidebar {
            x: start,
            width: original,
            right,
        }) = self.chrome.drag
        else {
            return;
        };
        let width = bounds(self.window).width();
        let was_right = self.settings.sidebar_right;
        let crossed = if right {
            x < width / if was_right { 4 } else { 3 }
        } else if was_right {
            x > width * 2 / 3
        } else {
            x > width * 3 / 4
        };
        self.settings.sidebar_right = right ^ crossed;
        let desired = if crossed {
            original
        } else {
            original + if right { start - x } else { x - start }
        };
        let desired = (self.clamp_sidebar(desired, width) * 96 / self.dpi).max(144);
        if was_right == self.settings.sidebar_right && desired == self.settings.sidebar_width {
            return;
        }
        self.settings.sidebar_width = desired;
        self.layout_geometry();
        if was_right != self.settings.sidebar_right {
            repaint(self.window);
        }
    }

    pub(super) fn save_sidebar_settings(&self) {
        if let Err(error) = self.settings.save() {
            self.report(&crate::i18n::message(
                "ui.could.not.save.settings",
                &[(error).to_string()],
            ));
        }
    }

    fn tab_width(&self, document: &Document) -> i32 {
        let letters = document
            .label
            .chars()
            .map(|ch| if ch.is_ascii() { 7 } else { 13 })
            .sum::<i32>();
        self.px((letters + 74).clamp(118, 240))
    }

    fn tab_strip(&self, group: usize, area: Rect) -> TabStrip {
        let button_width = self.px(32).min(area.width());
        let room = area.width() - button_width;
        let widths = self
            .documents
            .iter()
            .filter(|doc| doc.group == group)
            .map(|doc| self.tab_width(doc));
        let total = widths.clone().sum::<i32>();
        let overflow = total > room && widths.clone().nth(1).is_some();
        let arrow_width = if overflow {
            (room / 4).min(self.px(29))
        } else {
            0
        };
        let viewport = room - 2 * arrow_width;
        let max_scroll = if overflow {
            (widths.map(|width| width.min(viewport)).sum::<i32>() - viewport).max(0)
        } else {
            0
        };
        TabStrip {
            viewport,
            max_scroll,
            arrow_width,
            new_tab: Rect::from_size(
                area.left + total.min(viewport),
                area.top,
                button_width,
                area.height(),
            ),
        }
    }

    fn tab_close_visible(&self, start: i32, end: i32, viewport: i32) -> bool {
        end <= viewport && end - start.max(0) >= self.px(54)
    }

    pub(super) fn tab_reveal(&mut self, index: usize) {
        let Some(doc) = self.documents.get(index) else {
            return;
        };
        let group = doc.group;
        let tabs = self.chrome.tab_handle(group);
        let TabStrip {
            viewport,
            max_scroll,
            ..
        } = self.tab_strip(group, bounds(tabs));
        let begin = self.documents[..index]
            .iter()
            .filter(|doc| doc.group == group)
            .map(|doc| self.tab_width(doc).min(viewport))
            .sum::<i32>();
        let end = begin + self.tab_width(doc).min(viewport);
        let offset = &mut self.chrome.panes[group].tab_offset;
        if begin < *offset {
            *offset = begin;
        } else if end > *offset + viewport {
            *offset = end - viewport;
        }
        *offset = (*offset).clamp(0, max_scroll);
        repaint(tabs);
    }

    pub(super) fn clamp_tab_scroll(&mut self) {
        for group in self.editor_groups() {
            let max = self
                .tab_strip(group, bounds(self.chrome.tab_handle(group)))
                .max_scroll;
            let offset = &mut self.chrome.panes[group].tab_offset;
            *offset = (*offset).clamp(0, max);
        }
    }

    pub(super) fn clear_tab_motion(&mut self) {
        for pane in &mut self.chrome.panes {
            motion::clear(pane.tabs);
            pane.tab_hover = None;
        }
    }

    fn tab_target(&self, group: usize, point: Point, viewport: i32) -> Option<(usize, bool)> {
        if point.x >= viewport
            || point.x < 0
            || point.y < 0
            || point.y >= bounds(self.chrome.tab_handle(group)).height()
        {
            return None;
        }
        let mut x = -self.chrome.panes[group].tab_offset;
        for (index, doc) in self
            .documents
            .iter()
            .enumerate()
            .filter(|(_, doc)| doc.group == group)
        {
            let end = x + self.tab_width(doc).min(viewport);
            if (x..end).contains(&point.x) {
                return Some((
                    index,
                    self.tab_close_visible(x, end, viewport) && point.x >= end - self.px(30),
                ));
            }
            x = end;
        }
        None
    }

    pub(super) fn editor_tab_at(&self, point: Point) -> Option<usize> {
        let group = self.pane_group_at(point)?;
        let strip = self.chrome.tab_handle(group);
        if !is_shown(strip) {
            return None;
        }
        let viewport = self.tab_strip(group, bounds(strip)).viewport;
        self.tab_target(group, map_point(self.window, strip, point), viewport)
            .map(|(index, _)| index)
    }

    pub(super) fn tab_cell(&self, index: usize) -> Option<Rect> {
        let doc = self.documents.get(index)?;
        let group = doc.group;
        let view = bounds(self.chrome.tab_handle(group));
        let viewport = self.tab_strip(group, view).viewport;
        let offset = self.documents[..index]
            .iter()
            .filter(|doc| doc.group == group)
            .map(|doc| self.tab_width(doc).min(viewport))
            .sum::<i32>()
            - self.chrome.panes[group].tab_offset;
        let cell = Rect {
            left: offset.max(0),
            right: (offset + self.tab_width(doc).min(viewport)).min(viewport),
            ..view
        };
        (cell.width() > 0).then_some(cell)
    }

    fn tab_insertion(&self, group: usize, point: Point) -> Option<dock::TabInsertion> {
        let rect = bounds(self.chrome.tab_handle(group));
        let viewport = self.tab_strip(group, rect).viewport;
        if !rect.has(point) || point.x >= viewport {
            return None;
        }
        let index = self
            .tab_target(group, point, viewport)
            .map(|(index, _)| index)
            .or_else(|| self.documents.iter().rposition(|doc| doc.group == group))?;
        let cell = self.tab_cell(index)?;
        Some(dock::TabInsertion::at(index, cell, point.x))
    }

    pub(super) fn animate_editor_tab_open(&self, index: usize) {
        let strip = self.chrome.tab_handle(self.documents[index].group);
        motion::open_tab(self.window, strip, index);
    }

    pub(super) fn finish_attachment_tab_open(&self, index: usize, previous: Option<usize>) {
        let strip = self.chrome.tab_handle(self.documents[index].group);
        motion::finish(Key::item(strip, index, Effect::TabOpen));
        motion::finish(Key::item(strip, index, Effect::Selected));
        if let Some(previous) = previous.filter(|&previous| {
            self.documents
                .get(previous)
                .is_some_and(|doc| doc.group == self.documents[index].group)
        }) {
            motion::finish(Key::item(strip, previous, Effect::Selected));
        }
        repaint(strip);
    }

    pub(super) fn animate_editor_tabs(&self, previous: Option<usize>, next: Option<usize>) {
        if previous == next {
            return;
        }
        for index in previous.into_iter().chain(next) {
            if let Some(rect) = self.tab_cell(index) {
                let group = self.documents[index].group;
                if Some(index) == previous && self.group_document(group) == Some(index) {
                    continue;
                }
                let selected = Some(index) == next;
                motion::animate(
                    self.window,
                    Key::item(self.chrome.tab_handle(group), index, Effect::Selected),
                    Area::Rect(rect),
                    !selected,
                    selected,
                );
            }
        }
    }

    fn paint_breadcrumb(&self, group: usize, dc: Handle, rect: Rect, palette: Paint) {
        fill(dc, rect, palette.background);
        let Some(doc) = self
            .group_document(group)
            .map(|index| &self.documents[index])
        else {
            return;
        };
        let area = Rect {
            left: self.px(13),
            right: rect.right - self.px(8),
            ..rect
        };
        let name = if let Some(tab) = &doc.terminal {
            tab.directory().display().to_string()
        } else if let Some(view) = &doc.browser {
            view.base().display().to_string()
        } else if let Some(path) = &doc.path {
            let shown = self
                .root
                .as_ref()
                .and_then(|root| path.strip_prefix(root).ok())
                .unwrap_or(path);
            let mut filename = area;
            if let Some(parent) = shown
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
            {
                let trail = parent
                    .components()
                    .map(|entry| entry.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("  ›  ");
                let separator = self.px(18);
                let width = text_width(dc, &trail, palette.font)
                    .min(area.width() - text_width(dc, &doc.label, palette.font) - separator);
                if width >= self.px(32) {
                    let end = area.left + width;
                    draw_label(
                        dc,
                        Rect { right: end, ..area },
                        &trail,
                        palette.font,
                        palette.muted,
                        false,
                    );
                    draw_label(
                        dc,
                        Rect {
                            left: end,
                            right: end + separator,
                            ..area
                        },
                        "›",
                        palette.font,
                        palette.muted,
                        true,
                    );
                    filename.left = end + separator;
                }
            }
            draw_label(
                dc,
                filename,
                &doc.label,
                palette.font,
                palette.foreground,
                false,
            );
            return;
        } else {
            doc.label.clone()
        };
        draw_label(dc, area, &name, palette.font, palette.muted, false);
    }

    fn paint_tabs(&self, group: usize, dc: Handle, rect: Rect, palette: Paint) {
        let tabs = self.chrome.tab_handle(group);
        fill(dc, rect, palette.chrome);
        let TabStrip {
            viewport,
            max_scroll,
            arrow_width,
            new_tab,
        } = self.tab_strip(group, rect);
        let mut start = -self.chrome.panes[group].tab_offset;
        let current_group = self.active_group() == group;
        let selected_index = self.group_document(group);
        let hovered = self.chrome.panes[group]
            .tab_hover
            .and_then(|point| self.tab_target(group, point, viewport));
        for (index, document) in self
            .documents
            .iter()
            .enumerate()
            .filter(|(_, doc)| doc.group == group)
        {
            let end = start + self.tab_width(document).min(viewport);
            if start >= viewport {
                break;
            }
            if end > 0 {
                let active = selected_index == Some(index);
                let over = hovered.is_some_and(|(tab, _)| tab == index);
                let selected = motion::value(Key::item(tabs, index, Effect::Selected), active);
                let hover = if over { 1.0 } else { 0.0 };
                let opened = motion::value(Key::item(tabs, index, Effect::TabOpen), true);
                let slide = ((1.0 - opened) * self.px(6) as f32).round() as i32;
                let cell = Rect {
                    left: start.max(0),
                    right: end.min(viewport),
                    ..rect
                };
                let audio_target = document.audio.as_ref().is_some_and(|view| {
                    self.audio_drop
                        .is_some_and(|drop| drop.tab && drop.surface == view.surface)
                });
                let idle = motion::mix(
                    palette.chrome_rgb,
                    palette.selected_rgb,
                    if audio_target { 1.0 } else { hover },
                );
                let background = motion::mix(idle, palette.editor_rgb, selected * opened);
                let tint = |color| motion::mix(background, color, opened);
                fill_color(dc, cell, background);
                if audio_target {
                    fill(
                        dc,
                        Rect {
                            bottom: cell.top + self.px(2).max(1),
                            ..cell
                        },
                        palette.accent_brush,
                    );
                }
                if selected > 0.0 {
                    fill_color(
                        dc,
                        Rect {
                            top: rect.bottom - self.px(2),
                            right: cell.left + (cell.width() as f32 * opened).round() as i32,
                            ..cell
                        },
                        motion::mix(
                            background,
                            if current_group {
                                palette.accent
                            } else {
                                palette.muted
                            },
                            selected * opened * if current_group { 1.0 } else { 0.42 },
                        ),
                    );
                }
                let has_close = self.tab_close_visible(start, end, viewport);
                let has_icon = end - start >= self.px(74);
                if has_icon && opened > 0.14 {
                    icon(
                        dc,
                        Point {
                            x: start + self.px(11),
                            y: (rect.height() + slide) / 2,
                        },
                        if document.codex.is_some() {
                            CODEX_TAB_ICON
                        } else if document.is_terminal() {
                            11
                        } else {
                            file_icon(document.path.as_deref())
                        },
                        palette,
                        self.dpi,
                        cell,
                    );
                }
                let label = Rect {
                    left: (start + self.px(if has_icon { 33 } else { 7 })).max(0),
                    right: (end - self.px(if has_close { 32 } else { 6 })).min(viewport),
                    top: rect.top + slide,
                    ..rect
                };
                if label.width() > 0 {
                    draw_label(
                        dc,
                        label,
                        &document.label,
                        if document.transient {
                            palette.preview_font
                        } else {
                            palette.font
                        },
                        tint(motion::mix(
                            palette.muted,
                            palette.foreground,
                            selected.max(0.45 + hover * 0.35),
                        )),
                        false,
                    );
                }
                if has_close {
                    let close = Rect::from_size(
                        end - self.px(26),
                        self.px(5),
                        self.px(21),
                        rect.height() - self.px(10),
                    );
                    if hovered == Some((index, true)) && opened > 0.0 {
                        fill_rounded(
                            dc,
                            close,
                            self.px(4),
                            motion::mix(background, palette.control_rgb, opened),
                        );
                    }
                    let visibility = if document.dirty {
                        1.0
                    } else {
                        selected.max(0.55 + hover * 0.45)
                    };
                    if visibility > 0.0 {
                        draw_label(
                            dc,
                            close,
                            if document.dirty && !over { "●" } else { "×" },
                            palette.font,
                            motion::mix(
                                background,
                                if document.dirty {
                                    palette.accent
                                } else {
                                    palette.foreground
                                },
                                visibility * opened,
                            ),
                            true,
                        );
                    }
                }
                if end > 0 && end <= viewport {
                    fill(
                        dc,
                        Rect::from_size(end - 1, rect.top, 1, rect.height()),
                        palette.border,
                    );
                }
            }
            start = end;
        }
        paint_closed_tab(
            dc,
            tabs,
            Rect {
                right: viewport,
                ..rect
            },
            palette,
            self.px(4),
        );
        if max_scroll > 0 {
            for (index, arrow) in ["‹", "›"].into_iter().enumerate() {
                let cell = Rect::from_size(
                    new_tab.right + index as i32 * arrow_width,
                    0,
                    arrow_width,
                    rect.height(),
                );
                if self.chrome.panes[group]
                    .tab_hover
                    .is_some_and(|point| cell.has(point))
                {
                    fill(dc, cell, palette.control);
                }
                draw_label(
                    dc,
                    cell,
                    arrow,
                    palette.large_font,
                    palette.foreground,
                    true,
                );
            }
        }
        if self.chrome.panes[group]
            .tab_hover
            .is_some_and(|point| new_tab.has(point))
        {
            fill(dc, new_tab, palette.control);
        }
        draw_label(
            dc,
            new_tab,
            "+",
            palette.large_font,
            palette.foreground,
            true,
        );
        fill(
            dc,
            Rect {
                top: rect.bottom - 1,
                ..rect
            },
            palette.border,
        );
    }

    pub(super) fn cancel_tab_drag(&mut self) -> bool {
        let Some(drag) = self.chrome.tab_drag.take() else {
            return false;
        };
        let tabs = self.chrome.tab_handle(drag.group);
        unsafe {
            KillTimer(self.window, TAB_DRAG_TIMER);
            if GetCapture() == tabs {
                ReleaseCapture();
            }
        }
        self.clear_dock();
        repaint(tabs);
        true
    }

    pub(super) fn poll_tab_drag(&mut self) {
        let Some(drag) = self.chrome.tab_drag else {
            return;
        };
        let tabs = self.chrome.tab_handle(drag.group);
        if drag.sample.is_none()
            && unsafe { GetCapture() == tabs && GetForegroundWindow() == self.window }
        {
            return;
        }
        if unsafe { GetAsyncKeyState(0x1b) < 0 } {
            self.cancel_tab_drag();
            return;
        }
        let primary_button = if unsafe { GetSystemMetrics(23) } == 0 {
            1
        } else {
            2
        };
        let held = unsafe { GetAsyncKeyState(primary_button) < 0 || GetAsyncKeyState(0x12) < 0 };
        if let Some(screen) = cursor_position() {
            let (window, _) = window_at(0, screen);
            self.track_tab_drag_pointer(screen, window, held);
        } else if !held {
            self.cancel_tab_drag();
        }
    }

    fn track_tab_drag_pointer(&mut self, screen: Point, window: Handle, held: bool) {
        let Some(drag) = self.chrome.tab_drag else {
            return;
        };
        let group = drag.group;
        let tabs = self.chrome.tab_handle(group);
        let point = map_point(0, tabs, screen);
        let sample = (point.x, point.y, window);
        if held {
            if drag.sample == Some(sample) {
                return;
            }
            self.chrome.tab_drag.as_mut().unwrap().sample = Some(sample);
        }
        if window != self.window && self.transfer_target(tabs, point).is_none() {
            if held {
                self.clear_dock();
            } else {
                self.cancel_tab_drag();
            }
            return;
        }
        self.tabs_mouse(
            group,
            if held { WM_MOUSEMOVE } else { WM_LBUTTONUP },
            0,
            point,
        );
    }

    fn tabs_mouse(&mut self, group: usize, message: u32, wp: usize, point: Point) {
        let tabs = self.chrome.tab_handle(group);
        let area = bounds(tabs);
        let TabStrip {
            viewport,
            max_scroll,
            arrow_width,
            new_tab,
        } = self.tab_strip(group, area);
        let on_arrow = |point: Point| max_scroll > 0 && area.has(point) && point.x >= new_tab.right;
        if let Some(drag) = self.chrome.tab_drag.filter(|drag| drag.group == group) {
            let distance = (point.x - drag.origin.x)
                .abs()
                .max((point.y - drag.origin.y).abs());
            let moved = drag.started || distance >= self.px(7);
            match message {
                WM_MOUSEMOVE if moved => {
                    self.chrome.tab_drag.as_mut().unwrap().started = true;
                    if self.preview_tab_transfer(tabs, point, dock::TabKind::File) {
                        return;
                    }
                    let target_group = if area.has(point) {
                        Some(group)
                    } else {
                        self.other_tab_at(tabs, point)
                    };
                    if let Some(target_group) = target_group {
                        let strip = self.chrome.tab_handle(target_group);
                        let point = map_point(tabs, strip, point);
                        if let Some(insertion) = self.tab_insertion(target_group, point) {
                            self.show_tab_insertion(strip, insertion.edge);
                        } else {
                            self.clear_dock();
                        }
                    } else {
                        let (target, pane) = self.docking_for_tab(tabs, point);
                        let moving = self
                            .documents
                            .iter()
                            .position(|doc| doc.editor == drag.editor);
                        self.show_tab_dock(target, pane, moving);
                    }
                    return;
                }
                WM_LBUTTONUP => {
                    let (target, pane) = self.docking_for_tab(tabs, point);
                    self.cancel_tab_drag();
                    if moved
                        && let Some(index) = self
                            .documents
                            .iter()
                            .position(|doc| doc.editor == drag.editor)
                    {
                        self.pin_tab(index);
                        if let Some(target) = self.transfer_target(tabs, point) {
                            if let Err(error) = self.move_document_to_window(index, target) {
                                self.show_error(error);
                            }
                        } else if area.has(point) {
                            if let Some(insertion) = self.tab_insertion(group, point) {
                                self.move_document(index, insertion.index(index));
                            }
                        } else if let Some(other_group) = self.other_tab_at(tabs, point) {
                            let strip = self.chrome.tab_handle(other_group);
                            let insertion =
                                self.tab_insertion(other_group, map_point(tabs, strip, point));
                            self.move_to_group(index, other_group, insertion);
                        } else {
                            if target == dock::Destination::Window {
                                if let Err(error) = self.detach_document(index) {
                                    self.show_error(error);
                                }
                            } else {
                                let previous = drag.previous.and_then(|editor| {
                                    self.documents.iter().position(|doc| doc.editor == editor)
                                });
                                self.split_document(index, target, previous, pane);
                            }
                        }
                    }
                    repaint(tabs);
                    return;
                }
                // A foreground change can take capture while the button is still held.
                WM_CAPTURECHANGED => return,
                WM_MOUSEMOVE | WM_MOUSEWHEEL => self.clear_dock(),
                _ => {}
            }
        }
        match message {
            WM_MOUSEMOVE | WM_MOUSELEAVE => {
                let target = |point: Point| {
                    if new_tab.has(point) {
                        (None, Some(2))
                    } else if on_arrow(point) {
                        (
                            None,
                            Some(i32::from(point.x >= new_tab.right + arrow_width)),
                        )
                    } else {
                        (self.tab_target(group, point, viewport), None)
                    }
                };
                let next = (message == WM_MOUSEMOVE).then_some(point);
                let old = self.chrome.panes[group].tab_hover.map(target);
                let current = next.map(target);
                self.chrome.panes[group].tab_hover = next;
                if old == current {
                    return;
                }
                let from = old.and_then(|hit| hit.0).map(|hit| hit.0);
                let to = current.and_then(|hit| hit.0).map(|hit| hit.0);
                for index in from.into_iter().chain(to.filter(|_| to != from)) {
                    if let Some(rect) = self.tab_cell(index) {
                        repaint_rect(tabs, rect);
                    }
                }
                if old.and_then(|hit| hit.1) != current.and_then(|hit| hit.1) {
                    repaint_rect(tabs, new_tab);
                    if max_scroll > 0 {
                        repaint_rect(
                            tabs,
                            Rect {
                                left: new_tab.right,
                                ..area
                            },
                        );
                    }
                }
                return;
            }
            WM_MOUSEWHEEL => {
                motion::clear(tabs);
                let delta = (wp >> 16) as i16 as i32;
                let offset = &mut self.chrome.panes[group].tab_offset;
                *offset = (*offset - delta).clamp(0, max_scroll);
            }
            WM_LBUTTONDBLCLK => {
                if let Some((index, false)) = self.tab_target(group, point, viewport) {
                    self.pin_tab(index);
                }
            }
            WM_LBUTTONDOWN | WM_MBUTTONDOWN => {
                if message == WM_LBUTTONDOWN && new_tab.has(point) {
                    if let Some(index) = self.group_document(group) {
                        self.activate(index, false);
                    }
                    self.command(browser::NEW_TAB);
                } else if on_arrow(point) {
                    motion::clear(tabs);
                    let step = self.px(132).min(viewport)
                        * if point.x < new_tab.right + arrow_width {
                            -1
                        } else {
                            1
                        };
                    let offset = &mut self.chrome.panes[group].tab_offset;
                    *offset = (*offset + step).clamp(0, max_scroll);
                } else if let Some((index, close)) = self.tab_target(group, point, viewport) {
                    if close || message == WM_MBUTTONDOWN {
                        self.close_document(index);
                    } else {
                        let previous = self.active.map(|index| self.documents[index].editor);
                        self.activate(index, true);
                        self.chrome.tab_drag = Some(TabDrag {
                            group,
                            editor: self.documents[index].editor,
                            origin: point,
                            previous,
                            started: false,
                            sample: None,
                        });
                        unsafe {
                            SetCapture(tabs);
                            SetTimer(self.window, TAB_DRAG_TIMER, 25, 0);
                        }
                    }
                }
            }
            _ => return,
        }
        repaint(tabs);
    }

    fn other_tab_at(&self, from: Handle, point: Point) -> Option<usize> {
        let point = map_point(from, self.window, point);
        let group = self.pane_group_at(point)?;
        let target = self.chrome.tab_handle(group);
        (target != from && is_shown(target) && relative_rect(target, self.window).has(point))
            .then_some(group)
    }

    #[cfg(test)]
    pub(super) fn verify_editor_tab_drag(&mut self) -> io::Result<()> {
        let first = self.documents.len();
        self.new_document()?;
        self.new_document()?;
        let group = self.active_group();
        let first_editor = self.documents[first].editor;
        let dragged_editor = self.documents[first + 1].editor;
        let position = |app: &App, index, dx| {
            let cell = app.tab_cell(index).expect("visible editor tab");
            Point {
                x: cell.left + dx,
                y: cell.height() / 2,
            }
        };
        let from = position(self, first + 1, 10);
        let to = position(self, first, 2);
        self.tabs_mouse(group, WM_LBUTTONDOWN, 0, from);
        self.tabs_mouse(group, WM_MOUSEMOVE, 0, to);
        assert!(is_shown(self.dock.guide));
        self.tabs_mouse(group, WM_CAPTURECHANGED, 0, Point::default());
        assert!(self.chrome.tab_drag.is_some());
        let screen = map_point(self.chrome.tab_handle(group), 0, to);
        self.track_tab_drag_pointer(screen, self.window, false);
        assert!(self.chrome.tab_drag.is_none());
        assert!(!is_shown(self.dock.guide));
        assert_eq!(self.active, Some(first));
        assert_eq!(self.documents[first].editor, dragged_editor);
        assert_eq!(self.documents[first + 1].editor, first_editor);
        self.remove_document(first + 1, false);
        self.remove_document(first, false);
        Ok(())
    }

    pub(super) fn open_menu(&mut self, owner: usize, rows: &[(usize, &str)]) {
        if self
            .chrome
            .menu
            .as_ref()
            .is_some_and(|menu| menu.owner == owner && menu.completion.is_none())
        {
            self.close_menu(true);
            return;
        }
        self.show_action_menu(owner, rows, None, None, false);
    }

    pub(super) fn open_context_menu(
        &mut self,
        rows: &[(usize, &str)],
        anchor: Point,
        keyboard: bool,
    ) {
        self.show_action_menu(0, rows, Some(anchor), None, keyboard);
    }

    pub(super) fn open_dropdown(&mut self, control: Handle, rows: &[(usize, &str)]) {
        if self
            .chrome
            .menu
            .as_ref()
            .is_some_and(|menu| menu.dropdown == Some(control))
        {
            self.close_menu(true);
            return;
        }
        let anchor = relative_rect(control, self.window);
        self.show_action_menu(
            0,
            rows,
            Some(Point {
                x: anchor.left,
                y: anchor.bottom,
            }),
            Some(control),
            true,
        );
    }

    pub(super) fn dismiss_menu_at(&mut self, target: Handle, screen: Point) {
        let Some(menu) = self.chrome.menu.as_ref() else {
            return;
        };
        let point = map_point(0, self.window, screen);
        if target == self.chrome.popup
            && self
                .chrome
                .popup_bounds
                .get()
                .is_some_and(|rect| rect.has(point))
        {
            return;
        }
        if let Some(control) = menu.dropdown {
            if target == control && relative_rect(control, self.window).has(point) {
                return;
            }
        } else if !self.context_menu_open()
            && self.toolbar.iter().any(|&(control, _)| control == target)
        {
            return;
        }
        self.close_menu(menu.dropdown.is_none());
    }

    fn show_action_menu(
        &mut self,
        owner: usize,
        rows: &[(usize, &str)],
        anchor: Option<Point>,
        dropdown: Option<Handle>,
        keyboard: bool,
    ) {
        let previous_focus = self
            .chrome
            .menu
            .as_ref()
            .map_or_else(|| unsafe { GetFocus() }, |menu| menu.previous_focus);
        if let Some(previous) = self.menu_owner().filter(|&id| id != 0 && id != owner) {
            self.animate_menu_button(previous, false);
        }
        self.chrome.closing_menu = None;
        motion::clear(self.chrome.popup);
        self.chrome.menu = Some(Menu {
            owner,
            anchor,
            dropdown,
            rows: rows
                .iter()
                .map(|&(id, text)| (id, text.to_owned()))
                .collect(),
            active: keyboard
                .then(|| rows.iter().position(|row| row.0 != 0))
                .flatten(),
            scroll: 0,
            completion: None,
            previous_focus,
        });
        self.position_menu();
        if owner != 0 {
            self.animate_menu_button(owner, true);
        }
        if dropdown.is_none() {
            self.animate_menu_reveal(true);
        }
        unsafe {
            SetFocus(self.chrome.popup);
        }
    }

    pub(super) fn show_suggestions(&mut self, suggestions: Suggestions) {
        let opening = self.suggestion_editor() != Some(suggestions.editor);
        if opening {
            self.chrome.closing_menu = None;
            motion::clear(self.chrome.popup);
        }
        let selected = self.chrome.menu.as_ref().and_then(|menu| {
            let current = menu.completion.as_ref()?;
            if current.editor != suggestions.editor {
                return None;
            }
            let candidate = current.candidates.get(menu.active?)?;
            suggestions
                .candidates
                .iter()
                .position(|new| new.label == candidate.label && new.kind == candidate.kind)
        });
        let rows = suggestions
            .candidates
            .iter()
            .enumerate()
            .map(|(index, candidate)| {
                (
                    index + 1,
                    format!("{}\t{}", candidate.label, candidate.kind.label()),
                )
            })
            .collect();
        self.chrome.menu = Some(Menu {
            owner: 0,
            anchor: None,
            dropdown: None,
            rows,
            active: selected.or(Some(0)),
            scroll: 0,
            previous_focus: suggestions.editor,
            completion: Some(suggestions),
        });
        self.position_menu();
        if opening {
            self.animate_menu_reveal(true);
        }
        self.reveal_menu_row();
    }

    fn animate_menu_button(&self, id: usize, open: bool) {
        let window = self.toolbar_handle(id);
        motion::animate(
            self.window,
            Key::control(window, Effect::Selected),
            Area::Control,
            !open,
            open,
        );
    }

    fn animate_menu_reveal(&self, open: bool) {
        motion::animate(
            self.window,
            Key::control(self.chrome.popup, Effect::Reveal),
            Area::Control,
            !open,
            open,
        );
    }

    pub(super) fn suggestion_editor(&self) -> Option<Handle> {
        Some(self.chrome.menu.as_ref()?.completion.as_ref()?.editor)
    }

    pub(super) fn emmet_suggestion(&self) -> bool {
        self.chrome.menu.as_ref().is_some_and(Menu::emmet)
    }

    fn menu_geometry(&self, menu: &Menu) -> (i32, i32) {
        let available = bounds(self.window);
        let width = self
            .px(if menu.emmet() {
                330
            } else if menu.completion.is_some() {
                264
            } else if menu.anchor.is_some() {
                270
            } else {
                302
            })
            .min(available.width());
        let height = self.menu_height(menu);
        (width, height)
    }

    fn menu_height(&self, menu: &Menu) -> i32 {
        self.px(8)
            + menu
                .rows
                .iter()
                .map(|row| self.px(if row.0 == 0 { 9 } else { 27 }))
                .sum::<i32>()
    }

    pub(super) fn position_menu(&self) {
        let Some(menu) = self.chrome.menu.as_ref() else {
            return;
        };
        let available = bounds(self.window);
        let (width, height) = self.menu_geometry(menu);
        let rect = if let Some(control) = menu.dropdown {
            let anchor = relative_rect(control, self.window);
            let gap = self.px(3);
            let below = (available.bottom - anchor.bottom - gap).max(0);
            let above = (anchor.top - gap).max(0);
            let opens_above = height > below && above > below;
            let height = height.min(if opens_above { above } else { below });
            let top = if opens_above {
                anchor.top - gap - height
            } else {
                anchor.bottom + gap
            };
            Rect::from_size(
                anchor.left.clamp(0, available.right - width),
                top,
                width,
                height,
            )
        } else if let Some(point) = menu.anchor {
            let height = height.min(available.height());
            let left = if point.x + width > available.right && point.x >= width {
                point.x - width
            } else {
                point.x
            };
            let top = if point.y + height > available.bottom && point.y >= height {
                point.y - height
            } else {
                point.y
            };
            Rect::from_size(
                left.clamp(0, available.right - width),
                top.clamp(0, available.bottom - height),
                width,
                height,
            )
        } else {
            self.control_menu_rect(menu, available, width, height)
        };
        if self.chrome.popup_bounds.replace(Some(rect)) != Some(rect) {
            show_overlay(self.chrome.popup, rect);
        }
    }

    fn control_menu_rect(&self, menu: &Menu, available: Rect, width: i32, height: i32) -> Rect {
        let anchor = if let Some(suggestions) = &menu.completion {
            let editor = suggestions.editor;
            let mut caret = Point::default();
            send(
                editor,
                0x00d6,
                &mut caret as *mut _ as usize,
                if menu.emmet() {
                    suggestions.range.start
                } else {
                    suggestions.caret
                } as isize,
            );
            let caret = map_point(editor, self.window, caret);
            Rect::from_size(caret.x, caret.y, 1, self.px(self.settings.points + 9))
        } else {
            relative_rect(self.toolbar_handle(menu.owner), self.window)
        };
        let below = (available.height() - anchor.bottom - self.px(3)).max(0);
        let above = (anchor.top - self.px(3)).max(0);
        let graph_picker = matches!(menu.owner, git::GRAPH_BRANCH | git::GRAPH_COMPARE);
        let opens_up =
            (graph_picker || menu.completion.is_some()) && height > below && above > below;
        let height = height.min(if opens_up { above } else { below }).min(
            if menu.completion.is_some() || graph_picker {
                self.px(224)
            } else {
                i32::MAX
            },
        );
        let top = if opens_up {
            anchor.top - height
        } else {
            anchor.bottom
        };
        Rect::from_size(
            anchor.left.clamp(0, available.width() - width),
            top.max(0),
            width,
            height,
        )
    }

    pub(super) fn close_menu(&mut self, restore: bool) {
        if let Some(menu) = self.chrome.menu.take() {
            let dropdown = menu.dropdown;
            self.chrome.popup_bounds.set(None);
            if menu.owner != 0 {
                self.animate_menu_button(menu.owner, false);
            }
            if restore && menu.previous_focus != 0 && menu.previous_focus != self.chrome.popup {
                unsafe {
                    SetFocus(menu.previous_focus);
                }
            } else if restore {
                self.focus_editor();
            }
            if motion::enabled() && dropdown.is_none() {
                self.chrome.closing_menu = Some(menu);
                self.animate_menu_reveal(false);
                self.finish_chrome_motion();
            } else {
                self.chrome.closing_menu = None;
                motion::clear(self.chrome.popup);
                show(self.chrome.popup, false);
            }
            if let Some(control) = dropdown {
                let hovered = cursor_position()
                    .is_some_and(|point| window_from_screen_point(point) == control);
                if hovered || HOVERED_BUTTON.get() == control {
                    set_button_hover(self.window, if hovered { control } else { 0 });
                }
                if PRESSED_BUTTON.get() == control {
                    PRESSED_BUTTON.set(0);
                }
                motion::finish(Key::control(control, Effect::Hover));
                motion::finish(Key::control(control, Effect::Press));
                repaint(control);
            }
        }
    }

    pub(super) fn animate_editor_tools(&mut self, open: bool) {
        let key = Key::control(self.editor_tools, Effect::Reveal);
        if open {
            self.cancel_editor_tools_motion();
        } else {
            for window in [
                self.mode_label,
                self.query,
                self.replacement,
                self.action,
                self.second,
                self.third,
                self.dismiss,
            ] {
                show(window, false);
            }
            self.chrome.closing_editor_tools = true;
        }
        motion::animate(self.window, key, Area::Control, !open, open);
        self.finish_chrome_motion();
    }

    pub(super) fn cancel_editor_tools_motion(&mut self) {
        if self.chrome.closing_editor_tools {
            self.chrome.closing_editor_tools = false;
            clear_clip(self.editor_tools);
        }
        motion::clear(self.editor_tools);
    }

    pub(super) fn finish_chrome_motion(&mut self) {
        self.finish_dock_motion();
        if self.chrome.closing_menu.is_some()
            && !motion::active(Key::control(self.chrome.popup, Effect::Reveal))
        {
            self.chrome.closing_menu = None;
            show(self.chrome.popup, false);
        }
        if self.chrome.closing_editor_tools {
            let key = Key::control(self.editor_tools, Effect::Reveal);
            if motion::active(key) {
                let area = bounds(self.editor_tools);
                let height =
                    ((area.height() as f32 * motion::value(key, false)).round() as i32).max(1);
                clip_client(
                    self.editor_tools,
                    Rect {
                        top: area.bottom - height,
                        ..area
                    },
                );
            } else {
                show(self.editor_tools, false);
                self.cancel_editor_tools_motion();
            }
        }
    }

    pub(super) fn menu_owner(&self) -> Option<usize> {
        self.chrome.menu.as_ref().map(|menu| menu.owner)
    }

    pub(super) fn context_menu_open(&self) -> bool {
        self.chrome
            .menu
            .as_ref()
            .is_some_and(|menu| menu.anchor.is_some())
    }

    pub(super) fn menu_key(&mut self, key: i32) -> bool {
        let Some(menu) = self.chrome.menu.as_mut() else {
            return false;
        };
        match key {
            0x1b => self.close_menu(true),
            13 | 32 | 9
                if key == 13
                    || key == 9 && menu.completion.is_some()
                    || key == 32 && menu.completion.is_none() =>
            {
                if let Some(index) = menu.active {
                    self.run_menu_index(index);
                }
            }
            0x24 | 0x23 | 0x26 | 0x28 => {
                let old = menu.active;
                let next = |index| {
                    menu.rows
                        .iter()
                        .enumerate()
                        .skip(index)
                        .find(|(_, row)| row.0 != 0)
                        .map(|(i, _)| i)
                };
                let prev = |end| {
                    menu.rows
                        .iter()
                        .enumerate()
                        .take(end)
                        .rev()
                        .find(|(_, row)| row.0 != 0)
                        .map(|(i, _)| i)
                };
                menu.active = match key {
                    0x24 => next(0),
                    0x23 => prev(menu.rows.len()),
                    0x26 => menu.active.and_then(prev).or_else(|| prev(menu.rows.len())),
                    _ => next(menu.active.map_or(0, |i| i + 1)).or_else(|| next(0)),
                };
                let next = menu.active;
                self.animate_menu_selection(old, next);
                self.reveal_menu_row();
            }
            0x25 | 0x27
                if menu.completion.is_none()
                    && BUTTONS.iter().any(|button| button.0 == menu.owner) =>
            {
                let index = BUTTONS
                    .iter()
                    .position(|button| button.0 == menu.owner)
                    .unwrap_or(0);
                let next = if key == 0x25 {
                    index + BUTTONS.len() - 1
                } else {
                    index + 1
                };
                self.command(BUTTONS[next % BUTTONS.len()].0);
            }
            _ => return false,
        }
        true
    }

    fn reveal_menu_row(&mut self) {
        let popup = self.chrome.popup;
        let viewport = bounds(popup).height();
        let dpi = self.dpi;
        let px = |value| value * dpi / 96;
        if let Some(menu) = self.chrome.menu.as_mut()
            && let Some(index) = menu.active
        {
            let top = px(4)
                + menu.rows[..index]
                    .iter()
                    .map(|row| px(if row.0 == 0 { 9 } else { 27 }))
                    .sum::<i32>();
            if top < menu.scroll + px(4) {
                menu.scroll = (top - px(4)).max(0);
            } else if top + px(27) > menu.scroll + viewport - px(4) {
                menu.scroll = top + px(31) - viewport;
            }
        }
        repaint(popup);
    }

    fn menu_mouse(&mut self, message: u32, wp: usize, point: Point) {
        let Some(menu) = self.chrome.menu.as_ref() else {
            return;
        };
        if message == WM_MOUSEWHEEL {
            let height = self.menu_height(menu);
            let max = (height - bounds(self.chrome.popup).height()).max(0);
            let delta = (wp >> 16) as i16 as i32;
            let scroll = (menu.scroll - self.px(delta) / 2).clamp(0, max);
            let point = map_point(0, self.chrome.popup, point);
            let dropdown = menu.dropdown.is_some();
            let menu = self.chrome.menu.as_mut().expect("visible menu");
            menu.active = None;
            menu.scroll = scroll;
            if dropdown {
                self.menu_mouse(WM_MOUSEMOVE, 0, point);
            }
            repaint(self.chrome.popup);
            return;
        }
        let area = bounds(self.chrome.popup);
        let mut y = self.menu_row_top(menu);
        let mut index = None;
        for (i, (id, _)) in menu.rows.iter().enumerate() {
            let h = self.px(if *id == 0 { 9 } else { 27 });
            let row = Rect::from_size(self.px(4), y, area.width() - 2 * self.px(4), h);
            if *id != 0 && area.has(point) && row.has(point) {
                index = Some(i);
                break;
            }
            y += h;
        }
        if message == WM_LBUTTONUP && bounds(self.chrome.popup).has(point) {
            if let Some(i) = index {
                self.run_menu_index(i);
            }
        } else if matches!(message, WM_MOUSEMOVE | WM_MOUSELEAVE) {
            let next = if message == WM_MOUSELEAVE {
                None
            } else {
                index
            };
            if next != menu.active {
                let previous = menu.active;
                let dropdown = menu.dropdown.is_some();
                self.chrome.menu.as_mut().expect("visible menu").active = next;
                if dropdown {
                    repaint(self.chrome.popup);
                } else {
                    self.animate_menu_selection(previous, next);
                }
            }
        }
    }

    fn menu_reveal(&self, menu: &Menu) -> f32 {
        if menu.dropdown.is_some() {
            1.0
        } else {
            motion::value(
                Key::control(self.chrome.popup, Effect::Reveal),
                self.chrome.menu.is_some(),
            )
        }
    }

    fn menu_row_top(&self, menu: &Menu) -> i32 {
        self.px(4)
            - menu.scroll
            - ((1.0 - self.menu_reveal(menu)) * self.px(4) as f32).round() as i32
    }

    fn animate_menu_selection(&self, old: Option<usize>, next: Option<usize>) {
        if old == next {
            return;
        }
        for index in old.into_iter().chain(next) {
            let selected = Some(index) == next;
            motion::animate(
                self.window,
                Key::item(self.chrome.popup, index, Effect::Hover),
                Area::Control,
                !selected,
                selected,
            );
        }
    }

    fn run_menu_index(&mut self, index: usize) {
        let Some(menu) = self.chrome.menu.as_ref() else {
            return;
        };
        let id = menu.rows[index].0;
        if let Some(suggestions) = &menu.completion {
            let selection_now = selection(suggestions.editor);
            if selection_now.start != suggestions.caret
                || selection_now.end != suggestions.caret
                || self.completion_pending == Some(suggestions.editor)
            {
                self.complete(false);
                return;
            }
            let editor = suggestions.editor;
            let range = suggestions.range;
            let choice = &suggestions.candidates[index];
            let caret = range.start + text::wide_offset(&choice.insert, choice.caret);
            let value = choice.insert.clone();
            self.close_menu(false);
            self.dismiss_completion_request();
            select(editor, range.start, range.end);
            self.insert(editor, &value);
            select(editor, caret, caret);
            send(editor, EM_SCROLLCARET, 0, 0);
            self.focus_editor();
            self.update_status();
        } else {
            self.close_menu(true);
            self.command(id);
        }
    }

    fn paint_menu(&self, dc: Handle, rect: Rect, palette: Paint) {
        let Some(menu) = self
            .chrome
            .menu
            .as_ref()
            .or(self.chrome.closing_menu.as_ref())
        else {
            return;
        };
        let shown = self.menu_reveal(menu);
        let background = motion::mix(palette.panel_rgb, palette.menu_rgb, shown);
        let text_tone = |color| motion::mix(background, color, shown);
        fill_color(dc, rect, text_tone(palette.border_rgb));
        fill_color(
            dc,
            Rect::from_size(1, 1, rect.width() - 2, rect.height() - 2),
            background,
        );
        let mut y = self.menu_row_top(menu);
        for (index, (id, text)) in menu.rows.iter().enumerate() {
            let height = self.px(if *id == 0 { 9 } else { 27 });
            let row = Rect::from_size(self.px(4), y, rect.width() - 2 * self.px(4), height);
            if *id == 0 {
                fill_color(
                    dc,
                    Rect::from_size(self.px(9), y + height / 2, rect.width() - self.px(18), 1),
                    text_tone(palette.border_rgb),
                );
            } else {
                let selected = if menu.dropdown.is_some() {
                    f32::from(menu.active == Some(index))
                } else {
                    motion::value(
                        Key::item(self.chrome.popup, index, Effect::Hover),
                        menu.active == Some(index),
                    )
                };
                if selected > 0.0 {
                    fill_rounded(
                        dc,
                        Rect {
                            top: row.top + 1,
                            bottom: row.bottom - 1,
                            ..row
                        },
                        self.px(4).max(2),
                        motion::mix(background, palette.selected_rgb, selected * shown),
                    );
                }
                let mut label = Rect {
                    left: self.px(14),
                    right: rect.right - self.px(14),
                    ..row
                };
                if let Some((name, shortcut)) = text.split_once('\t') {
                    let emmet = menu.emmet();
                    let right_aligned = emmet || menu.anchor.is_some();
                    if emmet {
                        let size = self.px(14);
                        icons::paint(
                            dc,
                            Rect::from_size(
                                label.left,
                                row.top + (row.height() - size) / 2,
                                size,
                                size,
                            ),
                            icons::Icon::Component,
                            text_tone(palette.accent),
                        );
                        label.left += size + self.px(6);
                    }
                    let separator = if right_aligned {
                        label.right
                            - text_width(dc, shortcut, palette.font).min(label.width() / 2)
                            - self.px(10)
                    } else {
                        rect.right - self.px(if menu.completion.is_some() { 60 } else { 108 })
                    };
                    draw_label(
                        dc,
                        Rect {
                            right: separator,
                            ..label
                        },
                        name,
                        palette.font,
                        text_tone(if emmet {
                            palette.accent
                        } else {
                            palette.foreground
                        }),
                        false,
                    );
                    draw_label(
                        dc,
                        Rect {
                            left: separator + if right_aligned { self.px(10) } else { 0 },
                            ..label
                        },
                        shortcut,
                        palette.font,
                        text_tone(palette.muted),
                        false,
                    );
                } else {
                    draw_label(
                        dc,
                        label,
                        text,
                        palette.font,
                        text_tone(palette.foreground),
                        false,
                    );
                }
            }
            y += height;
        }
    }
}

const VIDEO_FILE_ICON: usize = 23;
pub(super) const CODEX_TAB_ICON: usize = 24;

pub(super) fn file_icon(path: Option<&Path>) -> usize {
    let Some(path) = path else {
        return 0;
    };
    if video_view::supported(path) {
        return VIDEO_FILE_ICON;
    }
    let name = path.file_name().and_then(OsStr::to_str).unwrap_or("");
    if name.eq_ignore_ascii_case("Cargo.toml") {
        return 15;
    }
    if name.eq_ignore_ascii_case("Cargo.lock")
        || matches!(name, "package-lock.json" | "pnpm-lock.yaml" | "yarn.lock")
    {
        return 16;
    }
    if name.to_ascii_lowercase().starts_with("readme") {
        return 19;
    }
    if audio_view::supported(path) || audio_view::is_project(path) {
        return 20;
    }
    match path
        .extension()
        .and_then(OsStr::to_str)
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "rs" => 3,
        "js" | "mjs" | "cjs" => 4,
        "ts" | "mts" | "cts" => 5,
        "jsx" => 21,
        "tsx" => 22,
        "py" | "pyi" | "pyw" => 6,
        "json" | "jsonc" | "toml" | "yaml" | "yml" | "ini" | "lock" | "xml" => 7,
        "html" | "htm" | "css" | "less" | "scss" => 8,
        "md" | "markdown" | "txt" | "rst" => 9,
        "png" | "jpg" | "jpeg" | "webp" | "ico" | "bmp" | "svg" => 10,
        "zip" | "7z" | "rar" | "tar" | "gz" | "xz" => 17,
        "exe" | "msi" | "dll" | "com" => 18,
        "sh" | "ps1" | "cmd" | "bat" => 11,
        "c" | "h" | "cpp" | "hpp" | "cs" | "java" | "go" | "rb" | "php" | "sql" => 12,
        _ if name.starts_with('.') || name.eq_ignore_ascii_case("Dockerfile") => 7,
        _ => 0,
    }
}

pub(super) fn folder_icon(path: &Path, open: bool) -> usize {
    let name = path
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    let type_id = match name.as_str() {
        "src" | "source" => 1,
        "app" | "apps" => 2,
        "target" | "build" | "dist" => 3,
        "debug" => 4,
        "release" => 5,
        "test" | "tests" | "__tests__" => 6,
        ".git" => 7,
        "assets" | "images" | "public" | "static" => 8,
        _ => 0,
    };
    32 + type_id * 2 + usize::from(open)
}

fn folder_shape(code: usize) -> bool {
    (32..=49).contains(&code)
}

pub(super) fn icon(dc: Handle, point: Point, code: usize, palette: Paint, dpi: i32, clip: Rect) {
    let size = 18 * dpi / 96;
    let rect = Rect::from_size(point.x, point.y - size / 2, size, size);
    if rect.left < clip.left || rect.right > clip.right {
        return;
    }
    let (glyph, tone) = match code {
        4 => ("JS", 2),
        5 => ("TS", 3),
        6 => ("Py", 3),
        7 => ("{}", 2),
        8 => ("<>", 1),
        9 => ("≡", 3),
        11 => (">_", 5),
        12 => ("# ", 4),
        13 => ("!", 1),
        _ => ("□", 0),
    };
    if folder_shape(code) {
        let folder = (code - 32) / 2;
        let open = !code.is_multiple_of(2);
        let colors = [
            rgb(141, 167, 179),
            rgb(123, 203, 131),
            rgb(239, 139, 138),
            rgb(125, 175, 213),
            rgb(246, 174, 85),
            rgb(226, 128, 164),
            rgb(178, 149, 226),
            rgb(238, 144, 103),
            rgb(93, 191, 185),
        ];
        let badge = ["", "‹›", "▪", "◎", "›", "↑", "✓", "•", "▧"][folder];
        let color = colors[folder];
        let p = |value| value * dpi / 96;
        let inner = Rect::from_size(rect.left + p(2), rect.top + p(6), p(14), p(9));
        fill_color(
            dc,
            Rect::from_size(inner.left, inner.top - p(2), p(6), p(2)),
            color,
        );
        fill_color(dc, inner, color);
        if open {
            fill_color(
                dc,
                Rect::from_size(inner.left + p(2), inner.top + p(2), p(13), p(1)),
                palette.editor_rgb,
            );
            fill_color(
                dc,
                Rect::from_size(inner.left + p(2), inner.top + p(3), p(13), p(5)),
                color,
            );
        }
        if !badge.is_empty() {
            draw_label(
                dc,
                Rect::from_size(inner.left + p(4), inner.top - p(1), p(10), p(11)),
                badge,
                palette.icon_font,
                rgb(27, 43, 51),
                true,
            );
        }
    } else if matches!(code, 50 | 51) {
        paint_file_mark(dc, rect, 17, palette, dpi);
    } else if matches!(code, 0 | 3 | 10 | 15..=19) {
        paint_file_mark(dc, rect, code, palette, dpi);
    } else if matches!(code, 20..=22 | VIDEO_FILE_ICON | CODEX_TAB_ICON) {
        let (glyph, color) = match code {
            20 => (icons::Icon::Pitch, palette.icons[4]),
            21 => (icons::Icon::Component, palette.icons[5]),
            VIDEO_FILE_ICON => (icons::Icon::Video, palette.icons[5]),
            CODEX_TAB_ICON => (icons::Icon::Codex, palette.accent),
            _ => (icons::Icon::Component, palette.icons[3]),
        };
        icons::paint(dc, rect, glyph, color);
    } else {
        draw_label(
            dc,
            rect,
            glyph,
            palette.icon_font,
            palette.icons[tone],
            true,
        );
    }
}

fn paint_file_mark(dc: Handle, rect: Rect, code: usize, palette: Paint, dpi: i32) {
    let size = |value: i32| value * dpi / 96;
    let pixel = |x, y, width, height, color| {
        fill_color(
            dc,
            Rect::from_size(
                rect.left + size(x),
                rect.top + size(y),
                size(width).max(1),
                size(height).max(1),
            ),
            color,
        );
    };
    let background = palette.editor_rgb;
    match code {
        0 => {
            for (x, y, w, h) in [
                (4, 2, 7, 1),
                (4, 3, 1, 13),
                (5, 15, 9, 1),
                (13, 5, 1, 10),
                (10, 3, 1, 3),
                (11, 4, 2, 2),
            ] {
                pixel(x, y, w, h, palette.muted);
            }
        }
        3 => {
            let orange = if palette.editor_rgb == rgb(24, 29, 35) {
                rgb(249, 155, 103)
            } else {
                rgb(186, 74, 26)
            };
            for (x, y, w, h) in [
                (5, 3, 8, 12),
                (3, 5, 12, 8),
                (8, 1, 2, 3),
                (8, 14, 2, 3),
                (1, 8, 3, 2),
                (14, 8, 3, 2),
                (3, 3, 3, 3),
                (12, 3, 3, 3),
                (3, 12, 3, 3),
                (12, 12, 3, 3),
            ] {
                pixel(x, y, w, h, orange);
            }
            pixel(5, 5, 8, 8, background);
            draw_label(dc, rect, "R", palette.icon_font, orange, true);
        }
        10 => {
            let green = rgb(74, 174, 163);
            pixel(3, 2, 12, 14, green);
            pixel(5, 4, 8, 10, background);
            pixel(6, 5, 2, 2, green);
            for (x, y, w, h) in [(6, 12, 6, 1), (7, 11, 5, 1), (9, 10, 3, 1), (10, 9, 2, 1)] {
                pixel(x, y, w, h, green);
            }
        }
        15 => {
            let coral = rgb(212, 119, 122);
            pixel(2, 2, 14, 14, coral);
            pixel(3, 3, 12, 12, background);
            draw_label(dc, rect, "T", palette.icon_font, palette.foreground, true);
        }
        16 => {
            let yellow = rgb(235, 179, 68);
            pixel(6, 3, 6, 2, yellow);
            pixel(5, 5, 2, 4, yellow);
            pixel(11, 5, 2, 4, yellow);
            pixel(4, 8, 10, 7, yellow);
            pixel(8, 10, 2, 3, rgb(50, 45, 33));
        }
        17 => {
            let olive = rgb(164, 175, 67);
            pixel(4, 2, 10, 14, olive);
            for y in 4..=12 {
                pixel(8 + y % 2, y, 1, 1, rgb(49, 55, 35));
            }
            pixel(8, 13, 3, 2, rgb(49, 55, 35));
        }
        18 => {
            let coral = rgb(229, 122, 104);
            pixel(2, 4, 14, 10, coral);
            pixel(3, 7, 12, 6, background);
            pixel(4, 5, 1, 1, background);
            pixel(6, 5, 1, 1, background);
        }
        19 => {
            let blue = rgb(95, 178, 243);
            pixel(5, 2, 8, 14, blue);
            pixel(3, 4, 12, 10, blue);
            pixel(8, 5, 2, 2, rgb(24, 43, 55));
            pixel(8, 8, 2, 5, rgb(24, 43, 55));
        }
        _ => {}
    }
}

fn file_row_icon_left(depth: usize, width: i32, dpi: i32) -> i32 {
    let px = |n| n * dpi / 96;
    (px(16) + depth.min(40) as i32 * px(14)).min((width - px(72)).max(px(16)))
}

pub(super) fn file_row_label_left(depth: usize, width: i32, dpi: i32) -> i32 {
    file_row_icon_left(depth, width, dpi) + 22 * dpi / 96
}

pub(super) fn paint_file_row(item: &DrawItem, palette: Paint, dpi: i32) {
    let selected = motion::value(
        Key::item(item.window, item.item as usize, Effect::Selected),
        item.state & 1 != 0,
    );
    let background = file_row_tint(item, palette);
    fill_color(item.dc, item.rect, background);
    if item.item == u32::MAX {
        return;
    }
    let px = |n| n * dpi / 96;
    let depth = (item.data >> 8) & 255;
    let code = item.data & 255;
    if code == 14 {
        fill(item.dc, item.rect, palette.chrome);
        let label = list_label(item.window, item.item as usize);
        draw_label(
            item.dc,
            Rect {
                left: item.rect.left + px(9),
                right: item.rect.right - px(4),
                ..item.rect
            },
            &label,
            palette.font,
            palette.muted,
            false,
        );
        return;
    }
    if selected > 0.0 {
        fill_color(
            item.dc,
            Rect {
                right: item.rect.left + px(2),
                ..item.rect
            },
            motion::mix(background, palette.accent, selected),
        );
    }
    let x = item.rect.left + file_row_icon_left(depth, item.rect.width(), dpi);
    let mut guide = item.rect.left + px(11);
    while guide < x - px(5) {
        fill(
            item.dc,
            Rect::from_size(guide, item.rect.top, 1, item.rect.height()),
            palette.border,
        );
        guide += px(14).max(1);
    }
    let center_y = (item.rect.top + item.rect.bottom) / 2;
    let tree = folder_shape(code) || matches!(code, 50 | 51);
    if tree {
        let open = motion::value(
            Key::item(item.window, item.item as usize, Effect::Arrow),
            !code.is_multiple_of(2),
        );
        chevron(
            item.dc,
            Point {
                x: x - px(10),
                y: center_y,
            },
            px(3).max(2),
            open,
            palette.muted,
        );
    }
    icon(
        item.dc,
        Point { x, y: center_y },
        code,
        palette,
        dpi,
        item.rect,
    );
    let label = list_label(item.window, item.item as usize);
    let badge = ((item.data >> 16) & 255) as u8;
    let badge_color = match badge {
        b'U' | b'A' => palette.icons[5],
        b'D' | b'!' => palette.icons[1],
        _ => palette.icons[2],
    };
    let badge_rect = Rect {
        left: item.rect.right - px(23),
        right: item.rect.right - px(5),
        ..item.rect
    };
    if badge != 0 {
        if item.data & (1 << 24) != 0 {
            let dot = px(6).max(3);
            fill_rounded(
                item.dc,
                Rect::from_size(badge_rect.right - px(7), center_y - dot / 2, dot, dot),
                dot / 2,
                motion::mix(background, badge_color, 0.78),
            );
        } else {
            draw_label(
                item.dc,
                badge_rect,
                &char::from(badge).to_string(),
                palette.font,
                badge_color,
                true,
            );
        }
    }
    let cell = Rect {
        left: item.rect.left + file_row_label_left(depth, item.rect.width(), dpi),
        right: if badge == 0 {
            item.rect.right - px(5)
        } else {
            badge_rect.left - px(2)
        },
        ..item.rect
    };
    if cell.width() > 0 {
        draw_label(
            item.dc,
            cell,
            &label,
            palette.font,
            if badge == 0 {
                palette.foreground
            } else {
                motion::mix(palette.foreground, badge_color, 0.8)
            },
            false,
        );
    }
}

pub(super) fn chevron(dc: Handle, center: Point, radius: i32, open: f32, color: u32) {
    let (sin, cos) = (open * std::f32::consts::FRAC_PI_2).sin_cos();
    let point = |x: f32, y: f32| Point {
        x: center.x + ((x * cos - y * sin) * radius as f32).round() as i32,
        y: center.y + ((x * sin + y * cos) * radius as f32).round() as i32,
    };
    let tip = point(0.7, 0.0);
    stroke_line(dc, point(-0.6, -1.0), tip, color);
    stroke_line(dc, point(-0.6, 1.0), tip, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dismissing_dropdown_releases_nested_button_hover() -> io::Result<()> {
        let _ole = Ole::init()?;
        let class = "MakerDropdownHoverTest";
        setup(class, window_proc)?;
        register()?;
        let window = main_window(class)?;
        let mut app = App::new(window)?;
        let panel = child(window, 0, "STATIC", "", 0)?;
        let button = child(panel, 0, "BUTTON", "", BS_OWNERDRAW)?;
        watch_child_button(button, window);
        place(panel, 150, 150, 180, 100);
        place(button, 0, 0, 100, 24);
        show(panel, true);
        show(button, true);
        motion::set_enabled(window, true);

        let hover = Key::control(button, Effect::Hover);
        send(button, WM_MOUSEMOVE, 0, 0x0004_0004);
        assert_eq!(HOVERED_BUTTON.get(), button);
        assert!(motion::active(hover));
        app.open_dropdown(button, &[(1, "First choice")]);
        let outside = map_point(window, 0, Point { x: 24, y: 24 });
        app.dismiss_menu_at(window, outside);
        assert!(app.chrome.menu.is_none());
        assert!(HOVERED_BUTTON.get() != button);
        assert_eq!(motion::value(hover, false), 0.0);

        send(button, WM_MOUSEMOVE, 0, 0x0004_0004);
        assert_eq!(HOVERED_BUTTON.get(), button);
        motion::finish(hover);
        assert_eq!(motion::value(hover, HOVERED_BUTTON.get() == button), 1.0);
        send(button, WM_MOUSELEAVE, 0, 0);
        motion::set_enabled(window, false);
        unsafe { DestroyWindow(window) };
        Ok(())
    }

    #[test]
    fn new_tab_button_follows_the_last_tab_and_works_when_tabs_overflow() -> io::Result<()> {
        let _ole = Ole::init()?;
        let class = "MakerNewTabButtonTest";
        setup(class, window_proc)?;
        register()?;
        terminal::register()?;
        let window = main_window(class)?;
        let mut app = App::new(window)?;
        let group = app.active_group();
        let area = bounds(app.chrome.tab_handle(group));
        assert_eq!(app.tab_strip(group, area).new_tab.left, 0);
        app.new_document()?;
        let button = app.tab_strip(group, area).new_tab;
        assert_eq!(button.left, app.tab_cell(0).unwrap().right);
        assert!(button.right < area.right);
        app.tabs_mouse(
            group,
            WM_LBUTTONDOWN,
            1,
            Point {
                x: area.right - 1,
                y: 5,
            },
        );
        assert_eq!(app.documents.len(), 1);
        app.tabs_mouse(
            group,
            WM_LBUTTONDOWN,
            1,
            Point {
                x: button.left + 3,
                y: 5,
            },
        );
        assert!(app.documents[1].browser.is_some());
        for _ in 0..12 {
            app.new_document()?;
        }
        let overflow = app.tab_strip(group, area);
        assert!(overflow.max_scroll > 0);
        assert_eq!(overflow.new_tab.left, overflow.viewport);
        assert_eq!(
            overflow.new_tab.right + 2 * overflow.arrow_width,
            area.right
        );
        app.tabs_mouse(
            group,
            WM_LBUTTONDOWN,
            1,
            Point {
                x: overflow.new_tab.left + 3,
                y: 5,
            },
        );
        assert!(app.documents.last().unwrap().browser.is_some());
        unsafe { DestroyWindow(window) };
        Ok(())
    }

    #[test]
    fn welcome_terminal_button_has_no_shortcut_badge() -> io::Result<()> {
        let _ole = Ole::init()?;
        let class = "MakerWelcomeTerminalButtonTest";
        setup(class, window_proc)?;
        register()?;
        terminal::register()?;
        let window = main_window(class)?;
        let mut app = App::new(window)?;
        app.settings.theme = Theme::Dark;
        app.apply_preferences();
        let palette = PAINT.get().unwrap();
        let mut item = DrawItem {
            kind: 4,
            id: WELCOME_TERMINAL as u32,
            item: 0,
            action: 1,
            state: 0,
            window: app.welcome_actions[3],
            dc: 0,
            rect: Rect::from_size(0, 0, app.px(320), app.px(33)),
            data: 0,
        };
        let button_color = button_tint(&item, palette, palette.control_rgb, false);
        assert_ne!(button_color, palette.editor_rgb);
        assert_eq!(
            rendered_pixel(
                Point {
                    x: app.px(304),
                    y: app.px(16)
                },
                |dc| {
                    item.dc = dc;
                    paint_workbench_action(&item, palette);
                }
            )?,
            button_color
        );
        unsafe { DestroyWindow(window) };
        Ok(())
    }

    #[test]
    fn editor_horizontal_scrollbar_follows_content() -> io::Result<()> {
        let _ole = Ole::init()?;
        let class = "MakerHorizontalScrollbarTest";
        setup(class, window_proc)?;
        register()?;
        let window = main_window(class)?;
        let result = (|| {
            let mut app = App::new(window)?;
            app.settings.wrap = false;
            app.settings.font = "Consolas".into();
            app.settings.points = 11;
            app.apply_preferences();
            app.add_document(None, "Horizontal".into(), "short", Encoding::default())?;
            let group = app.active_group();
            let editor = app.editor().unwrap();
            show(window, true);
            let bar = |app: &App| app.chrome.panes[group].bars[1];
            let scroll = || {
                let mut position = Point::default();
                send(editor, EM_GETSCROLLPOS, 0, &mut position as *mut _ as isize);
                position
            };
            let height = bounds(editor).height();
            assert!(!bar(&app).visible);
            let mut long = "wide text ".repeat(180);
            long.push_str(&"\nMore text".repeat(120));
            set_editor_text(editor, &long);
            app.redraw_scroll_position(editor);
            let horizontal = bar(&app);
            assert!(horizontal.visible);
            assert!(bounds(editor).height() < height);
            let info = horizontal.scroll_info().unwrap();
            let end = info.max - info.page as i32 + 1;
            assert!(end > 0 && end < info.max);
            let position = Point { x: 0, y: 80 };
            send(editor, EM_SETSCROLLPOS, 0, &position as *const _ as isize);
            let y = scroll().y;
            assert!(y > 0);
            app.scroll_to(EDITOR_SCROLL_FIRST + 2 * group + 1, i32::MAX, 0);
            assert_eq!(scroll().x, end);
            assert_eq!(scroll().y, y);
            let overflow = Point { x: info.max, y };
            send(editor, EM_SETSCROLLPOS, 0, &overflow as *const _ as isize);
            app.redraw_scroll_position(editor);
            assert_eq!(scroll().x, end);
            set_editor_text(editor, "short once more");
            unsafe { UpdateWindow(editor) };
            app.redraw_scroll_position(editor);
            assert!(!bar(&app).visible);
            assert_eq!(bounds(editor).height(), height);
            assert_eq!(scroll().x, 0);
            set_editor_text(editor, &long);
            app.redraw_scroll_position(editor);
            assert!(bar(&app).visible);
            app.settings.wrap = true;
            app.apply_preferences();
            assert!(!bar(&app).visible);
            assert_eq!(bounds(editor).height(), height);
            app.settings.wrap = false;
            app.apply_preferences();
            assert!(bar(&app).visible);
            set_editor_text(editor, &"x".repeat(52));
            unsafe { UpdateWindow(editor) };
            app.redraw_scroll_position(editor);
            assert!(!bar(&app).visible);
            let full = relative_rect(editor, window);
            place(editor, full.left, full.top, app.px(240), full.height());
            app.redraw_scroll_position(editor);
            assert!(bar(&app).visible);
            place(editor, full.left, full.top, full.width(), full.height());
            app.redraw_scroll_position(editor);
            assert!(!bar(&app).visible);
            assert_eq!(bounds(editor).height(), height);
            Ok(())
        })();
        unsafe { DestroyWindow(window) };
        result
    }

    #[test]
    fn tab_hover_repaints_immediately_with_motion_enabled() -> io::Result<()> {
        let _ole = Ole::init()?;
        let class = "MakerInstantTabHoverTest";
        setup(class, window_proc)?;
        register()?;
        terminal::register()?;
        let window = main_window(class)?;
        let result = (|| {
            let mut app = App::new(window)?;
            app.add_document(None, "First".into(), "", Encoding::default())?;
            app.add_document(None, "Second".into(), "", Encoding::default())?;
            let group = app.active_group();
            let tabs = app.chrome.tab_handle(group);
            let area = bounds(tabs);
            motion::set_enabled(window, true);
            motion::clear(tabs);
            let cell = app.tab_cell(0).unwrap();
            let point = Point {
                x: cell.left + app.px(5),
                y: cell.top + app.px(3),
            };
            let paint = PAINT.get().unwrap();
            let color =
                |app: &App| rendered_pixel(point, |dc| app.paint_tabs(group, dc, area, paint));
            assert_eq!(color(&app)?, paint.chrome_rgb);
            app.tabs_mouse(group, WM_MOUSEMOVE, 0, point);
            assert_eq!(color(&app)?, paint.selected_rgb);
            app.tabs_mouse(group, WM_MOUSELEAVE, 0, Point::default());
            assert_eq!(color(&app)?, paint.chrome_rgb);
            Ok(())
        })();
        unsafe { DestroyWindow(window) };
        result
    }

    #[test]
    fn opening_explorer_row_keeps_other_rows_and_viewport_in_place() -> io::Result<()> {
        thread_local! {
            static DRAWN_ROWS: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
        }
        extern "system" fn record_rows(
            window: Handle,
            message: u32,
            wp: usize,
            lp: isize,
            _id: usize,
            _data: usize,
        ) -> isize {
            if message == WM_DRAWITEM && wp == LIST {
                let item = unsafe { &*(lp as *const DrawItem) };
                DRAWN_ROWS.with_borrow_mut(|rows| rows.push(item.item));
            }
            unsafe { DefSubclassProc(window, message, wp, lp) }
        }

        let _ole = Ole::init()?;
        let class = "MakerExplorerClickTest";
        setup(class, window_proc)?;
        register()?;
        terminal::register()?;
        let window = main_window(class)?;
        let mut app = App::new(window)?;
        let path = std::env::temp_dir().join(format!("maker-explorer-{}.txt", std::process::id()));
        fs::write(&path, "preview")?;
        app.root = path.parent().map(Path::to_owned);
        app.sidebar = true;
        app.set_list(
            (0..80)
                .map(|row| {
                    let file = if row == 1 {
                        path.clone()
                    } else {
                        path.with_file_name(format!("file-{row}.txt"))
                    };
                    ListItem::File(file, Some(0))
                })
                .collect(),
        );
        app.layout();
        let list = app.list;
        APP.with_borrow_mut(|slot| *slot = Some(app));
        show(window, true);
        list_select(list, 0);
        unsafe {
            SetFocus(list);
            UpdateWindow(window);
            UpdateWindow(list);
        }
        subclass(window, record_rows, 0);
        let rect = list_item_rect(list, 1).unwrap();
        let point = (32 | ((rect.top + rect.height() / 2) as usize) << 16) as isize;
        let click = || {
            send(list, WM_LBUTTONDOWN, 1, point);
            send(list, WM_LBUTTONUP, 0, point);
        };
        let dispatch_click = || unsafe {
            let mut message: Msg = zeroed();
            assert_ne!(
                PeekMessageW(&mut message, window, EXPLORER_CLICK, EXPLORER_CLICK, 1),
                0
            );
            DispatchMessageW(&message);
        };
        click();
        dispatch_click();
        unsafe {
            UpdateWindow(window);
            UpdateWindow(list);
        }
        let drawn = DRAWN_ROWS.with_borrow_mut(std::mem::take);
        assert!(drawn.contains(&1), "clicked row was not redrawn: {drawn:?}");
        assert!(
            drawn.iter().all(|&row| row < 2),
            "unrelated rows were redrawn: {drawn:?}"
        );
        assert!(with_app(|app| app.find_open_path(&path).is_some()).unwrap());

        click();
        send(list, LB_SETTOPINDEX, 40, 0);
        dispatch_click();
        assert_eq!(send(list, LB_GETTOPINDEX, 0, 0), 40);
        assert_eq!(with_app(|app| app.explorer_top), Some(40));
        APP.with_borrow_mut(|slot| slot.take());
        unsafe { DestroyWindow(window) };
        fs::remove_file(path)
    }

    #[test]
    fn terminal_body_and_tab_contexts_target_the_clicked_terminal() -> io::Result<()> {
        let _ole = Ole::init()?;
        let class = "MakerTerminalContextTest";
        setup(class, window_proc)?;
        register()?;
        terminal::register()?;
        let window = main_window(class)?;
        let mut app = App::new(window)?;
        app.new_document()?;
        app.terminal_command(terminal::IN_PANE)?;
        let index = app.active.unwrap();
        let body = app.documents[index].editor;
        let group = app.active_group();
        let tabs = app.chrome.tab_handle(group);
        APP.with_borrow_mut(|slot| *slot = Some(app));
        show(window, true);

        send(body, WM_RBUTTONUP, 0, 10 | (10 << 16));
        with_app(|app| {
            let menu = app.chrome.menu.as_ref().unwrap();
            let labels = |key| menu.rows.iter().any(|row| row.1 == i18n::text(key));
            assert!(labels("terminal.context.paste"));
            assert!(!labels("terminal.context.copy"));
            assert!(app.menu_key(0x1b));
            app.activate(0, false);
        })
        .unwrap();

        let click = with_app(|app| {
            let cell = app.tab_cell(index).unwrap();
            (cell.left as isize + 8) | (6 << 16)
        })
        .unwrap();
        send(tabs, WM_RBUTTONUP, 0, click);
        with_app(|app| {
            assert_eq!(app.active, Some(index));
            let menu = app.chrome.menu.as_ref().unwrap();
            assert_eq!(menu.rows[0].1, i18n::text("terminal.context.rename"));
            assert!(app.menu_key(0x24));
            assert!(app.menu_key(0x28));
            assert!(app.menu_key(13));
            let split = app.active.unwrap();
            assert!(app.documents[split].is_terminal());
            assert_ne!(app.active_group(), group);
            assert!(is_shown(body));
            assert!(
                app.pane_rect(group).unwrap().right
                    < app.pane_rect(app.active_group()).unwrap().left
            );
        })
        .unwrap();

        APP.with_borrow_mut(|slot| slot.take());
        unsafe { DestroyWindow(window) };
        Ok(())
    }

    #[test]
    fn explorer_context_menu_targets_rows_and_runs_its_actions() -> io::Result<()> {
        let _ole = Ole::init()?;
        let class = "MakerExplorerContextTest";
        setup(class, window_proc)?;
        register()?;
        terminal::register()?;
        let window = main_window(class)?;
        let mut app = App::new(window)?;
        let root = std::env::temp_dir().join(format!("maker-explorer-menu-{}", std::process::id()));
        let folder = root.join("nested");
        let path = root.join("file.txt");
        fs::create_dir_all(&folder)?;
        fs::write(&path, "context menu fixture")?;
        app.root = Some(root.clone());
        app.sidebar = true;
        app.show_files("");
        app.new_document()?;
        let left_group = app.active_group();
        let list = app.list;
        APP.with_borrow_mut(|slot| *slot = Some(app));
        show(window, true);

        let right_click = |point: Point| {
            let packed = (point.x as u16 as isize) | ((point.y as u16 as isize) << 16);
            send(list, WM_RBUTTONDOWN, 2, packed);
            send(list, WM_RBUTTONUP, 0, packed);
        };
        let row_point = |row| {
            let rect = list_item_rect(list, row).unwrap();
            Point {
                x: 24,
                y: rect.top + rect.height() / 2,
            }
        };
        let has_action = |menu: &Menu, key| menu.rows.iter().any(|row| row.1 == i18n::text(key));
        list_select(list, 0);
        right_click(row_point(1));
        assert_eq!(list_selection(list), vec![1]);
        with_app(|app| {
            assert_eq!(app.explorer_selection.as_ref(), Some(&path));
            let menu = app.chrome.menu.as_ref().unwrap();
            assert!(has_action(menu, "explorer.context.open_side"));
            assert!(has_action(menu, "explorer.context.copy_relative_path"));
            assert!(!has_action(menu, "ui.new.folder"));
            let popup = app.chrome.popup_bounds.get().unwrap();
            let anchor = map_point(list, window, row_point(1));
            assert_eq!(popup.left, anchor.x);
            assert_eq!(popup.top, anchor.y);
            assert_eq!(app.documents.len(), 1);
            assert!(app.menu_key(0x24)); // Home
            assert!(app.menu_key(0x28)); // Down
            assert!(app.menu_key(13));
            assert!(app.chrome.menu.is_none());
            let index = app.find_open_path(&path).unwrap();
            assert_ne!(app.documents[index].group, left_group);
            assert_eq!(app.documents[0].group, left_group);
        })
        .unwrap();

        list_mark(list, 0);
        right_click(row_point(0));
        assert_eq!(list_selection(list), vec![0, 1]);
        with_app(|app| {
            let menu = app.chrome.menu.as_ref().unwrap();
            assert!(has_action(menu, "explorer.context.copy"));
            assert!(!has_action(menu, "explorer.context.rename"));
            assert!(app.menu_key(0x1b));
        })
        .unwrap();

        list_select(list, 0);
        send(list, WM_CONTEXTMENU, list as usize, -1);
        with_app(|app| {
            let menu = app.chrome.menu.as_ref().unwrap();
            assert_eq!(menu.active, Some(0));
            assert!(has_action(menu, "ui.new.folder"));
            assert!(has_action(menu, "explorer.context.paste"));
            assert!(app.menu_key(0x23)); // End
            assert!(app.menu_key(0x26)); // Up
            assert!(app.menu_key(13));
            assert!(app.explorer_editing());
            assert_eq!(caption(app.explorer.input), "nested");
            app.cancel_explorer_edit(true);
        })
        .unwrap();

        let viewport = bounds(list);
        right_click(Point {
            x: viewport.right - 2,
            y: viewport.bottom - 2,
        });
        assert!(list_selection(list).is_empty());
        with_app(|app| {
            assert!(app.explorer_root_selected());
            let menu = app.chrome.menu.as_ref().unwrap();
            assert!(has_action(menu, "explorer.context.terminal"));
            assert!(has_action(menu, "ui.new.file"));
            assert!(!has_action(menu, "explorer.context.delete"));
            let viewport = bounds(window);
            let popup = app.chrome.popup_bounds.get().unwrap();
            assert!(popup.right <= viewport.right && popup.bottom <= viewport.bottom);
            assert!(app.menu_key(0x1b));
        })
        .unwrap();

        list_select(list, 0);
        with_app(App::track_explorer_selection).unwrap();
        let blank = 20 | ((viewport.bottom as isize - 4) << 16);
        send(list, WM_LBUTTONDOWN, 1, blank);
        send(list, WM_LBUTTONUP, 0, blank);
        assert!(list_selection(list).is_empty());
        let raster = root.join("canvas.png");
        with_app(|app| {
            assert!(app.explorer_root_selected());
            app.new_explorer_item(false)?;
            title(app.explorer.input, "canvas.png");
            app.commit_explorer_edit()
        })
        .unwrap()?;
        assert!(image_view::project::data_path(&raster)?.is_some());

        APP.with_borrow_mut(|slot| slot.take());
        unsafe { DestroyWindow(window) };
        image_view::project::discard_staging(&raster);
        fs::remove_file(raster)?;
        fs::remove_dir(root.join(".maker").join("image"))?;
        fs::remove_dir(root.join(".maker"))?;
        fs::remove_file(path)?;
        fs::remove_dir(folder)?;
        fs::remove_dir(root)
    }

    #[test]
    fn pointer_hover_invalidates_only_the_entered_and_departed_list_rows() -> io::Result<()> {
        let _ole = Ole::init()?;
        let class = "MakerListHoverTest";
        setup(class, window_proc)?;
        let parent = main_window(class)?;
        let list = child(parent, LIST, "LISTBOX", "", WS_VSCROLL | LBS_HASSTRINGS)?;
        watch_control(list, false);
        place(list, 0, 0, 180, 110);
        for label in ["First", "Second", "Third"] {
            list_entry(list, label, 0);
        }
        show(parent, true);
        show(list, true);
        unsafe {
            UpdateWindow(list);
        }
        let points = [0, 1, 2].map(|row| {
            let rect = list_item_rect(list, row).unwrap();
            Point {
                x: rect.left + 4,
                y: rect.top + rect.height() / 2,
            }
        });
        let move_to = |point: Point| {
            let packed = (point.x as u16 as usize | (point.y as u16 as usize) << 16) as isize;
            send(list, WM_MOUSEMOVE, 0, packed);
        };
        move_to(points[0]);
        assert_eq!(
            points.map(|point| update_includes(list, point)),
            [true, false, false]
        );
        unsafe {
            UpdateWindow(list);
        }
        move_to(points[2]);
        assert_eq!(
            points.map(|point| update_includes(list, point)),
            [true, false, true]
        );
        unsafe {
            UpdateWindow(list);
        }
        move_to(points[2]);
        assert_eq!(
            points.map(|point| update_includes(list, point)),
            [false, false, false]
        );
        send(list, WM_MOUSELEAVE, 0, 0);
        assert_eq!(
            points.map(|point| update_includes(list, point)),
            [false, false, true]
        );
        unsafe {
            DestroyWindow(parent);
        }
        Ok(())
    }
    #[test]
    fn thumb_scales_to_both_limits() {
        let info = ScrollInfo::for_range(0, 99999, 800, 49600);
        let thumb = Thumb::measure(info, 300, 20).unwrap();
        assert_eq!(thumb.start, 140);
        assert_eq!(thumb.position(0), 0);
        assert_eq!(thumb.position(280), 99200);
    }

    #[test]
    fn wheel_uses_system_distance_and_retains_fractional_input() {
        assert_eq!(wheel_steps(-120, 3, 0), (-3, 0));
        assert_eq!(wheel_steps(-40, 3, 0), (-1, 0));
        assert_eq!(wheel_steps(-20, 3, 0), (0, -60));
        assert_eq!(wheel_steps(-20, 3, -60), (-1, 0));
        assert_eq!(wheel_steps(20, 3, -60), (0, 0));
        assert_eq!(wheel_steps(-120, u32::MAX, 0), (-1, 0));
        assert_eq!(wheel_steps(-40, u32::MAX, 0), (0, -40));
    }
}
