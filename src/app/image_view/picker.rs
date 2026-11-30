use super::*;
use image::Rgba;

const CLASS: &str = "MakerColorPicker";
const APPLY: usize = 501;
const CANCEL: usize = 502;
const PRESETS: [[u8; 4]; 10] = [
    [22, 30, 42, 255],
    [255, 255, 255, 255],
    [255, 61, 103, 255],
    [255, 136, 71, 255],
    [255, 211, 68, 255],
    [74, 202, 128, 255],
    [37, 198, 213, 255],
    [56, 127, 244, 255],
    [148, 97, 251, 255],
    [227, 86, 186, 255],
];

thread_local! {
    static PICKER: RefCell<Option<Picker>> = const { RefCell::new(None) };
    static RECENT: RefCell<Vec<Rgba<u8>>> = const { RefCell::new(Vec::new()) };
}

#[derive(Clone, Copy)]
struct Hsva {
    h: f32,
    s: f32,
    v: f32,
    a: u8,
}

impl Hsva {
    fn from_color(Rgba([r, g, b, a]): Rgba<u8>, previous_hue: f32) -> Self {
        let [r, g, b] = [r, g, b].map(|value| f32::from(value) / 255.0);
        let v = r.max(g).max(b);
        let d = v - r.min(g).min(b);
        let h = if d == 0.0 {
            previous_hue
        } else {
            let sector = if v == r {
                (g - b) / d
            } else if v == g {
                (b - r) / d + 2.0
            } else {
                (r - g) / d + 4.0
            };
            (sector / 6.0_f32).rem_euclid(1.0)
        };
        Self {
            h,
            s: if v == 0.0 { 0.0 } else { d / v },
            v,
            a,
        }
    }

    fn color(self) -> Rgba<u8> {
        let channel = |n: f32| {
            let k = (n + self.h * 6.0).rem_euclid(6.0);
            ((self.v - self.v * self.s * k.min(4.0 - k).clamp(0.0, 1.0)) * 255.0).round() as u8
        };
        Rgba([channel(5.0), channel(3.0), channel(1.0), self.a])
    }
}

fn parse_hex(value: &str, opacity: u8) -> Option<Rgba<u8>> {
    let value = value.trim();
    let value = value.strip_prefix('#').unwrap_or(value);
    if !matches!(value.len(), 6 | 8) || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let channel = |at| u8::from_str_radix(&value[at..at + 2], 16).ok();
    Some(Rgba([
        channel(0)?,
        channel(2)?,
        channel(4)?,
        if value.len() == 8 {
            channel(6)?
        } else {
            opacity
        },
    ]))
}

fn hex(Rgba([r, g, b, a]): Rgba<u8>) -> String {
    format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
}

#[derive(Clone, Copy)]
enum Part {
    Field,
    Hue,
    Alpha,
}

struct Layout {
    field: Rect,
    hue: Rect,
    alpha: Rect,
    presets: Rect,
    recent: Rect,
    sample: Rect,
    hex: Rect,
    apply: Rect,
    cancel: Rect,
}

struct Picker {
    window: Handle,
    surface: Handle,
    fields: [Handle; 3],
    source: Rgba<u8>,
    color: Hsva,
    drag: Option<Part>,
    square: Option<(u32, i32, i32, AlphaBitmap)>,
    apply: Option<Box<dyn FnOnce(Rgba<u8>)>>,
}

impl Picker {
    fn dpi(&self) -> i32 {
        (unsafe { GetDpiForWindow(self.window) } as i32).max(96)
    }

    fn layout(&self) -> Layout {
        let area = bounds(self.window);
        let px = |n| n * self.dpi() / 96;
        let margin = px(16);
        let right = (area.right - margin).max(margin);
        let width = right - margin;
        let buttons = area.bottom - px(43);
        let hex = Rect::from_size(
            margin + px(132),
            buttons - px(40),
            (width - px(132)).max(0),
            px(30),
        );
        let recent = Rect::from_size(margin, hex.top - px(30), width, px(21));
        let presets = Rect::from_size(margin, recent.top - px(28), width, px(21));
        let bar = |y| Rect::from_size(margin + px(99), y, (width - px(99)).max(0), px(15));
        let alpha = bar(presets.top - px(29));
        let hue = bar(alpha.top - px(27));
        Layout {
            field: Rect::from_size(margin, margin, width, (hue.top - margin - px(12)).max(0)),
            hue,
            alpha,
            presets,
            recent,
            hex,
            sample: Rect::from_size(margin, hex.top, px(120), hex.height()),
            apply: Rect::from_size(right - px(88), buttons, px(88), px(30)),
            cancel: Rect::from_size(right - px(186), buttons, px(88), px(30)),
        }
    }

