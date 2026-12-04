use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{ImageDecoder, ImageFormat, Pixel, Rgba, RgbaImage};
use std::{
    collections::{BTreeSet, VecDeque},
    io::{Cursor, Read, Seek, SeekFrom, Write},
};
use tiny_skia::{Paint as Ink, PathBuilder, Pixmap, Rect as InkRect, Stroke, Transform};

const HISTORY_BYTES: usize = 64 * 1024 * 1024;
const DRAFT_PREFIX: &str = "\0Maker image PNG\n";
const PROJECT_DRAFT_PREFIX: &str = "\0Maker image layers\n";
const DEFAULT_WIDTH: u32 = 1024;
const DEFAULT_HEIGHT: u32 = 768;
const RASTER_MAX_SIDE: u32 = 16_384;
const RASTER_MAX_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Tool {
    Pan,
    Select,
    Brush,
    Dots,
    Line,
    Curve,
    Rectangle,
    Ellipse,
    Fill,
    Eraser,
    Pick,
    Insert,
    Text,
}

#[derive(Clone, Copy)]
pub(super) struct Style {
    pub color: Rgba<u8>,
    pub width: u32,
    pub solid: bool,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            color: Rgba([43, 136, 237, 255]),
            width: 8,
            solid: false,
        }
    }
}

pub(super) type Position = (f64, f64);

