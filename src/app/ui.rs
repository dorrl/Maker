use super::*;
pub(super) mod scroll_frame;

const WM_NCCALCSIZE: u32 = 0x0083;
const WM_NCHITTEST: u32 = 0x0084;
const WM_GETFONT: u32 = 0x0031;
const WM_SETFONT: u32 = 0x0030;
const EM_SETSEL: u32 = 0x00b1;
const DIALOG_CLASS: &str = "MakerPrompt";
const BODY: usize = 400;
const CANCEL: usize = 2;
const WIDTH: usize = 401;
const HEIGHT: usize = 402;
const FORM_ERROR: usize = 403;
const TEXT_FONT: usize = 404;
const TEXT_WEIGHT: usize = 405;
const TEXT_SIZE: usize = 406;
const CB_ADDSTRING: u32 = 0x0143;
const CB_GETCURSEL: u32 = 0x0147;
const CB_SETCURSEL: u32 = 0x014e;
const CB_SETITEMHEIGHT: u32 = 0x0153;
const CB_GETDROPPEDSTATE: u32 = 0x0157;
const CBS_DROPDOWNLIST: u32 = 0x0003;
const CBS_OWNERDRAWFIXED: u32 = 0x0010;
const CBS_HASSTRINGS: u32 = 0x0200;

thread_local! {
    static PROMPT: Cell<Option<(Handle, usize, usize)>> = const { Cell::new(None) };
}

pub(super) fn input(parent: Handle, id: usize, value: &str, style: u32) -> io::Result<Handle> {
    let control = child(parent, id, "EDIT", value, style & !WS_BORDER)?;
    center_input(control, style & WS_BORDER != 0);
    Ok(control)
}

pub(super) fn center_input(control: Handle, border: bool) {
    if control != 0 {
        subclass(control, input_proc, usize::from(border));
    }
}

fn multiline_input(parent: Handle, value: &str) -> io::Result<Handle> {
    let control = child(
        parent,
        BODY,
        "EDIT",
        value,
        WS_BORDER | WS_TABSTOP | ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN,
    )?;
    scroll_frame::attach(control, false);
    Ok(control)
}

const TRACK_POSITION: u32 = 0x0400;
const TRACK_SET_POSITION: u32 = 0x0405;
const TRACK_THUMB_RECT: u32 = 0x0419;
const TRACK_CHANNEL_RECT: u32 = 0x041a;

#[derive(Clone, Copy)]
pub(super) struct SliderRange {
    pub min: i32,
    pub max: i32,
    pub decimals: u32,
}

#[derive(Clone, Copy)]
pub(super) enum SliderBackground {
    Editor,
    Panel,
    Chrome,
}

impl SliderRange {
    fn scale(self) -> f64 {
        f64::from(10u32.pow(self.decimals))
    }

    pub fn create(
        self,
        parent: Handle,
        id: usize,
        label: &str,
        value: f64,
        background: SliderBackground,
    ) -> io::Result<Handle> {
        let track = child(parent, id, "msctls_trackbar32", label, WS_TABSTOP | 0x0010)?; // TBS_NOTICKS
        send(track, 0x0407, 0, self.min as isize); // TBM_SETRANGEMIN
        send(track, 0x0408, 0, self.max as isize); // TBM_SETRANGEMAX
        send(
            track,
            0x0415,
            0,
            ((self.max - self.min) / 10).max(1) as isize,
        ); // TBM_SETPAGESIZE
        send(track, 0x0417, 0, 1); // TBM_SETLINESIZE
        self.set_position(track, value);
        subclass(track, slider_proc, background as usize);
        Ok(track)
    }

    pub fn read(self, input: Handle) -> Option<f64> {
        let value = caption(input)
            .trim()
            .replace(',', ".")
            .parse::<f64>()
            .ok()?;
        let scaled = value * self.scale();
        (f64::from(self.min)..=f64::from(self.max))
            .contains(&scaled)
            .then_some(value)
    }

    pub fn position(self, track: Handle) -> f64 {
        send(track, TRACK_POSITION, 0, 0) as f64 / self.scale()
    }

