use super::*;

const CLASS: &str = "MakerPreferencesWindow";
const THEME_ROW: i32 = 1;
const WRAP_ROW: i32 = 2;
const FONT_ROW: i32 = 3;
const SIZE_ROW: i32 = 4;
const INDENT_ROW: i32 = 5;
const SIDEBAR_ROW: i32 = 6;
const APPLY: i32 = 7;
const CLOSE: i32 = 8;
const LANGUAGE_ROW: i32 = 9;
const VOLUME_ENTRY: i32 = 10;
const VOLUME_SLIDER: i32 = 11;
const IMPORT_THEME: i32 = 12;
const OPEN_THEMES: i32 = 13;
const ASSOCIATION_STATUS: i32 = 14;
const TOGGLE_REGISTRATION: i32 = 15;
const DEFAULT_APPS: i32 = 16;
const WM_ACTIVATE: u32 = 0x0006;
const THEME_ACTION_TOP: i32 = 163;
const VOLUME_TOP: i32 = 455;
const ASSOCIATION_TOP: i32 = 537;
const ACTION_TOP: i32 = 604;
const WINDOW_HEIGHT: i32 = 678;
const VOLUME: ui::SliderRange = ui::SliderRange {
    min: 0,
    max: 100,
    decimals: 0,
};
const GET_SELECTION: u32 = 0x0147;
const SET_SELECTION: u32 = 0x014e;
const SHOW_DROPDOWN: u32 = 0x014f;
const DROPDOWN_OPEN: u32 = 0x0157;
const GET_EDIT_SELECTION: u32 = 0x0140;
const SET_EDIT_SELECTION: u32 = 0x0142;
const CBN_EDITCHANGE: usize = 5;
const CBN_DROPDOWN: usize = 7;
const SELECT_ONLY: usize = 0;
const FONT_CHOICE: usize = 2;
const GET_CHECK: u32 = 0x00f0;
const SET_CHECK: u32 = 0x00f1;
const AUTO_CHECKBOX: u32 = 0x0003;

thread_local! {
    static FONT_NAMES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static CHANGING_FONT_CHOICES: Cell<bool> = const { Cell::new(false) };
    static DISPLAYED_VOLUME: Cell<u32> = const { Cell::new(100) };
    static DISPLAYED_REGISTRATION: Cell<bool> = const { Cell::new(false) };
    static THEME_FILES: RefCell<Vec<crate::theme::ThemeFile>> = const { RefCell::new(Vec::new()) };
}

const ROWS: [(i32, i32, &str); 7] = [
    (LANGUAGE_ROW, 95, "settings.language"),
    (THEME_ROW, 129, "settings.theme"),
    (SIDEBAR_ROW, 197, "settings.sidebar"),
    (FONT_ROW, 275, "settings.font"),
    (SIZE_ROW, 309, "settings.size"),
    (WRAP_ROW, 343, "settings.wrap"),
    (INDENT_ROW, 377, "settings.indent"),
];

fn panel_button(id: i32) -> bool {
    matches!(
        id,
        IMPORT_THEME | OPEN_THEMES | TOGGLE_REGISTRATION | DEFAULT_APPS
    )
}

pub(super) fn register() -> io::Result<()> {
    register_class(CLASS, procedure)
}

pub(super) fn has_focus(window: Handle, target: Handle) -> bool {
    is_child(window, target) || is_child(field(window, FONT_ROW), target)
}

pub(super) fn keyboard(window: Handle, key: i32) -> bool {
    let focus = unsafe { GetFocus() };
    let font = field(window, FONT_ROW);
    let focus = if is_child(font, focus) { font } else { focus };
    if key == 9 {
        if focus == font && send(font, DROPDOWN_OPEN, 0, 0) != 0 {
            send(font, SHOW_DROPDOWN, 0, 0);
        }
        next_dialog_control(window, focus, unsafe { GetKeyState(0x10) < 0 });
        return true;
    }
    if !matches!(key, 0x1b | 13) {
        return false;
    }
    let id = unsafe { GetDlgCtrlID(focus) };
    if matches!(
        id,
        THEME_ROW | INDENT_ROW | SIDEBAR_ROW | LANGUAGE_ROW | FONT_ROW
    ) && send(focus, DROPDOWN_OPEN, 0, 0) != 0
    {
        return false;
    }
    let command = if key == 0x1b || id == CLOSE {
        CLOSE
    } else if panel_button(id) {
        id
    } else {
        APPLY
    };
    unsafe {
        PostMessageW(window, WM_COMMAND, command as usize, 0);
    }
    true
}