    fn place(&self) {
        let layout = self.layout();
        for (control, rect) in
            self.fields
                .into_iter()
                .zip([layout.hex, layout.apply, layout.cancel])
        {
            place(control, rect.left, rect.top, rect.width(), rect.height());
            show(control, true);
        }
    }

    fn set_color(&mut self, color: Rgba<u8>) {
        self.color = Hsva::from_color(color, self.color.h);
        self.sync();
    }

    fn sync(&self) {
        title(self.fields[0], &hex(self.color.color()));
        enable_control(self.fields[1], true);
        repaint(self.window);
    }

    fn drag(&mut self, part: Part, point: Point) {
        let layout = self.layout();
        let rect = match part {
            Part::Field => layout.field,
            Part::Hue => layout.hue,
            Part::Alpha => layout.alpha,
        };
        let fraction = |coord: i32, start: i32, width: i32| {
            ((coord - start) as f32 / (width - 1).max(1) as f32).clamp(0.0, 1.0)
        };
        let x = fraction(point.x, rect.left, rect.width());
        match part {
            Part::Field => {
                self.color.s = x;
                self.color.v = 1.0 - fraction(point.y, rect.top, rect.height());
            }
            Part::Hue => self.color.h = x,
            Part::Alpha => self.color.a = (x * 255.0).round() as u8,
        }
        self.sync();
    }

    fn paint(&mut self, dc: Handle, area: Rect, palette: Paint) {
        fill(dc, area, palette.panel);
        let layout = self.layout();
        let footer = Rect {
            top: layout.apply.top - 8 * self.dpi() / 96,
            ..area
        };
        fill(dc, footer, palette.chrome);
        fill(
            dc,
            Rect {
                bottom: footer.top + 1,
                ..footer
            },
            palette.border,
        );
        let (width, height) = (layout.field.width(), layout.field.height());
        let h = self.color.h.to_bits();
        if self
            .square
            .as_ref()
            .is_none_or(|(old, w, hgt, _)| (*old, *w, *hgt) != (h, width, height))
        {
            let hue = self.color.h;
            self.square = gradient(width, height, |x, y, w, h| {
                Hsva {
                    h: hue,
                    s: x as f32 / w.max(1) as f32,
                    v: 1.0 - y as f32 / h.max(1) as f32,
                    a: 255,
                }
                .color()
            })
            .map(|bitmap| (h, width, height, bitmap));
        }
        if let Some((_, _, _, square)) = &self.square {
            square.draw(dc, layout.field);
        }
        if let Some(hue) = gradient(layout.hue.width(), 1, |x, _, w, _| {
            Hsva {
                h: x as f32 / w.max(1) as f32,
                s: 1.0,
                v: 1.0,
                a: 255,
            }
            .color()
        }) {
            hue.draw(dc, layout.hue);
        }
        let selected = self.color.color();
        if let Some(alpha) = gradient(layout.alpha.width(), layout.alpha.height(), |x, y, w, _| {
            let a = x as f32 / w.max(1) as f32;
            let check = if (x / 6 + y / 6) & 1 == 0 {
                209.0
            } else {
                147.0
            };
            let [r, g, b, _] = selected.0;
            let mix = |c| (f32::from(c) * a + check * (1.0 - a)).round() as u8;
            Rgba([mix(r), mix(g), mix(b), 255])
        }) {
            alpha.draw(dc, layout.alpha);
        }
        outline(dc, layout.field, palette.border_rgb);
        outline(dc, layout.hue, palette.border_rgb);
        outline(dc, layout.alpha, palette.border_rgb);
        let knob_x = |rect: Rect, value: f32| {
            rect.left + (value * (rect.width() - 1).max(0) as f32).round() as i32
        };
        let outline_knob = |x, y, w, h| {
            let rect = Rect::from_size(x, y, w, h);
            outline(dc, rect, 0x00171717);
            outline(
                dc,
                Rect::from_size(x + 1, y + 1, (w - 2).max(0), (h - 2).max(0)),
                0x00ffffff,
            );
        };
        let center = Point {
            x: knob_x(layout.field, self.color.s),
            y: layout.field.top
                + ((1.0 - self.color.v) * (height - 1).max(0) as f32).round() as i32,
        };
        let radius = (6 * self.dpi() / 96).max(5);
        let rgb =
            u32::from(selected[0]) | (u32::from(selected[1]) << 8) | (u32::from(selected[2]) << 16);
        for (r, color) in [
            (radius, 0x00171717),
            (radius - 1, 0x00ffffff),
            (radius - 3, rgb),
        ] {
            fill_rounded(
                dc,
                Rect::from_size(center.x - r, center.y - r, r * 2, r * 2),
                r,
                color,
            );
        }
        outline_knob(
            knob_x(layout.hue, self.color.h) - 3,
            layout.hue.top - 2,
            7,
            layout.hue.height() + 4,
        );
        outline_knob(
            knob_x(layout.alpha, f32::from(self.color.a) / 255.0) - 3,
            layout.alpha.top - 2,
            7,
            layout.alpha.height() + 4,
        );
        for (rect, label) in [
            (layout.hue, i18n::text("image.hue").to_owned()),
            (
                layout.alpha,
                format!(
                    "{} {}%",
                    i18n::text("image.opacity"),
                    (u16::from(self.color.a) * 100 + 127) / 255
                ),
            ),
        ] {
            draw_label(
                dc,
                Rect {
                    left: layout.field.left,
                    right: rect.left - 4,
                    ..rect
                },
                &label,
                palette.font,
                palette.foreground,
                false,
            );
        }
        for (i, color) in PRESETS.into_iter().map(Rgba).enumerate() {
            swatch(dc, swatch_at(layout.presets, i), color, palette);
        }
        RECENT.with_borrow(|recent| {
            for (i, &color) in recent.iter().enumerate() {
                swatch(dc, swatch_at(layout.recent, i), color, palette);
            }
        });
        let middle = layout.sample.left + layout.sample.width() / 2;
        swatch(
            dc,
            Rect {
                right: middle,
                ..layout.sample
            },
            self.source,
            palette,
        );
        swatch(
            dc,
            Rect {
                left: middle,
                ..layout.sample
            },
            selected,
            palette,
        );
    }
}

