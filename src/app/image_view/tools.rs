use super::{
    edit::{Gesture, Position, Region, Style, Tool},
    icons::Icon,
    *,
};
use image::{Rgba, RgbaImage};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Button {
    Toggle,
    Tool(Tool),
    Shapes,
    Color,
    Smaller,
    Size,
    Bigger,
    Solid,
    Undo,
    Redo,
}

pub(super) struct Controls {
    pub editing: bool,
    tool: Tool,
    style: Style,
    pub gesture: Option<Gesture>,
    insertion: Option<Insertion>,
    shape: Tool,
    hover: Option<Button>,
    selected: Option<Region>,
    pub(super) selection_drag: Option<SelectionDrag>,
}

struct Insertion {
    image: RgbaImage,
    preview: AlphaBitmap,
    anchor: Option<Position>,
    corner: Option<Position>,
}

impl Insertion {
    fn new(image: RgbaImage) -> io::Result<Self> {
        let side = image.width().max(image.height());
        let thumbnail = if side > 768 {
            let scale = |dimension: u32| (dimension * 768 / side).max(1);
            std::borrow::Cow::Owned(image::imageops::thumbnail(
                &image,
                scale(image.width()),
                scale(image.height()),
            ))
        } else {
            std::borrow::Cow::Borrowed(&image)
        };
        let pixels = raster_pixels(thumbnail.dimensions(), thumbnail.as_raw().clone());
        let preview = AlphaBitmap::new(pixels.width, pixels.height, &pixels.bgra)?;
        Ok(Self {
            image,
            preview,
            anchor: None,
            corner: None,
        })
    }

    fn region(&self, raster: bool) -> Option<Region> {
        let anchor = self.anchor?;
        let corner = self.corner?;
        let (mut dx, mut dy) = (corner.0 - anchor.0, corner.1 - anchor.1);
        if raster {
            dx = dx.floor();
            dy = dy.floor();
        }
        if dx <= 0.0 || dy <= 0.0 {
            return None;
        }
        let (w, h) = (
            f64::from(self.image.width()),
            f64::from(self.image.height()),
        );
        let scale = (dx / w).min(dy / h);
        let (mut width, mut height) = (w * scale, h * scale);
        if raster {
            width = width.round().clamp(1.0, dx);
            height = height.round().clamp(1.0, dy);
        }
        Region::between(anchor, (anchor.0 + width, anchor.1 + height))
    }
}

pub(super) struct SelectionDrag {
    start: Position,
    end: Position,
    moving: Option<Region>,
}

impl SelectionDrag {
    fn region(&self, size: Position, raster: bool) -> Option<Region> {
        if let Some(moving) = self.moving {
            let (region, _) = moving.moved(self.delta(), size, raster);
            Some(region)
        } else {
            let region = Region::between(self.start, self.end)?;
            Some(if raster {
                region.pixel_aligned()
            } else {
                region
            })
        }
    }

    fn delta(&self) -> Position {
        (self.end.0 - self.start.0, self.end.1 - self.start.1)
    }
}

impl Default for Controls {
    fn default() -> Self {
        Self {
            editing: false,
            tool: Tool::Brush,
            style: Style::default(),
            gesture: None,
            insertion: None,
            shape: Tool::Rectangle,
            hover: None,
            selected: None,
            selection_drag: None,
        }
    }
}

const TOOLS: &[Button] = &[
    Button::Toggle,
    Button::Tool(Tool::Select),
    Button::Tool(Tool::Pan),
    Button::Tool(Tool::Brush),
    Button::Tool(Tool::Dots),
    Button::Shapes,
    Button::Tool(Tool::Fill),
    Button::Tool(Tool::Eraser),
    Button::Tool(Tool::Pick),
    Button::Tool(Tool::Insert),
    Button::Color,
    Button::Smaller,
    Button::Size,
    Button::Bigger,
    Button::Solid,
    Button::Undo,
    Button::Redo,
];

const SHAPES: [Tool; 3] = [Tool::Line, Tool::Rectangle, Tool::Ellipse];