fn paint_settings(dc: Handle, area: Rect, paint: Paint) {
    let px = |n: i32| n * paint.dpi / 96;
    let rect = |x, y, w, h| Rect::from_size(px(x), px(y), px(w), px(h));
    fill(dc, area, paint.background);
    fill(dc, rect(0, 0, 580, 52), paint.chrome);
    fill(dc, rect(28, 13, 3, 26), paint.accent_brush);
    draw_label(
        dc,
        rect(43, 8, 500, 35),
        i18n::text("settings.title"),
        paint.large_font,
        paint.foreground,
        false,
    );
    for (top, height, key) in [
        (63, 170, "settings.appearance"),
        (243, 170, "settings.editor"),
        (423, 68, "settings.audio"),
        (501, 77, "settings.associations"),
    ] {
        fill_rounded(dc, rect(24, top, 515, height), px(5), paint.border_rgb);
        fill_rounded(
            dc,
            rect(25, top + 1, 513, height - 2),
            px(5),
            paint.panel_rgb,
        );
        draw_label(
            dc,
            rect(39, top + 4, 320, 25),
            i18n::text(key),
            paint.font,
            paint.accent,
            false,
        );
    }
    for (_, top, key) in ROWS {
        draw_label(
            dc,
            rect(42, top, 217, 28),
            i18n::text(key),
            paint.font,
            paint.foreground,
            false,
        );
    }
    draw_label(
        dc,
        rect(42, VOLUME_TOP, 217, 27),
        i18n::text("settings.playback_volume"),
        paint.font,
        paint.foreground,
        false,
    );
    draw_label(
        dc,
        rect(509, VOLUME_TOP, 18, 27),
        "%",
        paint.font,
        paint.muted,
        false,
    );
    fill(dc, rect(24, ACTION_TOP - 13, 515, 1), paint.border);
}

fn combo_label(window: Handle, index: usize) -> String {
    let length = send(window, 0x0149, index, 0);
    if length <= 0 {
        return String::new();
    }
    let mut units = vec![0u16; length as usize + 1];
    send(window, 0x0148, index, units.as_mut_ptr() as isize);
    String::from_utf16_lossy(&units[..length as usize])
}

fn paint_choice(window: Handle, dc: Handle, rect: Rect, paint: Paint, editable: bool) {
    let px = |n: i32| n * paint.dpi / 96;
    let opened = send(window, DROPDOWN_OPEN, 0, 0) != 0;
    let focused = is_child(window, unsafe { GetFocus() });
    let border = if focused || opened {
        paint.accent_brush
    } else {
        paint.border
    };
    fill(dc, rect, border);
    let inside = Rect::from_size(1, 1, rect.width() - 2, rect.height() - 2);
    let edge = if editable {
        combo_info(window).button.left.max(inside.left)
    } else {
        (rect.right - px(27)).max(inside.left)
    };
    fill(
        dc,
        inside,
        if opened && !editable {
            paint.selected
        } else {
            paint.control
        },
    );
    fill(
        dc,
        Rect::from_size(edge, inside.top + px(5), 1, inside.height() - px(10)),
        paint.border,
    );
    let selected = send(window, GET_SELECTION, 0, 0);
    if !editable && selected >= 0 {
        draw_label(
            dc,
            Rect {
                left: px(8),
                right: edge - px(5),
                ..inside
            },
            &combo_label(window, selected as usize),
            paint.font,
            paint.foreground,
            false,
        );
    }
    let x = edge + (rect.right - edge) / 2;
    let y = rect.height() / 2;
    let color = if focused || opened {
        paint.accent
    } else {
        paint.muted
    };
    chrome::chevron(
        dc,
        Point { x, y },
        px(4),
        if opened { -1.0 } else { 1.0 },
        color,
    );
}

