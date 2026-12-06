use super::*;
use std::rc::Rc;

pub(super) struct Picture {
    path: PathBuf,
    bitmap: Rc<attachment::Thumbnail>,
    width: i32,
    height: i32,
    padding: i32,
    inset: i32,
    sent: bool,
}

impl Picture {
    pub fn new(
        path: &Path,
        bitmap: Rc<attachment::Thumbnail>,
        viewport: i32,
        dpi: i32,
        sent: bool,
    ) -> Self {
        let px = |n| n * dpi / 96;
        let padding = px(3).min(viewport / 12);
        let inset = px(12);
        let width_limit = (viewport - 2 * (inset + padding)).clamp(1, px(240));
        let (width, height) = bitmap.fit(width_limit, px(160));
        Self {
            path: path.to_path_buf(),
            bitmap,
            width: width.max(1) + padding * 2,
            height: height.max(1) + padding * 2,
            padding,
            inset,
            sent,
        }
    }

    pub fn height(&self) -> i32 {
        self.height
    }
}

struct Image {
    character: i32,
    picture: Picture,
}

fn character_position(edit: Handle, character: i32) -> Point {
    let mut at = Point::default();
    send(
        edit,
        EM_POSFROMCHAR,
        &mut at as *mut _ as usize,
        character as isize,
    );
    at
}

impl Image {
    fn rect(&self, edit: Handle, viewport: Rect) -> Rect {
        let y = character_position(edit, self.character).y;
        let picture = &self.picture;
        // The anchor scrolls with the text. Its x position depends on Rich Edit's margins.
        let inset = picture.inset.min(viewport.width() / 3);
        let width = picture.width.min(viewport.width() - 2 * inset);
        let x = if picture.sent {
            viewport.right - inset - width
        } else {
            viewport.left + inset
        };
        let height = picture.height * width / picture.width;
        Rect::from_size(x, y, width, height)
    }
}

struct Bubble {
    start: i32,
    end: i32,
}

impl Bubble {
    fn rect(&self, edit: Handle, dpi: i32) -> Rect {
        let first = character_position(edit, self.start);
        let right = character_position(edit, self.end).x;
        let bottom = character_position(edit, self.end + 2).y;
        let padding = (155 * dpi + 720) / 1440; // The table's 155-twip cell gap.
        Rect {
            left: first.x - padding,
            top: first.y,
            right,
            bottom,
        }
    }
}

struct CornerMask {
    radius: i32,
    color: u32,
    bitmap: AlphaBitmap,
}

impl CornerMask {
    fn new(radius: i32, color: u32) -> io::Result<Self> {
        let side = 2 * radius;
        let mut pixels = Vec::with_capacity((side * side * 4) as usize);
        for y in 0..side {
            for x in 0..side {
                let dx = x as f32 + 0.5 - radius as f32;
                let dy = y as f32 + 0.5 - radius as f32;
                let coverage = (dx.hypot(dy) - radius as f32 + 0.5).clamp(0.0, 1.0);
                pixels.extend(
                    [16, 8, 0]
                        .map(|shift| (((color >> shift) & 255) as f32 * coverage).round() as u8),
                );
                pixels.push((coverage * 255.0).round() as u8);
            }
        }
        Ok(Self {
            radius,
            color,
            bitmap: AlphaBitmap::new(side, side, &pixels)?,
        })
    }

