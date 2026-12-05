use super::{
    Pixels,
    edit::{Position, Region},
    i18n, raster_pixels,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::Rgba;
use pdfium_render::prelude::*;
use resvg::tiny_skia;
use std::collections::VecDeque;
use std::{io, path::Path, sync::LazyLock};

const DRAFT: &str = "\0Maker PDF\n";
const HISTORY_BYTES: usize = 48 * 1024 * 1024;
const RENDER_SIDE: f32 = 1800.0;

pub(super) fn engine() -> io::Result<&'static Pdfium> {
    static ENGINE: LazyLock<Result<Pdfium, String>> = LazyLock::new(|| {
        let exe = std::env::current_exe().map_err(|error| error.to_string())?;
        let beside_exe = exe.with_file_name("pdfium.dll");
        let bundled =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor/pdfium/win-x64/pdfium.dll");
        let library = if !beside_exe.exists() && cfg!(target_arch = "x86_64") {
            bundled
        } else {
            beside_exe
        };
        Pdfium::bind_to_library(library)
            .map(Pdfium::new)
            .map_err(|error| error.to_string())
    });
    ENGINE
        .as_ref()
        .map_err(|error| io::Error::other(format!("{} ({error})", i18n::text("pdf.runtime"))))
}

struct Frame {
    pixels: Pixels,
    objects: Vec<Object>,
    device_to_page: tiny_skia::Transform,
}

#[derive(Clone, Copy)]
struct Object {
    id: usize,
    bounds: Region,
    text: bool,
    color: Option<Rgba<u8>>,
}

struct Snapshot {
    bytes: Vec<u8>,
    revision: u64,
    page: i32,
}

pub(in crate::app) struct Document {
    document: PdfDocument<'static>,
    page: i32,
    revision: u64,
    next_revision: u64,
    saved: Option<u64>,
    objects: Vec<Object>,
    device_to_page: tiny_skia::Transform,
    undo: VecDeque<Snapshot>,
    redo: Vec<Snapshot>,
}

impl Document {
    pub fn open(bytes: Vec<u8>, dirty: bool, page: i32) -> io::Result<Self> {
        let document = engine()?
            .load_pdf_from_byte_vec(bytes, None)
            .map_err(io::Error::other)?;
        if document.pages().is_empty() {
            return Err(io::Error::other(i18n::text("pdf.empty")));
        }
        Ok(Self {
            page: page.clamp(0, document.pages().len() - 1),
            document,
            revision: 0,
            next_revision: 1,
            saved: (!dirty).then_some(0),
            objects: Vec::new(),
            device_to_page: tiny_skia::Transform::identity(),
            undo: VecDeque::new(),
            redo: Vec::new(),
        })
    }

    pub fn page(&self) -> i32 {
        self.page
    }
    pub fn pages(&self) -> i32 {
        self.document.pages().len()
    }
    pub fn dirty(&self) -> bool {
        self.saved != Some(self.revision)
    }
    pub fn saved(&mut self) {
        self.saved = Some(self.revision);
    }

    pub fn bytes(&self) -> io::Result<Vec<u8>> {
        self.document.save_to_bytes().map_err(io::Error::other)
    }

    pub fn draft(&self) -> io::Result<String> {
        Ok(format!("{DRAFT}{}", STANDARD.encode(self.bytes()?)))
    }

    pub(super) fn render(&mut self) -> io::Result<Pixels> {
        let Frame {
            pixels,
            objects,
            device_to_page,
        } = render(&self.document, self.page)?;
        self.objects = objects;
        self.device_to_page = device_to_page;
        Ok(pixels)
    }

    pub(super) fn navigate(&mut self, step: i32) -> io::Result<Option<Pixels>> {
        let next = self.page.saturating_add(step).clamp(0, self.pages() - 1);
        if next == self.page {
            return Ok(None);
        }
        let Frame {
            pixels,
            objects,
            device_to_page,
        } = render(&self.document, next)?;
        self.page = next;
        self.objects = objects;
        self.device_to_page = device_to_page;
        Ok(Some(pixels))
    }

    pub(super) fn bounds(&self, id: usize) -> Option<Region> {
        self.objects
            .iter()
            .find(|object| object.id == id)
            .map(|object| object.bounds)
    }