extern "system" fn choice_proc(
    window: Handle,
    message: u32,
    wp: usize,
    lp: isize,
    _id: usize,
    kind: usize,
) -> isize {
    let editable = kind == FONT_CHOICE;
    if ui::scroll_frame::combo_input(window, message, wp, lp) {
        return 0;
    }
    if let Some(paint) = PAINT.get() {
        if message == WM_NCPAINT && paint_window_frame(window, paint.border) {
            return 0;
        }
        match message {
            WM_ERASEBKGND => return 1,
            WM_PAINT => {
                buffered_paint(window, |dc, rect| {
                    paint_choice(window, dc, rect, paint, editable)
                });
                return 0;
            }
            WM_PRINTCLIENT => {
                paint_choice(window, wp as Handle, bounds(window), paint, editable);
                return 0;
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX if editable => {
                return choice_colors(wp as Handle, paint);
            }
            _ => {}
        }
    }
    let result = unsafe { DefSubclassProc(window, message, wp, lp) };
    if matches!(message, SHOW_DROPDOWN | WM_LBUTTONDOWN | WM_KEYDOWN)
        && send(window, DROPDOWN_OPEN, 0, 0) != 0
    {
        send(combo_info(window).list, ui::scroll_frame::REPAINT, 0, 0);
    }
    if matches!(
        message,
        WM_SETFOCUS | WM_KILLFOCUS | SHOW_DROPDOWN | SET_SELECTION
    ) {
        repaint(window);
    }
    result
}

pub(super) fn theme_list_choice(window: Handle) {
    subclass(window, choice_proc, SELECT_ONLY);
    ui::scroll_frame::attach(combo_info(window).list, true);
}

pub(super) fn paint_choice_row(item: &DrawItem, paint: Paint) {
    if item.state & 0x1000 != 0 {
        // ODS_COMBOBOXEDIT: the closed field draws its own text and arrow.
        repaint(item.window);
        return;
    }
    let selected = item.state & 1 != 0;
    fill(
        item.dc,
        item.rect,
        if selected {
            paint.selected
        } else {
            paint.control
        },
    );
    let rect = Rect {
        left: item.rect.left + 7 * paint.dpi / 96,
        ..item.rect
    };
    draw_label(
        item.dc,
        rect,
        &combo_label(item.window, item.item as usize),
        paint.font,
        if selected {
            paint.accent
        } else {
            paint.foreground
        },
        false,
    );
}

pub(super) fn choice_colors(dc: Handle, paint: Paint) -> Handle {
    unsafe {
        SetTextColor(dc, paint.foreground);
        SetBkColor(dc, paint.control_rgb);
    }
    paint.control
}

extern "system" fn checkbox_proc(
    window: Handle,
    message: u32,
    wp: usize,
    lp: isize,
    _: usize,
    _: usize,
) -> isize {
    let paint = |dc, area: Rect, palette: Paint| {
        let px = |n| n * palette.dpi / 96;
        fill(dc, area, palette.panel);
        let checked = send(window, GET_CHECK, 0, 0) != 0;
        let focused = unsafe { GetFocus() } == window;
        let side = px(17);
        let mark = Rect::from_size(px(2), (area.height() - side) / 2, side, side);
        let border = if checked || focused {
            palette.accent
        } else {
            palette.border_rgb
        };
        fill_rounded(dc, mark, px(3), border);
        fill_rounded(
            dc,
            Rect::from_size(mark.left + 1, mark.top + 1, side - 2, side - 2),
            px(2),
            if checked {
                palette.selected_rgb
            } else {
                palette.control_rgb
            },
        );
        if checked {
            draw_label(dc, mark, "✓", palette.font, palette.accent, true);
        }
    };
    if let Some(palette) = PAINT.get() {
        match message {
            WM_ERASEBKGND => return 1,
            WM_PAINT => {
                buffered_paint(window, |dc, area| paint(dc, area, palette));
                return 0;
            }
            WM_PRINTCLIENT => {
                paint(wp as Handle, bounds(window), palette);
                return 0;
            }
            _ => {}
        }
    }
    let result = unsafe { DefSubclassProc(window, message, wp, lp) };
    if matches!(
        message,
        SET_CHECK | WM_SETFOCUS | WM_KILLFOCUS | WM_LBUTTONUP | WM_KEYUP
    ) {
        repaint(window);
    }
    result
}

fn display_registration(window: Handle, registered: bool) {
    DISPLAYED_REGISTRATION.set(registered);
    let (status, action) = if registered {
        ("settings.registered", "settings.unregister")
    } else {
        ("settings.not_registered", "settings.register")
    };
    title(
        field(window, ASSOCIATION_STATUS),
        &i18n::message(status, &[associations::registered_name().to_owned()]),
    );
    title(field(window, TOGGLE_REGISTRATION), i18n::text(action));
}

fn open_default_apps(window: Handle) -> io::Result<()> {
    const DEFAULTS: &str = "ms-settings:defaultapps";
    if DISPLAYED_REGISTRATION.get() {
        // The app-specific link is available on recent versions of Windows 11.
        let name = associations::registered_name().replace(' ', "%20");
        let uri = format!("{DEFAULTS}?registeredAppUser={name}");
        if shell_open(window, OsStr::new(&uri)).is_ok() {
            return Ok(());
        }
    }
    shell_open(window, OsStr::new(DEFAULTS))
        .map_err(|_| io::Error::other(i18n::text("settings.default_apps_error")))
}

extern "system" fn procedure(window: Handle, message: u32, wp: usize, lp: isize) -> isize {
    match message {
        WM_ACTIVATE if wp & 0xffff != 0 && field(window, DEFAULT_APPS) != 0 => {
            // The installer or another Maker window may have changed the registration.
            display_registration(window, associations::is_registered());
        }
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            buffered_paint(window, |dc, area| {
                if let Some(paint) = PAINT.get() {
                    paint_settings(dc, area, paint);
                }
            });
            return 0;
        }
        WM_DRAWITEM => {
            if let Some(paint) = PAINT.get() {
                let item = unsafe { &*(lp as *const DrawItem) };
                let id = item.id as i32;
                if matches!(id, APPLY | CLOSE) || panel_button(id) {
                    let background = if panel_button(id) {
                        paint.panel
                    } else {
                        paint.background
                    };
                    ui::dialog_button(item, paint, id == APPLY, background);
                } else {
                    paint_choice_row(item, paint);
                }
            }
            return 1;
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            if let Some(paint) = PAINT.get() {
                if lp == field(window, ASSOCIATION_STATUS) {
                    unsafe {
                        SetTextColor(wp as Handle, paint.foreground);
                        SetBkColor(wp as Handle, paint.panel_rgb);
                    }
                    return paint.panel;
                }
                return choice_colors(wp as Handle, paint);
            }
        }
        WM_HSCROLL if lp != 0 && lp == field(window, VOLUME_SLIDER) => {
            VOLUME.sync_from_slider(lp, field(window, VOLUME_ENTRY));
            return 0;
        }
        WM_COMMAND if wp & 0xffff == VOLUME_ENTRY as usize && wp >> 16 == EN_CHANGE as usize => {
            VOLUME.sync_from_input(lp, field(window, VOLUME_SLIDER));
            return 0;
        }
        WM_COMMAND if wp as i32 == TOGGLE_REGISTRATION => {
            let result = if DISPLAYED_REGISTRATION.get() {
                associations::unregister()
            } else {
                associations::register()
            };
            display_registration(window, associations::is_registered());
            if let Err(error) = result {
                report_error(window, &error.to_string());
            }
            return 0;
        }
        WM_COMMAND if wp as i32 == DEFAULT_APPS => {
            if let Err(error) = open_default_apps(window) {
                report_error(window, &error.to_string());
            }
            return 0;
        }
        WM_COMMAND if matches!(wp as i32, IMPORT_THEME | OPEN_THEMES) => {
            let result = if wp as i32 == IMPORT_THEME {
                with_app(|app| app.import_theme(window)).unwrap_or(Ok(()))
            } else {
                (|| {
                    let folder = crate::theme::directory()?;
                    fs::create_dir_all(&folder)?;
                    shell_open(window, folder.as_os_str())
                })()
            };
            if let Err(error) = result {
                report_error(window, &error.to_string());
            }
            return 0;
        }
        WM_COMMAND if wp & 0xffff == APPLY as usize => {
            with_app(|app| {
                if let Err(error) = app.save_preferences(window) {
                    report_error(window, &error.to_string());
                }
            });
            return 0;
        }
        WM_COMMAND if wp & 0xffff == CLOSE as usize => {
            unsafe {
                DestroyWindow(window);
            }
            return 0;
        }
        WM_COMMAND
            if wp & 0xffff == FONT_ROW as usize
                && matches!(wp >> 16, CBN_EDITCHANGE | CBN_DROPDOWN)
                && lp != 0 =>
        {
            let font = lp as Handle;
            let text = caption(combo_info(font).edit);
            update_font_choices(font, &text, wp >> 16 == CBN_EDITCHANGE);
            return 0;
        }
        WM_COMMAND if matches!(wp >> 16, 1 | 3 | 4 | CBN_DROPDOWN | 8) && lp != 0 => {
            // Selection, focus, and dropdown changes can affect the themed field.
            repaint(lp as Handle);
            return 0;
        }
        WM_DESTROY => {
            FONT_NAMES.with_borrow_mut(|names| *names = Vec::new());
            THEME_FILES.with_borrow_mut(Vec::clear);
            with_app(|app| {
                if app.preferences_window == window {
                    app.preferences_window = 0;
                }
            });
            return 0;
        }
        _ => {}
    }
    unsafe { DefWindowProcW(window, message, wp, lp) }
}

