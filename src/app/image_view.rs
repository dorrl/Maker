use super::*;
use resvg::{tiny_skia, usvg};
use std::sync::LazyLock;

mod edit;
pub(super) mod picker;
mod svg_edit;
mod tools;

pub(super) use edit::{Raster, blank_file, is_draft, read_draft, writable_format};
pub(super) use picker::{key as picker_key, refresh as refresh_picker};

const CLASS: &str = "MakerImageView";
pub(super) const SURFACE: usize = 407;
pub(super) const READY: u32 = 0x8052;
const SVG_MAX_RENDER_SIDE: f64 = 2048.0;
const SVG_SOURCE_LIMIT: usize = 8 * 1024 * 1024;

pub(super) fn is_svg(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"))
}

pub(super) fn is_raster(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(image::ImageFormat::from_extension),
        Some(
            image::ImageFormat::Png
                | image::ImageFormat::Jpeg
                | image::ImageFormat::WebP
                | image::ImageFormat::Gif
                | image::ImageFormat::Bmp
                | image::ImageFormat::Ico
        )
    )
}

struct Pixels {
    width: i32,
    height: i32,
    size: (f64, f64),
    bgra: Vec<u8>,
    transparent: bool,
    svg_tree: Option<Arc<usvg::Tree>>,
    raster: Option<image::RgbaImage>,
}

struct Preview {
    bitmap: AlphaBitmap,
    size: (f64, f64),
    transparent: bool,
    svg_tree: Option<Arc<usvg::Tree>>,
    render_side: u32,
    thumbnail: bool,
}

pub(super) struct View {
    pub surface: Handle,
    pub svg: bool,
    preview: Option<Preview>,
    pending: Option<mpsc::Receiver<io::Result<Pixels>>>,
    failed: bool,
    zoom: f64,
    offset: (f64, f64),
    drag: Option<Point>,
    pub raster: Option<Raster>,
    tools: tools::Controls,
}

fn raster_pixels((width, height): (u32, u32), mut bgra: Vec<u8>) -> Pixels {
    let mut transparent = false;
    for pixel in bgra.chunks_exact_mut(4) {
        let alpha = u16::from(pixel[3]);
        if alpha != 255 {
            transparent = true;
            for channel in &mut pixel[..3] {
                *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
            }
        }
        pixel.swap(0, 2);
    }
    Pixels {
        width: width as i32,
        height: height as i32,
        size: (f64::from(width), f64::from(height)),
        bgra,
        transparent,
        svg_tree: None,
        raster: None,
    }
}

fn decode_raster(path: PathBuf, edit: bool) -> io::Result<Pixels> {
    let image = edit::load_raster(&path)?;
    let size = image.dimensions();
    if edit {
        let mut pixels = raster_pixels(size, image.as_raw().clone());
        pixels.raster = Some(image);
        Ok(pixels)
    } else {
        Ok(raster_pixels(size, image.into_raw()))
    }
}

fn parse_svg(source: &str) -> io::Result<Arc<usvg::Tree>> {
    if source.len() > SVG_SOURCE_LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "SVG source exceeds 8 MiB",
        ));
    }
    static FONTS: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
        let mut fonts = usvg::fontdb::Database::new();
        fonts.load_system_fonts();
        Arc::new(fonts)
    });
    let options = usvg::Options {
        fontdb: Arc::clone(&FONTS),
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    usvg::Tree::from_str(source, &options)
        .map(Arc::new)
        .map_err(io::Error::other)
}

fn svg_size(tree: &usvg::Tree) -> (f64, f64) {
    (
        f64::from(tree.size().width()),
        f64::from(tree.size().height()),
    )
}

fn render_svg(tree: Arc<usvg::Tree>, render_side: u32) -> io::Result<Pixels> {
    let (width, height) = svg_size(&tree);
    let scale = f64::from(render_side) / width.max(height);
    let pixel_width = (width * scale).round().max(1.0) as u32;
    let pixel_height = (height * scale).round().max(1.0) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(pixel_width, pixel_height)
        .ok_or_else(|| io::Error::other("Could not allocate SVG preview"))?;
    let (sx, sy) = (
        (f64::from(pixel_width) / width) as f32,
        (f64::from(pixel_height) / height) as f32,
    );
    if !sx.is_finite() || !sy.is_finite() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid SVG size",
        ));
    }
    let transform = tiny_skia::Transform::from_scale(sx, sy);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    let mut bgra = pixmap.take();
    let mut transparent = false;
    for pixel in bgra.chunks_exact_mut(4) {
        transparent |= pixel[3] != 255;
        pixel.swap(0, 2);
    }
    Ok(Pixels {
        width: pixel_width as i32,
        height: pixel_height as i32,
        size: (width, height),
        bgra,
        transparent,
        svg_tree: Some(tree),
        raster: None,
    })
}