    pub(super) fn regions(&self) -> Vec<Region> {
        self.objects.iter().map(|object| object.bounds).collect()
    }

    pub fn hit(&self, point: Position) -> Option<usize> {
        self.objects
            .iter()
            .rev()
            .find(|object| object.bounds.contains(point))
            .map(|object| object.id)
    }

    pub fn hit_near(&self, (x, y): Position, (sx, sy): Position) -> Option<usize> {
        self.hit((x, y)).or_else(|| {
            let limit = f64::from(super::OBJECT_PICK_RADIUS);
            self.objects
                .iter()
                .rev()
                .filter_map(|object| {
                    let bounds = object.bounds;
                    let dx = (x - x.clamp(bounds.low.0, bounds.high.0)) * sx;
                    let dy = (y - y.clamp(bounds.low.1, bounds.high.1)) * sy;
                    let distance = dx * dx + dy * dy;
                    (distance <= limit * limit).then_some((object.id, distance))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(id, _)| id)
        })
    }

    pub fn is_text(&self, id: usize) -> bool {
        self.objects
            .iter()
            .any(|object| object.id == id && object.text)
    }

    pub(super) fn selected(&self, area: Region) -> Vec<usize> {
        self.objects
            .iter()
            .filter(|object| area.encloses(object.bounds))
            .map(|object| object.id)
            .collect()
    }

    pub fn text(&self, id: usize) -> io::Result<String> {
        let page = self
            .document
            .pages()
            .get(self.page)
            .map_err(io::Error::other)?;
        let object = page.objects().get(id).map_err(io::Error::other)?;
        Ok(object
            .as_text_object()
            .ok_or_else(|| io::Error::other(i18n::text("pdf.select_text")))?
            .text())
    }

    pub fn color(&self, id: usize) -> Option<Rgba<u8>> {
        self.objects.iter().find(|object| object.id == id)?.color
    }

    pub(super) fn replace_text(&mut self, id: usize, value: &str) -> io::Result<Option<Pixels>> {
        let value = value.replace(['\r', '\n'], " ");
        if value.is_empty() {
            return self.delete(&[id]);
        }
        if self.text(id)? == value {
            return Ok(None);
        }
        self.edit(|page| {
            let mut object = page.objects().get(id).map_err(io::Error::other)?;
            if let Some(text) = object.as_text_object_mut() {
                if text.set_text(&value).is_err() || text.text() != value {
                    return Err(io::Error::other(i18n::text("pdf.text.font")));
                }
            }
            Ok(())
        })
        .map(Some)
    }

    pub(super) fn transform(
        &mut self,
        ids: &[usize],
        change: tiny_skia::Transform,
    ) -> io::Result<Option<Pixels>> {
        if ids.is_empty() {
            return Ok(None);
        }
        let map = self.device_to_page;
        let transform = map
            .pre_concat(change)
            .pre_concat(map.invert().unwrap_or_default());
        self.edit(|page| {
            for &id in ids {
                page.objects()
                    .get(id)
                    .and_then(|mut object| {
                        object.transform(
                            transform.sx,
                            transform.ky,
                            transform.kx,
                            transform.sy,
                            transform.tx,
                            transform.ty,
                        )
                    })
                    .map_err(io::Error::other)?;
            }
            Ok(())
        })
        .map(Some)
    }

    pub(super) fn recolor(&mut self, id: usize, color: Rgba<u8>) -> io::Result<Pixels> {
        let [r, g, b, a] = color.0;
        self.edit(|page| {
            let mut object = page.objects().get(id).map_err(io::Error::other)?;
            let color = PdfColor::new(r, g, b, a);
            object.set_fill_color(color).map_err(io::Error::other)?;
            if object.object_type() == PdfPageObjectType::Path
                || object
                    .as_text_object()
                    .is_some_and(|text| text_uses_stroke(text.render_mode()))
            {
                object.set_stroke_color(color).map_err(io::Error::other)?;
            }
            Ok(())
        })
    }

    pub(super) fn delete(&mut self, ids: &[usize]) -> io::Result<Option<Pixels>> {
        if ids.is_empty() {
            return Ok(None);
        }
        let mut ids = ids.to_vec();
        ids.sort_unstable_by(|a, b| b.cmp(a));
        self.edit(|page| {
            for &id in &ids {
                page.objects_mut()
                    .remove_object_at_index(id)
                    .map_err(io::Error::other)?;
            }
            Ok(())
        })
        .map(Some)
    }

    fn edit(
        &mut self,
        apply: impl FnOnce(&mut PdfPage<'static>) -> io::Result<()>,
    ) -> io::Result<Pixels> {
        let before = self.snapshot()?;
        // Edit a copy so a rejected font, failed redraw or incomplete mutation leaves the open PDF intact.
        let document = engine()?
            .load_pdf_from_byte_vec(before.bytes.clone(), None)
            .map_err(io::Error::other)?;
        {
            let mut page = document.pages().get(self.page).map_err(io::Error::other)?;
            page.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
            apply(&mut page)?;
            page.regenerate_content().map_err(io::Error::other)?;
        }
        let Frame {
            pixels,
            objects,
            device_to_page,
        } = render(&document, self.page)?;
        self.document = document;
        self.objects = objects;
        self.device_to_page = device_to_page;
        self.revision = self.next_revision;
        self.next_revision = self.next_revision.wrapping_add(1);
        self.redo.clear();
        self.record(before);
        Ok(pixels)
    }

    fn snapshot(&self) -> io::Result<Snapshot> {
        Ok(Snapshot {
            bytes: self.bytes()?,
            revision: self.revision,
            page: self.page,
        })
    }

    fn record(&mut self, snapshot: Snapshot) {
        self.undo.push_back(snapshot);
        while self.undo.len() > 1
            && (self.undo.len() > 32
                || self
                    .undo
                    .iter()
                    .map(|frame| frame.bytes.len())
                    .sum::<usize>()
                    > HISTORY_BYTES)
        {
            self.undo.pop_front();
        }
    }

    pub(super) fn history(&mut self, redo: bool) -> io::Result<Option<Pixels>> {
        let next = if redo {
            self.redo.last()
        } else {
            self.undo.back()
        };
        let Some(next) = next else {
            return Ok(None);
        };
        let current = self.snapshot()?;
        let document = engine()?
            .load_pdf_from_byte_vec(next.bytes.clone(), None)
            .map_err(io::Error::other)?;
        let Frame {
            pixels,
            objects,
            device_to_page,
        } = render(&document, next.page)?;
        self.page = next.page;
        self.revision = next.revision;
        self.document = document;
        self.objects = objects;
        self.device_to_page = device_to_page;
        if redo {
            self.redo.pop();
            self.record(current);
        } else {
            self.undo.pop_back();
            self.redo.push(current);
        }
        Ok(Some(pixels))
    }
}

pub(in crate::app) fn draft_bytes(draft: &str) -> Option<io::Result<Vec<u8>>> {
    draft
        .strip_prefix(DRAFT)
        .map(|encoded| STANDARD.decode(encoded).map_err(io::Error::other))
}

fn render(document: &PdfDocument<'_>, index: i32) -> io::Result<Frame> {
    let page = document.pages().get(index).map_err(io::Error::other)?;
    let (width, height) = (page.width().value, page.height().value);
    let scale = RENDER_SIDE / width.max(height);
    let (w, h) = (
        (width * scale).round().max(1.0) as i32,
        (height * scale).round().max(1.0) as i32,
    );
    let config = PdfRenderConfig::new().set_fixed_size(w, h);
    let bitmap = page.render_with_config(&config).map_err(io::Error::other)?;
    let coord = |x, y| {
        page.pixels_to_points(x, y, &config)
            .map_err(io::Error::other)
    };
    let ((x, y), (right, right_y), (bottom_x, bottom)) = (coord(0, 0)?, coord(w, 0)?, coord(0, h)?);
    let device_to_page = tiny_skia::Transform::from_row(
        (right.value - x.value) / w as f32,
        (right_y.value - y.value) / w as f32,
        (bottom_x.value - x.value) / h as f32,
        (bottom.value - y.value) / h as f32,
        x.value,
        y.value,
    );
    let page_to_device = device_to_page
        .invert()
        .ok_or_else(|| io::Error::other(i18n::text("pdf.empty")))?;
    let objects = page
        .objects()
        .as_range()
        .filter_map(|id| {
            let object = page.objects().get(id).ok()?;
            let bounds = object.bounds().ok()?.to_rect();
            let rect = tiny_skia::Rect::from_ltrb(
                bounds.left().value,
                bounds.bottom().value,
                bounds.right().value,
                bounds.top().value,
            )?;
            let rect = rect.transform(page_to_device)?;
            let bounds = Region::between(
                (rect.left() as f64, rect.top() as f64),
                (rect.right() as f64, rect.bottom() as f64),
            )?;
            let text = object.as_text_object().map(|text| text.render_mode());
            if matches!(
                text,
                Some(PdfPageTextRenderMode::Invisible | PdfPageTextRenderMode::InvisibleClipping)
            ) {
                return None;
            }
            let path = object.as_path_object();
            let stroke_only = matches!(
                text,
                Some(
                    PdfPageTextRenderMode::StrokedUnfilled
                        | PdfPageTextRenderMode::StrokedUnfilledClipping
                )
            ) || path.is_some_and(|path| {
                path.fill_mode()
                    .is_ok_and(|mode| mode == PdfPathFillMode::None)
            });
            let color = (text.is_some() || path.is_some())
                .then(|| {
                    if stroke_only {
                        object.stroke_color().ok()
                    } else {
                        object.fill_color().ok()
                    }
                })
                .flatten()
                .map(|color| Rgba([color.red(), color.green(), color.blue(), color.alpha()]));
            Some(Object {
                id,
                bounds,
                text: text.is_some(),
                color,
            })
        })
        .collect();
    let pixels = raster_pixels(
        (bitmap.width() as u32, bitmap.height() as u32),
        bitmap.as_rgba_bytes(),
    );
    Ok(Frame {
        pixels,
        objects,
        device_to_page,
    })
}

fn text_uses_stroke(mode: PdfPageTextRenderMode) -> bool {
    matches!(
        mode,
        PdfPageTextRenderMode::StrokedUnfilled
            | PdfPageTextRenderMode::StrokedUnfilledClipping
            | PdfPageTextRenderMode::FilledThenStroked
            | PdfPageTextRenderMode::FilledThenStrokedClipping
    )
}

#[cfg(test)]
pub(super) fn test_pdf() -> io::Result<Vec<u8>> {
    let mut source = engine()?.create_new_pdf().map_err(io::Error::other)?;
    let font = source.fonts_mut().helvetica();
    {
        let mut page = source
            .pages_mut()
            .create_page_at_end(PdfPagePaperSize::a4())
            .map_err(io::Error::other)?;
        page.objects_mut()
            .create_text_object(
                PdfPoints::new(80.0),
                PdfPoints::new(680.0),
                "Before",
                font,
                PdfPoints::new(26.0),
            )
            .map_err(io::Error::other)?;
    }
    source
        .pages_mut()
        .create_page_at_end(PdfPagePaperSize::a4())
        .map_err(io::Error::other)?;
    source.save_to_bytes().map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdf_page_objects_remain_editable_after_save() -> io::Result<()> {
        let mut pdf = Document::open(test_pdf()?, false, 0)?;
        pdf.render()?;
        let before = pdf.bounds(0).unwrap();
        assert_eq!(
            pdf.hit((
                (before.low.0 + before.high.0) / 2.0,
                (before.low.1 + before.high.1) / 2.0
            )),
            Some(0)
        );
        assert_eq!(pdf.text(0)?, "Before");
        pdf.transform(&[0], tiny_skia::Transform::from_translate(20.0, 30.0))?;
        let after = pdf.bounds(0).unwrap();
        assert!((after.low.0 - before.low.0 - 20.0).abs() < 0.01);
        assert!((after.low.1 - before.low.1 - 30.0).abs() < 0.01);
        pdf.replace_text(0, "After")?;
        pdf.recolor(0, Rgba([14, 30, 90, 255]))?;
        let mut reopened = Document::open(pdf.bytes()?, false, 0)?;
        reopened.render()?;
        assert_eq!(reopened.text(0)?, "After");
        assert_eq!(reopened.color(0), Some(Rgba([14, 30, 90, 255])));
        assert!(reopened.navigate(1)?.is_some());
        assert_eq!(reopened.page(), 1);
        pdf.delete(&[0])?;
        assert!(pdf.bounds(0).is_none());
        pdf.history(false)?;
        assert_eq!(pdf.text(0)?, "After");
        Ok(())
    }
}