fn field(window: Handle, id: i32) -> Handle {
    unsafe { GetDlgItem(window, id) }
}

fn set_combo(control: Handle, choices: &[&str], selected: usize) {
    send(control, 0x014b, 0, 0);
    for choice in choices {
        add_choice(control, choice);
    }
    send(control, SET_SELECTION, selected, 0);
}

fn add_choice(control: Handle, choice: &str) {
    let text = choice.encode_utf16().chain([0]).collect::<Vec<_>>();
    send(control, 0x0143, 0, text.as_ptr() as isize);
}

fn update_font_choices(control: Handle, value: &str, filtering: bool) {
    if CHANGING_FONT_CHOICES.replace(true) {
        return;
    }
    let info = combo_info(control);
    let caret = send(control, GET_EDIT_SELECTION, 0, 0);
    let query = if filtering {
        value.trim().to_lowercase()
    } else {
        String::new()
    };
    let open = send(control, DROPDOWN_OPEN, 0, 0) != 0;
    let list_visible = unsafe { IsWindowVisible(info.list) != 0 };
    if list_visible {
        painting(info.list, false);
    }
    send(control, 0x014b, 0, 0);
    let mut count = 0;
    FONT_NAMES.with_borrow(|names| {
        for name in names
            .iter()
            .filter(|name| query.is_empty() || name.to_lowercase().contains(&query))
        {
            add_choice(control, name);
            count += 1;
        }
    });
    if list_visible {
        painting(info.list, true);
        repaint(info.list);
    }
    if filtering && open != (count > 0) {
        send(control, SHOW_DROPDOWN, usize::from(count > 0), 0);
    }
    title(info.edit, value);
    send(control, SET_EDIT_SELECTION, 0, caret);
    unsafe { PostMessageW(info.list, ui::scroll_frame::REPAINT, 0, 0) };
    repaint(control);
    CHANGING_FONT_CHOICES.set(false);
}

