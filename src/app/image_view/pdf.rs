use super::{
    Pixels, TileRegion,
    edit::{Position, Region},
    i18n, raster_pixels,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::Rgba;
use pdfium_render::prelude::*;
use resvg::tiny_skia;
use std::collections::{BTreeSet, VecDeque};
use std::{
    io::{self, Cursor},
    path::Path,
    sync::{Arc, LazyLock},
};

mod text_move;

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
    bytes: Arc<[u8]>,
    revision: u64,
    page: i32,
}

pub(in crate::app) struct Document {
    document: PdfDocument<'static>,
    source: Arc<[u8]>,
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
        let source = Arc::from(bytes);
        let document = load(Arc::clone(&source))?;
        if document.pages().is_empty() {
            return Err(io::Error::other(i18n::text("pdf.empty")));
        }
        Ok(Self {
            page: page.clamp(0, document.pages().len() - 1),
            document,
            source,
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
        Ok(self.source.to_vec())
    }

    pub fn draft(&self) -> io::Result<String> {
        Ok(format!("{DRAFT}{}", STANDARD.encode(&self.source)))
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

    pub(super) fn tile_job(
        &self,
        region: TileRegion,
    ) -> io::Result<impl FnOnce() -> io::Result<Pixels> + Send + 'static> {
        let bytes = Arc::clone(&self.source);
        let index = self.page;
        Ok(move || render_tile(bytes, index, region))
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
        self.edit(None, |page| {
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
        self.edit(Some((ids, transform)), |page| {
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
        self.edit(None, |page| {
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
        self.edit(None, |page| {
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
        transform: Option<(&[usize], tiny_skia::Transform)>,
        apply: impl FnOnce(&mut PdfPage<'static>) -> io::Result<()>,
    ) -> io::Result<Pixels> {
        let before = self.snapshot();
        let working = load(Arc::clone(&before.bytes))?;
        let mut page = working.pages().get(self.page).map_err(io::Error::other)?;
        page.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
        let localized = transform.and_then(|(ids, matrix)| {
            let objects = page.objects();
            let (text_ids, origins): (Vec<_>, Vec<_>) = objects
                .as_range()
                .filter_map(|id| {
                    let object = objects.get(id).ok()?;
                    let text = object.as_text_object()?;
                    let origin = text
                        .matrix()
                        .ok()
                        .map(|matrix| tiny_skia::Point::from_xy(matrix.e(), matrix.f()));
                    Some((id, origin))
                })
                .unzip();
            let selected = ids
                .iter()
                .map(|id| text_ids.binary_search(id).ok())
                .collect::<Option<BTreeSet<_>>>()?;
            text_move::write(&before.bytes, self.page, &selected, &origins, matrix)
        });
        apply(&mut page)?;
        // Rendering the edited object graph before serialization still uses the original fonts.
        let (expected, _) = render_bitmap(&page)?;
        let expected_text = page_text(&page)?;
        let candidate =
            localized.and_then(|bytes| verified(bytes, self.page, &expected, &expected_text).ok());
        let (
            source,
            document,
            Frame {
                pixels,
                objects,
                device_to_page,
            },
        ) = match candidate {
            Some(candidate) => candidate,
            None => {
                page.regenerate_content().map_err(io::Error::other)?;
                drop(page);
                let bytes = working.save_to_bytes().map_err(io::Error::other)?;
                verified(bytes, self.page, &expected, &expected_text)?
            }
        };
        self.document = document;
        self.source = source;
        self.objects = objects;
        self.device_to_page = device_to_page;
        self.revision = self.next_revision;
        self.next_revision = self.next_revision.wrapping_add(1);
        self.redo.clear();
        self.record(before);
        Ok(pixels)
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            bytes: Arc::clone(&self.source),
            revision: self.revision,
            page: self.page,
        }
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
        let current = self.snapshot();
        let source = Arc::clone(&next.bytes);
        let document = load(Arc::clone(&source))?;
        let Frame {
            pixels,
            objects,
            device_to_page,
        } = render(&document, next.page)?;
        self.page = next.page;
        self.revision = next.revision;
        self.document = document;
        self.source = source;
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

fn load(bytes: Arc<[u8]>) -> io::Result<PdfDocument<'static>> {
    engine()?
        .load_pdf_from_reader(Cursor::new(bytes), None)
        .map_err(io::Error::other)
}

fn verified(
    bytes: Vec<u8>,
    index: i32,
    expected: &Pixels,
    expected_text: &str,
) -> io::Result<(Arc<[u8]>, PdfDocument<'static>, Frame)> {
    let bytes: Arc<[u8]> = Arc::from(bytes);
    let document = load(Arc::clone(&bytes))?;
    let page = document.pages().get(index).map_err(io::Error::other)?;
    let frame = render_page(&page)?;
    if !same_appearance(expected, &frame.pixels) || page_text(&page)? != expected_text {
        return Err(io::Error::other(i18n::text("pdf.edit.preserve")));
    }
    drop(page);
    Ok((bytes, document, frame))
}

fn page_text(page: &PdfPage<'_>) -> io::Result<String> {
    Ok(page
        .text()
        .map_err(io::Error::other)?
        .all()
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect())
}

fn same_appearance(expected: &Pixels, actual: &Pixels) -> bool {
    if (expected.width, expected.height) != (actual.width, actual.height) {
        return false;
    }
    const BLOCK: usize = 24;
    let width = expected.width as usize;
    let mut changed = vec![0u8; width.div_ceil(BLOCK)];
    for (y, (a, b)) in expected
        .bgra
        .chunks_exact(width * 4)
        .zip(actual.bgra.chunks_exact(width * 4))
        .enumerate()
    {
        if y % BLOCK == 0 {
            changed.fill(0);
        }
        for (x, (a, b)) in a.chunks_exact(4).zip(b.chunks_exact(4)).enumerate() {
            // Allow small antialiasing differences at glyph edges, even within otherwise white pages.
            if a.iter().zip(b).any(|(&a, &b)| a.abs_diff(b) > 36) {
                changed[x / BLOCK] += 1;
                if changed[x / BLOCK] > 8 {
                    return false;
                }
            }
        }
    }
    true
}

pub(in crate::app) fn draft_bytes(draft: &str) -> Option<io::Result<Vec<u8>>> {
    draft
        .strip_prefix(DRAFT)
        .map(|encoded| STANDARD.decode(encoded).map_err(io::Error::other))
}

fn render_tile(bytes: Arc<[u8]>, index: i32, region: TileRegion) -> io::Result<Pixels> {
    let document = load(bytes)?;
    let page = document.pages().get(index).map_err(io::Error::other)?;
    let crop = region.area;
    let config = PdfRenderConfig::new()
        .set_fixed_size(region.size.0, region.size.1)
        .set_origin(-crop.left, -crop.top);
    let mut bitmap = PdfBitmap::empty(crop.width(), crop.height(), PdfBitmapFormat::BGRA)
        .map_err(io::Error::other)?;
    page.render_into_bitmap_with_config(&mut bitmap, &config)
        .map_err(io::Error::other)?;
    let mut pixels = raster_pixels(
        (crop.width() as u32, crop.height() as u32),
        bitmap.as_rgba_bytes(),
    );
    pixels.tile = Some(region);
    Ok(pixels)
}

fn render(document: &PdfDocument<'_>, index: i32) -> io::Result<Frame> {
    let page = document.pages().get(index).map_err(io::Error::other)?;
    render_page(&page)
}

fn render_bitmap(page: &PdfPage<'_>) -> io::Result<(Pixels, PdfRenderConfig)> {
    let (width, height) = (page.width().value, page.height().value);
    let scale = RENDER_SIDE / width.max(height);
    let (w, h) = (
        (width * scale).round().max(1.0) as i32,
        (height * scale).round().max(1.0) as i32,
    );
    let config = PdfRenderConfig::new().set_fixed_size(w, h);
    let bitmap = page.render_with_config(&config).map_err(io::Error::other)?;
    let pixels = raster_pixels(
        (bitmap.width() as u32, bitmap.height() as u32),
        bitmap.as_rgba_bytes(),
    );
    Ok((pixels, config))
}

fn render_page(page: &PdfPage<'_>) -> io::Result<Frame> {
    let (pixels, config) = render_bitmap(page)?;
    let (w, h) = (pixels.width, pixels.height);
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
    use crate::win::Rect;
    use lopdf::{Dictionary, Stream, dictionary};

    fn pdf_with_embedded_formula_font() -> io::Result<Vec<u8>> {
        let mut document = lopdf::Document::with_version("1.7");
        let glyph = document.add_object(Stream::new(
            Dictionary::new(),
            b"600 0 0 0 550 680 d1 0 0 530 640 re f".to_vec(),
        ));
        let formula_font = document.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type3", "Name" => "Formula",
            "FontBBox" => vec![0.into(), 0.into(), 600.into(), 700.into()],
            "FontMatrix" => vec![0.001.into(), 0.into(), 0.into(), 0.001.into(), 0.into(), 0.into()],
            "CharProcs" => dictionary! { "A" => glyph },
            "Encoding" => dictionary! { "Type" => "Encoding", "Differences" => vec![65.into(), "A".into()] },
            "FirstChar" => 65, "LastChar" => 65, "Widths" => vec![600.into()],
            "Resources" => Dictionary::new(),
        });
        let regular_font = document.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
        });
        let contents = document.add_object(Stream::new(
            Dictionary::new(),
            b"q 1.2 0 0 0.8 4 10 cm BT /Regular 20 Tf 1 0 0 1 16 115 Tm (Move) Tj /Formula 22 Tf 5 Ts [100 (A) 80 (A)] TJ
              0 Ts 0 -36 Td (AA) Tj ET Q
              BT /Regular 13 Tf 1 0 0 1 12 22 Tm (Other text) Tj ET"
                .to_vec(),
        ));
        let pages = document.new_object_id();
        let page = document.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages, "Contents" => contents,
            "MediaBox" => vec![0.into(), 0.into(), 200.into(), 160.into()],
            "Resources" => dictionary! {
                "Font" => dictionary! { "Regular" => regular_font, "Formula" => formula_font },
            },
        });
        document.set_object(
            pages,
            dictionary! {
                "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1,
            },
        );
        let catalog = document.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
        document.trailer.set("Root", catalog);
        let mut bytes = Vec::new();
        document.save_to(&mut bytes).map_err(io::Error::other)?;
        Ok(bytes)
    }

    #[test]
    fn pdf_moves_text_without_rewriting_nearby_embedded_glyphs() -> io::Result<()> {
        let original = pdf_with_embedded_formula_font()?;
        let mut pdf = Document::open(original.clone(), false, 0)?;
        let before = pdf.render()?;
        let start = pdf.bounds(0).unwrap().low;
        let formula = pdf.bounds(1).unwrap();
        let x = formula.low.0.floor() as usize..formula.high.0.ceil() as usize;
        let y = formula.low.1.floor() as usize..formula.high.1.ceil() as usize;
        let glyph_pixels = |pixels: &Pixels| -> Vec<u8> {
            y.clone()
                .flat_map(|row| {
                    let offset = row * pixels.width as usize;
                    pixels.bgra[(offset + x.start) * 4..(offset + x.end) * 4]
                        .iter()
                        .copied()
                })
                .collect()
        };
        let expected_glyphs = glyph_pixels(&before);
        assert!(expected_glyphs.chunks_exact(4).any(|pixel| pixel[0] < 32));
        let after = pdf
            .transform(&[0], tiny_skia::Transform::from_translate(60.0, -200.0))?
            .unwrap();
        let average_difference = glyph_pixels(&after)
            .iter()
            .zip(&expected_glyphs)
            .map(|(&a, &b)| usize::from(a.abs_diff(b)))
            .sum::<usize>() as f32
            / expected_glyphs.len() as f32;
        assert!(
            average_difference < 0.2,
            "embedded glyph pixel difference {average_difference}"
        );
        let moved = pdf.bounds(0).unwrap().low;
        assert!((moved.0 - start.0 - 60.0).abs() < 0.01);
        assert!((moved.1 - start.1 + 200.0).abs() < 0.01);
        let saved = pdf.bytes()?;
        assert!(saved.starts_with(&original));
        let mut reopened = Document::open(saved.clone(), false, 0)?;
        assert!(reopened.render()?.bgra == after.bgra);
        assert!(pdf.history(false)?.unwrap().bgra == before.bgra);
        assert!(pdf.bytes()? == original);
        assert!(pdf.history(true)?.unwrap().bgra == after.bgra);
        assert!(pdf.history(false)?.unwrap().bgra == before.bgra);
        pdf.transform(&[1], tiny_skia::Transform::from_translate(0.0, 60.0))?;
        let formula_moved = pdf.bounds(1).unwrap().low;
        assert!((formula_moved.1 - formula.low.1 - 60.0).abs() < 0.01);
        assert!(pdf.bytes()?.starts_with(&original));
        assert!(reopened.bytes()? == saved);
        reopened.transform(&[0], tiny_skia::Transform::from_translate(0.0, 90.0))?;
        assert!(reopened.bytes()?.starts_with(&saved));
        Ok(())
    }

    #[test]
    fn pdf_rejects_a_rewrite_that_would_drop_embedded_glyphs() -> io::Result<()> {
        let original = pdf_with_embedded_formula_font()?;
        let mut pdf = Document::open(original.clone(), false, 0)?;
        let before = pdf.render()?;
        let error = pdf.recolor(0, Rgba([255, 0, 0, 255])).err().unwrap();
        assert_eq!(error.to_string(), i18n::text("pdf.edit.preserve"));
        assert!(pdf.render()?.bgra == before.bgra);
        assert!(pdf.bytes()? == original);
        assert!(pdf.history(false)?.is_none());
        assert!(!pdf.dirty());
        Ok(())
    }

    #[test]
    fn pdf_detail_matches_the_full_page_crop_and_antialiases_text() -> io::Result<()> {
        let pdf = Document::open(test_pdf()?, false, 0)?;
        let size = (1700, 2400);
        let crop = Rect::from_size(200, 380, 300, 110);
        let full = pdf
            .document
            .pages()
            .get(0)
            .map_err(io::Error::other)?
            .render_with_config(&PdfRenderConfig::new().set_fixed_size(size.0, size.1))
            .map_err(io::Error::other)?
            .as_rgba_bytes();
        let tile = pdf.tile_job(TileRegion { area: crop, size })?()?;
        assert_eq!((tile.width, tile.height), (crop.width(), crop.height()));
        assert!(
            tile.bgra
                .chunks_exact(4)
                .any(|pixel| pixel[0] > 0 && pixel[0] < 255)
        );
        let mut difference = 0_u64;
        for (row, y) in tile
            .bgra
            .chunks_exact(crop.width() as usize * 4)
            .zip(crop.top..crop.bottom)
        {
            let start = (y * size.0 + crop.left) as usize * 4;
            difference += row
                .iter()
                .zip(&full[start..start + row.len()])
                .map(|(&tile, &full)| u64::from(tile.abs_diff(full)))
                .sum::<u64>();
        }
        // PDFium may differ by a level of coverage at an antialiased glyph edge.
        assert!(
            difference * 4 < tile.bgra.len() as u64,
            "pixel difference: {difference}"
        );
        Ok(())
    }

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