#[derive(Clone, Copy)]
struct Viewport {
    area: Rect,
    dpi: i32,
    zoom: f64,
}

impl Viewport {
    fn scale(self, size: (f64, f64), svg: bool) -> f64 {
        let padding = f64::from(32 * self.dpi / 96);
        let width = (f64::from(self.area.width()) - padding).max(1.0);
        let height = (f64::from(self.area.height()) - padding).max(1.0);
        let fit = (width / size.0)
            .min(height / size.1)
            .min(if svg { 8.0 } else { 1.0 });
        let max = (16_384.0 / size.0.max(size.1)).min(if svg { 32.0 } else { 4.0 });
        self.zoom.clamp(fit, max.max(fit))
    }

    fn svg_render_side(self, size: (f64, f64)) -> u32 {
        (size.0.max(size.1) * self.scale(size, true))
            .round()
            .clamp(1.0, SVG_MAX_RENDER_SIDE) as u32
    }
}

impl View {
    pub fn raster(parent: Handle) -> io::Result<Self> {
        Self::new(parent, false)
    }

    pub fn svg(parent: Handle) -> io::Result<Self> {
        Self::new(parent, true)
    }

    pub fn for_svg_file(parent: Handle, path: &Path) -> io::Result<Option<Self>> {
        is_svg(path).then(|| Self::svg(parent)).transpose()
    }

    pub fn open_tools(&mut self) {
        self.tools.editing = true;
    }

    pub fn save_raster(&self, source: Option<&Path>, target: &Path) -> io::Result<()> {
        if let Some(raster) = &self.raster {
            raster.save(target)
        } else {
            let source = source.ok_or_else(|| io::Error::other(i18n::text("image.error")))?;
            Raster::new(edit::load_raster(source)?, false).save(target)
        }
    }

    fn new(parent: Handle, svg: bool) -> io::Result<Self> {
        static REGISTERED: LazyLock<io::Result<()>> =
            LazyLock::new(|| register_class(CLASS, surface_proc));
        REGISTERED
            .as_ref()
            .map_err(|error| io::Error::other(error.to_string()))?;
        let surface = child(parent, SURFACE, CLASS, "", WS_TABSTOP)?;
        Ok(Self {
            surface,
            svg,
            preview: None,
            pending: None,
            failed: false,
            zoom: 0.0,
            offset: (0.0, 0.0),
            drag: None,
            raster: None,
            tools: tools::Controls::default(),
        })
    }

    fn queue_render(
        &mut self,
        render: impl FnOnce() -> io::Result<Pixels> + Send + 'static,
    ) -> io::Result<()> {
        let surface = self.surface;
        let parent = unsafe { GetParent(surface) };
        let (sender, receiver) = mpsc::channel();
        thread::Builder::new()
            .name("image-preview".into())
            .spawn(move || {
                if sender.send(render()).is_ok() {
                    unsafe { PostMessageW(parent, READY, surface as usize, 0) };
                }
            })?;
        self.pending = Some(receiver);
        Ok(())
    }

    fn update_svg(&mut self, editor: Handle, area: Rect, dpi: i32) {
        if !self.svg
            || self.pending.is_some()
            || self.failed
            || area.width() == 0
            || area.height() == 0
        {
            return;
        }
        let viewport = self.viewport(area, dpi);
        let current = self
            .preview
            .as_ref()
            .and_then(|preview| Some((preview, preview.svg_tree.as_ref()?)));
        let result = if let Some((preview, tree)) = current {
            let wanted = viewport.svg_render_side(preview.size);
            let current = preview.render_side;
            // Keep the last frame through intermediate resize and zoom steps.
            if wanted <= current + current / 8 && wanted.saturating_mul(2) >= current {
                return;
            }
            let tree = Arc::clone(tree);
            self.queue_render(move || render_svg(tree, wanted))
        } else {
            if editor_size(editor) > SVG_SOURCE_LIMIT {
                self.failed = true;
                return;
            }
            let source = editor_text(editor);
            self.queue_render(move || {
                let tree = parse_svg(&source)?;
                let side = viewport.svg_render_side(svg_size(&tree));
                render_svg(tree, side)
            })
        };
        self.failed = result.is_err();
    }