    pub fn set_position(self, track: Handle, value: f64) {
        let position = (value * self.scale()).round() as isize;
        if send(track, TRACK_POSITION, 0, 0) != position {
            send(track, TRACK_SET_POSITION, 1, position);
        }
    }

    pub fn sync_from_input(self, input: Handle, track: Handle) {
        if let Some(value) = self.read(input) {
            self.set_position(track, value);
        }
    }

    pub fn sync_from_slider(self, track: Handle, input: Handle) {
        let value = self.position(track);
        let text = format!("{:.*}", self.decimals as usize, value);
        if caption(input) != text {
            title(input, &text);
        }
        repaint(track);
    }
}

extern "system" fn slider_proc(
    window: Handle,
    message: u32,
    wp: usize,
    lp: isize,
    _: usize,
    background: usize,
) -> isize {
    let Some(paint) = PAINT.get() else {
        return unsafe { DefSubclassProc(window, message, wp, lp) };
    };
    if matches!(message, WM_PAINT | WM_PRINTCLIENT) {
        let draw = |dc, area: Rect| {
            fill(
                dc,
                area,
                match background {
                    value if value == SliderBackground::Panel as usize => paint.panel,
                    value if value == SliderBackground::Chrome as usize => paint.chrome,
                    _ => paint.background,
                },
            );
            let mut channel = Rect::default();
            let mut thumb = Rect::default();
            send(
                window,
                TRACK_CHANNEL_RECT,
                0,
                &mut channel as *mut _ as isize,
            );
            send(window, TRACK_THUMB_RECT, 0, &mut thumb as *mut _ as isize);
            let enabled = unsafe { IsWindowEnabled(window) } != 0;
            let scale = |n: i32| (n * paint.dpi / 96).max(1);
            let y = area.top + area.height() / 2;
            let x = thumb.left + thumb.width() / 2;
            let track = Rect::from_size(channel.left, y - scale(2), channel.width(), scale(4));
            let accent = if enabled { paint.accent } else { paint.muted };
            fill_rounded(dc, track, scale(2), paint.border_rgb);
            if x > track.left {
                fill_rounded(
                    dc,
                    Rect {
                        right: x.min(track.right),
                        ..track
                    },
                    scale(2),
                    accent,
                );
            }
            let radius = scale(5);
            let focused = enabled && unsafe { GetFocus() } == window;
            if focused {
                let halo = radius + scale(3);
                fill_rounded(
                    dc,
                    Rect::from_size(x - halo, y - halo, 2 * halo, 2 * halo),
                    halo,
                    paint.selected_rgb,
                );
            }
            fill_rounded(
                dc,
                Rect::from_size(x - radius, y - radius, 2 * radius, 2 * radius),
                radius,
                accent,
            );
        };
        if message == WM_PAINT {
            buffered_paint(window, draw);
        } else {
            draw(wp as Handle, bounds(window));
        }
        return 0;
    }
    if message == WM_ERASEBKGND {
        return 1;
    }
    let result = unsafe { DefSubclassProc(window, message, wp, lp) };
    if matches!(message, WM_SETFOCUS | WM_KILLFOCUS | TRACK_SET_POSITION) {
        repaint(window);
    }
    if message == WM_SETFOCUS {
        unsafe {
            let id = GetDlgCtrlID(window) as usize;
            PostMessageW(
                GetParent(window),
                WM_COMMAND,
                id | ((EN_SETFOCUS as usize) << 16),
                window,
            );
        }
    }
    result
}