impl App {
    #[cfg(test)]
    pub(super) fn verify_preferences_controls(&self) -> io::Result<()> {
        register()?;
        let window = tool_window(
            CLASS,
            "Playback volume",
            self.window,
            Point {
                x: self.px(572),
                y: self.px(WINDOW_HEIGHT),
            },
        )?;
        let result = (|| {
            self.build_preferences(window)?;
            self.refresh_preferences(window);
            let actions = [IMPORT_THEME, OPEN_THEMES].map(|id| field(window, id));
            assert!(actions.iter().all(|&button| is_shown(button)));
            let buttons = actions.map(|button| relative_rect(button, window));
            assert!(buttons[0].right < buttons[1].left);
            let theme = relative_rect(field(window, THEME_ROW), window);
            let sidebar = relative_rect(field(window, SIDEBAR_ROW), window);
            assert!(theme.bottom < buttons[0].top && buttons[0].bottom < sidebar.top);
            let controls =
                [ASSOCIATION_STATUS, TOGGLE_REGISTRATION, DEFAULT_APPS].map(|id| field(window, id));
            assert!(controls.iter().all(|&control| is_shown(control)));
            let [status, toggle, defaults] = controls.map(|control| relative_rect(control, window));
            assert!(status.right < toggle.left && toggle.right < defaults.left);
            assert!(relative_rect(field(window, VOLUME_ENTRY), window).bottom < status.top);
            assert!(defaults.bottom < relative_rect(field(window, APPLY), window).top);
            let initial = DISPLAYED_REGISTRATION.get();
            for (registered, key) in [(false, "settings.register"), (true, "settings.unregister")] {
                display_registration(window, registered);
                assert_eq!(caption(controls[1]), i18n::text(key));
                assert!(caption(controls[0]).contains(associations::registered_name()));
                with_client_dc(window, |dc| {
                    for control in controls {
                        let width = text_width(dc, &caption(control), PAINT.get().unwrap().font);
                        assert!(width + 8 <= bounds(control).width());
                    }
                });
            }
            display_registration(window, initial);
            let wrap = field(window, WRAP_ROW);
            let checked = usize::from(self.settings.wrap);
            assert_eq!(send(wrap, GET_CHECK, 0, 0), checked as isize);
            send(wrap, 0x00f5, 0, 0); // BM_CLICK
            assert_eq!(send(wrap, GET_CHECK, 0, 0), (1 - checked) as isize);
            let edit = field(window, VOLUME_ENTRY);
            let track = field(window, VOLUME_SLIDER);
            title(edit, "37");
            assert_eq!(send(track, 0x0400, 0, 0), 37);
            send(track, 0x0405, 1, 76);
            send(window, WM_HSCROLL, 0, track);
            assert_eq!(caption(edit), "76");
            title(edit, "101");
            assert!(VOLUME.read(edit).is_none());
            assert_eq!(send(track, 0x0400, 0, 0), 76);
            Ok(())
        })();
        unsafe { DestroyWindow(window) };
        result
    }