    fn receive(&mut self) {
        let Some(receiver) = &self.pending else {
            return;
        };
        let result = receiver.try_recv();
        if matches!(result, Err(mpsc::TryRecvError::Empty)) {
            return;
        }
        self.pending = None;
        if !is_shown(self.surface) {
            return;
        }
        match result {
            Ok(Ok(mut pixels)) => {
                if let Some(raster) = pixels.raster.take() {
                    self.raster = Some(Raster::new(raster, false));
                }
                self.failed = self.set_preview(pixels).is_err();
            }
            _ => self.failed = true,
        }
        repaint(self.surface);
    }

    fn set_preview(&mut self, pixels: Pixels) -> io::Result<()> {
        let bitmap = AlphaBitmap::new(pixels.width, pixels.height, &pixels.bgra)?;
        self.preview = Some(Preview {
            bitmap,
            size: pixels.size,
            transparent: pixels.transparent,
            svg_tree: pixels.svg_tree,
            render_side: pixels.width.max(pixels.height) as u32,
            thumbnail: false,
        });
        Ok(())
    }

    fn refresh_raster(&mut self) -> io::Result<()> {
        let Some(raster) = &self.raster else {
            return Ok(());
        };
        self.set_preview(raster_pixels(
            raster.pixels.dimensions(),
            raster.pixels.as_raw().clone(),
        ))?;
        repaint(self.surface);
        Ok(())
    }

    fn prepare_raster(&mut self, path: Option<&Path>) {
        if self.svg || self.pending.is_some() || self.failed {
            return;
        }
        let rebuild = self
            .preview
            .as_ref()
            .is_none_or(|preview| preview.thumbnail);
        if self.raster.is_some() {
            if rebuild {
                self.failed = self.refresh_raster().is_err();
            }
        } else if (rebuild || self.tools.editing)
            && let Some(path) = path
        {
            let path = path.to_owned();
            let editing = self.tools.editing;
            self.failed = self
                .queue_render(move || decode_raster(path, editing))
                .is_err();
        }
    }

    fn layout(&mut self, editor: Handle, path: Option<&Path>, area: Option<Rect>, dpi: i32) {
        let area = area.filter(|rect| rect.width() > 0 && rect.height() > 0);
        if let Some(rect) = area {
            place(
                self.surface,
                rect.left,
                rect.top,
                rect.width(),
                rect.height(),
            );
            if self.svg {
                self.update_svg(editor, self.canvas(rect, dpi), dpi);
            } else {
                self.prepare_raster(path);
            }
            repaint(self.surface);
        } else {
            if let Some(preview) = self.preview.as_mut().filter(|preview| !preview.thumbnail) {
                if let Ok(bitmap) = preview.bitmap.thumbnail() {
                    preview.bitmap = bitmap;
                    preview.thumbnail = true;
                    preview.render_side = (preview.render_side / 2).max(1);
                    preview.svg_tree = None;
                } else {
                    self.preview = None;
                }
            }
            self.failed = false;
            self.drag = None;
            self.tools.gesture = None;
            self.tools.selection_drag = None;
            if self
                .raster
                .as_ref()
                .is_some_and(|raster| !raster.dirty() && !raster.has_history())
            {
                self.raster = None;
            }
        }
        show(self.surface, area.is_some());
    }

    fn viewport(&self, area: Rect, dpi: i32) -> Viewport {
        Viewport {
            area,
            dpi,
            zoom: self.zoom,
        }
    }

    #[cfg(test)]
    pub fn cached_side(&self) -> Option<u32> {
        self.preview
            .as_ref()
            .filter(|preview| !preview.thumbnail)
            .map(|preview| preview.render_side)
    }

    pub(super) fn suspend_raster(&mut self) -> io::Result<()> {
        self.raster.as_mut().map_or(Ok(()), Raster::suspend)
    }

    pub(super) fn wake_raster(&mut self) -> io::Result<()> {
        self.raster.as_mut().map_or(Ok(()), Raster::wake)
    }