extern "system" fn input_proc(
    window: Handle,
    message: u32,
    wp: usize,
    lp: isize,
    _: usize,
    border: usize,
) -> isize {
    let scale = || unsafe { GetDpiForWindow(window) }.max(96) as i32;
    match message {
        WM_NCCALCSIZE if lp != 0 => {
            unsafe { DefSubclassProc(window, message, wp, lp) };
            // RECT and NCCALCSIZE_PARAMS both start with the proposed client rectangle.
            let rect = unsafe { &mut *(lp as *mut Rect) };
            let font = send(window, WM_GETFONT, 0, 0);
            let line = cell_size(window, font).y.max(1);
            let inset = (rect.height() - line).max(0);
            rect.top += inset / 2;
            rect.bottom -= inset - inset / 2;
            let padding = (6 * scale() / 96).min(rect.width() / 3);
            rect.left += padding;
            rect.right -= padding;
            return 0;
        }
        WM_NCHITTEST => return 1,
        WM_NCPAINT => {
            if let Some(paint) = PAINT.get() {
                let recessed = unsafe { GetDlgCtrlID(window) } as usize == git::MESSAGE;
                let background = if recessed {
                    paint.background
                } else {
                    paint.control
                };
                paint_window_frame_with_scroll(window, background, |dc, _| {
                    if border != 0 {
                        let area = relative_rect(window, 0);
                        let color = if unsafe { GetFocus() } == window {
                            paint.accent
                        } else {
                            paint.border_rgb
                        };
                        let width = area.width();
                        let height = area.height();
                        for rect in [
                            Rect::from_size(0, 0, width, 1),
                            Rect::from_size(0, height - 1, width, 1),
                            Rect::from_size(0, 0, 1, height),
                            Rect::from_size(width - 1, 0, 1, height),
                        ] {
                            fill_color(dc, rect, color);
                        }
                    }
                });
                return 0;
            }
        }
        WM_SETFONT if send(window, WM_GETFONT, 0, 0) != wp as isize => {
            let result = unsafe { DefSubclassProc(window, message, wp, lp) };
            unsafe { SetWindowPos(window, 0, 0, 0, 0, 0, 0x0037) }; // SWP_FRAMECHANGED with unchanged bounds
            return result;
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            let result = unsafe { DefSubclassProc(window, message, wp, lp) };
            send(window, WM_NCPAINT, 1, 0);
            return result;
        }
        _ => {}
    }
    unsafe { DefSubclassProc(window, message, wp, lp) }
}

pub(super) fn dialog_button(item: &DrawItem, palette: Paint, primary: bool, background: Handle) {
    let radius = (5 * palette.dpi / 96).max(2);
    let disabled = item.state & 4 != 0;
    let primary = primary && !disabled;
    let focused = item.state & 0x10 != 0;
    let base = if primary {
        palette.accent
    } else {
        palette.control_rgb
    };
    let fill_tone = if item.state & 1 != 0 {
        motion::mix(base, palette.selected_rgb, 0.45)
    } else {
        base
    };
    fill(item.dc, item.rect, background);
    let inset = |rect: Rect, px| Rect {
        left: rect.left + px,
        top: rect.top + px,
        right: rect.right - px,
        bottom: rect.bottom - px,
    };
    fill_rounded(
        item.dc,
        item.rect,
        radius,
        if focused {
            palette.foreground
        } else {
            palette.border_rgb
        },
    );
    fill_rounded(item.dc, inset(item.rect, 1), radius - 1, fill_tone);
    let ink = if disabled {
        palette.muted
    } else if primary {
        let brightness = (base & 255) * 3 + ((base >> 8) & 255) * 6 + ((base >> 16) & 255);
        if brightness > 1350 {
            rgb(20, 24, 29)
        } else {
            rgb(255, 255, 255)
        }
    } else {
        palette.foreground
    };
    draw_label(
        item.dc,
        inset(item.rect, 4),
        &caption(item.window),
        palette.font,
        ink,
        true,
    );
}

pub(super) fn prompt(owner: Handle, text: &str, style: u32) -> i32 {
    let Some(palette) = PAINT.get().filter(|_| owner != 0 && PROMPT.get().is_none()) else {
        return message(owner, text, "Maker", style);
    };
    create_prompt(owner, style, palette, PromptContent::Message(text))
        .unwrap_or_else(|_| message(owner, text, "Maker", style))
}

pub(super) fn guide_prompt(owner: Handle, text: &str) -> bool {
    PAINT
        .get()
        .filter(|_| PROMPT.get().is_none())
        .and_then(|palette| {
            create_prompt(owner, MB_OKCANCEL, palette, PromptContent::Guide(text)).ok()
        })
        .unwrap_or_else(|| message(owner, text, i18n::text("build.guide"), MB_OKCANCEL))
        == 1
}