fn outline(dc: Handle, rect: Rect, color: u32) {
    if rect.width() == 0 || rect.height() == 0 {
        return;
    }
    for area in [
        Rect {
            bottom: rect.top + 1,
            ..rect
        },
        Rect {
            top: rect.bottom - 1,
            ..rect
        },
        Rect {
            right: rect.left + 1,
            ..rect
        },
        Rect {
            left: rect.right - 1,
            ..rect
        },
    ] {
        fill_color(dc, area, color);
    }
}

fn gradient(
    width: i32,
    height: i32,
    pixel: impl Fn(i32, i32, i32, i32) -> Rgba<u8>,
) -> Option<AlphaBitmap> {
    let w = width.clamp(1, 768);
    let h = height.clamp(1, 512);
    let mut bgra = Vec::with_capacity(w as usize * h as usize * 4);
    for y in 0..h {
        for x in 0..w {
            let [r, g, b, a] = pixel(x, y, w - 1, h - 1).0;
            bgra.extend([b, g, r, a]);
        }
    }
    AlphaBitmap::new(w, h, &bgra).ok()
}

fn swatch_at(row: Rect, index: usize) -> Rect {
    let size = row.width() / PRESETS.len() as i32;
    Rect::from_size(
        row.left + index as i32 * size,
        row.top,
        (size - 4).max(0),
        row.height(),
    )
}

pub(in crate::app) fn swatch(dc: Handle, rect: Rect, color: Rgba<u8>, palette: Paint) {
    let [r, g, b, a] = color.0;
    if a == 255 {
        fill_color(dc, rect, rgb(r, g, b));
    } else {
        checkerboard(dc, rect, rect, palette);
        let premul = |channel| (u16::from(channel) * u16::from(a) / 255) as u8;
        if let Ok(bitmap) = AlphaBitmap::new(1, 1, &[premul(b), premul(g), premul(r), a]) {
            bitmap.draw(dc, rect);
        }
    }
    outline(dc, rect, palette.border_rgb);
}

fn with_picker<T>(callback: impl FnOnce(&mut Picker) -> T) -> Option<T> {
    PICKER
        .try_with(|slot| slot.try_borrow_mut().ok()?.as_mut().map(callback))
        .ok()
        .flatten()
}

#[cfg(test)]
pub(in crate::app) fn input_for_test() -> Option<Handle> {
    with_picker(|picker| picker.fields[0])
}