    pub(super) fn open_font_preferences(&mut self) -> io::Result<()> {
        self.open_preferences()?;
        let combo = field(self.preferences_window, FONT_ROW);
        unsafe { SetFocus(combo) };
        send(combo, SHOW_DROPDOWN, 1, 0);
        Ok(())
    }

    pub(super) fn open_preferences(&mut self) -> io::Result<()> {
        if self.preferences_window != 0 {
            unsafe {
                SetForegroundWindow(self.preferences_window);
            }
            return Ok(());
        }
        self.close_menu(false);
        let window = tool_window(
            CLASS,
            i18n::text("settings.window"),
            self.window,
            Point {
                x: self.px(572),
                y: self.px(WINDOW_HEIGHT),
            },
        )?;
        if let Err(error) = self.build_preferences(window) {
            unsafe {
                DestroyWindow(window);
            }
            return Err(error);
        }
        self.preferences_window = window;
        FONT_NAMES.with_borrow_mut(|names| *names = font_families(window));
        self.refresh_preferences(window);
        show_main_window(window, false);
        unsafe {
            SetFocus(field(window, LANGUAGE_ROW));
        }
        Ok(())
    }

    fn build_preferences(&self, window: Handle) -> io::Result<()> {
        let add = |id, class: &str, style, rect: Rect| {
            let control = if class == "EDIT" {
                ui::input(window, id as usize, "", style | WS_TABSTOP)?
            } else {
                child(window, id as usize, class, "", style | WS_TABSTOP)?
            };
            place(
                control,
                self.px(rect.left),
                self.px(rect.top),
                self.px(rect.width()),
                self.px(rect.height()),
            );
            show(control, true);
            Ok::<_, io::Error>(control)
        };
        for (id, y, _) in ROWS {
            if id == SIDEBAR_ROW {
                for (action, x, width) in [(IMPORT_THEME, 252, 132), (OPEN_THEMES, 392, 130)] {
                    add(
                        action,
                        "BUTTON",
                        BS_OWNERDRAW,
                        Rect::from_size(x, THEME_ACTION_TOP, width, 28),
                    )?;
                }
            }
            if id == SIZE_ROW {
                let control = add(
                    id,
                    "EDIT",
                    WS_BORDER | ES_AUTOHSCROLL,
                    Rect::from_size(284, y + 2, 238, 23),
                )?;
                send(control, 0x00c5, 2, 0);
            } else if id == WRAP_ROW {
                let control = add(id, "BUTTON", AUTO_CHECKBOX, Rect::from_size(284, y, 31, 28))?;
                title(control, i18n::text("settings.wrap"));
                subclass(control, checkbox_proc, 0);
            } else {
                let editable = id == FONT_ROW;
                const WS_CLIPCHILDREN: u32 = 0x02000000;
                // Editable CBS_DROPDOWN or CBS_DROPDOWNLIST, both owner-drawn.
                let kind = if editable {
                    2 | WS_CLIPCHILDREN | WS_VSCROLL | ES_AUTOHSCROLL
                } else {
                    3
                };
                let style = kind | 0x10 | 0x200;
                let control = add(id, "COMBOBOX", style, Rect::from_size(284, y, 238, 245))?;
                send(control, 0x0153, usize::MAX, self.px(25) as isize);
                send(control, 0x0153, 0, self.px(24) as isize);
                subclass(
                    control,
                    choice_proc,
                    if editable { FONT_CHOICE } else { SELECT_ONLY },
                );
                let info = combo_info(control);
                ui::scroll_frame::attach(info.list, true);
                if editable {
                    send(control, 0x0141, 31, 0); // CB_LIMITTEXT
                    ui::center_input(info.edit, false);
                }
            }
        }
        let track = VOLUME.create(
            window,
            VOLUME_SLIDER as usize,
            i18n::text("settings.playback_volume"),
            f64::from(Settings::playback_volume()),
            ui::SliderBackground::Panel,
        )?;
        place(
            track,
            self.px(284),
            self.px(VOLUME_TOP),
            self.px(157),
            self.px(27),
        );
        show(track, true);
        let input = add(
            VOLUME_ENTRY,
            "EDIT",
            WS_BORDER | ES_AUTOHSCROLL | 1,
            Rect::from_size(449, VOLUME_TOP, 53, 27),
        )?;
        send(input, 0x00c5, 3, 0); // EM_SETLIMITTEXT
        let status = child(
            window,
            ASSOCIATION_STATUS as usize,
            "STATIC",
            "",
            SS_CENTERIMAGE | SS_NOPREFIX,
        )?;
        place(
            status,
            self.px(42),
            self.px(ASSOCIATION_TOP),
            self.px(234),
            self.px(28),
        );
        show(status, true);
        for (id, x, width) in [(TOGGLE_REGISTRATION, 284, 94), (DEFAULT_APPS, 386, 136)] {
            add(
                id,
                "BUTTON",
                BS_OWNERDRAW,
                Rect::from_size(x, ASSOCIATION_TOP, width, 28),
            )?;
        }
        add(
            CLOSE,
            "BUTTON",
            BS_OWNERDRAW,
            Rect::from_size(328, ACTION_TOP, 90, 29),
        )?;
        add(
            APPLY,
            "BUTTON",
            BS_OWNERDRAW,
            Rect::from_size(432, ACTION_TOP, 90, 29),
        )?;
        Ok(())
    }