impl Controls {
    fn layout(&self, area: Rect, dpi: i32, svg: bool, mut visit: impl FnMut(Button, Rect)) -> i32 {
        let px = |size: i32| (size * dpi / 96).max(1);
        let margin = px(5);
        let row = px(36);
        let mut y = area.top + px(4);
        let start = area.left + margin;
        let content = (area.width() - margin * 2).max(0);
        let mut x = start;
        for &button in if self.editing { TOOLS } else { &TOOLS[..1] } {
            if svg && button == Button::Tool(Tool::Pick) {
                continue;
            }
            let units = match button {
                Button::Toggle if !self.editing => 107,
                Button::Shapes => 44,
                Button::Size => 45,
                _ => 32,
            };
            let width = px(units).min(content);
            if x > start && x + width > start + content {
                x = start;
                y += row;
            }
            visit(button, Rect::from_size(x, y, width, row - px(4)));
            x += width + px(2);
        }
        (y + row).min(area.bottom)
    }

    fn label(&self, button: Button) -> String {
        let key = match button {
            Button::Toggle if self.editing => "image.edit.done",
            Button::Toggle => "image.edit",
            Button::Tool(Tool::Select) => "image.select",
            Button::Tool(Tool::Pan) => "image.pan",
            Button::Tool(Tool::Brush) => "image.brush",
            Button::Tool(Tool::Dots) => "image.dots",
            Button::Tool(Tool::Line) => "image.line",
            Button::Tool(Tool::Rectangle) => "image.rectangle",
            Button::Tool(Tool::Ellipse) => "image.ellipse",
            Button::Tool(Tool::Fill) => "image.fill",
            Button::Tool(Tool::Eraser) => "image.eraser",
            Button::Tool(Tool::Pick) => "image.pick",
            Button::Tool(Tool::Insert) => "image.insert",
            Button::Shapes => "image.shapes",
            Button::Color => "image.color",
            Button::Smaller | Button::Bigger | Button::Size => "image.size",
            Button::Solid => {
                if self.style.solid {
                    "image.solid"
                } else {
                    "image.outline"
                }
            }
            Button::Undo => "image.undo",
            Button::Redo => "image.redo",
        };
        i18n::text(key).to_owned()
    }

    fn icon(&self, button: Button) -> Option<Icon> {
        Some(match button {
            Button::Toggle => {
                if self.editing {
                    Icon::Done
                } else {
                    Icon::Edit
                }
            }
            Button::Tool(Tool::Select) => Icon::Select,
            Button::Tool(Tool::Pan) => Icon::Pan,
            Button::Tool(Tool::Brush) => Icon::Brush,
            Button::Tool(Tool::Dots) => Icon::Dots,
            Button::Shapes => match self.shape {
                Tool::Line => Icon::Line,
                Tool::Ellipse => Icon::Ellipse,
                _ => Icon::Rectangle,
            },
            Button::Tool(Tool::Line) => Icon::Line,
            Button::Tool(Tool::Rectangle) => Icon::Rectangle,
            Button::Tool(Tool::Ellipse) => Icon::Ellipse,
            Button::Tool(Tool::Fill) => Icon::Fill,
            Button::Tool(Tool::Eraser) => Icon::Eraser,
            Button::Tool(Tool::Pick) => Icon::Pick,
            Button::Tool(Tool::Insert) => Icon::Insert,
            Button::Smaller => Icon::Minus,
            Button::Bigger => Icon::Plus,
            Button::Solid => {
                if self.style.solid {
                    Icon::Solid
                } else {
                    Icon::Outline
                }
            }
            Button::Undo => Icon::Undo,
            Button::Redo => Icon::Redo,
            Button::Size | Button::Color => return None,
        })
    }

    fn at(&self, area: Rect, dpi: i32, svg: bool, point: Point) -> Option<(Button, Rect)> {
        let mut hit = None;
        self.layout(area, dpi, svg, |button, rect| {
            if area.has(point) && rect.has(point) {
                hit = Some((button, rect));
            }
        });
        hit
    }
}

impl View {
    pub(super) fn canvas(&self, area: Rect, dpi: i32) -> Rect {
        Rect {
            top: self.tools.layout(area, dpi, self.svg, |_, _| ()),
            ..area
        }
    }