struct ImageSizeFields {
    size: (u32, u32),
    valid: fn(u32, u32) -> bool,
    error: &'static str,
}

pub(super) fn image_size_dialog(
    owner: Handle,
    size: (u32, u32),
    svg: bool,
) -> io::Result<Option<(u32, u32)>> {
    let palette = PAINT
        .get()
        .ok_or_else(|| io::Error::other(i18n::text("image.error")))?;
    let mut fields = ImageSizeFields {
        size,
        valid: if svg {
            |w, h| w > 0 && h > 0
        } else {
            image_view::valid_raster_size
        },
        error: i18n::text(if svg {
            "image.resize.invalid_svg"
        } else {
            "image.resize.invalid_raster"
        }),
    };
    let result = create_prompt(
        owner,
        MB_OKCANCEL,
        palette,
        PromptContent::Dimensions(&mut fields),
    )?;
    Ok((result == 1).then_some(fields.size))
}

pub(super) struct ImageText {
    pub value: String,
    pub family: String,
    pub size: u32,
    pub weight: u32,
}

enum PromptContent<'a> {
    Message(&'a str),
    Guide(&'a str),
    Dimensions(&'a mut ImageSizeFields),
    Text {
        fields: &'a mut ImageText,
        fonts: &'a [String],
    },
    EditText {
        value: &'a mut String,
        multiline: bool,
    },
}

pub(super) fn edit_image_text_dialog(
    owner: Handle,
    mut value: String,
    multiline: bool,
) -> io::Result<Option<String>> {
    let palette = PAINT
        .get()
        .ok_or_else(|| io::Error::other(i18n::text("image.error")))?;
    let result = create_prompt(
        owner,
        MB_OKCANCEL,
        palette,
        PromptContent::EditText {
            value: &mut value,
            multiline,
        },
    )?;
    Ok((result == 1).then_some(value))
}

pub(super) fn image_text_dialog(owner: Handle, fonts: &[String]) -> io::Result<Option<ImageText>> {
    let palette = PAINT
        .get()
        .ok_or_else(|| io::Error::other(i18n::text("image.error")))?;
    let family = ["Segoe UI", "Malgun Gothic"]
        .into_iter()
        .find_map(|name| fonts.iter().find(|font| font.as_str() == name))
        .or_else(|| fonts.first())
        .ok_or_else(|| io::Error::other(i18n::text("image.text.no_fonts")))?;
    let mut fields = ImageText {
        value: String::new(),
        family: family.clone(),
        size: 32,
        weight: 400,
    };
    let result = create_prompt(
        owner,
        MB_OKCANCEL,
        palette,
        PromptContent::Text {
            fields: &mut fields,
            fonts,
        },
    )?;
    Ok((result == 1).then_some(fields))
}

fn dialog_child(window: Handle, id: usize) -> Handle {
    unsafe { GetDlgItem(window, id as i32) }
}

fn build_text_fields(
    window: Handle,
    palette: Paint,
    px: impl Fn(i32) -> i32,
    fields: &ImageText,
    fonts: &[String],
) -> io::Result<()> {
    let width = bounds(window).width();
    let put = |handle, x, y, w, h| {
        set_font(handle, palette.font);
        place(handle, px(x), px(y), w, px(h));
        show(handle, true);
    };
    let label = |key, y| -> io::Result<()> {
        let field = child(window, 0, "STATIC", i18n::text(key), 0)?;
        put(field, 20, y, px(125), 20);
        Ok(())
    };
    label("image.text.content", 12)?;
    let value = multiline_input(window, "")?;
    send(value, 0x00c5, 4096, 0); // EM_SETLIMITTEXT
    put(value, 20, 36, width - px(40), 86);

    for (id, key, y, choices, selected) in [
        (
            TEXT_FONT,
            "image.text.font",
            136,
            fonts.iter().map(String::as_str).collect::<Vec<_>>(),
            fonts
                .iter()
                .position(|font| font == &fields.family)
                .unwrap_or(0),
        ),
        (
            TEXT_WEIGHT,
            "image.text.weight",
            174,
            [
                "image.text.weight.100",
                "image.text.weight.200",
                "image.text.weight.300",
                "image.text.weight.400",
                "image.text.weight.500",
                "image.text.weight.600",
                "image.text.weight.700",
                "image.text.weight.800",
                "image.text.weight.900",
            ]
            .into_iter()
            .map(i18n::text)
            .collect(),
            (fields.weight / 100 - 1) as usize,
        ),
    ] {
        label(key, y + 4)?;
        let combo = child(
            window,
            id,
            "COMBOBOX",
            "",
            WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS,
        )?;
        send(combo, CB_SETITEMHEIGHT, usize::MAX, px(23) as isize);
        send(combo, CB_SETITEMHEIGHT, 0, px(23) as isize);
        preferences::theme_list_choice(combo);
        for choice in choices {
            let text = choice.encode_utf16().chain([0]).collect::<Vec<_>>();
            send(combo, CB_ADDSTRING, 0, text.as_ptr() as isize);
        }
        send(combo, CB_SETCURSEL, selected, 0);
        put(combo, 155, y, width - px(175), 188);
    }
    label("image.text.size", 216)?;
    let size = input(
        window,
        TEXT_SIZE,
        &fields.size.to_string(),
        WS_BORDER | WS_TABSTOP | 0x2000,
    )?; // ES_NUMBER
    send(size, 0x00c5, 3, 0);
    put(size, 155, 210, width - px(175), 29);
    let error = child(
        window,
        FORM_ERROR,
        "STATIC",
        i18n::text("image.text.invalid"),
        0,
    )?;
    set_font(error, palette.font);
    place(error, px(20), px(249), width - px(40), px(40));
    Ok(())
}

fn submit_prompt(content: &mut PromptContent<'_>, window: Handle) -> bool {
    let field = |id| caption(dialog_child(window, id));
    match content {
        PromptContent::Message(_) | PromptContent::Guide(_) => true,
        PromptContent::EditText { value, .. } => {
            **value = field(BODY).replace("\r\n", "\n");
            true
        }
        PromptContent::Dimensions(fields) => {
            if let (Ok(width), Ok(height)) = (field(WIDTH).parse(), field(HEIGHT).parse())
                && (fields.valid)(width, height)
            {
                fields.size = (width, height);
                return true;
            }
            false
        }
        PromptContent::Text { fields, fonts } => {
            let selected = |id| send(dialog_child(window, id), CB_GETCURSEL, 0, 0) as usize;
            let value = field(BODY);
            let weight = selected(TEXT_WEIGHT);
            if !value.trim().is_empty()
                && let Ok(size @ 1..=512) = field(TEXT_SIZE).parse::<u32>()
                && let Some(font) = fonts.get(selected(TEXT_FONT))
                && weight < 9
            {
                **fields = ImageText {
                    value,
                    family: font.clone(),
                    size,
                    weight: (weight as u32 + 1) * 100,
                };
                return true;
            }
            false
        }
    }
}

fn create_prompt(
    owner: Handle,
    style: u32,
    palette: Paint,
    mut content: PromptContent<'_>,
) -> io::Result<i32> {
    use std::sync::LazyLock;
    static CLASS: LazyLock<io::Result<()>> =
        LazyLock::new(|| register_class(DIALOG_CLASS, prompt_proc));
    CLASS
        .as_ref()
        .map_err(|error| io::Error::other(error.to_string()))?;
    let px = |value| value * unsafe { GetDpiForWindow(owner) }.max(96) as i32 / 96;
    let error = style & 0xf0 == MB_ICONERROR;
    let (key, body_height, scroll) = match content {
        PromptContent::Dimensions(_) => ("image.resize", px(122), false),
        PromptContent::Text { .. } => ("image.text", px(280), false),
        PromptContent::EditText { multiline, .. } => (
            "image.text.edit",
            px(if multiline { 148 } else { 42 }),
            false,
        ),
        PromptContent::Message(text) | PromptContent::Guide(text) => {
            let words = wrapped_text_height(owner, text, palette.font, px(382));
            (
                if matches!(content, PromptContent::Guide(_)) {
                    "build.guide"
                } else if error {
                    "dialog.error"
                } else {
                    "dialog.confirm"
                },
                (words + px(8)).clamp(px(39), px(220)),
                words > px(205),
            )
        }
    };
    let window = tool_window(
        DIALOG_CLASS,
        i18n::text(key),
        owner,
        Point {
            x: px(452),
            y: body_height + px(108),
        },
    )?;
    let buttons: &[(usize, &str)] = match style & 15 {
        MB_YESNOCANCEL => &[
            (CANCEL, "image.cancel"),
            (7, "dialog.discard"),
            (6, "dialog.save"),
        ],
        MB_OKCANCEL if matches!(content, PromptContent::Text { .. }) => {
            &[(CANCEL, "image.cancel"), (1, "image.insert")]
        }
        MB_OKCANCEL if matches!(content, PromptContent::EditText { .. }) => {
            &[(CANCEL, "image.cancel"), (1, "image.apply")]
        }
        MB_OKCANCEL if matches!(content, PromptContent::Guide(_)) => {
            &[(CANCEL, "settings.close"), (1, "build.guide.open")]
        }
        MB_OKCANCEL => &[(CANCEL, "image.cancel"), (1, "dialog.ok")],
        _ => &[(1, "dialog.ok")],
    };
    let primary = buttons.last().expect("prompt has a button").0;
    let build = || -> io::Result<()> {
        let area = bounds(window);
        if let PromptContent::Dimensions(fields) = &content {
            for (id, key, value, y) in [
                (WIDTH, "image.resize.width", fields.size.0, 14),
                (HEIGHT, "image.resize.height", fields.size.1, 54),
            ] {
                let label = child(window, 0, "STATIC", i18n::text(key), 0)?;
                set_font(label, palette.font);
                place(label, px(20), px(y + 6), px(130), px(24));
                show(label, true);
                let field = input(
                    window,
                    id,
                    &value.to_string(),
                    WS_TABSTOP | WS_BORDER | 0x2000,
                )?; // ES_NUMBER
                set_font(field, palette.font);
                send(field, 0x00c5, 10, 0); // EM_SETLIMITTEXT
                place(field, px(155), px(y), area.width() - px(175), px(31));
                show(field, true);
            }
            let label = child(window, FORM_ERROR, "STATIC", fields.error, 0)?;
            set_font(label, palette.font);
            place(label, px(20), px(93), area.width() - px(40), px(42));
        } else if let PromptContent::Text { fields, fonts } = &content {
            build_text_fields(window, palette, px, fields, fonts)?;
        } else if let PromptContent::EditText { value, multiline } = &content {
            let value = value.replace('\n', "\r\n");
            let body = if *multiline {
                multiline_input(window, &value)?
            } else {
                input(
                    window,
                    BODY,
                    &value,
                    WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL,
                )?
            };
            set_font(body, palette.font);
            send(body, 0x00c5, 32767, 0);
            place(
                body,
                px(20),
                px(15),
                area.width() - px(40),
                if *multiline { body_height } else { px(31) },
            );
            show(body, true);
        } else if let PromptContent::Message(text) | PromptContent::Guide(text) = content {
            let body = child(
                window,
                BODY,
                "EDIT",
                &text.replace('\n', "\r\n"),
                ES_MULTILINE | 0x0800 | if scroll { WS_VSCROLL } else { 0 },
            )?;
            set_font(body, palette.font);
            place(body, px(20), px(15), area.width() - px(40), body_height);
            show(body, true);
        }
        let width = px(110);
        let gap = px(8);
        let mut x = area.right - px(18) - buttons.len() as i32 * (width + gap) + gap;
        for &(id, key) in buttons {
            let button = child(
                window,
                id,
                "BUTTON",
                i18n::text(key),
                WS_TABSTOP | BS_OWNERDRAW,
            )?;
            place(button, x, area.bottom - px(41), width, px(29));
            show(button, true);
            x += width + gap;
        }
        Ok(())
    };
    if let Err(error) = build() {
        unsafe { DestroyWindow(window) };
        return Err(error);
    }
    let was_enabled = unsafe { IsWindowEnabled(owner) } != 0;
    let focus = unsafe { GetFocus() };
    PROMPT.set(Some((window, primary, 0)));
    title_theme(
        window,
        palette.editor_rgb & 255 < 128,
        palette.chrome_rgb,
        palette.foreground,
    );
    if was_enabled {
        enable_control(owner, false);
    }
    show(window, true);
    unsafe {
        SetForegroundWindow(window);
        let field = dialog_child(
            window,
            match content {
                PromptContent::Message(_) | PromptContent::Guide(_) => primary,
                PromptContent::Dimensions(_) => WIDTH,
                PromptContent::Text { .. } | PromptContent::EditText { .. } => BODY,
            },
        );
        SetFocus(field);
        if matches!(
            content,
            PromptContent::Dimensions(_) | PromptContent::EditText { .. }
        ) {
            send(field, EM_SETSEL, 0, -1);
        }
    }
    let mut event: Msg = unsafe { zeroed() };
    while let Some((window, primary, result)) = PROMPT.get() {
        if result != 0 {
            if result != primary || submit_prompt(&mut content, window) {
                break;
            }
            show(dialog_child(window, FORM_ERROR), true);
            finish_prompt(0);
        }
        let text_mode = matches!(content, PromptContent::Text { .. });
        let multiline = text_mode
            || matches!(
                content,
                PromptContent::EditText {
                    multiline: true,
                    ..
                }
            );
        let dropdown_open = text_mode
            && [TEXT_FONT, TEXT_WEIGHT]
                .into_iter()
                .any(|id| send(dialog_child(window, id), CB_GETDROPPEDSTATE, 0, 0) != 0);
        let filter = if dropdown_open { 0 } else { window };
        let status = unsafe { GetMessageW(&mut event, filter, 0, 0) };
        if status <= 0 {
            if status == 0 {
                unsafe { PostQuitMessage(event.wparam as i32) };
            }
            break;
        }
        if event.message == WM_KEYDOWN && !dropdown_open {
            match event.wparam {
                0x1b => {
                    finish_prompt(if buttons.len() == 1 { primary } else { CANCEL });
                    continue;
                }
                13 if !multiline
                    || event.window != dialog_child(window, BODY)
                    || unsafe { GetKeyState(0x11) } < 0 =>
                {
                    let id = unsafe { GetDlgCtrlID(event.window) } as usize;
                    finish_prompt(if buttons.iter().any(|&(button, _)| button == id) {
                        id
                    } else {
                        primary
                    });
                    continue;
                }
                9 => {
                    next_dialog_control(window, event.window, unsafe { GetKeyState(0x10) } < 0);
                    continue;
                }
                _ => {}
            }
        }
        unsafe {
            TranslateMessage(&event);
            DispatchMessageW(&event);
        }
    }
    let result = PROMPT.take().map_or(
        CANCEL,
        |(_, _, result)| if result == 0 { CANCEL } else { result },
    );
    if was_enabled {
        enable_control(owner, true);
    }
    unsafe {
        DestroyWindow(window);
        if was_enabled {
            SetForegroundWindow(owner);
            if focus != 0 {
                SetFocus(focus);
            }
        }
    }
    Ok(result as i32)
}

fn finish_prompt(result: usize) {
    if let Some((window, primary, _)) = PROMPT.get() {
        PROMPT.set(Some((window, primary, result)));
    }
}

extern "system" fn prompt_proc(window: Handle, message: u32, wp: usize, lp: isize) -> isize {
    match message {
        WM_CLOSE | WM_DESTROY => {
            finish_prompt(CANCEL);
            return 0;
        }
        WM_COMMAND if wp >> 16 == 0 && matches!(wp & 0xffff, 1 | 2 | 6 | 7) => {
            finish_prompt(wp & 0xffff);
            return 0;
        }
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            buffered_paint(window, |dc, area| {
                if let Some(paint) = PAINT.get() {
                    fill(dc, area, paint.panel);
                    let height = 51 * paint.dpi / 96;
                    let footer = Rect::from_size(0, area.bottom - height, area.width(), height);
                    fill(dc, footer, paint.chrome);
                    fill(
                        dc,
                        Rect::from_size(0, footer.top, area.width(), 1),
                        paint.border,
                    );
                }
            });
            return 0;
        }
        WM_DRAWITEM => {
            if let Some(paint) = PAINT.get() {
                let item = unsafe { &*(lp as *const DrawItem) };
                if matches!(item.id as usize, TEXT_FONT | TEXT_WEIGHT) {
                    preferences::paint_choice_row(item, paint);
                } else {
                    dialog_button(
                        item,
                        paint,
                        PROMPT.get().is_some_and(|(_, primary, _)| primary == wp),
                        paint.chrome,
                    );
                }
                return 1;
            }
        }
        WM_CTLCOLORLISTBOX => {
            if let Some(paint) = PAINT.get() {
                return preferences::choice_colors(wp as Handle, paint);
            }
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
            if let Some(paint) = PAINT.get() {
                unsafe {
                    SetTextColor(wp as Handle, paint.foreground);
                    SetBkColor(wp as Handle, paint.panel_rgb);
                }
                return paint.panel;
            }
        }
        _ => {}
    }
    unsafe { DefWindowProcW(window, message, wp, lp) }
}

#[cfg(test)]
#[test]
fn image_text_choices_draw_with_prompt_palette() -> io::Result<()> {
    let _ole = Ole::init()?;
    let class = "MakerImageTextThemeTest";
    setup(class, prompt_proc)?;
    let window = tool_window(class, "Image Text", 0, Point { x: 452, y: 400 })?;
    let palette = Paint::new(&Settings::load(), 96, window);
    let previous = PAINT.replace(Some(palette));
    let result = (|| -> io::Result<()> {
        let fields = ImageText {
            value: String::new(),
            family: "Segoe UI".into(),
            size: 32,
            weight: 400,
        };
        build_text_fields(
            window,
            palette,
            |value| value,
            &fields,
            &[fields.family.clone()],
        )?;
        for (id, selected) in [(TEXT_FONT, 0), (TEXT_WEIGHT, 3)] {
            let choice = dialog_child(window, id);
            assert_eq!(send(choice, CB_GETCURSEL, 0, 0), selected);
            assert_eq!(
                rendered_pixel(Point { x: 2, y: 2 }, |dc| {
                    send(choice, WM_PRINTCLIENT, dc as usize, 4);
                })?,
                palette.control_rgb
            );
            assert_eq!(
                rendered_pixel(Point { x: 2, y: 2 }, |dc| {
                    let item = DrawItem {
                        kind: 3,
                        id: id as u32,
                        item: selected as u32,
                        action: 1,
                        state: 1,
                        window: choice,
                        dc,
                        rect: Rect::from_size(0, 0, 180, 23),
                        data: 0,
                    };
                    send(window, WM_DRAWITEM, id, &item as *const _ as isize);
                })?,
                palette.selected_rgb
            );
        }
        Ok(())
    })();
    unsafe { DestroyWindow(window) };
    PAINT.set(previous);
    palette.release();
    result
}

#[cfg(test)]
#[test]
fn single_line_input_centers_its_native_text_area() -> io::Result<()> {
    let _ole = Ole::init()?;
    let class = "MakerCenteredInputTest";
    setup(class, window_proc)?;
    let window = main_window(class)?;
    let input = input(window, 400, "1.0", WS_TABSTOP | WS_BORDER | 1)?;
    for (height, text_size) in [(30, 13), (44, 20)] {
        let font = font(text_size);
        place(input, 20, 25, 120, height);
        set_font(input, font);
        let text = bounds(input);
        let window_rect = relative_rect(input, window);
        let origin = map_point(input, window, Point::default());
        let above = origin.y - window_rect.top;
        let below = window_rect.bottom - origin.y - text.height();
        assert!(
            above > 0 && below > 0 && (above - below).abs() <= 1,
            "{above}, {below}"
        );
        assert_eq!(text.height(), cell_size(input, font).y);
        assert!(origin.x > window_rect.left);
        set_font(input, 0);
        unsafe { DeleteObject(font) };
    }
    unsafe { DestroyWindow(window) };
    Ok(())
}