    fn refresh_preferences(&self, window: Handle) {
        title(window, i18n::text("settings.window"));
        let font = field(window, FONT_ROW);
        update_font_choices(font, &self.settings.font, false);
        edit_hint(combo_info(font).edit, i18n::text("settings.search_fonts"));
        title(field(window, SIZE_ROW), &self.settings.points.to_string());
        let volume = Settings::playback_volume();
        DISPLAYED_VOLUME.set(volume);
        let input = field(window, VOLUME_ENTRY);
        let track = field(window, VOLUME_SLIDER);
        title(input, &volume.to_string());
        title(track, i18n::text("settings.playback_volume"));
        VOLUME.sync_from_input(input, track);
        title(field(window, APPLY), i18n::text("settings.apply"));
        title(field(window, CLOSE), i18n::text("settings.close"));
        title(
            field(window, DEFAULT_APPS),
            i18n::text("settings.default_apps"),
        );
        display_registration(window, associations::is_registered());
        title(
            field(window, IMPORT_THEME),
            i18n::text("settings.import_theme"),
        );
        title(
            field(window, OPEN_THEMES),
            i18n::text("settings.open_themes"),
        );
        set_combo(
            field(window, LANGUAGE_ROW),
            &[
                i18n::text("settings.korean"),
                i18n::text("settings.english"),
            ],
            usize::from(self.settings.locale == i18n::Locale::English),
        );
        self.refresh_theme_choices(window);
        let wrap = field(window, WRAP_ROW);
        title(wrap, i18n::text("settings.wrap"));
        send(wrap, SET_CHECK, usize::from(self.settings.wrap), 0);
        set_combo(
            field(window, SIDEBAR_ROW),
            &[i18n::text("settings.left"), i18n::text("settings.right")],
            usize::from(self.settings.sidebar_right),
        );
        let spaces: Vec<_> = (1..=8)
            .map(|n| i18n::message("settings.spaces", &[n.to_string()]))
            .collect();
        let choices: Vec<_> = std::iter::once(i18n::text("settings.tab"))
            .chain(spaces.iter().map(String::as_str))
            .collect();
        set_combo(field(window, INDENT_ROW), &choices, self.settings.spaces);
        self.style_preferences(window);
    }