    pub(super) fn paint_tools(&self, dc: Handle, area: Rect, palette: Paint) {
        let top = self.canvas(area, palette.dpi).top;
        fill(
            dc,
            Rect {
                bottom: top,
                ..area
            },
            palette.chrome,
        );
        self.tools
            .layout(area, palette.dpi, self.svg, |button, rect| {
                if rect.width() < 12 || rect.top >= area.bottom {
                    return;
                }
                let selected = matches!(button, Button::Tool(tool) if tool == self.tools.tool)
                    || button == Button::Solid && self.tools.style.solid
                    || button == Button::Shapes && SHAPES.contains(&self.tools.tool);
                let hovered = self.tools.hover == Some(button);
                if selected || hovered || !self.tools.editing {
                    let background = if selected {
                        motion::mix(palette.control_rgb, palette.accent, 0.23)
                    } else {
                        palette.control_rgb
                    };
                    fill_rounded(dc, rect, 5 * palette.dpi / 96, background);
                }
                let color = if selected {
                    palette.accent
                } else {
                    palette.foreground
                };
                let glyph = (20 * palette.dpi / 96).min(rect.height()).min(rect.width());
                let center = |left: i32, size: i32| {
                    Rect::from_size(left, rect.top + (rect.height() - size) / 2, size, size)
                };
                match button {
                    Button::Size => draw_label(
                        dc,
                        rect,
                        &format!("{} px", self.tools.style.width),
                        palette.font,
                        palette.muted,
                        true,
                    ),
                    Button::Color => picker::swatch(
                        dc,
                        center(rect.left + (rect.width() - glyph) / 2, glyph),
                        self.tools.style.color,
                        palette,
                    ),
                    _ => {
                        let glyph_rect = if button == Button::Shapes || !self.tools.editing {
                            center(rect.left + (5 * palette.dpi / 96), glyph)
                        } else {
                            center(rect.left + (rect.width() - glyph) / 2, glyph)
                        };
                        if let Some(icon) = self.tools.icon(button) {
                            icons::paint(dc, glyph_rect, icon, color);
                        }
                        if button == Button::Shapes {
                            let size = 10 * palette.dpi / 96;
                            icons::paint(
                                dc,
                                center(rect.right - size - (5 * palette.dpi / 96), size),
                                Icon::Chevron,
                                color,
                            );
                        } else if !self.tools.editing {
                            draw_label(
                                dc,
                                Rect {
                                    left: glyph_rect.right + 4,
                                    ..rect
                                },
                                &self.tools.label(button),
                                palette.font,
                                palette.foreground,
                                false,
                            );
                        }
                    }
                }
            });
        if !self.tools.editing {
            return;
        }
        if let Some(hovered) = self.tools.hover {
            self.tools
                .layout(area, palette.dpi, self.svg, |button, rc| {
                    if button != hovered || rc.top >= area.bottom {
                        return;
                    }
                    let px = |n| n * palette.dpi / 96;
                    let label = self.tools.label(button);
                    let w = (px(22) + (label.chars().count() as i32 * px(11))).min(area.width());
                    let x = rc.left.min(area.right - w).max(area.left);
                    let tooltip = Rect::from_size(x, top + px(3), w, px(25));
                    fill_rounded(dc, tooltip, px(4), palette.menu_rgb);
                    draw_label(dc, tooltip, &label, palette.font, palette.foreground, true);
                });
        }
    }

    fn region_rect(region: Region, target: Rect, size: Position) -> Rect {
        let x =
            |value: f64| target.left + (value / size.0 * f64::from(target.width())).round() as i32;
        let y =
            |value: f64| target.top + (value / size.1 * f64::from(target.height())).round() as i32;
        Rect {
            left: x(region.low.0),
            top: y(region.low.1),
            right: x(region.high.0),
            bottom: y(region.high.1),
        }
    }

    pub(super) fn paint_selection(&self, dc: Handle, area: Rect, target: Rect, size: Position) {
        if !self.tools.editing {
            return;
        }
        let region = if let Some(drag) = &self.tools.selection_drag {
            drag.region(size, !self.svg)
        } else {
            self.tools.selected
        };
        let Some(region) = region else {
            return;
        };
        Self::paint_region_outline(dc, area, Self::region_rect(region, target, size));
    }

    pub(super) fn paint_insertion(
        &self,
        dc: Handle,
        area: Rect,
        target: Rect,
        size: Position,
        palette: Paint,
    ) {
        let Some(insertion) = &self.tools.insertion else {
            return;
        };
        if let Some(region) = insertion.region(!self.svg) {
            let rect = Self::region_rect(region, target, size);
            let mut clip = area;
            if let Some(selected) = self.tools.selected.filter(|_| !self.svg) {
                let selected = Self::region_rect(selected, target, size);
                clip = Rect {
                    left: clip.left.max(selected.left),
                    top: clip.top.max(selected.top),
                    right: clip.right.min(selected.right),
                    bottom: clip.bottom.min(selected.bottom),
                };
            }
            insertion
                .preview
                .draw_clipped(dc, rect, clip, self.tools.style.color[3]);
            Self::paint_region_outline(dc, area, rect);
        } else if let Some(anchor) = insertion.anchor {
            let pixel = Self::region_rect(
                Region {
                    low: anchor,
                    high: anchor,
                },
                target,
                size,
            );
            if area.has(Point {
                x: pixel.left,
                y: pixel.top,
            }) {
                let length = (6 * palette.dpi / 96).max(2);
                let x = pixel.left - length;
                let y = pixel.top - length;
                fill_color(
                    dc,
                    Rect::from_size(x, pixel.top, 2 * length + 1, 1),
                    palette.accent,
                );
                fill_color(
                    dc,
                    Rect::from_size(pixel.left, y, 1, 2 * length + 1),
                    palette.accent,
                );
            }
        }
    }

