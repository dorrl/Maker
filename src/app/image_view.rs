use super::*;
use image::GenericImageView;
use resvg::{tiny_skia, usvg};
use std::sync::LazyLock;

mod edit;
pub(super) mod pdf;
pub(super) mod picker;
pub(super) mod project;
mod snap;
mod svg_edit;
pub(super) mod text_insert;
mod tools;

pub(super) use edit::valid_raster_size;
pub(super) use edit::{Raster, blank_file, is_draft, read_draft, writable_format};
pub(super) use picker::{key as picker_key, refresh as refresh_picker};

const CLASS: &str = "MakerImageView";
pub(super) const SURFACE: usize = 407;
pub(super) const READY: u32 = 0x8052;
const SVG_MAX_RENDER_SIDE: f64 = 2048.0;
const RASTER_OVERVIEW_SIDE: u32 = 1024;
const TILE_MARGIN: i32 = 96;
const SVG_SOURCE_LIMIT: usize = 8 * 1024 * 1024;
const OBJECT_PICK_RADIUS: u32 = 5;
const MK_SHIFT: usize = 0x0004;

#[derive(Clone, Copy, Default)]
pub(super) struct PointerInput {
    shift: bool,
    alt: bool,
    pan: bool,
}

impl PointerInput {
    fn from_mouse(flags: usize, pan: bool) -> Self {
        Self {
            shift: flags & MK_SHIFT != 0,
            alt: unsafe { GetKeyState(0x12) < 0 },
            pan,
        }
    }
}

pub(super) fn is_svg(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"))
}

pub(super) fn is_pdf(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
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

pub(super) fn export_raster(source: &Path, target: &Path) -> io::Result<()> {
    project::open(source)?.save(target)
}

struct Pixels {
    width: i32,
    height: i32,
    size: (f64, f64),
    bgra: Vec<u8>,
    transparent: bool,
    svg_tree: Option<Arc<usvg::Tree>>,
    raster: Option<Raster>,
    source: Option<Arc<RasterSource>>,
    tile: Option<TileRegion>,
}

struct RasterSource {
    data: tab_cache::Mapped,
    size: (i32, i32),
}

#[derive(Clone, Copy)]
struct TileRegion {
    area: Rect,
    size: (i32, i32),
}

impl TileRegion {
    fn around(view: Rect, target: Rect, size: (i32, i32), margin: i32) -> Option<Self> {
        let visible = intersection(view, target)?;
        let x = |x, end| screen_to_tile(x - target.left, target.width(), size.0, end);
        let y = |y, end| screen_to_tile(y - target.top, target.height(), size.1, end);
        Some(Self {
            area: Rect {
                left: x((visible.left - margin).max(target.left), false),
                right: x((visible.right + margin).min(target.right), true),
                top: y((visible.top - margin).max(target.top), false),
                bottom: y((visible.bottom + margin).min(target.bottom), true),
            },
            size,
        })
    }

    fn display(self, full: Rect) -> Rect {
        let x = |x| {
            full.left + ((i64::from(x) * i64::from(full.width())) / i64::from(self.size.0)) as i32
        };
        let y = |y| {
            full.top + ((i64::from(y) * i64::from(full.height())) / i64::from(self.size.1)) as i32
        };
        Rect {
            left: x(self.area.left),
            right: x(self.area.right),
            top: y(self.area.top),
            bottom: y(self.area.bottom),
        }
    }
}

fn screen_to_tile(pixel: i32, display: i32, source: i32, round_up: bool) -> i32 {
    let value = i64::from(pixel) * i64::from(source);
    let rounded = value + if round_up { i64::from(display - 1) } else { 0 };
    (rounded / i64::from(display)) as i32
}

fn intersection(left: Rect, right: Rect) -> Option<Rect> {
    let area = Rect {
        left: left.left.max(right.left),
        top: left.top.max(right.top),
        right: left.right.min(right.right),
        bottom: left.bottom.min(right.bottom),
    };
    (area.width() > 0 && area.height() > 0).then_some(area)
}

struct Tile {
    bitmap: AlphaBitmap,
    region: TileRegion,
    resolution: (i32, i32),
}

impl Tile {
    fn covers(&self, view: Rect, target: Rect) -> bool {
        let display = self.region.display(target);
        intersection(view, target)
            .is_some_and(|visible| intersection(visible, display) == Some(visible))
    }
}

struct Preview {
    bitmap: AlphaBitmap,
    size: (f64, f64),
    transparent: bool,
    svg_tree: Option<Arc<usvg::Tree>>,
    render_side: u32,
    thumbnail: bool,
    source: Option<Arc<RasterSource>>,
    tile: Option<Tile>,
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
    pub pdf: Option<pdf::Document>,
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
        source: None,
        tile: None,
    }
}