pub(super) fn open(owner: Handle, surface: Handle, color: Rgba<u8>, dpi: i32) -> io::Result<()> {
    open_picker(owner, surface, color, dpi, None)
}

pub(in crate::app) fn open_for_text(
    owner: Handle,
    editor: Handle,
    color: Rgba<u8>,
    dpi: i32,
    apply: impl FnOnce(Rgba<u8>) + 'static,
) -> io::Result<()> {
    open_picker(owner, editor, color, dpi, Some(Box::new(apply)))
}

fn open_picker(
    owner: Handle,
    surface: Handle,
    color: Rgba<u8>,
    dpi: i32,
    apply: Option<Box<dyn FnOnce(Rgba<u8>)>>,
) -> io::Result<()> {
    static REGISTERED: LazyLock<io::Result<()>> = LazyLock::new(|| register_class(CLASS, proc));
    REGISTERED
        .as_ref()
        .map_err(|error| io::Error::other(error.to_string()))?;
    let previous = with_picker(|picker| (picker.window, picker.surface));
    if let Some((window, target)) = previous {
        if apply.is_none() && target == surface {
            unsafe { SetForegroundWindow(window) };
            return Ok(());
        }
        unsafe { DestroyWindow(window) };
    }
    let window = tool_window(
        CLASS,
        i18n::text("image.color"),
        owner,
        Point {
            x: 376 * dpi / 96,
            y: 416 * dpi / 96,
        },
    )?;
    let controls = (|| {
        Ok::<_, io::Error>([
            ui::input(
                window,
                500,
                "",
                WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL | 1, // ES_CENTER
            )?,
            child(
                window,
                APPLY,
                "BUTTON",
                i18n::text("image.apply"),
                WS_TABSTOP | BS_OWNERDRAW,
            )?,
            child(
                window,
                CANCEL,
                "BUTTON",
                i18n::text("image.cancel"),
                WS_TABSTOP | BS_OWNERDRAW,
            )?,
        ])
    })();
    let fields = match controls {
        Ok(fields) => fields,
        Err(error) => {
            unsafe { DestroyWindow(window) };
            return Err(error);
        }
    };
    send(fields[0], 0x00c5, 9, 0); // EM_SETLIMITTEXT
    let picker = Picker {
        window,
        surface,
        fields,
        source: color,
        color: Hsva::from_color(color, 0.0),
        drag: None,
        square: None,
        apply,
    };
    PICKER.with_borrow_mut(|slot| *slot = Some(picker));
    refresh();
    with_picker(|picker| {
        picker.place();
        picker.sync();
    });
    show(window, true);
    unsafe {
        SetForegroundWindow(window);
        SetFocus(fields[0]);
    }
    send(fields[0], 0x00b1, 0, -1); // EM_SETSEL
    Ok(())
}

pub(in crate::app) fn refresh() {
    if let Some(palette) = PAINT.get() {
        with_picker(|picker| {
            let dark = (palette.chrome_rgb & 255) < 128;
            title_theme(picker.window, dark, palette.chrome_rgb, palette.foreground);
            for control in picker.fields {
                set_font(control, palette.font);
                repaint(control);
            }
            repaint(picker.window);
        });
    }
}

pub(in crate::app) fn close_for(surface: Handle) {
    if let Some(window) =
        with_picker(|picker| (picker.surface == surface).then_some(picker.window)).flatten()
    {
        unsafe { DestroyWindow(window) };
    }
}

fn finish(window: Handle, accept: bool) {
    let chosen = with_picker(|picker| {
        if !accept {
            return None;
        }
        parse_hex(&caption(picker.fields[0]), picker.color.a)
            .map(|color| (picker.surface, color, picker.apply.take()))
    })
    .flatten();
    if accept && chosen.is_none() {
        return;
    }
    unsafe { DestroyWindow(window) };
    if let Some((surface, color, apply)) = chosen {
        RECENT.with_borrow_mut(|colors| {
            colors.retain(|&old| old != color);
            colors.insert(0, color);
            colors.truncate(PRESETS.len());
        });
        if let Some(apply) = apply {
            apply(color);
        } else {
            with_app(|app| app.set_image_color(surface, color));
        }
    }
}

pub(in crate::app) fn key(target: Handle, key: i32) -> Option<bool> {
    let window =
        with_picker(|picker| is_child(picker.window, target).then_some(picker.window)).flatten()?;
    match key {
        0x1b => finish(window, false),
        13 if with_picker(|picker| picker.fields[2] == target).unwrap_or(false) => {
            finish(window, false)
        }
        13 => finish(window, true),
        9 => next_dialog_control(window, target, unsafe { GetKeyState(0x10) < 0 }),
        _ => return Some(false),
    }
    Some(true)
}