    fn paint_region_outline(dc: Handle, area: Rect, rect: Rect) {
        if rect.width() == 0 || rect.height() == 0 {
            return;
        }
        let dash = |horizontal, fixed, low: i32, high: i32| {
            let (min, max, first, last) = if horizontal {
                (area.left, area.right, area.top, area.bottom)
            } else {
                (area.top, area.bottom, area.left, area.right)
            };
            if !(first..last).contains(&fixed) {
                return;
            }
            let (start, end) = (low.max(min), high.min(max));
            let segment = |a, b| {
                if horizontal {
                    Rect::from_size(a, fixed, b - a, 1)
                } else {
                    Rect::from_size(fixed, a, 1, b - a)
                }
            };
            if start >= end {
                return;
            }
            fill_color(dc, segment(start, end), 0x00101010);
            let mut mark = start - (start - low).rem_euclid(8);
            while mark < end {
                let a = mark.max(start);
                let b = (mark + 4).min(end);
                if a < b {
                    fill_color(dc, segment(a, b), 0x00ffffff);
                }
                mark += 8;
            }
        };
        for y in [rect.top, rect.bottom - 1] {
            dash(true, y, rect.left, rect.right);
        }
        for x in [rect.left, rect.right - 1] {
            dash(false, x, rect.top, rect.bottom);
        }
    }

    pub(super) fn paint_gesture(&self, dc: Handle, area: Rect, target: Rect, size: Position) {
        let Some(gesture) = &self.tools.gesture else {
            return;
        };
        let clip = self
            .tools
            .selected
            .filter(|_| !self.svg)
            .map_or(target, |region| Self::region_rect(region, target, size));
        let visible = Rect {
            left: area.left.max(clip.left),
            top: area.top.max(clip.top),
            right: area.right.min(clip.right),
            bottom: area.bottom.min(clip.bottom),
        };
        // Keep the live overlay bounded by the visible canvas, even with a large zoom.
        let width = visible.width() as u32;
        let height = visible.height() as u32;
        let scale = (2048.0 / f64::from(width.max(height))).min(1.0);
        let Some(mut overlay) = tiny_skia::Pixmap::new(
            (f64::from(width) * scale).ceil() as u32,
            (f64::from(height) * scale).ceil() as u32,
        ) else {
            return;
        };
        gesture.draw(
            &mut overlay,
            tiny_skia::Transform::from_row(
                (f64::from(target.width()) / size.0 * scale) as f32,
                0.0,
                0.0,
                (f64::from(target.height()) / size.1 * scale) as f32,
                (f64::from(target.left - visible.left) * scale) as f32,
                (f64::from(target.top - visible.top) * scale) as f32,
            ),
            true,
        );
        let (width, height) = (overlay.width(), overlay.height());
        let mut bgra = overlay.take();
        for pixel in bgra.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        if let Ok(bitmap) = AlphaBitmap::new(width as i32, height as i32, &bgra) {
            bitmap.draw(dc, visible);
        }
    }

    fn image_position(&self, point: Point, dpi: i32, initial: bool) -> Option<Position> {
        let size = self.preview.as_ref()?.size;
        let canvas = self.canvas(bounds(self.surface), dpi);
        let target = self.image_rect(canvas, size, dpi);
        if initial && (!canvas.has(point) || !target.has(point)) {
            return None;
        }
        let x = f64::from(point.x - target.left) * size.0 / f64::from(target.width());
        let y = f64::from(point.y - target.top) * size.1 / f64::from(target.height());
        Some((
            x.clamp(
                0.0,
                if initial {
                    (size.0 - 0.001).max(0.0)
                } else {
                    size.0
                },
            ),
            y.clamp(
                0.0,
                if initial {
                    (size.1 - 0.001).max(0.0)
                } else {
                    size.1
                },
            ),
        ))
    }