fn decode_raster(path: PathBuf, edit: bool) -> io::Result<Pixels> {
    if edit {
        let raster = project::open(&path)?;
        let mut pixels = raster_overview(&raster.pixels, raster.layers.as_ref())?;
        pixels.raster = Some(raster);
        return Ok(pixels);
    }
    let image = edit::load_raster(&path)?;
    let size = image.dimensions();
    if size.0.max(size.1) > RASTER_OVERVIEW_SIDE
        && let Ok(data) = tab_cache::Mapped::store(image.as_raw())
    {
        let mut pixels = raster_overview(&image, None)?;
        pixels.source = Some(Arc::new(RasterSource {
            data,
            size: (size.0 as i32, size.1 as i32),
        }));
        Ok(pixels)
    } else {
        Ok(raster_pixels(size, image.into_raw()))
    }
}

fn raster_overview(
    image: &image::RgbaImage,
    layers: Option<&project::Layers>,
) -> io::Result<Pixels> {
    let size = image.dimensions();
    let side = size.0.max(size.1);
    let bound = |n: u32| (n * RASTER_OVERVIEW_SIDE / side).max(1);
    let mut overview = if side <= RASTER_OVERVIEW_SIDE {
        image.clone()
    } else {
        filtered_thumbnail(image, bound(size.0), bound(size.1))
    };
    if let Some(layers) = layers {
        let transform = tiny_skia::Transform::from_scale(
            overview.width() as f32 / size.0 as f32,
            overview.height() as f32 / size.1 as f32,
        );
        layers.composite(&mut overview, transform)?;
    }
    let mut pixels = raster_pixels(overview.dimensions(), overview.into_raw());
    pixels.size = (f64::from(size.0), f64::from(size.1));
    Ok(pixels)
}

fn filtered_thumbnail(
    image: &impl GenericImageView<Pixel = image::Rgba<u8>>,
    width: u32,
    height: u32,
) -> image::RgbaImage {
    if image.dimensions() == (width, height) {
        return image::RgbaImage::from_fn(width, height, |x, y| image.get_pixel(x, y));
    }
    struct Premultiplied<'a, T>(&'a T);
    impl<T: GenericImageView<Pixel = image::Rgba<u8>>> GenericImageView for Premultiplied<'_, T> {
        type Pixel = image::Rgba<u16>;

        fn dimensions(&self) -> (u32, u32) {
            self.0.dimensions()
        }

        fn get_pixel(&self, x: u32, y: u32) -> Self::Pixel {
            let [r, g, b, a] = self.0.get_pixel(x, y).0.map(u16::from);
            image::Rgba([r * a, g * a, b * a, a * 255])
        }
    }
    let reduced = image::imageops::thumbnail(&Premultiplied(image), width, height);
    image::RgbaImage::from_fn(width, height, |x, y| {
        let [r, g, b, a] = reduced.get_pixel(x, y).0.map(u32::from);
        if a < 128 {
            return image::Rgba([0; 4]);
        }
        let channel = |value: u32| ((value * 255 + a / 2) / a).min(255) as u8;
        image::Rgba([channel(r), channel(g), channel(b), ((a + 127) / 255) as u8])
    })
}

fn raster_tile(bytes: &[u8], region: TileRegion, display: Rect) -> Pixels {
    raster_tile_with_layers(bytes, region, display, None).expect("plain raster tile")
}