    fn geometry(&self, area: Rect, size: (f64, f64), dpi: i32) -> (f64, (f64, f64)) {
        let scale = self.viewport(area, dpi).scale(size, self.svg);
        let x_limit = ((size.0 * scale - f64::from(area.width())) / 2.0).max(0.0);
        let y_limit = ((size.1 * scale - f64::from(area.height())) / 2.0).max(0.0);
        (
            scale,
            (
                self.offset.0.clamp(-x_limit, x_limit),
                self.offset.1.clamp(-y_limit, y_limit),
            ),
        )
    }

    fn zoom_at(&mut self, point: Point, steps: f64, dpi: i32) {
        let Some(preview) = &self.preview else {
            return;
        };
        let size = preview.size;
        let area = self.canvas(bounds(self.surface), dpi);
        let (previous, offset) = self.geometry(area, size, dpi);
        self.zoom = previous * 1.25_f64.powf(steps);
        let (scale, _) = self.geometry(area, size, dpi);
        self.zoom = scale;
        let ratio = scale / previous;
        let x = f64::from(point.x - area.left) - f64::from(area.width()) / 2.0;
        let y = f64::from(point.y - area.top) - f64::from(area.height()) / 2.0;
        self.offset = (x - (x - offset.0) * ratio, y - (y - offset.1) * ratio);
        self.offset = self.geometry(area, size, dpi).1;
    }

    fn pan(&mut self, point: Point, dpi: i32) {
        if let (Some(preview), Some(last)) = (&self.preview, self.drag) {
            self.drag = Some(point);
            let area = self.canvas(bounds(self.surface), dpi);
            let (_, (x, y)) = self.geometry(area, preview.size, dpi);
            self.offset = (
                x + f64::from(point.x - last.x),
                y + f64::from(point.y - last.y),
            );
            self.offset = self.geometry(area, preview.size, dpi).1;
        }
    }

    fn reset_zoom(&mut self) {
        self.offset = (0.0, 0.0);
        self.zoom = 0.0;
    }

    pub fn status(&self, dpi: i32) -> String {
        let Some(preview) = &self.preview else {
            return i18n::text("image.preview").to_owned();
        };
        let (width, height) = preview.size;
        let (scale, _) = self.geometry(self.canvas(bounds(self.surface), dpi), preview.size, dpi);
        format!("{width:.0} × {height:.0}   ·   {:.0}%", scale * 100.0)
    }

    fn paint(&self, dc: Handle, area: Rect, palette: Paint) {
        let canvas = self.canvas(area, palette.dpi);
        self.paint_canvas(dc, canvas, palette);
        self.paint_tools(dc, area, palette);
    }

    fn paint_canvas(&self, dc: Handle, area: Rect, palette: Paint) {
        let Some(preview) = &self.preview else {
            let key = if self.failed {
                "image.error"
            } else {
                "image.loading"
            };
            draw_label(dc, area, i18n::text(key), palette.font, palette.muted, true);
            return;
        };
        let target = self.image_rect(area, preview.size, palette.dpi);
        if preview.transparent {
            checkerboard(dc, area, target, palette);
        }
        preview.bitmap.draw(dc, target);
        self.paint_insertion(dc, area, target, preview.size, palette);
        self.paint_gesture(dc, area, target, preview.size);
        self.paint_selection(dc, area, target, preview.size);
    }

    fn image_rect(&self, area: Rect, size: edit::Position, dpi: i32) -> Rect {
        let (scale, (x, y)) = self.geometry(area, size, dpi);
        let width = (size.0 * scale).round().max(1.0) as i32;
        let height = (size.1 * scale).round().max(1.0) as i32;
        Rect::from_size(
            area.left + (area.width() - width) / 2 + x.round() as i32,
            area.top + (area.height() - height) / 2 + y.round() as i32,
            width,
            height,
        )
    }
}

impl Drop for View {
    fn drop(&mut self) {
        picker::close_for(self.surface);
        unsafe { DestroyWindow(self.surface) };
    }
}