    pub(super) fn invalidate_svg(&mut self) {
        self.pending = None;
        self.failed = false;
        if let Some(preview) = &mut self.preview {
            preview.svg_tree = None;
        }
    }
}

impl App {
    pub(super) fn image_index(&self, surface: Handle) -> Option<usize> {
        self.documents.iter().position(|doc| {
            doc.image
                .as_ref()
                .is_some_and(|view| view.surface == surface)
        })
    }

    fn prepare_image_edit(&mut self, index: usize) {
        let doc = &mut self.documents[index];
        let view = doc.image.as_mut().unwrap();
        if view.svg {
            let canvas = view.canvas(bounds(view.surface), self.dpi);
            view.update_svg(doc.editor, canvas, self.dpi);
        } else {
            view.prepare_raster(doc.path.as_deref());
        }
        repaint(view.surface);
        self.update_image_status();
    }

    pub(super) fn image_hover(&mut self, surface: Handle, point: Option<Point>) {
        let dpi = self.dpi;
        if let Some(index) = self.image_index(surface) {
            let view = self.documents[index].image.as_mut().unwrap();
            let button = point.and_then(|point| {
                view.tools
                    .at(bounds(surface), dpi, view.svg, point)
                    .map(|(button, _)| button)
            });
            let mut changed = view.tools.hover != button;
            view.tools.hover = button;
            if view
                .tools
                .insertion
                .as_ref()
                .is_some_and(|insertion| insertion.anchor.is_some())
            {
                let corner = point
                    .filter(|&point| view.canvas(bounds(surface), dpi).has(point))
                    .and_then(|point| view.image_position(point, dpi, false));
                let insertion = view.tools.insertion.as_mut().unwrap();
                changed |= insertion.corner != corner;
                insertion.corner = corner;
            }
            if changed {
                repaint(surface);
            }
        }
    }

    pub(super) fn set_image_color(&mut self, surface: Handle, color: Rgba<u8>) {
        if let Some(index) = self.image_index(surface) {
            self.documents[index]
                .image
                .as_mut()
                .unwrap()
                .tools
                .style
                .color = color;
            repaint(surface);
        }
    }

    pub(in crate::app) fn image_down(
        &mut self,
        surface: Handle,
        point: Point,
        force_pan: bool,
    ) -> io::Result<bool> {
        let Some(index) = self.image_index(surface) else {
            return Ok(false);
        };
        let view = self.documents[index].image.as_mut().unwrap();
        let area = bounds(surface);
        view.tools.hover = None;
        if !force_pan && let Some((button, rect)) = view.tools.at(area, self.dpi, view.svg, point) {
            self.image_button(index, button, Some(rect))?;
            return Ok(false);
        }
        if !view.canvas(area, self.dpi).has(point) {
            return Ok(false);
        }
        if !view.tools.editing || view.tools.tool == Tool::Pan || force_pan {
            view.drag = Some(point);
            return Ok(true);
        }
        if !view.svg && view.raster.is_none() {
            return Ok(false);
        }
        let sizing = view
            .tools
            .insertion
            .as_ref()
            .is_some_and(|insertion| insertion.anchor.is_some());
        let Some(point) = view.image_position(point, self.dpi, !sizing) else {
            return Ok(false);
        };
        let tool = view.tools.tool;
        if tool == Tool::Insert {
            self.image_insert_click(index, point)?;
            return Ok(false);
        }
        if tool == Tool::Select {
            let moving = view.tools.selected.filter(|region| region.contains(point));
            view.tools.selection_drag = Some(SelectionDrag {
                start: point,
                end: point,
                moving,
            });
            repaint(surface);
            return Ok(true);
        }
        view.tools.gesture = Some(Gesture {
            tool,
            style: view.tools.style,
            points: vec![point],
        });
        if matches!(tool, Tool::Fill | Tool::Pick) || view.svg && tool == Tool::Eraser {
            self.image_up(surface)?;
            return Ok(false);
        }
        repaint(surface);
        Ok(true)
    }

    pub(in crate::app) fn begin_image_insert(
        &mut self,
        index: usize,
        image: RgbaImage,
    ) -> io::Result<()> {
        let insertion = Insertion::new(image)?;
        let view = self.documents[index].image.as_mut().unwrap();
        view.tools.insertion = Some(insertion);
        view.tools.tool = Tool::Insert;
        self.report(i18n::text("image.insert.place"));
        self.prepare_image_edit(index);
        Ok(())
    }

    pub(in crate::app) fn insert_image_file(
        &mut self,
        index: usize,
        path: &Path,
    ) -> io::Result<()> {
        self.begin_image_insert(index, load_asset(path)?)
    }