extern "system" fn proc(window: Handle, message: u32, wp: usize, lp: isize) -> isize {
    match message {
        WM_PAINT => buffered_paint(window, |dc, area| {
            if let Some(palette) = PAINT.get() {
                with_picker(|picker| picker.paint(dc, area, palette));
            }
        }),
        WM_ERASEBKGND => return 1,
        WM_CLOSE => finish(window, false),
        WM_DESTROY => {
            let _ = PICKER.try_with(|slot| {
                if let Ok(mut slot) = slot.try_borrow_mut() {
                    slot.take();
                }
            });
        }
        WM_SIZE => {
            with_picker(|picker| picker.place());
        }
        WM_DPICHANGED => {
            let rect = unsafe { &*(lp as *const Rect) };
            place(window, rect.left, rect.top, rect.width(), rect.height());
            refresh();
            with_picker(|picker| picker.place());
        }
        WM_COMMAND => match (wp & 0xffff, (wp >> 16) as u16) {
            (APPLY | CANCEL, 0) => finish(window, wp & 0xffff == APPLY),
            (500, EN_CHANGE) => {
                with_picker(|picker| {
                    if let Some(color) = parse_hex(&caption(picker.fields[0]), picker.color.a) {
                        picker.color = Hsva::from_color(color, picker.color.h);
                        enable_control(picker.fields[1], true);
                        repaint(window);
                    } else {
                        enable_control(picker.fields[1], false);
                    }
                });
            }
            _ => (),
        },
        WM_CTLCOLOREDIT => {
            if let Some(palette) = PAINT.get() {
                unsafe {
                    SetTextColor(wp as Handle, palette.foreground);
                    SetBkColor(wp as Handle, palette.control_rgb);
                }
                return palette.control;
            }
        }
        WM_DRAWITEM => {
            if let Some(palette) = PAINT.get() {
                let item = unsafe { &*(lp as *const DrawItem) };
                ui::dialog_button(item, palette, wp == APPLY, palette.chrome);
                return 1;
            }
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let point = Point::packed(lp);
            let drag = with_picker(|picker| {
                let layout = picker.layout();
                for (part, rect) in [
                    (Part::Field, layout.field),
                    (Part::Hue, layout.hue),
                    (Part::Alpha, layout.alpha),
                ] {
                    if rect.has(point) {
                        picker.drag = Some(part);
                        picker.drag(part, point);
                        return true;
                    }
                }
                for i in 0..PRESETS.len() {
                    if swatch_at(layout.presets, i).has(point) {
                        picker.set_color(Rgba(PRESETS[i]));
                        return false;
                    }
                    if swatch_at(layout.recent, i).has(point)
                        && let Some(color) = RECENT.with_borrow(|recent| recent.get(i).copied())
                    {
                        picker.set_color(color);
                        return false;
                    }
                }
                if layout.sample.has(point)
                    && point.x < layout.sample.left + layout.sample.width() / 2
                {
                    picker.set_color(picker.source);
                }
                false
            })
            .unwrap_or(false);
            if drag {
                unsafe { SetCapture(window) };
            }
        }
        WM_MOUSEMOVE if wp & 1 != 0 => {
            with_picker(|picker| {
                if let Some(part) = picker.drag {
                    picker.drag(part, Point::packed(lp));
                }
            });
        }
        WM_LBUTTONUP => {
            if with_picker(|picker| picker.drag.take().is_some()).unwrap_or(false) {
                unsafe { ReleaseCapture() };
            }
        }
        WM_CAPTURECHANGED => {
            with_picker(|picker| picker.drag = None);
        }
        _ => return unsafe { DefWindowProcW(window, message, wp, lp) },
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsv_and_hex_keep_alpha_and_round_trip() {
        for color in PRESETS
            .into_iter()
            .map(Rgba)
            .chain([Rgba([13, 101, 208, 4]), Rgba([0; 4])])
        {
            assert_eq!(parse_hex(&hex(color), 255), Some(color));
            assert_eq!(Hsva::from_color(color, 0.0).color(), color);
        }
        assert_eq!(parse_hex("ff8000", 73), Some(Rgba([255, 128, 0, 73])));
        assert!(parse_hex("#12Z456", 255).is_none());
    }
}