    fn paint(&self, dc: Handle, rect: Rect) {
        let radius = self.radius;
        for (x, clip_left) in [
            (rect.left, rect.left),
            (rect.right - 2 * radius, rect.right - radius),
        ] {
            for (y, clip_top) in [
                (rect.top, rect.top),
                (rect.bottom - 2 * radius, rect.bottom - radius),
            ] {
                self.bitmap.draw_clipped(
                    dc,
                    Rect::from_size(x, y, 2 * radius, 2 * radius),
                    Rect::from_size(clip_left, clip_top, radius, radius),
                    255,
                );
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Inline {
    images: RefCell<Vec<Image>>,
    bubbles: RefCell<Vec<Bubble>>,
    corners: RefCell<Option<CornerMask>>,
    pressed: Cell<Option<usize>>,
}

impl Inline {
    pub fn update(&self, edit: Handle, pictures: Vec<Picture>) {
        self.pressed.set(None);
        let text = editor_raw_utf16(edit);
        let anchors = text
            .windows(2)
            .enumerate()
            .filter_map(|(offset, pair)| (pair == [8291, 8292]).then_some(offset as i32));
        self.images.replace(
            anchors
                .zip(pictures)
                .map(|(character, picture)| Image { character, picture })
                .collect(),
        );
        let mut bubbles = self.bubbles.borrow_mut();
        bubbles.clear();
        let mut start = None;
        for (offset, pair) in text.windows(2).enumerate() {
            // Rich Edit exposes a table row's opening and closing characters in GT_RAWTEXT.
            match pair {
                [0xfff9, 13] => start = Some(offset as i32),
                [0xfffb, 13] if let Some(start) = start.take() => bubbles.push(Bubble {
                    start,
                    end: offset as i32,
                }),
                _ => {}
            }
        }
    }

    pub fn path(&self, index: usize) -> Option<PathBuf> {
        self.images
            .borrow()
            .get(index)
            .map(|image| image.picture.path.clone())
    }

    pub fn is_empty(&self) -> bool {
        self.images.borrow().is_empty() && self.bubbles.borrow().is_empty()
    }

    #[cfg(test)]
    pub fn rect(&self, edit: Handle, index: usize) -> Option<Rect> {
        self.images
            .borrow()
            .get(index)
            .map(|image| image.rect(edit, bounds(edit)))
    }

    #[cfg(test)]
    pub fn bubble_rect(&self, edit: Handle, dpi: i32, index: usize) -> Option<Rect> {
        self.bubbles
            .borrow()
            .get(index)
            .map(|bubble| bubble.rect(edit, dpi))
    }

    pub fn paint(&self, edit: Handle, dc: Handle) {
        let area = bounds(edit);
        let Some(palette) = PAINT.get() else {
            return;
        };
        let bubbles = self.bubbles.borrow();
        if !bubbles.is_empty() {
            let radius = (9 * palette.dpi / 96).max(1);
            let refresh = self
                .corners
                .borrow()
                .as_ref()
                .is_none_or(|mask| mask.radius != radius || mask.color != palette.editor_rgb);
            if refresh {
                self.corners
                    .replace(CornerMask::new(radius, palette.editor_rgb).ok());
            }
            let corners = self.corners.borrow();
            if let Some(mask) = corners.as_ref() {
                let first = editor_character_at(edit, Point::default());
                let last = editor_character_at(
                    edit,
                    Point {
                        x: (area.right - 1).max(0),
                        y: (area.bottom - 1).max(0),
                    },
                );
                let start = bubbles.partition_point(|bubble| bubble.end + 2 < first);
                for bubble in bubbles[start..]
                    .iter()
                    .take_while(|bubble| bubble.start <= last + 2)
                {
                    let rect = bubble.rect(edit, palette.dpi);
                    if rect.top < area.bottom
                        && rect.bottom > area.top
                        && rect.width() >= 2 * radius
                        && rect.height() >= 2 * radius
                    {
                        mask.paint(dc, rect);
                    }
                }
            }
        }
        for image in self.images.borrow().iter() {
            let rect = image.rect(edit, area);
            if rect.bottom > area.top && rect.top < area.bottom {
                let picture = &image.picture;
                let pad = picture.padding.min(rect.width() / 3).min(rect.height() / 3);
                fill_rounded(dc, rect, pad * 2, palette.control_rgb);
                picture.bitmap.paint(
                    dc,
                    Rect {
                        left: rect.left + pad,
                        top: rect.top + pad,
                        right: rect.right - pad,
                        bottom: rect.bottom - pad,
                    },
                );
            }
        }
    }

    pub(super) fn hit(&self, edit: Handle, point: Point) -> Option<usize> {
        let area = bounds(edit);
        if !area.has(point) {
            return None;
        }
        self.images
            .borrow()
            .iter()
            .position(|image| image.rect(edit, area).has(point))
    }

    pub fn mouse(&self, edit: Handle, msg: u32, lp: isize) -> bool {
        match msg {
            WM_LBUTTONDOWN => {
                let hit = self.hit(edit, Point::packed(lp));
                self.pressed.set(hit);
                return hit.is_some();
            }
            WM_LBUTTONUP => {
                if let Some(index) = self.pressed.take()
                    && self.hit(edit, Point::packed(lp)) == Some(index)
                {
                    notify(edit, panel::IMAGE_PREVIEW, index);
                    return true;
                }
            }
            WM_SETCURSOR => {
                if cursor_position()
                    .is_some_and(|point| self.hit(edit, map_point(0, edit, point)).is_some())
                {
                    cursor(32649); // IDC_HAND
                    return true;
                }
            }
            WM_CAPTURECHANGED => self.pressed.set(None),
            _ => {}
        }
        false
    }
}

#[derive(Default)]
pub(super) struct Draft {
    images: Vec<(PathBuf, Option<Rc<attachment::Thumbnail>>)>,
    offset: i32,
    removable: bool,
    hovered: Option<DraftHit>,
    pressed: Option<DraftHit>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DraftHit {
    Open(usize),
    Remove(usize),
}

impl Draft {
    pub fn update(&mut self, attachments: &[Attachment]) {
        self.images = attachments
            .iter()
            .filter(|file| attachment::is_image(&file.path))
            .map(|file| (file.path.clone(), file.thumbnail.clone()))
            .collect();
        self.hovered = None;
        self.pressed = None;
        if self.images.is_empty() {
            self.offset = 0;
        }
    }

    pub fn set_removable(&mut self, removable: bool) -> bool {
        std::mem::replace(&mut self.removable, removable) != removable
    }

    pub fn path(&self, index: usize) -> Option<PathBuf> {
        self.images.get(index).map(|(path, _)| path.clone())
    }

    pub fn is_empty(&self) -> bool {
        self.images.is_empty()
    }

    fn geometry(&self, area: Rect, dpi: i32) -> Strip {
        let gap = 6 * dpi / 96;
        let tile = (area.height() - gap).max(0).min(area.width());
        let width = ((tile + gap) * self.images.len() as i32 - gap).max(0);
        let max = (width - area.width()).max(0);
        Strip {
            tile,
            gap,
            width,
            max,
            offset: self.offset.clamp(0, max),
        }
    }

    fn hit(&self, window: Handle, point: Point) -> Option<DraftHit> {
        let area = bounds(window);
        let g = self.geometry(area, dpi(window));
        if !area.has(point) || point.y >= g.tile || g.tile == 0 {
            return None;
        }
        let x = point.x + g.offset;
        let index = (x / (g.tile + g.gap)) as usize;
        (index < self.images.len() && g.rect(index).has(point)).then(|| {
            if self.removable && g.close(index).has(point) {
                DraftHit::Remove(index)
            } else {
                DraftHit::Open(index)
            }
        })
    }

    fn paint(&self, dc: Handle, area: Rect, palette: Paint) {
        let g = self.geometry(area, palette.dpi);
        fill_color(dc, area, panel::composer_color(palette));
        for (index, (path, image)) in self.images.iter().enumerate() {
            let rect = g.rect(index);
            if rect.right <= area.left || rect.left >= area.right {
                continue;
            }
            fill_rounded(
                dc,
                rect,
                g.gap,
                if self.hovered == Some(DraftHit::Open(index)) {
                    palette.selected_rgb
                } else {
                    palette.control_rgb
                },
            );
            let inner = Rect::from_size(
                rect.left + 3,
                rect.top + 3,
                (g.tile - 6).max(0),
                (g.tile - 6).max(0),
            );
            if let Some(image) = image {
                image.paint(dc, inner);
            } else {
                draw_label(
                    dc,
                    inner,
                    &file_name(path),
                    palette.font,
                    palette.muted,
                    true,
                );
            }
            if self.removable {
                let close = g.close(index);
                if close.width() > 6 {
                    fill_rounded(
                        dc,
                        close,
                        g.gap,
                        if self.hovered == Some(DraftHit::Remove(index)) {
                            palette.selected_rgb
                        } else {
                            palette.chrome_rgb
                        },
                    );
                    let middle = Point {
                        x: (close.left + close.right) / 2,
                        y: (close.top + close.bottom) / 2,
                    };
                    let radius = (close.width() / 4).max(2);
                    for direction in [-1, 1] {
                        stroke_line(
                            dc,
                            Point {
                                x: middle.x - radius,
                                y: middle.y - direction * radius,
                            },
                            Point {
                                x: middle.x + radius + 1,
                                y: middle.y + direction * (radius + 1),
                            },
                            palette.foreground,
                        );
                    }
                }
            }
        }
        if g.max > 0 {
            let bar = (area.width() * area.width() / g.width).max(g.gap);
            let left = (area.width() - bar) * g.offset / g.max;
            fill_rounded(
                dc,
                Rect::from_size(left, area.bottom - 3, bar, 2),
                2,
                palette.thumb_rgb,
            );
        }
    }
}

struct Strip {
    tile: i32,
    gap: i32,
    width: i32,
    max: i32,
    offset: i32,
}

impl Strip {
    fn rect(&self, index: usize) -> Rect {
        Rect::from_size(
            index as i32 * (self.tile + self.gap) - self.offset,
            0,
            self.tile,
            self.tile,
        )
    }

    fn close(&self, index: usize) -> Rect {
        let tile = self.rect(index);
        let margin = (self.gap / 2).max(1);
        let size = (3 * self.gap).min((self.tile - 2 * margin).max(0));
        Rect::from_size(tile.right - margin - size, tile.top + margin, size, size)
    }
}

fn dpi(window: Handle) -> i32 {
    (unsafe { GetDpiForWindow(window) } as i32).max(96)
}

fn notify(control: Handle, id: usize, index: usize) {
    let parent = unsafe { GetParent(control) };
    send(parent, WM_COMMAND, id | ((index + 1) << 16), control);
}

pub(super) extern "system" fn draft_proc(
    window: Handle,
    msg: u32,
    wp: usize,
    lp: isize,
    _: usize,
    data: usize,
) -> isize {
    let draft = unsafe { &*(data as *const RefCell<Draft>) };
    match msg {
        WM_PAINT | WM_PRINTCLIENT => {
            if let Some(palette) = PAINT.get() {
                let paint = |dc, area| draft.borrow().paint(dc, area, palette);
                if msg == WM_PAINT {
                    paint_client(window, paint);
                } else {
                    paint(wp as Handle, bounds(window));
                }
            }
            return 0;
        }
        WM_ERASEBKGND => return 1,
        WM_LBUTTONDOWN => {
            let mut draft = draft.borrow_mut();
            draft.pressed = draft.hit(window, Point::packed(lp));
            return 0;
        }
        WM_LBUTTONUP => {
            let hit = {
                let mut draft = draft.borrow_mut();
                draft
                    .pressed
                    .take()
                    .filter(|&pressed| draft.hit(window, Point::packed(lp)) == Some(pressed))
            };
            match hit {
                Some(DraftHit::Open(index)) => notify(window, panel::IMAGE_PREVIEW, index),
                Some(DraftHit::Remove(index)) => notify(window, panel::REMOVE_IMAGE, index),
                None => {}
            }
            return 0;
        }
        WM_MOUSEMOVE | WM_MOUSELEAVE => {
            let mut draft = draft.borrow_mut();
            let hovered = if msg == WM_MOUSEMOVE {
                watch_mouse(window);
                draft.hit(window, Point::packed(lp))
            } else {
                None
            };
            if std::mem::replace(&mut draft.hovered, hovered) != hovered {
                repaint(window);
            }
            return 0;
        }
        WM_SETCURSOR => {
            if cursor_position().is_some_and(|point| {
                draft
                    .borrow()
                    .hit(window, map_point(0, window, point))
                    .is_some()
            }) {
                cursor(32649);
                return 1;
            }
        }
        WM_MOUSEWHEEL | 0x020e => {
            // WM_MOUSEHWHEEL
            let mut draft = draft.borrow_mut();
            let g = draft.geometry(bounds(window), dpi(window));
            let delta = (wp >> 16) as i16 as i32;
            let direction = if msg == WM_MOUSEWHEEL { -1 } else { 1 };
            draft.offset = (g.offset + direction * delta * (g.tile + g.gap) / 120).clamp(0, g.max);
            repaint(window);
            return 0;
        }
        _ => {}
    }
    unsafe { DefSubclassProc(window, msg, wp, lp) }
}