    fn image_insert_click(&mut self, index: usize, point: Position) -> io::Result<()> {
        let doc = &mut self.documents[index];
        let view = doc.image.as_mut().unwrap();
        let Some(insertion) = &mut view.tools.insertion else {
            return Ok(());
        };
        let surface = view.surface;
        if insertion.anchor.is_none() {
            insertion.anchor = Some(if view.svg {
                point
            } else {
                (point.0.floor(), point.1.floor())
            });
            self.report(i18n::text("image.insert.size"));
            repaint(surface);
            return Ok(());
        }
        insertion.corner = Some(point);
        repaint(surface);
        let Some(region) = insertion.region(!view.svg) else {
            return Ok(());
        };
        let width = (region.high.0 - region.low.0).round().max(1.0) as u32;
        let height = (region.high.1 - region.low.1).round().max(1.0) as u32;
        let (sample_w, sample_h) = if view.svg {
            (
                width.min(insertion.image.width()),
                height.min(insertion.image.height()),
            )
        } else {
            (width, height)
        };
        let image = if insertion.image.dimensions() == (sample_w, sample_h) {
            std::borrow::Cow::Borrowed(&insertion.image)
        } else {
            std::borrow::Cow::Owned(image::imageops::resize(
                &insertion.image,
                sample_w,
                sample_h,
                image::imageops::FilterType::Triangle,
            ))
        };
        if view.svg {
            let Some(preview) = &view.preview else {
                return Ok(());
            };
            let gesture = Gesture {
                tool: Tool::Insert,
                style: view.tools.style,
                points: vec![region.low, region.high],
            };
            let source = editor_text(doc.editor);
            if let Some(change) = svg_edit::apply(&source, preview.size, &gesture, Some(&image))? {
                self.replace_svg(index, &source, change)?;
            }
            self.cancel_image_insert(surface);
        } else if let Some(raster) = &mut view.raster {
            let (x, y) = region.low;
            let changed = raster.insert(
                x as u32,
                y as u32,
                &image,
                view.tools.style.color[3],
                view.tools.selected,
            );
            self.cancel_image_insert(surface);
            if changed {
                self.raster_changed(index)?;
            }
        }
        Ok(())
    }

    pub(in crate::app) fn cancel_image_insert(&mut self, surface: Handle) -> bool {
        let Some(index) = self.image_index(surface) else {
            return false;
        };
        let view = self.documents[index].image.as_mut().unwrap();
        if view.tools.insertion.take().is_none() {
            return false;
        }
        view.tools.tool = Tool::Brush;
        repaint(surface);
        self.report("");
        true
    }

    pub(in crate::app) fn image_move(&mut self, surface: Handle, point: Point) {
        let Some(index) = self.image_index(surface) else {
            return;
        };
        let view = self.documents[index].image.as_mut().unwrap();
        let position = view.image_position(point, self.dpi, false);
        if let (Some(position), Some(drag)) = (position, &mut view.tools.selection_drag) {
            drag.end = position;
        } else if let Some(position) = position
            && let Some(gesture) = &mut view.tools.gesture
        {
            if gesture.points.last() != Some(&position) {
                if matches!(gesture.tool, Tool::Line | Tool::Rectangle | Tool::Ellipse)
                    && gesture.points.len() == 2
                {
                    gesture.points[1] = position;
                } else {
                    gesture.points.push(position);
                }
            }
        } else {
            view.pan(point, self.dpi);
        }
        repaint(surface);
    }

    pub(in crate::app) fn image_up(&mut self, surface: Handle) -> io::Result<()> {
        let Some(index) = self.image_index(surface) else {
            return Ok(());
        };
        let doc = &mut self.documents[index];
        let view = doc.image.as_mut().unwrap();
        view.drag = None;
        if let Some(drag) = view.tools.selection_drag.take() {
            let Some(size) = view.preview.as_ref().map(|preview| preview.size) else {
                return Ok(());
            };
            let region = drag.region(size, !view.svg);
            if let (Some(from), Some(to)) = (drag.moving, region)
                && from != to
            {
                self.edit_image_region(index, from, Some(to))?;
            }
            self.documents[index].image.as_mut().unwrap().tools.selected = region;
            repaint(surface);
            return Ok(());
        }
        let Some(gesture) = view.tools.gesture.take() else {
            return Ok(());
        };
        repaint(surface);
        if view.svg {
            let Some(size) = view.preview.as_ref().map(|preview| preview.size) else {
                return Ok(());
            };
            let source = editor_text(doc.editor);
            if let Some(change) = svg_edit::apply(&source, size, &gesture, None)? {
                self.replace_svg(index, &source, change)?;
            }
        } else if let Some(raster) = &mut view.raster {
            let (x, y) = (gesture.points[0].0 as u32, gesture.points[0].1 as u32);
            let changed = match gesture.tool {
                Tool::Fill => raster.fill(x, y, gesture.style.color, view.tools.selected),
                Tool::Pick => {
                    view.tools.style.color = *raster.pixels.get_pixel(x, y);
                    false
                }
                _ => raster.draw(&gesture, view.tools.selected),
            };
            if changed {
                self.raster_changed(index)?;
            }
        }
        Ok(())
    }