fn checkerboard(dc: Handle, area: Rect, image: Rect, palette: Paint) {
    let tile = (10 * palette.dpi / 96).max(1);
    let visible = Rect {
        left: area.left.max(image.left),
        top: area.top.max(image.top),
        right: area.right.min(image.right),
        bottom: area.bottom.min(image.bottom),
    };
    let base = brush(motion::mix(palette.panel_rgb, 0x00808080, 0.58));
    let alternate = brush(motion::mix(palette.control_rgb, 0x00acacac, 0.58));
    fill(dc, visible, base);
    let first_row = (visible.top - image.top) / tile;
    let first_col = (visible.left - image.left) / tile;
    let rows = first_row..(visible.bottom - image.top + tile - 1) / tile;
    let cols = first_col..(visible.right - image.left + tile - 1) / tile;
    for row in rows {
        let y = image.top + row * tile;
        for col in cols
            .clone()
            .skip(((row + first_col) & 1) as usize)
            .step_by(2)
        {
            let x = image.left + col * tile;
            fill(
                dc,
                Rect {
                    left: visible.left.max(x),
                    top: visible.top.max(y),
                    right: visible.right.min(x + tile),
                    bottom: visible.bottom.min(y + tile),
                },
                alternate,
            );
        }
    }
    unsafe {
        DeleteObject(base);
        DeleteObject(alternate);
    }
}