pub(super) fn curve_segments(points: &[Position]) -> impl Iterator<Item = [Position; 3]> + '_ {
    points.windows(2).enumerate().map(|(index, pair)| {
        let (start, end) = (pair[0], pair[1]);
        let previous = points[index.saturating_sub(1)];
        let next = points.get(index + 2).copied().unwrap_or(end);
        // Convert the tangents of a Catmull–Rom spline into cubic Bézier handles.
        [
            (
                start.0 + (end.0 - previous.0) / 6.0,
                start.1 + (end.1 - previous.1) / 6.0,
            ),
            (
                end.0 - (next.0 - start.0) / 6.0,
                end.1 - (next.1 - start.1) / 6.0,
            ),
            end,
        ]
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Region {
    pub low: Position,
    pub high: Position,
}

impl Region {
    pub fn size(self) -> Position {
        (self.high.0 - self.low.0, self.high.1 - self.low.1)
    }

    pub fn encloses(self, other: Self) -> bool {
        self.low.0 <= other.low.0
            && self.low.1 <= other.low.1
            && self.high.0 >= other.high.0
            && self.high.1 >= other.high.1
    }

    pub fn transform_to(self, other: Self) -> Transform {
        let (from_w, from_h) = self.size();
        let (to_w, to_h) = other.size();
        let (sx, sy) = (to_w / from_w, to_h / from_h);
        Transform::from_row(
            sx as f32,
            0.0,
            0.0,
            sy as f32,
            (other.low.0 - sx * self.low.0) as f32,
            (other.low.1 - sy * self.low.1) as f32,
        )
    }

    pub fn between(a: Position, b: Position) -> Option<Self> {
        let low = (a.0.min(b.0), a.1.min(b.1));
        let high = (a.0.max(b.0), a.1.max(b.1));
        (low.0 < high.0 && low.1 < high.1).then_some(Self { low, high })
    }

    pub fn contains(self, point: Position) -> bool {
        (self.low.0..self.high.0).contains(&point.0) && (self.low.1..self.high.1).contains(&point.1)
    }

    pub fn moved(self, delta: Position, size: Position, integer: bool) -> (Self, Position) {
        let offset = |value: f64, low: f64, high: f64, limit: f64| {
            let value = if integer { value.round() } else { value };
            value.clamp(-low, (limit - high).max(-low))
        };
        let (dx, dy) = (
            offset(delta.0, self.low.0, self.high.0, size.0),
            offset(delta.1, self.low.1, self.high.1, size.1),
        );
        (
            Self {
                low: (self.low.0 + dx, self.low.1 + dy),
                high: (self.high.0 + dx, self.high.1 + dy),
            },
            (dx, dy),
        )
    }

    pub fn pixel_aligned(self) -> Self {
        Self {
            low: (self.low.0.floor(), self.low.1.floor()),
            high: (self.high.0.ceil(), self.high.1.ceil()),
        }
    }

    fn clipped(self, width: u32, height: u32) -> Rect {
        let region = self.pixel_aligned();
        Rect {
            left: (region.low.0 as i32).clamp(0, width as i32),
            top: (region.low.1 as i32).clamp(0, height as i32),
            right: (region.high.0 as i32).clamp(0, width as i32),
            bottom: (region.high.1 as i32).clamp(0, height as i32),
        }
    }
}

pub(super) struct Gesture {
    pub tool: Tool,
    pub style: Style,
    pub points: Vec<Position>,
}

impl Gesture {
    pub fn ends(&self) -> (Position, Position) {
        (self.points[0], *self.points.last().unwrap())
    }

    pub fn box_bounds(&self) -> (Position, Position) {
        let ((x1, y1), (x2, y2)) = self.ends();
        ((x1.min(x2), y1.min(y2)), (x1.max(x2), y1.max(y2)))
    }

    pub fn dots(&self) -> BTreeSet<(i32, i32)> {
        let step = f64::from(self.style.width);
        let cell = |(x, y): Position| ((x / step).floor() as i32, (y / step).floor() as i32);
        let mut dots = BTreeSet::from([cell(self.points[0])]);
        for segment in self.points.windows(2) {
            let ((x1, y1), (x2, y2)) = (segment[0], segment[1]);
            let count = (((x2 - x1).abs().max((y2 - y1).abs()) / step) * 2.0).ceil() as u32;
            for n in 1..=count {
                let t = f64::from(n) / f64::from(count);
                dots.insert(cell((x1 + (x2 - x1) * t, y1 + (y2 - y1) * t)));
            }
        }
        dots
    }

    pub fn draw(&self, pixels: &mut Pixmap, transform: Transform, preview: bool) {
        let mut ink = Ink {
            anti_alias: self.tool != Tool::Dots,
            ..Ink::default()
        };
        let [r, g, b, a] = self.style.color.0;
        let erase = self.tool == Tool::Eraser;
        if erase && preview {
            ink.set_color_rgba8(230, 230, 230, a.min(160));
        } else {
            ink.set_color_rgba8(r, g, b, a);
        }
        let width = self.style.width as f32;
        let stroke = Stroke {
            width,
            line_cap: tiny_skia::LineCap::Round,
            line_join: tiny_skia::LineJoin::Round,
            ..Stroke::default()
        };
        let ((x1, y1), (x2, y2)) = self.ends();
        let mut path = PathBuilder::new();
        let fill = match self.tool {
            Tool::Dots => {
                for (x, y) in self.dots() {
                    if let Some(rect) =
                        InkRect::from_xywh(x as f32 * width, y as f32 * width, width, width)
                    {
                        path.push_rect(rect);
                    }
                }
                true
            }
            Tool::Rectangle | Tool::Ellipse => {
                let ((left, top), (right, bottom)) = self.box_bounds();
                let Some(rect) =
                    InkRect::from_ltrb(left as f32, top as f32, right as f32, bottom as f32)
                else {
                    return;
                };
                if self.tool == Tool::Ellipse {
                    path.push_oval(rect);
                } else {
                    path.push_rect(rect);
                }
                self.style.solid
            }
            Tool::Brush | Tool::Eraser | Tool::Line
                if self.points.iter().all(|&point| point == (x1, y1)) =>
            {
                path.push_circle(x1 as f32, y1 as f32, width / 2.0);
                true
            }
            Tool::Brush | Tool::Eraser | Tool::Line => {
                path.move_to(x1 as f32, y1 as f32);
                if self.tool == Tool::Line {
                    path.line_to(x2 as f32, y2 as f32);
                } else {
                    for &(x, y) in &self.points[1..] {
                        path.line_to(x as f32, y as f32);
                    }
                }
                false
            }
            Tool::Curve => {
                path.move_to(x1 as f32, y1 as f32);
                for [(ax, ay), (bx, by), (x, y)] in curve_segments(&self.points) {
                    path.cubic_to(
                        ax as f32, ay as f32, bx as f32, by as f32, x as f32, y as f32,
                    );
                }
                false
            }
            _ => return,
        };
        if let Some(path) = path.finish() {
            if fill {
                pixels.fill_path(&path, &ink, tiny_skia::FillRule::Winding, transform, None);
            } else {
                pixels.stroke_path(&path, &ink, &stroke, transform, None);
            }
        }
    }
}

struct Patch {
    origin: Option<(u32, u32)>,
    data: RgbaImage,
    revision: u64,
    layers: Option<Option<Arc<str>>>,
}

struct CachedPixels {
    file: fs::File,
    size: (u32, u32),
    undo: Vec<(u32, u32)>,
    redo: Vec<(u32, u32)>,
}

fn read_cached_pixels(mut file: &fs::File, (width, height): (u32, u32)) -> io::Result<RgbaImage> {
    let mut pixels = RgbaImage::new(width, height);
    file.read_exact(pixels.as_mut())?;
    Ok(pixels)
}

pub(in crate::app) fn valid_raster_size(width: u32, height: u32) -> bool {
    (1..=RASTER_MAX_SIDE).contains(&width)
        && (1..=RASTER_MAX_SIDE).contains(&height)
        && u64::from(width) * u64::from(height) * 4 <= RASTER_MAX_BYTES
}

fn resize_pixels(pixels: &RgbaImage, width: u32, height: u32) -> RgbaImage {
    let (original_w, original_h) = pixels.dimensions();
    // Resize the axis that produces the smaller intermediate buffer first.
    let transpose =
        u64::from(original_w) * u64::from(height) > u64::from(original_h) * u64::from(width);
    let axes = |x, y| if transpose { (y, x) } else { (x, y) };
    let (input_w, input_h) = axes(original_w, original_h);
    let (output_w, output_h) = axes(width, height);
    let premultiplied = image::ImageBuffer::from_fn(input_w, input_h, |x, y| {
        let (x, y) = axes(x, y);
        let [r, g, b, a] = pixels.get_pixel(x, y).0.map(u16::from);
        Rgba([r * a, g * a, b * a, a * 255])
    });
    let resized = image::imageops::resize(
        &premultiplied,
        output_w,
        output_h,
        image::imageops::FilterType::Triangle,
    );
    RgbaImage::from_fn(width, height, |x, y| {
        let (x, y) = axes(x, y);
        let [r, g, b, a] = resized.get_pixel(x, y).0.map(u32::from);
        let alpha = ((a + 127) / 255) as u8;
        if alpha == 0 {
            return Rgba([0; 4]);
        }
        let unpremultiply = |value: u32| ((value * 255 + a / 2) / a).min(255) as u8;
        Rgba([unpremultiply(r), unpremultiply(g), unpremultiply(b), alpha])
    })
}

pub(in crate::app) struct Raster {
    pub(super) pixels: RgbaImage,
    pub(super) layers: Option<project::Layers>,
    pub(super) project: bool,
    undo: VecDeque<Patch>,
    redo: Vec<Patch>,
    revision: u64,
    saved: Option<u64>,
    next: u64,
    cache: Option<CachedPixels>,
}

impl Raster {
    pub fn new(pixels: RgbaImage, dirty: bool) -> Self {
        Self {
            pixels,
            layers: None,
            project: false,
            undo: VecDeque::new(),
            redo: Vec::new(),
            revision: 0,
            saved: (!dirty).then_some(0),
            next: 1,
            cache: None,
        }
    }

    pub fn dirty(&self) -> bool {
        self.saved != Some(self.revision)
    }
    pub fn saved(&mut self) {
        self.project |= self.dirty();
        self.saved = Some(self.revision);
    }
    pub fn copy_draft(&self) -> Self {
        let mut draft = Self::new(self.pixels.clone(), true);
        draft.layers = self.layer_source().map(project::Layers::restored);
        draft
    }
    pub(super) fn has_history(&self) -> bool {
        !self.undo.is_empty() || !self.redo.is_empty()
    }

    pub(super) fn suspend(&mut self) -> io::Result<()> {
        if let Some(layers) = &mut self.layers {
            layers.release_preview();
        }
        let patches = self.undo.iter().chain(&self.redo);
        let bytes = self.pixels.len() + patches.map(|patch| patch.data.len()).sum::<usize>();
        if self.cache.is_some() || bytes < tab_cache::MIN_BYTES {
            return Ok(());
        }
        let mut file = tab_cache::file()?;
        file.write_all(self.pixels.as_raw())?;
        for patch in self.undo.iter().chain(&self.redo) {
            file.write_all(patch.data.as_raw())?;
        }
        self.cache = Some(CachedPixels {
            file,
            size: self.pixels.dimensions(),
            undo: self
                .undo
                .iter()
                .map(|patch| patch.data.dimensions())
                .collect(),
            redo: self
                .redo
                .iter()
                .map(|patch| patch.data.dimensions())
                .collect(),
        });
        self.pixels = RgbaImage::new(0, 0);
        for patch in self.undo.iter_mut().chain(&mut self.redo) {
            patch.data = RgbaImage::new(0, 0);
        }
        Ok(())
    }

    pub(super) fn wake(&mut self) -> io::Result<()> {
        let Some(cache) = &self.cache else {
            return Ok(());
        };
        let mut file = &cache.file;
        file.seek(SeekFrom::Start(0))?;
        let pixels = read_cached_pixels(file, cache.size)?;
        let patches = cache
            .undo
            .iter()
            .chain(&cache.redo)
            .map(|&size| read_cached_pixels(file, size))
            .collect::<io::Result<Vec<_>>>()?;
        self.pixels = pixels;
        for (patch, pixels) in self.undo.iter_mut().chain(&mut self.redo).zip(patches) {
            patch.data = pixels;
        }
        self.cache = None;
        Ok(())
    }

    fn record(&mut self, patch: Patch) {
        self.redo.clear();
        self.undo.push_back(patch);
        self.revision = self.next;
        self.next = self.next.wrapping_add(1);
        while self.undo.len() > 1
            && (self.undo.len() > 40
                || self
                    .undo
                    .iter()
                    .map(|patch| {
                        patch.data.len()
                            + patch
                                .layers
                                .as_ref()
                                .and_then(Option::as_ref)
                                .map_or(0, |source| source.len())
                    })
                    .sum::<usize>()
                    > HISTORY_BYTES)
        {
            self.undo.pop_front();
        }
    }

    fn patch(&self, x: u32, y: u32, w: u32, h: u32) -> Patch {
        let data = image::imageops::crop_imm(&self.pixels, x, y, w, h).to_image();
        Patch {
            origin: Some((x, y)),
            data,
            revision: self.revision,
            layers: None,
        }
    }

    pub(super) fn history(&mut self, redo: bool) -> bool {
        let patch = if redo {
            self.redo.pop()
        } else {
            self.undo.pop_back()
        };
        let Some(mut patch) = patch else {
            return false;
        };
        if let Some((left, top)) = patch.origin {
            for (x, y, pixel) in patch.data.enumerate_pixels_mut() {
                std::mem::swap(self.pixels.get_pixel_mut(left + x, top + y), pixel);
            }
        } else if !patch.data.is_empty() {
            std::mem::swap(&mut self.pixels, &mut patch.data);
        }
        if let Some(layers) = &mut patch.layers {
            let current = self.layer_source();
            self.layers = layers.take().map(project::Layers::restored);
            *layers = current;
        }
        std::mem::swap(&mut self.revision, &mut patch.revision);
        if redo {
            self.undo.push_back(patch);
        } else {
            self.redo.push(patch);
        }
        true
    }

    fn clip(&self, selection: Option<Region>) -> Rect {
        let (w, h) = self.pixels.dimensions();
        selection.map_or(Rect::from_size(0, 0, w as i32, h as i32), |region| {
            region.clipped(w, h)
        })
    }

    pub(super) fn resize(&mut self, width: u32, height: u32) -> bool {
        if self.pixels.dimensions() == (width, height) || !valid_raster_size(width, height) {
            return false;
        }
        let old_layers = self.layer_source();
        if let Some(layers) = &self.layers {
            let Ok(resized) = layers.resized(self.pixels.dimensions(), (width, height)) else {
                return false;
            };
            self.layers = Some(resized);
        }
        let resized = resize_pixels(&self.pixels, width, height);
        let original = std::mem::replace(&mut self.pixels, resized);
        self.record(Patch {
            origin: None,
            data: original,
            revision: self.revision,
            layers: old_layers.map(Some),
        });
        true
    }

    pub(super) fn layer_source(&self) -> Option<Arc<str>> {
        self.layers
            .as_ref()
            .map(|layers| Arc::clone(&layers.source))
    }

    pub(super) fn replace_layers(&mut self, source: String) -> io::Result<bool> {
        if self
            .layers
            .as_ref()
            .is_some_and(|layers| layers.source.as_ref() == source)
        {
            return Ok(false);
        }
        let before = self.layer_source();
        self.layers = Some(project::Layers::new(source.into())?);
        self.record(Patch {
            origin: None,
            data: RgbaImage::new(0, 0),
            revision: self.revision,
            layers: Some(before),
        });
        Ok(true)
    }

    pub(super) fn composite(&self) -> io::Result<RgbaImage> {
        let mut image = self.pixels.clone();
        if let Some(layers) = &self.layers {
            layers.composite(&mut image, Transform::identity())?;
        }
        Ok(image)
    }

    pub(super) fn sample(&self, x: u32, y: u32) -> io::Result<Rgba<u8>> {
        let mut pixel = *self.pixels.get_pixel(x, y);
        if let Some(layers) = &self.layers {
            let mut image = RgbaImage::from_pixel(1, 1, pixel);
            layers.composite(
                &mut image,
                Transform::from_translate(-(x as f32), -(y as f32)),
            )?;
            pixel = *image.get_pixel(0, 0);
        }
        Ok(pixel)
    }

    pub(super) fn draw(&mut self, gesture: &Gesture, selection: Option<Region>) -> bool {
        let (mut left, mut top, mut right, mut bottom) = (
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        );
        let segments = (gesture.tool == Tool::Curve).then(|| curve_segments(&gesture.points));
        for (x, y) in gesture
            .points
            .iter()
            .copied()
            .chain(segments.into_iter().flatten().flatten())
        {
            left = left.min(x);
            top = top.min(y);
            right = right.max(x);
            bottom = bottom.max(y);
        }
        let pad = f64::from(gesture.style.width) + 2.0;
        let clip = self.clip(selection);
        let x = ((left - pad).floor() as i32).max(clip.left) as u32;
        let y = ((top - pad).floor() as i32).max(clip.top) as u32;
        let w = ((right + pad).ceil() as u32)
            .min(clip.right as u32)
            .saturating_sub(x);
        let h = ((bottom + pad).ceil() as u32)
            .min(clip.bottom as u32)
            .saturating_sub(y);
        let Some(mut ink) = Pixmap::new(w, h) else {
            return false;
        };
        gesture.draw(
            &mut ink,
            Transform::from_translate(-(x as f32), -(y as f32)),
            false,
        );
        if !ink.pixels().iter().any(|pixel| pixel.alpha() != 0) {
            return false;
        }
        let patch = self.patch(x, y, w, h);
        let mut changed = false;
        for (i, color) in ink
            .pixels()
            .iter()
            .enumerate()
            .filter(|(_, color)| color.alpha() != 0)
        {
            let pixel = self
                .pixels
                .get_pixel_mut(x + i as u32 % w, y + i as u32 / w);
            let before = *pixel;
            if gesture.tool == Tool::Eraser {
                pixel[3] =
                    ((u16::from(pixel[3]) * u16::from(255 - color.alpha()) + 127) / 255) as u8;
            } else {
                let color = color.demultiply();
                pixel.blend(&Rgba([
                    color.red(),
                    color.green(),
                    color.blue(),
                    color.alpha(),
                ]));
            }
            changed |= *pixel != before;
        }
        if changed {
            self.record(patch);
        }
        changed
    }

    pub(super) fn fill(
        &mut self,
        x: u32,
        y: u32,
        color: Rgba<u8>,
        selection: Option<Region>,
    ) -> bool {
        let clip = self.clip(selection);
        if !clip.has(Point {
            x: x as i32,
            y: y as i32,
        }) {
            return false;
        }
        let target = *self.pixels.get_pixel(x, y);
        let mut replacement = target;
        replacement.blend(&color);
        if target == replacement {
            return false;
        }
        let matches = |pixel: &Rgba<u8>| *pixel == target || pixel[3] == 0 && target[3] == 0;
        let (width, height) = self.pixels.dimensions();
        let mut stack = vec![(x, y)];
        let mut runs = Vec::new();
        let (mut xmin, mut ymin, mut xmax, mut ymax) = (x, y, x, y);
        // Pack one visited flag per pixel. The untouched pixels become the undo patch.
        let mut visited = vec![0_u8; (width as usize * height as usize).div_ceil(8)];
        let available = |x: u32, y: u32, flags: &[u8]| {
            let i = (y * width + x) as usize;
            clip.has(Point {
                x: x as i32,
                y: y as i32,
            }) && flags[i / 8] & (1 << (i % 8)) == 0
                && matches(self.pixels.get_pixel(x, y))
        };
        while let Some((x, y)) = stack.pop() {
            if !available(x, y, &visited) {
                continue;
            }
            let (mut left, mut right) = (x, x);
            while left > 0 && available(left - 1, y, &visited) {
                left -= 1;
            }
            while right + 1 < width && available(right + 1, y, &visited) {
                right += 1;
            }
            for px in left..=right {
                let i = (y * width + px) as usize;
                visited[i / 8] |= 1 << (i % 8);
            }
            runs.push((left, right, y));
            xmin = xmin.min(left);
            xmax = xmax.max(right);
            ymin = ymin.min(y);
            ymax = ymax.max(y);
            for ny in [y.checked_sub(1), (y + 1 < height).then_some(y + 1)]
                .into_iter()
                .flatten()
            {
                let mut inside = false;
                for px in left..=right {
                    let hit = available(px, ny, &visited);
                    if hit && !inside {
                        stack.push((px, ny));
                    }
                    inside = hit;
                }
            }
        }
        let patch = self.patch(xmin, ymin, xmax - xmin + 1, ymax - ymin + 1);
        for (left, right, y) in runs {
            for x in left..=right {
                self.pixels.put_pixel(x, y, replacement);
            }
        }
        self.record(patch);
        true
    }

    pub(super) fn insert(
        &mut self,
        x: u32,
        y: u32,
        asset: &RgbaImage,
        opacity: u8,
        selection: Option<Region>,
    ) -> bool {
        let clip = self.clip(selection);
        let left = x.max(clip.left as u32);
        let top = y.max(clip.top as u32);
        let w = (x + asset.width())
            .min(clip.right as u32)
            .saturating_sub(left);
        let h = (y + asset.height())
            .min(clip.bottom as u32)
            .saturating_sub(top);
        if w == 0 || h == 0 || opacity == 0 {
            return false;
        }
        let patch = self.patch(left, top, w, h);
        let mut changed = false;
        for dy in 0..h {
            for dx in 0..w {
                let mut foreground = *asset.get_pixel(left - x + dx, top - y + dy);
                foreground[3] = ((u16::from(foreground[3]) * u16::from(opacity) + 127) / 255) as u8;
                let pixel = self.pixels.get_pixel_mut(left + dx, top + dy);
                let before = *pixel;
                pixel.blend(&foreground);
                changed |= *pixel != before;
            }
        }
        if changed {
            self.record(patch);
        }
        changed
    }

    pub(super) fn edit_region(&mut self, region: Region, destination: Option<Region>) -> bool {
        self.transform_region(region, destination, false)
    }

    pub(super) fn resize_region(&mut self, region: Region, destination: Region) -> bool {
        self.transform_region(region, Some(destination), true)
    }

    pub(super) fn region_thumbnail(&self, region: Region) -> RgbaImage {
        let rect = self.clip(Some(region));
        let crop = image::imageops::crop_imm(
            &self.pixels,
            rect.left as u32,
            rect.top as u32,
            rect.width() as u32,
            rect.height() as u32,
        );
        let scale = (768.0 / f64::from(rect.width().max(rect.height()))).min(1.0);
        let side = |pixels| (f64::from(pixels) * scale).round().max(1.0) as u32;
        image::imageops::thumbnail(&*crop, side(rect.width()), side(rect.height()))
    }

    fn transform_region(
        &mut self,
        region: Region,
        destination: Option<Region>,
        resize: bool,
    ) -> bool {
        let from = self.clip(Some(region));
        if from.width() == 0 || from.height() == 0 {
            return false;
        }
        let destination = destination.map(Region::pixel_aligned);
        let to = destination.map(|region| self.clip(Some(region)));
        if resize
            && !destination.is_some_and(|destination| {
                let (width, height) = destination.size();
                valid_raster_size(width as u32, height as u32)
            })
        {
            return false;
        }
        if to == Some(from)
            || !(from.top..from.bottom).any(|y| {
                (from.left..from.right).any(|x| self.pixels.get_pixel(x as u32, y as u32)[3] != 0)
            })
        {
            return false;
        }
        let affected = to.map_or(from, |to| Rect {
            left: from.left.min(to.left),
            top: from.top.min(to.top),
            right: from.right.max(to.right),
            bottom: from.bottom.max(to.bottom),
        });
        let patch = self.patch(
            affected.left as u32,
            affected.top as u32,
            affected.width() as u32,
            affected.height() as u32,
        );
        let moved = destination.map(|destination| {
            let crop = image::imageops::crop_imm(
                &self.pixels,
                from.left as u32,
                from.top as u32,
                from.width() as u32,
                from.height() as u32,
            )
            .to_image();
            let (width, height) = destination.size();
            let size = (width as u32, height as u32);
            let pixels = if resize && crop.dimensions() != size {
                resize_pixels(&crop, size.0, size.1)
            } else {
                crop
            };
            (destination.low, pixels)
        });
        for y in from.top..from.bottom {
            for x in from.left..from.right {
                self.pixels.put_pixel(x as u32, y as u32, Rgba([0; 4]));
            }
        }
        if let Some(((left, top), pixels)) = moved {
            image::imageops::overlay(&mut self.pixels, &pixels, left as i64, top as i64);
        }
        self.record(patch);
        true
    }

    pub fn draft(&self) -> io::Result<String> {
        if self.layers.is_some() {
            let mut output = Cursor::new(Vec::new());
            if let Some(cache) = &self.cache {
                let mut file = &cache.file;
                file.rewind()?;
                let mut raster = Self::new(read_cached_pixels(file, cache.size)?, true);
                raster.layers = self.layer_source().map(project::Layers::restored);
                project::write_data(&mut output, &raster)?;
            } else {
                project::write_data(&mut output, self)?;
            }
            return Ok(format!(
                "{PROJECT_DRAFT_PREFIX}{}",
                STANDARD.encode(output.into_inner())
            ));
        }
        let bytes = if let Some(cache) = &self.cache {
            let mut file = &cache.file;
            file.seek(SeekFrom::Start(0))?;
            png(&read_cached_pixels(file, cache.size)?)?
        } else {
            png(&self.pixels)?
        };
        Ok(format!("{DRAFT_PREFIX}{}", STANDARD.encode(bytes)))
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        project::save(self, path)
    }
}

pub(in crate::app) fn is_draft(draft: &str) -> bool {
    draft.starts_with(DRAFT_PREFIX) || draft.starts_with(PROJECT_DRAFT_PREFIX)
}

pub(in crate::app) fn read_draft(draft: &str) -> io::Result<Raster> {
    if let Some(data) = draft.strip_prefix(PROJECT_DRAFT_PREFIX) {
        return project::read_data(
            Cursor::new(STANDARD.decode(data).map_err(io::Error::other)?),
            true,
        );
    }
    let data = draft
        .strip_prefix(DRAFT_PREFIX)
        .ok_or_else(|| io::Error::other("Invalid image draft"))?;
    let bytes = STANDARD.decode(data).map_err(io::Error::other)?;
    let reader = image::ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    Ok(Raster::new(read_raster(reader)?, true))
}

pub(in crate::app) fn writable_format(path: &Path) -> Option<ImageFormat> {
    path.extension()
        .and_then(ImageFormat::from_extension)
        .filter(|format| {
            matches!(
                format,
                ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Bmp | ImageFormat::WebP
            )
        })
}

pub(super) fn encode(
    writer: &mut (impl Write + std::io::Seek),
    pixels: &RgbaImage,
    format: ImageFormat,
) -> io::Result<()> {
    if format == ImageFormat::Jpeg {
        let rgb = image::RgbImage::from_fn(pixels.width(), pixels.height(), |x, y| {
            let [r, g, b, a] = pixels.get_pixel(x, y).0;
            let composite = |channel| {
                ((u32::from(channel) * u32::from(a) + 255 * u32::from(255 - a) + 127) / 255) as u8
            };
            image::Rgb([composite(r), composite(g), composite(b)])
        });
        return image::codecs::jpeg::JpegEncoder::new_with_quality(writer, 92)
            .encode_image(&rgb)
            .map_err(io::Error::other);
    }
    pixels.write_to(writer, format).map_err(io::Error::other)
}

pub(super) fn png(pixels: &RgbaImage) -> io::Result<Vec<u8>> {
    let mut bytes = Cursor::new(Vec::new());
    encode(&mut bytes, pixels, ImageFormat::Png)?;
    Ok(bytes.into_inner())
}

pub(in crate::app) fn blank_file(path: &Path) -> io::Result<Vec<u8>> {
    if is_svg(path) {
        return Ok(format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{DEFAULT_WIDTH}\" height=\"{DEFAULT_HEIGHT}\" viewBox=\"0 0 {DEFAULT_WIDTH} {DEFAULT_HEIGHT}\">\n</svg>\n").into_bytes());
    }
    let Some(format) = path
        .extension()
        .and_then(ImageFormat::from_extension)
        .filter(|_| is_raster(path))
    else {
        return Ok(Vec::new());
    };
    let (width, height) = if format == ImageFormat::Ico {
        (256, 256)
    } else {
        (DEFAULT_WIDTH, DEFAULT_HEIGHT)
    };
    let image = RgbaImage::new(width, height);
    let mut bytes = Cursor::new(Vec::new());
    encode(&mut bytes, &image, format)?;
    Ok(bytes.into_inner())
}

pub(super) fn read_raster<R: Read + std::io::BufRead + std::io::Seek>(
    mut reader: image::ImageReader<R>,
) -> io::Result<RgbaImage> {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(RASTER_MAX_SIDE);
    limits.max_image_height = Some(RASTER_MAX_SIDE);
    limits.max_alloc = Some(RASTER_MAX_BYTES);
    reader.limits(limits.clone());
    let mut decoder = reader.into_decoder().map_err(io::Error::other)?;
    let (width, height) = decoder.dimensions();
    limits
        .check_dimensions(width, height)
        .map_err(io::Error::other)?;
    limits
        .reserve((u64::from(width) * u64::from(height) * 4).max(decoder.total_bytes()))
        .map_err(io::Error::other)?;
    decoder.set_limits(limits).map_err(io::Error::other)?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut image = image::DynamicImage::from_decoder(decoder).map_err(io::Error::other)?;
    image.apply_orientation(orientation);
    Ok(image.into_rgba8())
}

pub(super) fn load_raster(path: &Path) -> io::Result<RgbaImage> {
    read_raster(image::ImageReader::open(path)?.with_guessed_format()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resizing_selected_pixels_preserves_canvas_alpha_and_undo() {
        let color = Rgba([29, 90, 160, 120]);
        let mut image = RgbaImage::new(12, 10);
        for y in 2..6 {
            for x in 3..7 {
                image.put_pixel(x, y, color);
            }
        }
        image.put_pixel(1, 7, Rgba([9, 8, 7, 255]));
        let mut raster = Raster::new(image.clone(), false);
        let from = Region::between((3.0, 2.0), (7.0, 6.0)).unwrap();
        let to = Region::between((3.0, 2.0), (11.0, 5.0)).unwrap();
        assert!(raster.resize_region(from, to));
        let resized = raster.pixels.clone();
        assert_eq!(resized.dimensions(), (12, 10));
        assert_eq!(resized.get_pixel(10, 4), &color);
        assert_eq!(resized.get_pixel(4, 5)[3], 0);
        assert_eq!(resized.get_pixel(1, 7), image.get_pixel(1, 7));
        assert!(raster.history(false));
        assert_eq!(raster.pixels, image);
        assert!(raster.history(true));
        assert_eq!(raster.pixels, resized);
    }

    #[test]
    fn selection_padding_can_cross_a_canvas_edge_without_shifting_the_content() {
        let color = Rgba([15, 25, 30, 255]);
        let mut pixels = RgbaImage::new(12, 6);
        for x in 3..6 {
            pixels.put_pixel(x, 3, color);
        }
        let mut raster = Raster::new(pixels.clone(), false);
        let from = Region::between((1.0, 1.0), (7.0, 5.0)).unwrap();
        let to = Region::between((-2.0, 1.0), (4.0, 5.0)).unwrap();
        assert!(raster.edit_region(from, Some(to)));
        assert_eq!(raster.pixels.get_pixel(0, 3), &color);
        assert_eq!(raster.pixels.get_pixel(2, 3), &color);
        assert_eq!(raster.pixels.get_pixel(3, 3)[3], 0);
        assert!(raster.history(false));
        assert_eq!(raster.pixels, pixels);
    }

    #[test]
    fn resizing_resamples_alpha_and_keeps_history_across_dimensions() -> io::Result<()> {
        let original = RgbaImage::from_fn(256, 128, |x, _| {
            if x % 2 == 0 {
                Rgba([255, 0, 0, 255])
            } else {
                Rgba([0, 0, 255, 0])
            }
        });
        let mut raster = Raster::new(original.clone(), false);
        assert!(!raster.resize(0, 1));
        assert!(raster.resize(1, 1));
        let resized = raster.pixels.clone();
        assert_eq!(&resized.get_pixel(0, 0).0[..3], &[255, 0, 0]);
        assert!((126..=129).contains(&resized.get_pixel(0, 0)[3]));
        assert_eq!(read_draft(&raster.draft()?)?.pixels, resized);
        assert!(raster.fill(0, 0, Rgba([4, 12, 25, 255]), None));
        raster.suspend()?;
        assert!(raster.pixels.is_empty());
        raster.wake()?;
        assert!(raster.history(false));
        assert_eq!(raster.pixels, resized);
        assert!(raster.history(false));
        assert_eq!(raster.pixels, original);
        assert!(!raster.dirty());
        assert!(raster.history(true));
        assert_eq!(raster.pixels, resized);
        assert!(raster.history(true));
        assert_eq!(raster.pixels.get_pixel(0, 0), &Rgba([4, 12, 25, 255]));
        Ok(())
    }

    #[test]
    fn cached_raster_preserves_transparency_and_history() -> io::Result<()> {
        let transparent = Rgba([14, 22, 30, 0]);
        let changed = Rgba([7, 20, 89, 129]);
        let mut raster = Raster::new(RgbaImage::from_pixel(256, 256, transparent), false);
        assert!(raster.fill(0, 0, changed, None));
        assert!(raster.history(false));
        raster.suspend()?;
        assert!(raster.pixels.is_empty());
        assert!(!raster.dirty());
        assert_eq!(
            read_draft(&raster.draft()?)?.pixels.get_pixel(0, 0),
            &transparent
        );
        raster.wake()?;
        assert!(raster.history(true));
        assert_eq!(raster.pixels.get_pixel(0, 0), &changed);
        assert!(raster.dirty());
        Ok(())
    }

    #[test]
    fn raster_tools_respect_alpha_and_preserve_undo_and_drafts() -> io::Result<()> {
        let mut canvas = Raster::new(RgbaImage::new(12, 12), false);
        let style = Style {
            color: Rgba([255, 0, 0, 128]),
            width: 1,
            solid: false,
        };
        assert!(canvas.draw(
            &Gesture {
                tool: Tool::Dots,
                style,
                points: vec![(4.5, 0.5), (4.5, 11.5)]
            },
            None
        ));
        assert_eq!(*canvas.pixels.get_pixel(4, 8), style.color);
        assert_eq!(canvas.pixels.get_pixel(5, 8)[3], 0);
        assert!(canvas.fill(1, 3, Rgba([0, 255, 0, 64]), None));
        assert_eq!(*canvas.pixels.get_pixel(3, 3), Rgba([0, 255, 0, 64]));
        assert_eq!(canvas.pixels.get_pixel(5, 8)[3], 0);
        assert!(canvas.insert(
            8,
            8,
            &RgbaImage::from_pixel(2, 2, Rgba([0, 0, 255, 128])),
            128,
            None
        ));
        assert_eq!(*canvas.pixels.get_pixel(8, 8), Rgba([0, 0, 255, 64]));
        assert!(canvas.history(false));
        assert_eq!(canvas.pixels.get_pixel(8, 8)[3], 0);
        assert!(canvas.history(true));
        assert_eq!(canvas.pixels.get_pixel(8, 8)[3], 64);
        let recovered = read_draft(&canvas.draft()?)?;
        assert_eq!(canvas.pixels, recovered.pixels);
        assert!(recovered.dirty());
        canvas.saved();
        assert!(!canvas.dirty());
        assert!(canvas.history(false));
        assert!(canvas.dirty());
        assert!(canvas.history(true));
        assert!(!canvas.dirty());
        Ok(())
    }

    #[test]
    fn blank_files_are_valid_transparent_and_opaque_canvases() -> io::Result<()> {
        for name in [
            "canvas.PNG",
            "canvas.jpg",
            "canvas.webp",
            "canvas.gif",
            "canvas.bmp",
            "canvas.ico",
        ] {
            let data = blank_file(Path::new(name))?;
            let reader = image::ImageReader::new(Cursor::new(data)).with_guessed_format()?;
            let pixels = read_raster(reader)?;
            let expected = if name.ends_with(".jpg") {
                [255; 4]
            } else {
                [0; 4]
            };
            assert_eq!(pixels.get_pixel(0, 0).0, expected, "{name}");
        }
        let data = blank_file(Path::new("canvas.SVG"))?;
        let (source, _) = text::decode(&data)?;
        assert_eq!(svg_size(parse_svg(&source)?.as_ref()), (1024.0, 768.0));
        Ok(())
    }

    #[test]
    fn selection_clips_fill_and_moves_overlapping_pixels_in_one_undo_step() {
        let mut canvas = Raster::new(RgbaImage::new(12, 10), false);
        let region = Region::between((2.0, 2.0), (5.0, 5.0)).unwrap();
        let red = Rgba([255, 0, 0, 128]);
        assert!(canvas.fill(3, 3, red, Some(region)));
        assert_eq!(canvas.pixels.get_pixel(1, 3)[3], 0);
        assert_eq!(*canvas.pixels.get_pixel(2, 2), red);
        assert_eq!(canvas.pixels.get_pixel(5, 4)[3], 0);
        let before = canvas.pixels.clone();
        let (to, delta) = region.moved((2.2, 0.0), (12.0, 10.0), true);
        assert_eq!(delta, (2.0, 0.0));
        assert!(canvas.edit_region(region, Some(to)));
        assert_eq!(canvas.pixels.get_pixel(3, 3)[3], 0);
        assert_eq!(*canvas.pixels.get_pixel(4, 3), red);
        assert_eq!(*canvas.pixels.get_pixel(6, 4), red);
        assert!(canvas.history(false));
        assert_eq!(canvas.pixels, before);
        assert!(canvas.history(true));
        assert!(canvas.edit_region(to, None));
        assert!(canvas.pixels.pixels().all(|pixel| pixel[3] == 0));
    }
}