    fn edit_image_region(
        &mut self,
        index: usize,
        from: Region,
        to: Option<Region>,
    ) -> io::Result<()> {
        let doc = &mut self.documents[index];
        let view = doc.image.as_mut().unwrap();
        if view.svg {
            let source = editor_text(doc.editor);
            let delta = to.map(|to| (to.low.0 - from.low.0, to.low.1 - from.low.1));
            if let Some(change) = svg_edit::edit_region(&source, from, delta)? {
                self.replace_svg(index, &source, change)?;
            }
        } else if view
            .raster
            .as_mut()
            .is_some_and(|raster| raster.edit_region(from, to))
        {
            self.raster_changed(index)?;
        }
        Ok(())
    }

    fn replace_svg(
        &mut self,
        index: usize,
        source: &str,
        change: svg_edit::Change,
    ) -> io::Result<()> {
        let new_size = source.len() - change.range.len() + change.replacement.len();
        if new_size > SVG_SOURCE_LIMIT {
            return Err(io::Error::other(i18n::text("image.edit.limit")));
        }
        let editor = self.documents[index].editor;
        select(
            editor,
            text::wide_offset(source, change.range.start),
            text::wide_offset(source, change.range.end),
        );
        send(editor, EM_STOPGROUPTYPING, 0, 0);
        replace_selection(editor, &change.replacement);
        send(editor, EM_STOPGROUPTYPING, 0, 0);
        self.svg_changed(index);
        Ok(())
    }

    fn svg_changed(&mut self, index: usize) {
        let editor = self.documents[index].editor;
        let mut view = self.documents[index].image.take().unwrap();
        self.changed(editor);
        view.invalidate_svg();
        self.documents[index].image = Some(view);
        self.update_status();
        self.prepare_image_edit(index);
    }

    fn raster_changed(&mut self, index: usize) -> io::Result<()> {
        let doc = &mut self.documents[index];
        let view = doc.image.as_mut().unwrap();
        doc.dirty = view.raster.as_ref().unwrap().dirty();
        doc.revision = doc.revision.wrapping_add(1);
        let result = view.refresh_raster();
        self.refresh_tab();
        self.update_status();
        self.queue_session_save();
        result
    }

    fn image_history(&mut self, index: usize, redo: bool) -> io::Result<()> {
        let doc = &mut self.documents[index];
        let view = doc.image.as_mut().unwrap();
        view.tools.gesture = None;
        view.tools.selection_drag = None;
        view.tools.selected = None;
        repaint(view.surface);
        if view.svg {
            if send(doc.editor, if redo { EM_REDO } else { EM_UNDO }, 0, 0) != 0 {
                self.svg_changed(index);
            }
        } else if view
            .raster
            .as_mut()
            .is_some_and(|raster| raster.history(redo))
        {
            self.raster_changed(index)?;
        }
        Ok(())
    }