extern "system" fn surface_proc(window: Handle, message: u32, wp: usize, lp: isize) -> isize {
    let view_event = |status_changed, event: fn(&mut View, Point, usize, i32)| {
        with_app(|app| {
            let dpi = app.dpi;
            if let Some((editor, view)) = app.image_for(window) {
                event(view, Point::packed(lp), wp, dpi);
                repaint(window);
                if status_changed {
                    view.update_svg(editor, view.canvas(bounds(window), dpi), dpi);
                    app.update_image_status();
                }
            }
        });
    };
    match message {
        WM_PAINT | WM_PRINTCLIENT => {
            let draw = |dc, area| {
                if let Some(palette) = PAINT.get() {
                    fill(dc, area, palette.background);
                    with_app(|app| {
                        if let Some((_, view)) = app.image_for(window) {
                            view.paint(dc, area, palette);
                        }
                    });
                }
            };
            if message == WM_PAINT {
                buffered_paint(window, draw);
            } else {
                draw(wp as Handle, bounds(window));
            }
        }
        WM_ERASEBKGND => return 1,
        WM_SETFOCUS => {
            with_app(|app| app.focus_image(window));
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_MBUTTONDOWN => {
            unsafe {
                SetFocus(window);
            }
            let point = Point::packed(lp);
            let capture = with_app(|app| {
                if message == WM_LBUTTONDBLCLK
                    && let Some((editor, view)) = app.image_for(window)
                    && !view.tools.editing
                    && view
                        .canvas(bounds(window), PAINT.get().map_or(96, |paint| paint.dpi))
                        .has(point)
                {
                    let dpi = PAINT.get().map_or(96, |paint| paint.dpi);
                    view.reset_zoom();
                    view.update_svg(editor, view.canvas(bounds(window), dpi), dpi);
                    repaint(window);
                    app.update_image_status();
                    return false;
                }
                match app.image_down(window, point, message == WM_MBUTTONDOWN) {
                    Ok(capture) => capture,
                    Err(error) => {
                        app.show_error(error);
                        false
                    }
                }
            })
            .unwrap_or(false);
            if capture {
                unsafe { SetCapture(window) };
            }
        }
        WM_MOUSEMOVE if wp & (1 | 0x10) != 0 => {
            with_app(|app| app.image_move(window, Point::packed(lp)));
        }
        WM_MOUSEMOVE => {
            watch_mouse(window);
            with_app(|app| app.image_hover(window, Some(Point::packed(lp))));
        }
        WM_MOUSELEAVE => {
            with_app(|app| app.image_hover(window, None));
        }
        WM_RBUTTONDOWN if with_app(|app| app.cancel_image_insert(window)).unwrap_or(false) => {
            return 0;
        }
        WM_LBUTTONUP | WM_MBUTTONUP => {
            with_app(|app| {
                app.image_move(window, Point::packed(lp));
                if let Err(error) = app.image_up(window) {
                    app.show_error(error);
                }
            });
            unsafe { ReleaseCapture() };
        }
        WM_CAPTURECHANGED => view_event(false, |view, _, _, _| {
            view.drag = None;
            view.tools.gesture = None;
            view.tools.selection_drag = None;
        }),
        WM_MOUSEWHEEL => view_event(true, |view, point, wheel, dpi| {
            let delta = (wheel >> 16) as i16;
            let point = map_point(0, view.surface, point);
            if view.canvas(bounds(view.surface), dpi).has(point)
                && view.tools.gesture.is_none()
                && view.tools.selection_drag.is_none()
            {
                view.zoom_at(point, f64::from(delta) / 120.0, dpi);
            }
        }),
        WM_KEYDOWN
            if matches!(wp, 0x30 | 0x60 | 0x6b | 0x6d | 0xbb | 0xbd)
                && unsafe { GetKeyState(0x11) >= 0 && GetKeyState(0x12) >= 0 } =>
        {
            view_event(true, |view, _, key, dpi| {
                let area = view.canvas(bounds(view.surface), dpi);
                let center = Point {
                    x: area.left + area.width() / 2,
                    y: area.top + area.height() / 2,
                };
                match key {
                    0x6b | 0xbb => view.zoom_at(center, 1.0, dpi),
                    0x6d | 0xbd => view.zoom_at(center, -1.0, dpi),
                    _ => view.reset_zoom(),
                }
            });
        }
        _ => return unsafe { DefWindowProcW(window, message, wp, lp) },
    }
    0
}

impl App {
    fn image_for(&mut self, window: Handle) -> Option<(Handle, &mut View)> {
        self.documents
            .iter_mut()
            .filter_map(|doc| Some((doc.editor, doc.image.as_mut()?)))
            .find(|(_, view)| view.surface == window)
    }

    fn focus_image(&mut self, window: Handle) {
        if let Some(index) = self.documents.iter().position(|doc| {
            doc.image
                .as_ref()
                .is_some_and(|view| view.surface == window)
        }) && self.active != Some(index)
        {
            self.activate(index, false);
        }
    }

    pub(super) fn complete_image(&mut self, window: Handle) {
        let dpi = self.dpi;
        if let Some(index) = self.image_index(window) {
            let doc = &mut self.documents[index];
            let view = doc.image.as_mut().unwrap();
            view.receive();
            if is_shown(window) {
                if view.svg {
                    view.update_svg(doc.editor, view.canvas(bounds(window), dpi), dpi);
                } else {
                    view.prepare_raster(doc.path.as_deref());
                }
            }
            self.update_image_status();
        }
    }

    pub(super) fn update_image_status(&self) {
        if let Some(view) = self
            .active
            .and_then(|index| self.documents[index].image.as_ref())
        {
            title(self.location, &view.status(self.dpi));
        }
    }

    pub(super) fn layout_images(&mut self) {
        for index in 0..self.documents.len() {
            if self.documents[index].image.is_none() {
                continue;
            }
            let group = self.documents[index].group;
            let area =
                (self.group_document(group) == Some(index)).then(|| self.pane_content(group));
            let doc = &mut self.documents[index];
            if let Some(view) = &mut doc.image {
                view.layout(doc.editor, doc.path.as_deref(), area, self.dpi);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn svg_preview_renders_view_box_with_transparency() -> io::Result<()> {
        let tree = parse_svg(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 4 2">
                <path d="M0 0h2v2H0z" fill="red" opacity=".5"/>
            </svg>"#,
        )?;
        let viewport = Viewport {
            area: Rect::from_size(0, 0, 832, 532),
            dpi: 96,
            zoom: 0.0,
        };
        let pixels = render_svg(Arc::clone(&tree), viewport.svg_render_side(svg_size(&tree)))?;
        assert_eq!(pixels.size, (4.0, 2.0));
        assert_eq!((pixels.width, pixels.height), (32, 16));
        let sample = |x: i32, y: i32| {
            let offset = ((y * pixels.width + x) * 4) as usize;
            &pixels.bgra[offset..offset + 4]
        };
        assert_eq!(sample(8, 8), [0, 0, 128, 128]);
        assert_eq!(sample(24, 8), [0, 0, 0, 0]);
        assert_eq!(viewport.svg_render_side((2048.0, 1280.0)), 800);
        let zoomed = Viewport {
            zoom: 0.8,
            ..viewport
        };
        assert_eq!(zoomed.svg_render_side((2048.0, 1280.0)), 1638);
        let zoomed = Viewport {
            zoom: 2.0,
            ..viewport
        };
        assert_eq!(zoomed.svg_render_side((2048.0, 1280.0)), 2048);
        assert!(parse_svg("<svg").is_err());
        Ok(())
    }
}