fn raster_tile_with_layers(
    bytes: &[u8],
    region: TileRegion,
    display: Rect,
    layers: Option<&project::Layers>,
) -> io::Result<Pixels> {
    let crop = region.area;
    let width = display.width().clamp(1, crop.width()) as u32;
    let height = display.height().clamp(1, crop.height()) as u32;
    let source = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(
        region.size.0 as u32,
        region.size.1 as u32,
        bytes,
    )
    .expect("raster dimensions");
    let view = source.view(
        crop.left as u32,
        crop.top as u32,
        crop.width() as u32,
        crop.height() as u32,
    );
    let mut image = filtered_thumbnail(&*view, width, height);
    if let Some(layers) = layers {
        let sx = width as f32 / crop.width() as f32;
        let sy = height as f32 / crop.height() as f32;
        let transform = tiny_skia::Transform::from_row(
            sx,
            0.0,
            0.0,
            sy,
            -crop.left as f32 * sx,
            -crop.top as f32 * sy,
        );
        layers.composite(&mut image, transform)?;
    }
    let mut pixels = raster_pixels((width, height), image.into_raw());
    pixels.tile = Some(region);
    Ok(pixels)
}

fn svg_fonts() -> &'static Arc<usvg::fontdb::Database> {
    static FONTS: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
        let mut fonts = usvg::fontdb::Database::new();
        fonts.load_system_fonts();
        Arc::new(fonts)
    });
    &FONTS
}

pub(super) fn parse_svg(source: &str) -> io::Result<Arc<usvg::Tree>> {
    if source.len() > SVG_SOURCE_LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "SVG source exceeds 8 MiB",
        ));
    }
    let options = usvg::Options {
        fontdb: Arc::clone(svg_fonts()),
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
    svg_pixels(tree, (pixel_width, pixel_height), None)
}