    fn image_button(
        &mut self,
        index: usize,
        button: Button,
        anchor: Option<Rect>,
    ) -> io::Result<()> {
        let view = self.documents[index].image.as_mut().unwrap();
        match button {
            Button::Toggle => {
                view.tools.editing = !view.tools.editing;
                view.tools.gesture = None;
                view.tools.selection_drag = None;
                view.tools.hover = None;
                let canceled = view.tools.insertion.take().is_some();
                if canceled {
                    view.tools.tool = Tool::Brush;
                }
                view.failed = false;
                if canceled {
                    self.report("");
                }
            }
            Button::Shapes => {
                let mut area = anchor.unwrap_or_default();
                if anchor.is_none() {
                    view.tools
                        .layout(bounds(view.surface), self.dpi, view.svg, |button, rect| {
                            if button == Button::Shapes {
                                area = rect;
                            }
                        });
                }
                let labels = SHAPES.map(|shape| match shape {
                    Tool::Line => i18n::text("image.line"),
                    Tool::Ellipse => i18n::text("image.ellipse"),
                    _ => i18n::text("image.rectangle"),
                });
                let rows =
                    std::array::from_fn::<_, 3, _>(|i| (labels[i], view.tools.shape == SHAPES[i]));
                let point = map_point(
                    view.surface,
                    0,
                    Point {
                        x: area.left,
                        y: area.bottom,
                    },
                );
                if let Some(chosen) = choose_popup_item(self.window, point, &rows)? {
                    view.tools.shape = SHAPES[chosen];
                    view.tools.tool = view.tools.shape;
                    if view.tools.insertion.take().is_some() {
                        self.report("");
                    }
                }
            }
            Button::Tool(Tool::Insert) => {
                return self
                    .open_media_picker(media_picker::Target::Image(self.documents[index].editor));
            }
            Button::Tool(tool) => {
                view.tools.tool = tool;
                if SHAPES.contains(&tool) {
                    view.tools.shape = tool;
                }
                if view.tools.insertion.take().is_some() {
                    self.report("");
                }
            }
            Button::Color => {
                picker::open(self.window, view.surface, view.tools.style.color, self.dpi)?;
            }
            Button::Smaller => {
                view.tools.style.width = view.tools.style.width.saturating_sub(1).max(1)
            }
            Button::Bigger => view.tools.style.width = (view.tools.style.width + 1).min(128),
            Button::Solid => view.tools.style.solid = !view.tools.style.solid,
            Button::Undo | Button::Redo => {
                return self.image_history(index, button == Button::Redo);
            }
            Button::Size => (),
        }
        self.prepare_image_edit(index);
        Ok(())
    }

    pub(in crate::app) fn keyboard_image(
        &mut self,
        surface: Handle,
        key: i32,
        ctrl: bool,
        shift: bool,
        alt: bool,
    ) -> bool {
        let Some(index) = self.image_index(surface) else {
            return false;
        };
        let view = self.documents[index].image.as_mut().unwrap();
        if alt {
            return false;
        }
        if ctrl && matches!(key, 0x59 | 0x5a) {
            if let Err(error) = self.image_history(index, key == 0x59 || shift) {
                self.show_error(error);
            }
            return true;
        }
        if ctrl {
            return false;
        }
        let button = match key {
            0x45 => Button::Toggle,
            _ if !view.tools.editing => return false,
            0x1b if view.tools.insertion.is_some() => return self.cancel_image_insert(surface),
            0x1b => {
                view.tools.gesture = None;
                view.tools.selection_drag = None;
                view.tools.selected = None;
                repaint(surface);
                self.report("");
                return true;
            }
            0x2e if view.tools.selected.is_some() => {
                let from = view.tools.selected.take().unwrap();
                if let Err(error) = self.edit_image_region(index, from, None) {
                    self.show_error(error);
                }
                repaint(surface);
                return true;
            }
            0x4d => Button::Tool(Tool::Select),
            0x47 => Button::Shapes,
            0x43 => Button::Color,
            0x48 => Button::Tool(Tool::Pan),
            0x42 => Button::Tool(Tool::Brush),
            0x44 => Button::Tool(Tool::Dots),
            0x4c => Button::Tool(Tool::Line),
            0x52 => Button::Tool(Tool::Rectangle),
            0x4f => Button::Tool(Tool::Ellipse),
            0x46 => Button::Tool(Tool::Fill),
            0x58 => Button::Tool(Tool::Eraser),
            0x49 => Button::Tool(Tool::Insert),
            0xdb => Button::Smaller,
            0xdd => Button::Bigger,
            _ => return false,
        };
        if let Err(error) = self.image_button(index, button, None) {
            self.show_error(error);
        }
        true
    }
}

fn load_asset(path: &Path) -> io::Result<RgbaImage> {
    if !is_svg(path) {
        return edit::load_raster(path);
    }
    let (source, _) = text::read(path)?;
    let tree = parse_svg(&source)?;
    let size = svg_size(&tree);
    let side = size.0.max(size.1).round().clamp(1.0, SVG_MAX_RENDER_SIDE) as u32;
    let mut frame = render_svg(tree, side)?;
    for pixel in frame.bgra.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        let a = u32::from(pixel[3]);
        if a != 0 {
            for c in &mut pixel[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    RgbaImage::from_raw(frame.width as u32, frame.height as u32, frame.bgra)
        .ok_or_else(|| io::Error::other(i18n::text("image.error")))
}
