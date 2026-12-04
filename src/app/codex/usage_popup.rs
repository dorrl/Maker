use super::*;
use usage::UsageRow;

pub(super) struct Popup {
    pub window: Handle,
    rows: Box<RefCell<Vec<UsageRow>>>,
}

impl Popup {
    pub fn new(owner: Handle) -> io::Result<Self> {
        let window = child(
            owner,
            0,
            "STATIC",
            i18n::text("codex.usage_title"),
            SS_NOTIFY,
        )?;
        let rows = Box::new(RefCell::new(Vec::new()));
        subclass(
            window,
            procedure,
            (&*rows as *const RefCell<Vec<UsageRow>>) as usize,
        );
        Ok(Self { window, rows })
    }

    pub fn update(&self, control: Handle, usage: &Usage, open: bool) {
        if !open && !is_shown(self.window) {
            return;
        }
        let Some(palette) = PAINT.get() else {
            return;
        };
        let owner = unsafe { GetParent(self.window) };
        let available = bounds(owner);
        let anchor = relative_rect(control, owner);
        let px = |n| n * palette.dpi / 96;
        let rows = usage.details();
        let height = px(43) + rows.iter().map(|row| px(row_height(row))).sum::<i32>();
        self.rows.replace(rows);
        let gap = px(6);
        let width = px(272).min((available.width() - gap * 2).max(0));
        let above = (anchor.top - 2 * gap).max(0);
        let below = (available.bottom - anchor.bottom - 2 * gap).max(0);
        let opens_above = height <= above || above >= below;
        let height = height.min(if opens_above { above } else { below });
        let x = (anchor.right - width).clamp(gap, (available.right - width - gap).max(gap));
        let y = if opens_above {
            anchor.top - gap - height
        } else {
            anchor.bottom + gap
        };
        show_overlay(self.window, Rect::from_size(x, y, width, height));
        repaint(self.window);
    }

    pub fn dismiss(&self, anchor: Handle, target: Handle) -> bool {
        if !is_shown(self.window) || target == anchor || is_child(self.window, target) {
            return false;
        }
        show(self.window, false);
        true
    }
}

impl Drop for Popup {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.window) };
    }
}

fn row_height(row: &UsageRow) -> i32 {
    if row.reset.is_some() { 40 } else { 29 }
}

extern "system" fn procedure(
    window: Handle,
    message: u32,
    wp: usize,
    lp: isize,
    _: usize,
    data: usize,
) -> isize {
    match message {
        WM_PAINT => {
            let rows = unsafe { &*(data as *const RefCell<Vec<UsageRow>>) };
            paint_client(window, |dc, area| {
                if let Some(palette) = PAINT.get() {
                    paint(dc, area, palette, &rows.borrow());
                }
            });
            0
        }
        WM_ERASEBKGND => 1,
        _ => unsafe { DefSubclassProc(window, message, wp, lp) },
    }
}

fn paint(dc: Handle, area: Rect, palette: Paint, rows: &[UsageRow]) {
    let px = |n| n * palette.dpi / 96;
    let inset = px(13);
    let content_width = (area.width() - 2 * inset).max(0);
    let text = |x, y, width, height, value, color| {
        draw_label(
            dc,
            Rect::from_size(x, y, width, height),
            value,
            palette.font,
            color,
            false,
        );
    };
    fill_color(dc, area, palette.editor_rgb);
    fill_rounded(dc, area, px(10), palette.border_rgb);
    let panel = Rect::from_size(
        1,
        1,
        area.width().saturating_sub(2),
        area.height().saturating_sub(2),
    );
    fill_rounded(dc, panel, px(9), palette.menu_rgb);
    text(
        inset,
        px(5),
        content_width,
        px(28),
        i18n::text("codex.usage_title"),
        palette.muted,
    );
    fill_color(
        dc,
        Rect::from_size(inset, px(35), content_width, 1),
        palette.border_rgb,
    );
    let mut y = px(39);
    for row in rows {
        let value_width = row
            .value
            .as_ref()
            .map_or(0, |value| text_width(dc, value, palette.font));
        text(
            inset,
            y,
            (content_width - value_width - px(7)).max(0),
            px(23),
            &row.label,
            palette.foreground,
        );
        if let Some(value) = &row.value {
            text(
                area.right - inset - value_width,
                y,
                value_width + 2,
                px(23),
                value,
                palette.foreground,
            );
        }
        if let Some(reset) = &row.reset {
            text(
                inset,
                y + px(21),
                content_width,
                px(15),
                reset,
                palette.muted,
            );
        }
        y += px(row_height(row));
    }
}