    fn refresh_theme_choices(&self, window: Handle) {
        let files = crate::theme::files();
        let current = self.settings.theme_file.as_ref().and_then(|filename| {
            files
                .iter()
                .position(|file| file.filename.eq_ignore_ascii_case(filename))
        });
        let selected = current.map_or_else(
            || {
                Theme::ALL
                    .iter()
                    .position(|&theme| theme == self.settings.theme)
                    .unwrap_or(0)
            },
            |index| Theme::ALL.len() + index,
        );
        let labels: Vec<_> = Theme::ALL
            .into_iter()
            .map(|theme| i18n::text(theme.label_key()))
            .chain(files.iter().map(crate::theme::ThemeFile::label))
            .collect();
        set_combo(field(window, THEME_ROW), &labels, selected);
        THEME_FILES.replace(files);
    }

    fn style_preferences(&self, window: Handle) {
        if let Some(paint) = PAINT.get() {
            title_theme(
                window,
                self.settings.dark(),
                paint.chrome_rgb,
                paint.foreground,
            );
            for id in THEME_ROW..=DEFAULT_APPS {
                set_font(field(window, id), paint.font);
                repaint(field(window, id));
            }
        }
        repaint(window);
    }

    fn import_theme(&mut self, window: Handle) -> io::Result<()> {
        let folder = crate::theme::directory()?;
        let Some(path) = select_file_dialog(window, &folder, i18n::text("settings.theme_filter"))?
        else {
            return Ok(());
        };
        let file = crate::theme::import(&folder, &path)?;
        let mut settings = self.settings.clone();
        settings.theme = file.base;
        settings.theme_file = Some(file.filename);
        settings.save()?;
        self.settings = settings;
        self.apply_preferences();
        self.refresh_theme_choices(window);
        self.style_preferences(window);
        Ok(())
    }

    fn save_preferences(&mut self, window: Handle) -> io::Result<()> {
        let selected = |id| send(field(window, id), GET_SELECTION, 0, 0);
        let font = caption(combo_info(field(window, FONT_ROW)).edit);
        let font = font.trim();
        if font.is_empty() || font.chars().any(char::is_control) {
            return Err(io::Error::other(i18n::text("settings.invalid_font")));
        }
        let size = caption(field(window, SIZE_ROW))
            .parse::<i32>()
            .ok()
            .filter(|size| (8..=36).contains(size))
            .ok_or_else(|| io::Error::other(i18n::text("settings.invalid_size")))?;
        let volume = VOLUME
            .read(field(window, VOLUME_ENTRY))
            .filter(|value| value.fract() == 0.0)
            .ok_or_else(|| io::Error::other(i18n::text("settings.invalid_volume")))?
            as u32;
        let mut settings = self.settings.clone();
        settings.locale = if selected(LANGUAGE_ROW) == 1 {
            i18n::Locale::English
        } else {
            i18n::Locale::Korean
        };
        settings.font = font.to_owned();
        settings.points = size;
        let theme = selected(THEME_ROW).max(0) as usize;
        if let Some(&builtin) = Theme::ALL.get(theme) {
            settings.theme = builtin;
            settings.theme_file = None;
        } else {
            THEME_FILES.with_borrow(|files| {
                if let Some(file) = files.get(theme - Theme::ALL.len()) {
                    settings.theme = file.base;
                    settings.theme_file = Some(file.filename.clone());
                }
            });
        }
        settings.wrap = send(field(window, WRAP_ROW), GET_CHECK, 0, 0) == 1;
        settings.spaces = selected(INDENT_ROW).clamp(0, 8) as usize;
        settings.sidebar_right = selected(SIDEBAR_ROW) == 1;
        let volume_changed = volume != DISPLAYED_VOLUME.get();
        settings.save_with_playback_volume(volume_changed.then_some(volume))?;
        self.settings = settings;
        i18n::select(self.settings.locale);
        self.refresh_locale_labels();
        self.apply_preferences();
        if volume_changed {
            dock::notify_other_windows(self.window, media_volume::CHANGED);
        }
        self.refresh_preferences(window);
        Ok(())
    }
}