fn svg_pixels(
    tree: Arc<usvg::Tree>,
    (pixel_width, pixel_height): (u32, u32),
    tile: Option<TileRegion>,
) -> io::Result<Pixels> {
    let (width, height) = svg_size(&tree);
    let crop = tile.map_or(
        Rect::from_size(0, 0, pixel_width as i32, pixel_height as i32),
        |tile| tile.area,
    );
    let mut pixmap = tiny_skia::Pixmap::new(crop.width() as u32, crop.height() as u32)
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
    let transform =
        tiny_skia::Transform::from_row(sx, 0.0, 0.0, sy, -crop.left as f32, -crop.top as f32);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    let mut bgra = pixmap.take();
    let mut transparent = false;
    for pixel in bgra.chunks_exact_mut(4) {
        transparent |= pixel[3] != 255;
        pixel.swap(0, 2);
    }
    Ok(Pixels {
        width: crop.width(),
        height: crop.height(),
        size: (width, height),
        bgra,
        transparent,
        svg_tree: Some(tree),
        raster: None,
        source: None,
        tile,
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
    pub(super) fn reload_external_svg(&mut self) {
        self.preview = None;
        self.pending = None;
        self.failed = false;
    }

    pub fn pdf(parent: Handle, bytes: Vec<u8>, dirty: bool, page: i32) -> io::Result<Self> {
        let mut document = pdf::Document::open(bytes, dirty, page)?;
        let pixels = document.render()?;
        let mut view = Self::new(parent, false)?;
        view.pdf = Some(document);
        view.tools = tools::Controls::for_pdf();
        view.set_preview(pixels)?;
        Ok(view)
    }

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
            export_raster(source, target)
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
            pdf: None,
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

    fn update_preview(&mut self, editor: Handle, area: Rect, dpi: i32) {
        if self.pending.is_some() || self.failed || area.width() == 0 || area.height() == 0 {
            return;
        }
        if self.update_tile(area, dpi) || !self.svg {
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

    fn update_tile(&mut self, area: Rect, dpi: i32) -> bool {
        let Some(preview) = self.preview.as_ref().filter(|preview| !preview.thumbnail) else {
            return false;
        };
        let target = self.image_rect(area, preview.size, dpi);
        let display_side = target.width().max(target.height());
        let vector = self.svg || self.pdf.is_some();
        let basis = if vector {
            if self.pdf.is_some() && display_side <= preview.render_side as i32 {
                return false;
            }
            if self.svg
                && (preview.svg_tree.is_none() || display_side <= SVG_MAX_RENDER_SIDE as i32)
            {
                return false;
            }
            (target.width(), target.height())
        } else {
            if display_side <= preview.render_side as i32 {
                return false;
            }
            let size = (preview.size.0 as i32, preview.size.1 as i32);
            if size.0.max(size.1) <= preview.render_side as i32 {
                return false;
            }
            size
        };
        if preview.tile.as_ref().is_some_and(|tile| {
            if !tile.covers(area, target) {
                return false;
            }
            let display = tile.region.display(target);
            let needed = |side: i32, source| if vector { side } else { side.min(source) };
            tile.resolution.0 * 9 / 8 >= needed(display.width(), tile.region.area.width())
                && tile.resolution.1 * 9 / 8 >= needed(display.height(), tile.region.area.height())
        }) {
            return true;
        }
        let Some(region) = TileRegion::around(area, target, basis, TILE_MARGIN) else {
            return false;
        };
        let display = region.display(target);
        let result = if let Some(pdf) = &self.pdf {
            pdf.tile_job(region)
                .and_then(|render| self.queue_render(render))
        } else if let Some(tree) = preview.svg_tree.clone() {
            self.queue_render(move || {
                svg_pixels(tree, (basis.0 as u32, basis.1 as u32), Some(region))
            })
        } else if let Some(source) = preview.source.clone() {
            debug_assert_eq!(source.size, basis);
            self.queue_render(move || Ok(raster_tile(source.data.bytes(), region, display)))
        } else if let Some(raster) = &self.raster {
            raster_tile_with_layers(
                raster.pixels.as_raw(),
                region,
                display,
                raster.layers.as_ref(),
            )
            .and_then(|pixels| self.set_preview(pixels))
        } else {
            return false;
        };
        self.failed = result.is_err();
        true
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
                    self.raster = Some(raster);
                    self.tools.invalidate_layer_selection();
                }
                self.failed = self.set_preview(pixels).is_err();
            }
            _ => self.failed = true,
        }
        repaint(self.surface);
    }

    fn set_preview(&mut self, pixels: Pixels) -> io::Result<()> {
        let bitmap = AlphaBitmap::new(pixels.width, pixels.height, &pixels.bgra)?;
        if let Some(region) = pixels.tile {
            if let Some(preview) = self.preview.as_mut() {
                preview.tile = Some(Tile {
                    bitmap,
                    region,
                    resolution: (pixels.width, pixels.height),
                });
            }
            return Ok(());
        }
        self.preview = Some(Preview {
            bitmap,
            size: pixels.size,
            transparent: pixels.transparent,
            svg_tree: pixels.svg_tree,
            render_side: pixels.width.max(pixels.height) as u32,
            thumbnail: false,
            source: pixels.source,
            tile: None,
        });
        self.tools.invalidate_objects();
        Ok(())
    }

    fn refresh_raster(&mut self) -> io::Result<()> {
        let Some(raster) = &self.raster else {
            return Ok(());
        };
        self.set_preview(raster_overview(&raster.pixels, raster.layers.as_ref())?)?;
        let dpi = PAINT.get().map_or(96, |paint| paint.dpi);
        self.update_tile(self.canvas(bounds(self.surface), dpi), dpi);
        repaint(self.surface);
        Ok(())
    }

    fn prepare_raster(&mut self, path: Option<&Path>) {
        if self.svg || self.pdf.is_some() || self.pending.is_some() || self.failed {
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

    fn layout(
        &mut self,
        editor: Handle,
        path: Option<&Path>,
        area: Option<Rect>,
        dpi: i32,
        resizing: bool,
    ) {
        let area = area.filter(|rect| rect.width() > 0 && rect.height() > 0);
        if let Some(rect) = area {
            place(
                self.surface,
                rect.left,
                rect.top,
                rect.width(),
                rect.height(),
            );
            if !resizing {
                if !self.svg {
                    self.prepare_raster(path);
                }
                self.update_preview(editor, self.canvas(rect, dpi), dpi);
                repaint(self.surface);
            }
        } else {
            if let Some(preview) = &mut self.preview {
                preview.tile = None;
            }
            if let Some(preview) = self
                .preview
                .as_mut()
                .filter(|preview| !preview.thumbnail && self.pdf.is_none())
            {
                if let Ok(bitmap) = preview.bitmap.thumbnail() {
                    preview.bitmap = bitmap;
                    preview.thumbnail = true;
                    preview.render_side = (preview.render_side / 2).max(1);
                    preview.svg_tree = None;
                    preview.source = None;
                    preview.tile = None;
                } else {
                    self.preview = None;
                }
            }
            self.failed = false;
            self.drag = None;
            self.tools.gesture = None;
            self.tools.clear_guides();
            self.tools.clear_curve_hover();
            self.tools.clear_text_hover();
            self.tools.clear_element_hover();
            self.tools.dismiss_shape_menu();
            self.tools.selection_drag = None;
            self.tools.cancel_selection_resize();
            if self
                .raster
                .as_ref()
                .is_some_and(|raster| !raster.dirty() && !raster.has_history())
            {
                self.raster = None;
                self.tools.invalidate_layer_selection();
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
        if let Some(pdf) = &self.pdf {
            return i18n::message(
                "pdf.page.status",
                &[
                    (pdf.page() + 1).to_string(),
                    pdf.pages().to_string(),
                    format!("{:.0}", scale * 100.0),
                ],
            );
        }
        format!("{width:.0} × {height:.0}   ·   {:.0}%", scale * 100.0)
    }

    fn paint(&self, dc: Handle, area: Rect, palette: Paint) {
        let canvas = self.canvas(area, palette.dpi);
        self.paint_canvas(dc, canvas, palette);
        self.paint_tools(dc, area, palette);
        self.paint_shape_menu(dc, area, palette);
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
        with_clip(dc, area, || {
            if let Some(tile) = preview
                .tile
                .as_ref()
                .filter(|tile| tile.covers(area, target))
            {
                tile.bitmap.draw_smooth(dc, tile.region.display(target));
            } else {
                preview.bitmap.draw_smooth(dc, target);
            }
        });
        self.paint_raster_resize(dc, area, target, preview.size, palette);
        self.paint_insertion(dc, area, target, preview.size, palette);
        self.paint_text_insertion(dc, area, target, preview.size);
        self.paint_gesture(dc, area, target, preview.size);
        self.paint_selection(dc, area, target, preview.size);
        self.paint_svg_selection(dc, area, target, preview.size, palette);
        self.paint_pdf_selection(dc, area, target, preview.size);
        self.paint_curve_points(dc, area, target, preview.size, palette);
        self.paint_alignment(dc, area, target, preview.size, palette);
        self.paint_selection_handles(dc, area, target, preview.size, palette);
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

impl App {
    pub(super) fn reload_external_image(&mut self, index: usize, path: &Path) -> io::Result<()> {
        let old = self.documents[index].image.as_ref().unwrap();
        let mut view = if let Some(pdf) = &old.pdf {
            View::pdf(self.window, fs::read(path)?, false, pdf.page())?
        } else {
            View::raster(self.window)?
        };
        view.zoom = old.zoom;
        view.offset = old.offset;
        view.tools.editing = old.tools.editing;
        self.documents[index].image = Some(view);
        Ok(())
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
                    view.update_preview(editor, view.canvas(bounds(window), dpi), dpi);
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
        WM_SETCURSOR if lp as u16 == 1 => {
            let resize_cursor = cursor_position().and_then(|point| {
                with_app(|app| {
                    let dpi = app.dpi;
                    let (_, view) = app.image_for(window)?;
                    view.selection_resize_cursor(map_point(0, window, point), dpi)
                })
                .flatten()
            });
            if let Some(id) = resize_cursor {
                cursor(id);
                return 1;
            }
            return unsafe { DefWindowProcW(window, message, wp, lp) };
        }
        WM_SETFOCUS => {
            with_app(|app| app.focus_image(window));
        }
        WM_KILLFOCUS => {
            with_app(|app| {
                if let Some((_, view)) = app.image_for(window)
                    && view.tools.dismiss_shape_menu()
                {
                    repaint(window);
                }
            });
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_MBUTTONDOWN => {
            let input = PointerInput::from_mouse(wp, message == WM_MBUTTONDOWN);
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
                    view.update_preview(editor, view.canvas(bounds(window), dpi), dpi);
                    repaint(window);
                    app.update_image_status();
                    return false;
                }
                match app.image_down(window, point, input) {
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
            let input = PointerInput::from_mouse(wp, false);
            with_app(|app| app.image_move(window, Point::packed(lp), input));
        }
        WM_MOUSEMOVE => {
            watch_mouse(window);
            let input = PointerInput::from_mouse(wp, false);
            with_app(|app| app.image_hover(window, Some(Point::packed(lp)), input));
        }
        WM_MOUSELEAVE => {
            with_app(|app| app.image_hover(window, None, PointerInput::default()));
        }
        WM_RBUTTONDOWN if with_app(|app| app.cancel_image_edit(window)).unwrap_or(false) => {
            return 0;
        }
        WM_LBUTTONUP | WM_MBUTTONUP => {
            let input = PointerInput::from_mouse(wp, false);
            with_app(|app| {
                app.image_move(window, Point::packed(lp), input);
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
            view.tools.cancel_selection_resize();
            view.tools.clear_guides();
        }),
        WM_MOUSEWHEEL => view_event(true, |view, point, wheel, dpi| {
            let delta = (wheel >> 16) as i16;
            let point = map_point(0, view.surface, point);
            if view.canvas(bounds(view.surface), dpi).has(point)
                && view.tools.gesture.is_none()
                && view.tools.selection_drag.is_none()
                && !view.tools.resizing_selection()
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
            if is_shown(window) && !self.layout_resizing {
                if !view.svg {
                    view.prepare_raster(doc.path.as_deref());
                }
                view.update_preview(doc.editor, view.canvas(bounds(window), dpi), dpi);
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
                view.layout(
                    doc.editor,
                    doc.path.as_deref(),
                    area,
                    self.dpi,
                    self.layout_resizing,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_tiles_read_and_draw_the_visible_source_region() -> io::Result<()> {
        let full = Rect::from_size(-180, -100, 800, 400);
        let view = Rect::from_size(0, 0, 200, 100);
        let raster = image::RgbaImage::from_fn(400, 200, |x, y| {
            image::Rgba([(x % 256) as u8, y as u8, 0, 255])
        });
        let region = TileRegion::around(view, full, (400, 200), 20).unwrap();
        assert!(region.area == Rect::from_size(80, 40, 120, 70));
        let pixels = raster_tile(raster.as_raw(), region, region.display(full));
        assert_eq!((pixels.width, pixels.height), (120, 70));
        assert_eq!(&pixels.bgra[..4], &[0, 40, 80, 255]);

        let tree = parse_svg(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="400">
                <rect x="180" y="100" width="25" height="30" fill="red"/>
            </svg>"#,
        )?;
        let region = TileRegion::around(view, full, (800, 400), 20).unwrap();
        let pixels = svg_pixels(tree, (800, 400), Some(region))?;
        assert_eq!((pixels.width, pixels.height), (240, 140));
        let offset = ((21 * pixels.width + 21) * 4) as usize;
        assert_eq!(&pixels.bgra[offset..offset + 4], &[0, 0, 255, 255]);
        assert_eq!(&pixels.bgra[..4], &[0, 0, 0, 0]);
        Ok(())
    }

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
#[test]
fn raster_detail_downsampling_averages_coverage_and_preserves_alpha() {
    let pixels = [255, 0, 0, 255, 0, 0, 255, 0, 0, 0, 255, 0, 255, 0, 0, 255];
    let region = TileRegion {
        area: Rect::from_size(0, 0, 2, 2),
        size: (2, 2),
    };
    let preview = raster_tile(&pixels, region, Rect::from_size(0, 0, 1, 1));
    assert_eq!(preview.bgra, [0, 0, 128, 128]);
}
