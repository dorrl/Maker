use super::{
    edit::{Gesture, Position, Region, Style, Tool},
    icons::Icon,
    snap::{self, Guides, Scene},
    text_insert::TextLayer,
    *,
};
use image::{Rgba, RgbaImage};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Button {
    Toggle,
    Tool(Tool),
    Shapes,
    Resize,
    Color,
    Smaller,
    Size,
    Bigger,
    Solid,
    Undo,
    Redo,
    BringForward,
    SendBackward,
    EditText,
    PreviousPage,
    NextPage,
}

pub(super) struct Controls {
    pub editing: bool,
    tool: Tool,
    style: Style,
    pub gesture: Option<Gesture>,
    curve: Vec<Position>,
    curve_hover: Option<Position>,
    insertion: Option<Insertion>,
    text: Option<TextPlacement>,
    shape: Tool,
    shape_menu: Option<usize>,
    hover: Option<Button>,
    selected: Option<Region>,
    svg_elements: Option<svg_edit::Elements>,
    svg_hover: Option<usize>,
    svg_selected: Option<usize>,
    objects: Option<Vec<Region>>,
    guides: Guides,
    pub(super) selection_drag: Option<SelectionDrag>,
    selection_resize: Option<SelectionResize>,
}

struct TextPlacement {
    layer: TextLayer,
    preview: AlphaBitmap,
    size: Position,
    hover: Option<Position>,
}

struct Insertion {
    image: RgbaImage,
    preview: AlphaBitmap,
    anchor: Option<Position>,
    placement: Option<Region>,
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
            placement: None,
        })
    }

    fn region(&self, corner: Position, raster: bool) -> Option<Region> {
        let anchor = self.anchor?;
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
    subject: Option<Region>,
    destination: Option<Region>,
    element: Option<usize>,
    press: Point,
    started: bool,
}

impl SelectionDrag {
    fn region(&self, size: Position, raster: bool) -> Option<Region> {
        if let Some(moving) = self.moving {
            if let Some(destination) = self.destination {
                return Some(destination);
            }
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

#[derive(Clone, Copy)]
struct Corner {
    right: bool,
    bottom: bool,
}

const CORNERS: [Corner; 4] = [
    Corner {
        right: false,
        bottom: false,
    },
    Corner {
        right: true,
        bottom: false,
    },
    Corner {
        right: false,
        bottom: true,
    },
    Corner {
        right: true,
        bottom: true,
    },
];

impl Corner {
    fn point(self, region: Region) -> Position {
        (
            if self.right {
                region.high.0
            } else {
                region.low.0
            },
            if self.bottom {
                region.high.1
            } else {
                region.low.1
            },
        )
    }

    fn opposite(self) -> Self {
        Self {
            right: !self.right,
            bottom: !self.bottom,
        }
    }

    fn cursor(self) -> usize {
        if self.right == self.bottom {
            32642
        } else {
            32643
        }
    }
}

struct SelectionResize {
    corner: Corner,
    press: Position,
    from: Region,
    to: Region,
    element: Option<usize>,
    bitmap: Option<AlphaBitmap>,
}

fn resized_frame(
    from: Region,
    corner: Corner,
    point: Position,
    size: Position,
    raster: bool,
    lock: bool,
) -> Region {
    let fixed = corner.opposite().point(from);
    let (dx, dy) = (
        if corner.right { 1.0 } else { -1.0 },
        if corner.bottom { 1.0 } else { -1.0 },
    );
    let minimum = if raster { 1.0 } else { 0.001 };
    let max_width = (if corner.right {
        size.0 - fixed.0
    } else {
        fixed.0
    })
    .max(minimum);
    let max_height = (if corner.bottom {
        size.1 - fixed.1
    } else {
        fixed.1
    })
    .max(minimum);
    let (mut width, mut height) = ((point.0 - fixed.0) * dx, (point.1 - fixed.1) * dy);
    if lock {
        let (w, h) = from.size();
        let factor = ((width * w + height * h) / (w * w + h * h))
            .max((minimum / w).max(minimum / h))
            .min((max_width / w).min(max_height / h));
        (width, height) = (w * factor, h * factor);
    }
    if raster {
        (width, height) = (width.round(), height.round());
    }
    let final_point = (
        fixed.0 + width.clamp(minimum, max_width) * dx,
        fixed.1 + height.clamp(minimum, max_height) * dy,
    );
    Region::between(fixed, final_point).unwrap_or(from)
}

impl Default for Controls {
    fn default() -> Self {
        Self {
            editing: false,
            tool: Tool::Brush,
            style: Style::default(),
            gesture: None,
            curve: Vec::new(),
            curve_hover: None,
            insertion: None,
            text: None,
            shape: Tool::Rectangle,
            shape_menu: None,
            hover: None,
            selected: None,
            svg_elements: None,
            svg_hover: None,
            svg_selected: None,
            objects: None,
            guides: Guides::default(),
            selection_drag: None,
            selection_resize: None,
        }
    }
}

const TOOLS: &[Button] = &[
    Button::Toggle,
    Button::Tool(Tool::Select),
    Button::BringForward,
    Button::SendBackward,
    Button::Tool(Tool::Pan),
    Button::Tool(Tool::Brush),
    Button::Tool(Tool::Dots),
    Button::Shapes,
    Button::Tool(Tool::Fill),
    Button::Tool(Tool::Eraser),
    Button::Tool(Tool::Pick),
    Button::Tool(Tool::Insert),
    Button::Tool(Tool::Text),
    Button::Resize,
    Button::EditText,
    Button::Color,
    Button::Smaller,
    Button::Size,
    Button::Bigger,
    Button::Solid,
    Button::Undo,
    Button::Redo,
];

const PDF_TOOLS: &[Button] = &[
    Button::Toggle,
    Button::PreviousPage,
    Button::NextPage,
    Button::Tool(Tool::Select),
    Button::Tool(Tool::Pan),
    Button::EditText,
    Button::Color,
    Button::Undo,
    Button::Redo,
];

const SHAPES: [Tool; 4] = [Tool::Line, Tool::Curve, Tool::Rectangle, Tool::Ellipse];

struct ShapeMenuLayout {
    rect: Rect,
    padding: i32,
    row_height: i32,
}

impl ShapeMenuLayout {
    fn row(&self, index: usize) -> Rect {
        Rect::from_size(
            self.rect.left + self.padding,
            self.rect.top + self.padding + index as i32 * self.row_height,
            self.rect.width() - 2 * self.padding,
            self.row_height,
        )
    }

    fn hit(&self, point: Point) -> Option<usize> {
        (0..SHAPES.len()).find(|&index| self.row(index).has(point))
    }
}

impl Controls {
    pub(super) fn for_pdf() -> Self {
        Self {
            tool: Tool::Select,
            ..Self::default()
        }
    }

    pub(super) fn cancel_selection_resize(&mut self) -> bool {
        self.selection_resize.take().is_some()
    }

    pub(super) fn resizing_selection(&self) -> bool {
        self.selection_resize.is_some()
    }

    fn svg_selection(&self) -> Option<svg_edit::Selection> {
        self.svg_selected
            .map(svg_edit::Selection::Element)
            .or_else(|| self.selected.map(svg_edit::Selection::Area))
    }

    pub(super) fn clear_element_hover(&mut self) {
        self.svg_hover = None;
    }

    fn clear_element_selection(&mut self) {
        self.clear_element_hover();
        self.svg_selected = None;
    }

    pub(super) fn dismiss_shape_menu(&mut self) -> bool {
        self.shape_menu.take().is_some()
    }

    fn shape_menu_layout(&self, area: Rect, dpi: i32, svg: bool) -> Option<ShapeMenuLayout> {
        self.shape_menu?;
        let mut button_rect = None;
        self.layout(area, dpi, svg, false, |button, rect| {
            if button == Button::Shapes {
                button_rect = Some(rect);
            }
        });
        let button = button_rect?;
        let px = |n: i32| (n * dpi / 96).max(1);
        let padding = px(5);
        let width = px(188).min(area.width() - 2 * padding);
        let gap = px(3);
        let below = area.bottom - button.bottom - gap - padding;
        let above = button.top - area.top - gap - padding;
        let ideal = px(31) * SHAPES.len() as i32 + padding * 2;
        let show_below = below >= ideal || below >= above;
        let room = if show_below { below } else { above };
        let row_height = ((room - 2 * padding) / SHAPES.len() as i32).min(px(31));
        if width < px(58) || row_height < px(14) {
            return None;
        }
        let height = row_height * SHAPES.len() as i32 + 2 * padding;
        let left = button
            .left
            .clamp(area.left + padding, area.right - width - padding);
        let top = if show_below {
            button.bottom + gap
        } else {
            button.top - gap - height
        };
        Some(ShapeMenuLayout {
            rect: Rect::from_size(left, top, width, height),
            padding,
            row_height,
        })
    }

    pub(super) fn invalidate_objects(&mut self) {
        self.objects = None;
    }

    pub(super) fn invalidate_layer_selection(&mut self) {
        self.svg_elements = None;
        self.clear_element_selection();
    }

    pub(super) fn clear_guides(&mut self) {
        self.guides = Guides::default();
    }

    fn clear_curve(&mut self) -> bool {
        self.curve_hover = None;
        !std::mem::take(&mut self.curve).is_empty()
    }

    pub(super) fn clear_curve_hover(&mut self) {
        self.curve_hover = None;
    }

    pub(super) fn clear_text_hover(&mut self) {
        if let Some(text) = &mut self.text {
            text.hover = None;
        }
    }

    fn curve_preview(&self) -> Option<Gesture> {
        let last = self.curve.last()?;
        let mut points = self.curve.clone();
        if let Some(hover) = self.curve_hover.filter(|point| point != last) {
            points.push(hover);
        }
        (points.len() > 1).then_some(Gesture {
            tool: Tool::Curve,
            style: self.style,
            points,
        })
    }

    fn layout(
        &self,
        area: Rect,
        dpi: i32,
        svg: bool,
        pdf: bool,
        mut visit: impl FnMut(Button, Rect),
    ) -> i32 {
        let px = |size: i32| (size * dpi / 96).max(1);
        let margin = px(5);
        let row = px(36);
        let mut y = area.top + px(4);
        let start = area.left + margin;
        let content = (area.width() - margin * 2).max(0);
        let mut x = start;
        let buttons = match (pdf, self.editing) {
            (true, true) => PDF_TOOLS,
            (true, false) => &PDF_TOOLS[..3],
            (false, true) => TOOLS,
            (false, false) => &TOOLS[..1],
        };
        for &button in buttons {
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

    fn label(&self, button: Button, pdf: bool) -> String {
        let key = match button {
            Button::Toggle if self.editing => "image.edit.done",
            Button::Toggle if pdf => "pdf.edit",
            Button::Toggle => "image.edit",
            Button::Tool(Tool::Select) => "image.select",
            Button::Tool(Tool::Pan) => "image.pan",
            Button::Tool(Tool::Brush) => "image.brush",
            Button::Tool(Tool::Dots) => "image.dots",
            Button::Tool(Tool::Line) => "image.line",
            Button::Tool(Tool::Curve) => "image.curve",
            Button::Tool(Tool::Rectangle) => "image.rectangle",
            Button::Tool(Tool::Ellipse) => "image.ellipse",
            Button::Tool(Tool::Fill) => "image.fill",
            Button::Tool(Tool::Eraser) => "image.eraser",
            Button::Tool(Tool::Pick) => "image.pick",
            Button::Tool(Tool::Insert) => "image.insert",
            Button::Tool(Tool::Text) => "image.text",
            Button::Shapes => "image.shapes",
            Button::Resize => "image.resize",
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
            Button::BringForward => "image.order.forward",
            Button::SendBackward => "image.order.backward",
            Button::EditText => "image.text.edit",
            Button::PreviousPage => "pdf.page.previous",
            Button::NextPage => "pdf.page.next",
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
                Tool::Curve => Icon::Curve,
                Tool::Ellipse => Icon::Ellipse,
                _ => Icon::Rectangle,
            },
            Button::Tool(Tool::Line) => Icon::Line,
            Button::Tool(Tool::Curve) => Icon::Curve,
            Button::Tool(Tool::Rectangle) => Icon::Rectangle,
            Button::Tool(Tool::Ellipse) => Icon::Ellipse,
            Button::Tool(Tool::Fill) => Icon::Fill,
            Button::Tool(Tool::Eraser) => Icon::Eraser,
            Button::Tool(Tool::Pick) => Icon::Pick,
            Button::Tool(Tool::Insert) => Icon::Insert,
            Button::Tool(Tool::Text) => Icon::Text,
            Button::Resize => Icon::Resize,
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
            Button::BringForward => Icon::BringForward,
            Button::SendBackward => Icon::SendBackward,
            Button::EditText => Icon::Edit,
            Button::PreviousPage => Icon::PreviousPage,
            Button::NextPage => Icon::NextPage,
            Button::Size | Button::Color => return None,
        })
    }

    fn at(
        &self,
        area: Rect,
        dpi: i32,
        svg: bool,
        pdf: bool,
        point: Point,
    ) -> Option<(Button, Rect)> {
        let mut hit = None;
        self.layout(area, dpi, svg, pdf, |button, rect| {
            if area.has(point) && rect.has(point) {
                hit = Some((button, rect));
            }
        });
        hit
    }
}

impl View {
    fn selected_text(&self) -> Option<usize> {
        let id = self
            .tools
            .svg_selected
            .filter(|_| self.tools.tool == Tool::Select)?;
        let text = if let Some(pdf) = &self.pdf {
            pdf.is_text(id)
        } else {
            self.tools.svg_elements.as_ref()?.is_text(id)
        };
        text.then_some(id)
    }

    fn color_target(&self) -> Option<usize> {
        if let Some(pdf) = &self.pdf {
            self.tools
                .svg_selected
                .filter(|id| self.tools.tool == Tool::Select && pdf.color(*id).is_some())
        } else {
            self.tools.svg_selected.filter(|id| {
                self.tools.tool == Tool::Select
                    && self
                        .tools
                        .svg_elements
                        .as_ref()
                        .is_some_and(|elements| elements.colorable(*id))
            })
        }
    }

    fn selected_color(&self) -> Option<Rgba<u8>> {
        let id = self.color_target()?;
        if let Some(pdf) = &self.pdf {
            pdf.color(id)
        } else {
            self.tools.svg_elements.as_ref()?.element_color(id)
        }
    }

    fn tool_disabled(&self, button: Button) -> bool {
        match button {
            Button::BringForward | Button::SendBackward => {
                self.tools.tool != Tool::Select || self.tools.svg_selection().is_none()
            }
            Button::EditText => self.selected_text().is_none(),
            Button::Color if self.pdf.is_some() => self.color_target().is_none(),
            Button::PreviousPage => self.pdf.as_ref().is_none_or(|pdf| pdf.page() == 0),
            Button::NextPage => self
                .pdf
                .as_ref()
                .is_none_or(|pdf| pdf.page() + 1 == pdf.pages()),
            _ => false,
        }
    }

    pub(super) fn canvas(&self, area: Rect, dpi: i32) -> Rect {
        Rect {
            top: self
                .tools
                .layout(area, dpi, self.svg, self.pdf.is_some(), |_, _| ()),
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
        self.tools.layout(
            area,
            palette.dpi,
            self.svg,
            self.pdf.is_some(),
            |button, rect| {
                if rect.width() < 12 || rect.top >= area.bottom {
                    return;
                }
                let selected = matches!(button, Button::Tool(tool) if tool == self.tools.tool)
                    || button == Button::Solid && self.tools.style.solid
                    || button == Button::Shapes
                        && (SHAPES.contains(&self.tools.tool) || self.tools.shape_menu.is_some());
                let disabled = self.tool_disabled(button);
                let hovered = !disabled && self.tools.hover == Some(button);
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
                } else if disabled {
                    palette.muted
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
                        if disabled {
                            Rgba([0; 4])
                        } else {
                            self.selected_color().unwrap_or(self.tools.style.color)
                        },
                        palette,
                    ),
                    _ => {
                        let show_label = button == Button::Toggle && !self.tools.editing;
                        let glyph_rect = if button == Button::Shapes || show_label {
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
                        } else if show_label {
                            draw_label(
                                dc,
                                Rect {
                                    left: glyph_rect.right + 4,
                                    ..rect
                                },
                                &self.tools.label(button, self.pdf.is_some()),
                                palette.font,
                                palette.foreground,
                                false,
                            );
                        }
                    }
                }
            },
        );
        if (!self.tools.editing && self.pdf.is_none()) || self.tools.shape_menu.is_some() {
            return;
        }
        if let Some(hovered) = self.tools.hover {
            self.tools.layout(
                area,
                palette.dpi,
                self.svg,
                self.pdf.is_some(),
                |button, rc| {
                    if button != hovered || rc.top >= area.bottom {
                        return;
                    }
                    let px = |n| n * palette.dpi / 96;
                    let label = self.tools.label(button, self.pdf.is_some());
                    let w = (px(22) + (label.chars().count() as i32 * px(11))).min(area.width());
                    let x = rc.left.min(area.right - w).max(area.left);
                    let tooltip = Rect::from_size(x, top + px(3), w, px(25));
                    fill_rounded(dc, tooltip, px(4), palette.menu_rgb);
                    draw_label(dc, tooltip, &label, palette.font, palette.foreground, true);
                },
            );
        }
    }

    pub(super) fn paint_shape_menu(&self, dc: Handle, area: Rect, palette: Paint) {
        let Some(menu) = self.tools.shape_menu_layout(area, palette.dpi, self.svg) else {
            return;
        };
        let px = |n: i32| (n * palette.dpi / 96).max(1);
        let outer = menu.rect;
        fill_rounded(
            dc,
            Rect {
                left: outer.left + px(1),
                top: outer.top + px(3),
                right: outer.right + px(1),
                bottom: outer.bottom + px(3),
            },
            px(8),
            motion::mix(palette.editor_rgb, 0, 0.4),
        );
        fill_rounded(dc, outer, px(8), palette.border_rgb);
        let inner = Rect {
            left: outer.left + 1,
            top: outer.top + 1,
            right: outer.right - 1,
            bottom: outer.bottom - 1,
        };
        fill_rounded(dc, inner, px(7), palette.menu_rgb);
        for (index, tool) in SHAPES.into_iter().enumerate() {
            let row = menu.row(index);
            let chosen = self.tools.shape == tool;
            let active = self.tools.shape_menu == Some(index);
            if active || chosen {
                let tint = if active { 0.23 } else { 0.11 };
                fill_rounded(
                    dc,
                    row,
                    px(5),
                    motion::mix(palette.menu_rgb, palette.accent, tint),
                );
            }
            let color = if active || chosen {
                palette.accent
            } else {
                palette.foreground
            };
            let glyph = px(18).min(row.height());
            let icon_rect =
                |left| Rect::from_size(left, row.top + (row.height() - glyph) / 2, glyph, glyph);
            if let Some(icon) = self.tools.icon(Button::Tool(tool)) {
                icons::paint(dc, icon_rect(row.left + px(7)), icon, color);
            }
            draw_label(
                dc,
                Rect {
                    left: row.left + px(34),
                    right: row.right - px(25),
                    ..row
                },
                &self.tools.label(Button::Tool(tool), false),
                palette.font,
                palette.foreground,
                false,
            );
            if chosen {
                icons::paint(
                    dc,
                    icon_rect(row.right - glyph - px(6)),
                    Icon::Done,
                    palette.accent,
                );
            }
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
        let region = if let Some(resize) = &self.tools.selection_resize {
            resize.element.is_none().then_some(resize.to)
        } else if let Some(drag) = &self.tools.selection_drag {
            if drag.element.is_some() {
                return;
            }
            drag.region(size, !self.vector_selection())
        } else {
            self.tools.selected
        };
        let Some(region) = region else {
            return;
        };
        Self::paint_region_outline(dc, area, Self::region_rect(region, target, size));
    }

    fn selection_frame(&self, size: Position) -> Option<Region> {
        if !self.tools.editing || self.tools.tool != Tool::Select || self.tools.shape_menu.is_some()
        {
            return None;
        }
        if let Some(resize) = &self.tools.selection_resize {
            return Some(resize.to);
        }
        if let Some(drag) = &self.tools.selection_drag {
            return drag
                .moving
                .and_then(|_| drag.region(size, !self.vector_selection()));
        }
        if let Some(element) = self.tools.svg_selected {
            return self.object_bounds(element);
        }
        self.tools.selected
    }

    fn handle_rect(region: Region, corner: Corner, target: Rect, size: Position, dpi: i32) -> Rect {
        let position = corner.point(region);
        let pixel = Self::region_rect(
            Region {
                low: position,
                high: position,
            },
            target,
            size,
        );
        let half = (4 * dpi / 96).max(2);
        Rect::from_size(
            pixel.left - half,
            pixel.top - half,
            half * 2 + 1,
            half * 2 + 1,
        )
    }

    fn selection_handle_at(&self, point: Point, dpi: i32) -> Option<(Corner, Region)> {
        let size = self.preview.as_ref()?.size;
        let canvas = self.canvas(bounds(self.surface), dpi);
        let region = self.selection_frame(size)?;
        let target = self.image_rect(canvas, size, dpi);
        if !canvas.has(point) {
            return None;
        }
        CORNERS
            .into_iter()
            .filter_map(|corner| {
                let hit = Self::handle_rect(region, corner, target, size, dpi);
                if !hit.has(point) {
                    return None;
                }
                let dx = hit.left + hit.width() / 2 - point.x;
                let dy = hit.top + hit.height() / 2 - point.y;
                Some((dx * dx + dy * dy, corner))
            })
            .min_by_key(|(distance, _)| *distance)
            .map(|(_, corner)| (corner, region))
    }

    pub(super) fn selection_resize_cursor(&self, point: Point, dpi: i32) -> Option<usize> {
        self.tools
            .selection_resize
            .as_ref()
            .map(|resize| resize.corner.cursor())
            .or_else(|| {
                self.selection_handle_at(point, dpi)
                    .map(|(corner, _)| corner.cursor())
            })
    }

    pub(super) fn paint_selection_handles(
        &self,
        dc: Handle,
        area: Rect,
        target: Rect,
        size: Position,
        palette: Paint,
    ) {
        let Some(region) = self.selection_frame(size) else {
            return;
        };
        for corner in CORNERS {
            let handle = Self::handle_rect(region, corner, target, size, palette.dpi);
            let clipped = intersect_rect(handle, area);
            if clipped.width() == 0 || clipped.height() == 0 {
                continue;
            }
            fill_color(dc, clipped, palette.accent);
            let inner = Rect {
                left: handle.left + 2,
                top: handle.top + 2,
                right: handle.right - 2,
                bottom: handle.bottom - 2,
            };
            let inner = intersect_rect(inner, area);
            if inner.width() > 0 && inner.height() > 0 {
                fill_color(dc, inner, palette.editor_rgb);
            }
        }
    }

    pub(super) fn paint_raster_resize(
        &self,
        dc: Handle,
        area: Rect,
        target: Rect,
        size: Position,
        palette: Paint,
    ) {
        let Some(resize) = &self.tools.selection_resize else {
            return;
        };
        let Some(bitmap) = resize.bitmap.as_ref().filter(|_| resize.from != resize.to) else {
            return;
        };
        let clip = intersect_rect(area, target);
        let exposed = intersect_rect(clip, Self::region_rect(resize.from, target, size));
        if exposed.width() > 0 && exposed.height() > 0 {
            checkerboard(dc, exposed, target, palette);
        }
        bitmap.draw_clipped(dc, Self::region_rect(resize.to, target, size), clip, 255);
    }

    pub(super) fn paint_svg_selection(
        &self,
        dc: Handle,
        area: Rect,
        target: Rect,
        size: Position,
        palette: Paint,
    ) {
        if !self.tools.editing || self.tools.tool != Tool::Select {
            return;
        }
        let Some(elements) = &self.tools.svg_elements else {
            return;
        };
        let drag = self.tools.selection_drag.as_ref();
        for (element, selected) in [
            (
                self.tools
                    .svg_hover
                    .filter(|&element| Some(element) != self.tools.svg_selected && drag.is_none()),
                false,
            ),
            (self.tools.svg_selected, true),
        ] {
            let Some(element) = element else {
                continue;
            };
            let Some(bounds) = elements.bounds(element) else {
                continue;
            };
            let resized = self
                .tools
                .selection_resize
                .as_ref()
                .filter(|resize| resize.element == Some(element))
                .map(|resize| resize.to);
            let moved = drag
                .filter(|drag| drag.element == Some(element))
                .and_then(|drag| drag.destination);
            let displayed = resized.or(moved).unwrap_or(bounds);
            let rect = Self::region_rect(displayed, target, size);
            let weight = (if selected { 2 } else { 1 }) * palette.dpi;
            let pad = (weight / 96).max(1) + 2;
            let visible = Rect {
                left: (rect.left - pad).max(area.left).max(target.left),
                top: (rect.top - pad).max(area.top).max(target.top),
                right: (rect.right + pad).min(area.right).min(target.right),
                bottom: (rect.bottom + pad).min(area.bottom).min(target.bottom),
            };
            if visible.width() == 0 || visible.height() == 0 {
                continue;
            }
            let scale = (1024.0 / f64::from(visible.width().max(visible.height()))).min(1.0);
            let output = |value: i32| (f64::from(value) * scale).ceil() as u32;
            let Some(mut mask) =
                tiny_skia::Pixmap::new(output(visible.width()), output(visible.height()))
            else {
                continue;
            };
            let sx = f64::from(target.width()) / size.0;
            let sy = f64::from(target.height()) / size.1;
            let transform = tiny_skia::Transform::from_row(
                (sx * scale) as f32,
                0.0,
                0.0,
                (sy * scale) as f32,
                (f64::from(target.left - visible.left) * scale) as f32,
                (f64::from(target.top - visible.top) * scale) as f32,
            )
            .pre_concat(bounds.transform_to(displayed));
            if elements.render(element, transform, &mut mask).is_none() {
                continue;
            }
            let color = if selected {
                palette.accent
            } else {
                motion::mix(palette.accent, palette.foreground, 0.35)
            };
            let radius = (f64::from(weight) / 96.0 * scale).round().max(1.0) as usize;
            let width = mask.width() as usize;
            let height = mask.height() as usize;
            let bgra = element_outline(&mask, radius, color);
            if let Ok(bitmap) = AlphaBitmap::new(width as i32, height as i32, &bgra) {
                bitmap.draw(dc, visible);
            }
        }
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
        if let Some(region) = insertion.placement {
            let rect = Self::region_rect(region, target, size);
            let clip = self.placement_clip(area, target, size);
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

    pub(super) fn paint_alignment(
        &self,
        dc: Handle,
        area: Rect,
        target: Rect,
        size: Position,
        palette: Paint,
    ) {
        self.tools.guides.paint(dc, area, target, size, palette);
    }

    fn placement_clip(&self, area: Rect, target: Rect, size: Position) -> Rect {
        let content = self
            .tools
            .selected
            .filter(|_| !self.svg)
            .map_or(target, |selected| Self::region_rect(selected, target, size));
        Rect {
            left: area.left.max(content.left),
            top: area.top.max(content.top),
            right: area.right.min(content.right),
            bottom: area.bottom.min(content.bottom),
        }
    }

    pub(super) fn paint_text_insertion(
        &self,
        dc: Handle,
        area: Rect,
        target: Rect,
        size: Position,
    ) {
        let Some(text) = &self.tools.text else {
            return;
        };
        let Some((x, y)) = text.hover else {
            return;
        };
        let (x, y) = if self.svg {
            (x, y)
        } else {
            (x.floor(), y.floor())
        };
        let region = Region {
            low: (x, y),
            high: (x + text.size.0, y + text.size.1),
        };
        let rect = Self::region_rect(region, target, size);
        text.preview
            .draw_clipped(dc, rect, self.placement_clip(area, target, size), 255);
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
        let curve = self.tools.curve_preview();
        let Some(gesture) = self.tools.gesture.as_ref().or(curve.as_ref()) else {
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

    pub(super) fn paint_curve_points(
        &self,
        dc: Handle,
        area: Rect,
        target: Rect,
        size: Position,
        palette: Paint,
    ) {
        let radius = (3 * palette.dpi / 96).max(2);
        for &point in &self.tools.curve {
            let rect = Self::region_rect(
                Region {
                    low: point,
                    high: point,
                },
                target,
                size,
            );
            let (x, y) = (rect.left, rect.top);
            if x - radius < area.left
                || x + radius >= area.right
                || y - radius < area.top
                || y + radius >= area.bottom
            {
                continue;
            }
            fill_color(
                dc,
                Rect::from_size(x - radius, y - radius, radius * 2 + 1, radius * 2 + 1),
                0x00101010,
            );
            fill_color(
                dc,
                Rect::from_size(
                    x - radius + 1,
                    y - radius + 1,
                    radius * 2 - 1,
                    radius * 2 - 1,
                ),
                palette.accent,
            );
        }
    }

    fn image_position(&self, point: Point, dpi: i32, initial: bool) -> Option<Position> {
        let size = self.preview.as_ref()?.size;
        let canvas = self.canvas(bounds(self.surface), dpi);
        let target = self.image_rect(canvas, size, dpi);
        if initial && (!canvas.has(point) || !target.has(point)) {
            return None;
        }
        let (x, y) = Self::image_coordinates(point, target, size);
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

    fn image_coordinates(point: Point, target: Rect, size: Position) -> Position {
        (
            f64::from(point.x - target.left) * size.0 / f64::from(target.width()),
            f64::from(point.y - target.top) * size.1 / f64::from(target.height()),
        )
    }

    pub(super) fn invalidate_svg(&mut self) {
        self.tools.invalidate_objects();
        self.tools.svg_elements = None;
        self.tools.clear_element_selection();
        self.tools.cancel_selection_resize();
        self.pending = None;
        self.failed = false;
        if let Some(preview) = &mut self.preview {
            preview.svg_tree = None;
        }
    }

    fn prepare_svg_elements(&mut self, editor: Handle) {
        if self.tools.svg_elements.is_none()
            && self.preview.is_some()
            && let Some(source) = self.object_source(editor)
        {
            self.tools.svg_elements = Some(svg_edit::Elements::new(&source));
        }
    }

    fn object_source(&self, editor: Handle) -> Option<Arc<str>> {
        if self.svg {
            (editor_size(editor) <= SVG_SOURCE_LIMIT).then(|| editor_text(editor).into())
        } else {
            self.raster.as_ref()?.layer_source()
        }
    }

    fn drawing_source(&self, editor: Handle) -> Option<Arc<str>> {
        self.object_source(editor).or_else(|| {
            Some(project::Layers::blank(self.raster.as_ref()?.pixels.dimensions()).into())
        })
    }

    fn has_objects(&self) -> bool {
        self.vector_selection()
            || self
                .raster
                .as_ref()
                .is_some_and(|raster| raster.layers.is_some())
    }

    fn vector_selection(&self) -> bool {
        self.svg || self.pdf.is_some()
    }

    fn object_bounds(&self, element: usize) -> Option<Region> {
        if let Some(pdf) = &self.pdf {
            pdf.bounds(element)
        } else {
            self.tools.svg_elements.as_ref()?.bounds(element)
        }
    }

    fn hit_document_object(&mut self, editor: Handle, point: Position) -> Option<usize> {
        if let Some(pdf) = &self.pdf {
            return pdf.hit(point);
        }
        self.prepare_svg_elements(editor);
        self.tools.svg_elements.as_ref()?.hit(point)
    }

    fn select_document_object(
        &mut self,
        editor: Handle,
        point: Position,
        dpi: i32,
    ) -> Option<usize> {
        let size = self.preview.as_ref()?.size;
        let canvas = self.canvas(bounds(self.surface), dpi);
        let target = self.image_rect(canvas, size, dpi);
        let dip_scale = 96.0 / f64::from(dpi);
        let scale = (
            f64::from(target.width()) * dip_scale / size.0,
            f64::from(target.height()) * dip_scale / size.1,
        );
        if let Some(pdf) = &self.pdf {
            return pdf.hit_near(point, scale);
        }
        self.prepare_svg_elements(editor);
        self.tools.svg_elements.as_ref()?.hit_near(point, scale)
    }

    pub(super) fn paint_pdf_selection(&self, dc: Handle, area: Rect, target: Rect, size: Position) {
        if self.pdf.is_none() || !self.tools.editing || self.tools.tool != Tool::Select {
            return;
        }
        let hovered = self.tools.svg_hover.filter(|id| {
            Some(*id) != self.tools.svg_selected && self.tools.selection_drag.is_none()
        });
        for id in [hovered, self.tools.svg_selected].into_iter().flatten() {
            let frame = self
                .tools
                .selection_resize
                .as_ref()
                .filter(|resize| resize.element == Some(id))
                .map(|resize| resize.to)
                .or_else(|| {
                    self.tools
                        .selection_drag
                        .as_ref()
                        .filter(|drag| drag.element == Some(id))
                        .and_then(|drag| drag.destination)
                })
                .or_else(|| self.object_bounds(id));
            if let Some(frame) = frame {
                Self::paint_region_outline(dc, area, Self::region_rect(frame, target, size));
            }
        }
    }

    fn prepare_alignment(&mut self) {
        if self.tools.objects.is_some() {
            return;
        }
        if let Some(pdf) = &self.pdf {
            self.tools.objects = Some(pdf.regions());
        } else if self.svg {
            if let Some(preview) = &self.preview
                && let Some(tree) = &preview.svg_tree
            {
                self.tools.objects = Some(snap::vector_objects(tree, preview.size));
            }
        } else if let Some(raster) = &self.raster {
            let mut objects = snap::raster_objects(&raster.pixels);
            if let Some(elements) = &self.tools.svg_elements {
                objects.extend(elements.regions());
            } else if let Some(layers) = &raster.layers
                && let Some(preview) = &self.preview
                && let Ok(tree) = layers.tree()
            {
                objects.extend(snap::vector_objects(&tree, preview.size));
            }
            self.tools.objects = Some(objects);
        }
    }

    fn alignment_scene(&self, dpi: i32, alt: bool) -> Option<Scene<'_>> {
        let size = self.preview.as_ref()?.size;
        let target = self.image_rect(self.canvas(bounds(self.surface), dpi), size, dpi);
        let threshold = if alt {
            0.0
        } else {
            f64::from(dpi) * 7.0 / 96.0
        };
        Some(Scene {
            size,
            radius: (
                threshold * size.0 / f64::from(target.width()),
                threshold * size.1 / f64::from(target.height()),
            ),
            objects: self.tools.objects.as_deref().unwrap_or_default(),
            integer: !self.vector_selection(),
        })
    }

    fn has_placement(&self) -> bool {
        (self.tools.insertion.is_some()
            || self.tools.text.is_some()
            || SHAPES.contains(&self.tools.tool))
            && self.tools.editing
    }

    fn align_placement(
        &mut self,
        point: Option<Position>,
        dpi: i32,
        alt: bool,
    ) -> Option<Position> {
        self.tools.clear_guides();
        if let Some(insertion) = &mut self.tools.insertion {
            insertion.placement = None;
        }
        let point = point?;
        if !self.has_placement() {
            return Some(point);
        }
        self.prepare_alignment();
        let scene = self.alignment_scene(dpi, alt)?;
        if let Some(insertion) = &self.tools.insertion
            && insertion.anchor.is_some()
        {
            if let Some(region) = insertion.region(point, !self.svg) {
                let ratio =
                    f64::from(insertion.image.width()) / f64::from(insertion.image.height());
                let (region, guides) = scene.aspect(region, ratio);
                self.tools.insertion.as_mut().unwrap().placement = Some(region);
                self.tools.guides = guides;
            }
            return Some(point);
        }
        let (point, guides) = if let Some(text) = &self.tools.text {
            let (x, y) = if self.svg {
                point
            } else {
                (point.0.floor(), point.1.floor())
            };
            let moving = Region {
                low: (x, y),
                high: (x + text.size.0, y + text.size.1),
            };
            let anchor = Region {
                low: (x, y),
                high: (
                    x + 1.0_f64.min(scene.size.0 - x),
                    y + 1.0_f64.min(scene.size.1 - y),
                ),
            };
            let ((dx, dy), guides) = scene.translate(moving, anchor, None);
            ((x + dx, y + dy), guides)
        } else if self.tools.insertion.is_some() {
            scene.insertion_anchor(point)
        } else {
            scene.point(point)
        };
        self.tools.guides = guides;
        Some(point)
    }
}

fn intersect_rect(a: Rect, b: Rect) -> Rect {
    Rect {
        left: a.left.max(b.left),
        top: a.top.max(b.top),
        right: a.right.min(b.right),
        bottom: a.bottom.min(b.bottom),
    }
}

fn element_outline(mask: &tiny_skia::Pixmap, radius: usize, color: u32) -> Vec<u8> {
    let width = mask.width() as usize;
    let height = mask.height() as usize;
    let ink = [(color >> 16) as u8, (color >> 8) as u8, color as u8, 255];
    let mut output = vec![0; width * height * 4];
    let inside = |x: usize, y: usize| mask.pixels()[y * width + x].alpha() >= 24;
    for y in 0..height {
        for x in 0..width {
            let solid = inside(x, y);
            let left = x.saturating_sub(radius);
            let right = (x + radius).min(width - 1);
            let top = y.saturating_sub(radius);
            let bottom = (y + radius).min(height - 1);
            if [
                inside(left, y),
                inside(right, y),
                inside(x, top),
                inside(x, bottom),
            ]
            .into_iter()
            .any(|side| side != solid)
            {
                let pixel = (y * width + x) * 4;
                output[pixel..pixel + 4].copy_from_slice(&ink);
            }
        }
    }
    output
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
            view.update_preview(doc.editor, canvas, self.dpi);
        } else {
            view.prepare_raster(doc.path.as_deref());
        }
        repaint(view.surface);
        self.update_image_status();
    }

    pub(super) fn image_hover(
        &mut self,
        surface: Handle,
        point: Option<Point>,
        input: PointerInput,
    ) {
        let dpi = self.dpi;
        if let Some(index) = self.image_index(surface) {
            let doc = &mut self.documents[index];
            let view = doc.image.as_mut().unwrap();
            if let Some(menu) = view.tools.shape_menu_layout(bounds(surface), dpi, view.svg) {
                if let Some(row) = point.and_then(|point| menu.hit(point))
                    && view.tools.shape_menu != Some(row)
                {
                    view.tools.shape_menu = Some(row);
                    repaint(surface);
                }
                return;
            }
            let button = point.and_then(|point| {
                view.tools
                    .at(bounds(surface), dpi, view.svg, view.pdf.is_some(), point)
                    .map(|(button, _)| button)
            });
            let mut changed = view.tools.hover != button;
            view.tools.hover = button;
            let sizing = view
                .tools
                .insertion
                .as_ref()
                .is_some_and(|insertion| insertion.anchor.is_some());
            let point = point
                .filter(|&p| view.canvas(bounds(surface), dpi).has(p))
                .and_then(|point| view.image_position(point, dpi, !sizing));
            if view.has_objects() && view.tools.editing && view.tools.tool == Tool::Select {
                let candidate = point.filter(|&point| {
                    !input.shift
                        && !view
                            .tools
                            .selected
                            .is_some_and(|selection| selection.contains(point))
                });
                let hit =
                    candidate.and_then(|point| view.select_document_object(doc.editor, point, dpi));
                changed |= view.tools.svg_hover != hit;
                view.tools.svg_hover = hit;
            }
            let old_guides = view.tools.guides;
            let old_placement = view
                .tools
                .insertion
                .as_ref()
                .and_then(|item| item.placement);
            let hover = view.align_placement(point, dpi, input.alt);
            changed |= old_guides != view.tools.guides
                || old_placement
                    != view
                        .tools
                        .insertion
                        .as_ref()
                        .and_then(|item| item.placement);
            if view.tools.text.is_some() {
                let text = view.tools.text.as_mut().unwrap();
                changed |= text.hover != hover;
                text.hover = hover;
            }
            if !view.tools.curve.is_empty() {
                changed |= view.tools.curve_hover != hover;
                view.tools.curve_hover = hover;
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
        input: PointerInput,
    ) -> io::Result<bool> {
        let Some(index) = self.image_index(surface) else {
            return Ok(false);
        };
        let doc = &mut self.documents[index];
        let view = doc.image.as_mut().unwrap();
        let area = bounds(surface);
        let force_pan = input.pan;
        view.tools.hover = None;
        let toolbar = (!force_pan)
            .then(|| {
                view.tools
                    .at(area, self.dpi, view.svg, view.pdf.is_some(), point)
            })
            .flatten();
        if view.tools.shape_menu.is_some() {
            let row = view
                .tools
                .shape_menu_layout(area, self.dpi, view.svg)
                .and_then(|menu| menu.hit(point));
            view.tools.dismiss_shape_menu();
            repaint(surface);
            if matches!(toolbar, Some((Button::Shapes, _))) {
                return Ok(false);
            }
            if !force_pan && let Some(row) = row {
                self.choose_image_tool(index, SHAPES[row]);
                return Ok(false);
            }
            if toolbar.is_none() && !force_pan {
                return Ok(false);
            }
        }
        if let Some((button, _)) = toolbar {
            self.image_button(index, button)?;
            return Ok(false);
        }
        if !view.canvas(area, self.dpi).has(point) {
            return Ok(false);
        }
        if !view.tools.editing || view.tools.tool == Tool::Pan || force_pan {
            view.tools.clear_guides();
            view.drag = Some(point);
            return Ok(true);
        }
        if !view.vector_selection() && view.raster.is_none() {
            return Ok(false);
        }
        if let Some((corner, from)) = view.selection_handle_at(point, self.dpi)
            && let Some(size) = view.preview.as_ref().map(|preview| preview.size)
        {
            let target = view.image_rect(view.canvas(area, self.dpi), size, self.dpi);
            let bitmap = view
                .raster
                .as_ref()
                .filter(|_| view.tools.svg_selected.is_none())
                .map(|raster| {
                    let thumb = raster.region_thumbnail(from);
                    let data = raster_pixels(thumb.dimensions(), thumb.into_raw());
                    AlphaBitmap::new(data.width, data.height, &data.bgra)
                })
                .transpose()?;
            view.tools.clear_element_hover();
            view.tools.clear_guides();
            view.prepare_alignment();
            view.tools.selection_resize = Some(SelectionResize {
                corner,
                press: View::image_coordinates(point, target, size),
                from,
                to: from,
                element: view.tools.svg_selected,
                bitmap,
            });
            repaint(surface);
            return Ok(true);
        }
        let sizing = view
            .tools
            .insertion
            .as_ref()
            .is_some_and(|insertion| insertion.anchor.is_some());
        let press = point;
        let Some(point) = view.image_position(point, self.dpi, !sizing) else {
            return Ok(false);
        };
        let point = view
            .align_placement(Some(point), self.dpi, input.alt)
            .unwrap_or(point);
        let tool = view.tools.tool;
        if tool == Tool::Insert {
            self.image_insert_click(index, point)?;
            return Ok(false);
        }
        if tool == Tool::Text {
            self.place_image_text(index, point)?;
            return Ok(false);
        }
        if tool == Tool::Curve {
            if view.tools.curve.last() != Some(&point) {
                view.tools.curve.push(point);
            }
            view.tools.curve_hover = None;
            repaint(surface);
            self.report(i18n::text("image.curve.help"));
            return Ok(false);
        }
        if tool == Tool::Select {
            let marquee = view.has_objects() && input.shift;
            let existing = view
                .tools
                .selected
                .filter(|region| !marquee && region.contains(point));
            let element = if view.has_objects() && !marquee && existing.is_none() {
                view.select_document_object(doc.editor, point, self.dpi)
            } else {
                None
            };
            view.tools.svg_selected = element;
            view.tools.clear_element_hover();
            if marquee || element.is_some() {
                view.tools.selected = None;
            }
            let moving = existing.or_else(|| view.object_bounds(element?));
            let subject = moving.map(|selection| {
                view.prepare_alignment();
                if element.is_some() {
                    selection
                } else {
                    snap::selection_subject(
                        view.tools.objects.as_deref().unwrap_or_default(),
                        selection,
                        !view.vector_selection(),
                    )
                }
            });
            view.tools.selection_drag = Some(SelectionDrag {
                start: point,
                end: point,
                moving,
                subject,
                destination: None,
                element,
                press,
                started: false,
            });
            repaint(surface);
            return Ok(true);
        }
        view.tools.gesture = Some(Gesture {
            tool,
            style: view.tools.style,
            points: vec![point],
        });
        if matches!(tool, Tool::Fill | Tool::Pick)
            || tool == Tool::Eraser
                && (view.svg || view.hit_document_object(doc.editor, point).is_some())
        {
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
        view.tools.clear_curve();
        view.tools.clear_guides();
        view.tools.text = None;
        view.tools.insertion = Some(insertion);
        view.tools.tool = Tool::Insert;
        self.report(i18n::text("image.insert.place"));
        self.prepare_image_edit(index);
        Ok(())
    }

    pub(in crate::app) fn begin_image_text(
        &mut self,
        index: usize,
        input: ui::ImageText,
    ) -> io::Result<()> {
        let view = self.documents[index].image.as_mut().unwrap();
        let Some(size) = view.preview.as_ref().map(|preview| preview.size) else {
            self.report(i18n::text("image.loading"));
            return Ok(());
        };
        let layer = TextLayer::new(&input, view.tools.style.color)?;
        let (preview, size) = layer.preview(size)?;
        view.tools.clear_curve();
        view.tools.clear_guides();
        view.tools.insertion = None;
        view.tools.text = Some(TextPlacement {
            layer,
            preview,
            size,
            hover: None,
        });
        view.tools.tool = Tool::Text;
        self.report(i18n::text("image.text.place"));
        self.prepare_image_edit(index);
        Ok(())
    }

    fn place_image_text(&mut self, index: usize, point: Position) -> io::Result<()> {
        let doc = &mut self.documents[index];
        let view = doc.image.as_mut().unwrap();
        let Some(text) = &view.tools.text else {
            return Ok(());
        };
        let surface = view.surface;
        if view.svg || view.tools.selected.is_none() && view.raster.is_some() {
            let Some(size) = view.preview.as_ref().map(|preview| preview.size) else {
                return Ok(());
            };
            let Some(source) = view.drawing_source(doc.editor) else {
                return Ok(());
            };
            let change = svg_edit::insert_text(&source, size, &text.layer.svg(point))?;
            self.replace_svg(index, &source, change)?;
            self.cancel_image_edit(surface);
        } else if let Some(raster) = &mut view.raster {
            let (x, y) = (point.0 as u32, point.1 as u32);
            let limit = (
                raster.pixels.width().saturating_sub(x),
                raster.pixels.height().saturating_sub(y),
            );
            if limit.0 == 0 || limit.1 == 0 {
                return Ok(());
            }
            let image = text.layer.rasterize(limit)?;
            let changed = raster.insert(x, y, &image, 255, view.tools.selected);
            self.cancel_image_edit(surface);
            if changed {
                self.raster_changed(index)?;
            }
        }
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
        let Some(insertion) = &view.tools.insertion else {
            return Ok(());
        };
        let surface = view.surface;
        if insertion.anchor.is_none() {
            view.tools.insertion.as_mut().unwrap().anchor = Some(if view.svg {
                point
            } else {
                (point.0.floor(), point.1.floor())
            });
            self.report(i18n::text("image.insert.size"));
            repaint(surface);
            return Ok(());
        }
        repaint(surface);
        let Some(region) = insertion.placement else {
            return Ok(());
        };
        let width = (region.high.0 - region.low.0).round().max(1.0) as u32;
        let height = (region.high.1 - region.low.1).round().max(1.0) as u32;
        let object = view.svg || view.tools.selected.is_none() && view.raster.is_some();
        let (sample_w, sample_h) = if object {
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
        if object {
            let Some(preview) = &view.preview else {
                return Ok(());
            };
            let gesture = Gesture {
                tool: Tool::Insert,
                style: view.tools.style,
                points: vec![region.low, region.high],
            };
            let Some(source) = view.drawing_source(doc.editor) else {
                return Ok(());
            };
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
        view.tools.clear_guides();
        repaint(surface);
        self.report("");
        true
    }

    pub(super) fn cancel_image_edit(&mut self, surface: Handle) -> bool {
        let Some(index) = self.image_index(surface) else {
            return false;
        };
        let view = self.documents[index].image.as_mut().unwrap();
        if view.tools.cancel_selection_resize() {
            view.tools.clear_guides();
            repaint(surface);
            return true;
        }
        if self.documents[index]
            .image
            .as_mut()
            .unwrap()
            .tools
            .dismiss_shape_menu()
        {
            repaint(surface);
            return true;
        }
        if self.cancel_image_insert(surface) {
            return true;
        }
        let view = self.documents[index].image.as_mut().unwrap();
        if view.tools.text.take().is_some() {
            view.tools.tool = Tool::Brush;
            view.tools.clear_guides();
            repaint(surface);
            self.report("");
            return true;
        }
        if !view.tools.clear_curve() {
            return false;
        }
        view.tools.clear_guides();
        repaint(surface);
        self.report(i18n::text("image.curve.help"));
        true
    }

    fn finish_image_curve(&mut self, index: usize) -> io::Result<()> {
        let view = self.documents[index].image.as_mut().unwrap();
        if view.tools.curve.len() < 2 {
            return Ok(());
        }
        let gesture = Gesture {
            tool: Tool::Curve,
            style: view.tools.style,
            points: std::mem::take(&mut view.tools.curve),
        };
        view.tools.clear_curve_hover();
        view.tools.clear_guides();
        repaint(view.surface);
        let result = self.apply_image_gesture(index, &gesture);
        if result.is_err() {
            self.documents[index].image.as_mut().unwrap().tools.curve = gesture.points;
        }
        result
    }

    fn choose_image_tool(&mut self, index: usize, tool: Tool) {
        let controls = &mut self.documents[index].image.as_mut().unwrap().tools;
        let previous = controls.tool;
        if previous != tool {
            controls.clear_guides();
            controls.clear_element_selection();
            controls.cancel_selection_resize();
            controls.insertion = None;
            controls.text = None;
            controls.clear_curve();
        }
        controls.tool = tool;
        if SHAPES.contains(&tool) {
            controls.shape = tool;
        }
        if tool == Tool::Curve {
            self.report(i18n::text("image.curve.help"));
        } else if matches!(previous, Tool::Curve | Tool::Insert | Tool::Text) {
            self.report("");
        }
    }

    pub(in crate::app) fn image_move(
        &mut self,
        surface: Handle,
        point: Point,
        input: PointerInput,
    ) {
        let Some(index) = self.image_index(surface) else {
            return;
        };
        let doc = &mut self.documents[index];
        let view = doc.image.as_mut().unwrap();
        if let Some(resize) = &view.tools.selection_resize
            && let Some(size) = view.preview.as_ref().map(|preview| preview.size)
        {
            let target = view.image_rect(view.canvas(bounds(surface), self.dpi), size, self.dpi);
            let pointer = View::image_coordinates(point, target, size);
            let start = resize.corner.point(resize.from);
            let corner = (
                start.0 + pointer.0 - resize.press.0,
                start.1 + pointer.1 - resize.press.1,
            );
            let lock = input.shift;
            let mut guides = Guides::default();
            let mut to = if pointer == resize.press {
                resize.from
            } else {
                resized_frame(
                    resize.from,
                    resize.corner,
                    corner,
                    size,
                    !view.vector_selection(),
                    lock,
                )
            };
            if !lock
                && to != resize.from
                && let Some(scene) = view.alignment_scene(self.dpi, input.alt)
            {
                let fixed = resize.corner.opposite().point(resize.from);
                let (corner, snap) =
                    scene.selection_corner(fixed, resize.corner.point(to), Some(resize.from));
                to = resized_frame(
                    resize.from,
                    resize.corner,
                    corner,
                    size,
                    !view.vector_selection(),
                    false,
                );
                let landed = resize.corner.point(to);
                if (landed.0 - corner.0).abs() <= 0.5 && (landed.1 - corner.1).abs() <= 0.5 {
                    guides = snap;
                }
            }
            cursor(resize.corner.cursor());
            view.tools.selection_resize.as_mut().unwrap().to = to;
            view.tools.guides = guides;
            repaint(surface);
            return;
        }
        let position = view.image_position(point, self.dpi, false);
        if let (Some(position), Some(drag)) = (position, &view.tools.selection_drag) {
            let mut destination = None;
            let mut guides = Guides::default();
            let threshold = (3 * self.dpi / 96).max(1);
            let started = drag.element.is_none()
                || drag.started
                || (point.x - drag.press.x)
                    .abs()
                    .max((point.y - drag.press.y).abs())
                    >= threshold;
            if let (Some(from), Some(subject), Some(scene)) = (
                drag.moving,
                drag.subject,
                view.alignment_scene(self.dpi, input.alt),
            ) && started
                && position != drag.start
            {
                let delta = (position.0 - drag.start.0, position.1 - drag.start.1);
                let (proposed, offset, constraint) = if drag.element.is_some() {
                    let pointer = Region {
                        low: position,
                        high: position,
                    };
                    (snap::offset(subject, delta), delta, pointer)
                } else {
                    let (proposed, offset) =
                        subject.moved(delta, scene.size, !view.vector_selection());
                    (proposed, offset, proposed)
                };
                let (snap, result) = scene.translate(proposed, constraint, Some(from));
                destination = Some(snap::offset(from, (offset.0 + snap.0, offset.1 + snap.1)));
                guides = result;
            }
            let drag = view.tools.selection_drag.as_mut().unwrap();
            drag.end = position;
            drag.destination = destination;
            drag.started = started;
            view.tools.guides = guides;
        } else if let Some(position) = position
            && let Some(gesture) = &view.tools.gesture
        {
            let (position, guides) =
                if SHAPES.contains(&gesture.tool) && gesture.tool != Tool::Curve {
                    view.alignment_scene(self.dpi, input.alt)
                        .map_or((position, Guides::default()), |scene| {
                            scene.corner(gesture.points[0], position)
                        })
                } else {
                    (position, Guides::default())
                };
            view.tools.guides = guides;
            let gesture = view.tools.gesture.as_mut().unwrap();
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
            if view.drag.is_some() {
                view.update_preview(doc.editor, view.canvas(bounds(surface), self.dpi), self.dpi);
            }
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
        view.tools.clear_guides();
        if let Some(resize) = view.tools.selection_resize.take() {
            if resize.from != resize.to {
                self.resize_image_selection(index, resize)?;
            }
            repaint(surface);
            return Ok(());
        }
        if let Some(drag) = view.tools.selection_drag.take() {
            if let Some(element) = drag.element {
                if let (Some(from), Some(to)) = (drag.moving, drag.destination)
                    && from != to
                {
                    let delta = (to.low.0 - from.low.0, to.low.1 - from.low.1);
                    self.edit_selected_element(index, element, Some(delta))?;
                }
                repaint(surface);
                return Ok(());
            }
            let Some(size) = view.preview.as_ref().map(|preview| preview.size) else {
                return Ok(());
            };
            let region = drag.region(size, !view.vector_selection());
            if let (Some(from), Some(to)) = (drag.moving, region)
                && from != to
            {
                self.edit_image_region(index, from, Some(to))?;
            }
            self.documents[index].image.as_mut().unwrap().tools.selected =
                region.and_then(|region| snap::clip_to_canvas(region, size));
            repaint(surface);
            return Ok(());
        }
        let Some(gesture) = view.tools.gesture.take() else {
            return Ok(());
        };
        repaint(surface);
        self.apply_image_gesture(index, &gesture)
    }

    fn edit_selected_element(
        &mut self,
        index: usize,
        element: usize,
        delta: Option<Position>,
    ) -> io::Result<()> {
        let doc = &mut self.documents[index];
        let view = doc.image.as_mut().unwrap();
        if let Some(pdf) = &mut view.pdf {
            let pixels = match delta {
                Some((x, y)) => pdf.transform(
                    &[element],
                    tiny_skia::Transform::from_translate(x as f32, y as f32),
                )?,
                None => pdf.delete(&[element])?,
            };
            if let Some(pixels) = pixels {
                self.pdf_changed(index, pixels, delta.map(|_| element))?;
            }
            return Ok(());
        }
        view.prepare_svg_elements(doc.editor);
        let Some(source) = view.object_source(doc.editor) else {
            return Ok(());
        };
        let Some(change) = view
            .tools
            .svg_elements
            .as_ref()
            .and_then(|elements| elements.change(&source, element, delta))
        else {
            return Ok(());
        };
        self.replace_svg(index, &source, change)?;
        if delta.is_some() {
            let doc = &mut self.documents[index];
            let view = doc.image.as_mut().unwrap();
            view.tools.svg_selected = Some(element);
            view.prepare_svg_elements(doc.editor);
        }
        Ok(())
    }

    fn resize_image_selection(&mut self, index: usize, resize: SelectionResize) -> io::Result<()> {
        let doc = &mut self.documents[index];
        let view = doc.image.as_mut().unwrap();
        if let Some(pdf) = &mut view.pdf {
            let ids = resize
                .element
                .map_or_else(|| pdf.selected(resize.from), |id| vec![id]);
            if let Some(pixels) = pdf.transform(&ids, resize.from.transform_to(resize.to))? {
                self.pdf_changed(index, pixels, resize.element)?;
                if resize.element.is_none() {
                    self.documents[index].image.as_mut().unwrap().tools.selected = Some(resize.to);
                }
            }
        } else if view.svg || resize.element.is_some() {
            view.prepare_svg_elements(doc.editor);
            let Some(source) = view.object_source(doc.editor) else {
                return Ok(());
            };
            let selection = resize.element.map_or(
                svg_edit::Selection::Area(resize.from),
                svg_edit::Selection::Element,
            );
            let change =
                view.tools.svg_elements.as_ref().and_then(|elements| {
                    elements.resize(&source, selection, resize.from, resize.to)
                });
            if let Some(change) = change {
                self.replace_svg(index, &source, change)?;
            }
            let doc = &mut self.documents[index];
            let view = doc.image.as_mut().unwrap();
            if let Some(element) = resize.element {
                view.prepare_svg_elements(doc.editor);
                view.tools.svg_selected = Some(element);
            } else {
                view.tools.selected = Some(resize.to);
            }
        } else if let Some(raster) = &mut view.raster {
            let changed = raster.resize_region(resize.from, resize.to);
            view.tools.selected = Some(resize.to);
            if changed {
                self.raster_changed(index)?;
            }
        }
        Ok(())
    }

    fn reorder_svg_selection(&mut self, index: usize, forward: bool) -> io::Result<()> {
        let doc = &mut self.documents[index];
        let view = doc.image.as_mut().unwrap();
        if !view.has_objects()
            || view.pdf.is_some()
            || view.tools.tool != Tool::Select
            || view.tools.resizing_selection()
        {
            return Ok(());
        }
        let Some(selection) = view.tools.svg_selection() else {
            return Ok(());
        };
        view.prepare_svg_elements(doc.editor);
        let Some(source) = view.object_source(doc.editor) else {
            return Ok(());
        };
        let Some(elements) = &view.tools.svg_elements else {
            return Ok(());
        };
        let Some((change, relocated)) = elements.reorder(&source, selection, forward)? else {
            return Ok(());
        };
        self.replace_svg(index, &source, change)?;
        let doc = &mut self.documents[index];
        let view = doc.image.as_mut().unwrap();
        if let Some(start) = relocated {
            view.prepare_svg_elements(doc.editor);
            view.tools.svg_selected = view
                .tools
                .svg_elements
                .as_ref()
                .and_then(|elements| elements.element_at(start));
        } else if let svg_edit::Selection::Area(region) = selection {
            view.tools.selected = Some(region);
        }
        repaint(view.surface);
        Ok(())
    }

    fn apply_image_gesture(&mut self, index: usize, gesture: &Gesture) -> io::Result<()> {
        let doc = &mut self.documents[index];
        let view = doc.image.as_mut().unwrap();
        if view.svg {
            let Some(size) = view.preview.as_ref().map(|preview| preview.size) else {
                return Ok(());
            };
            let source = editor_text(doc.editor);
            if let Some(change) = svg_edit::apply(&source, size, gesture, None)? {
                self.replace_svg(index, &source, change)?;
            }
        } else if view.raster.is_some() {
            let (x, y) = (gesture.points[0].0 as u32, gesture.points[0].1 as u32);
            if view.tools.selected.is_none() {
                let change = match gesture.tool {
                    Tool::Rectangle | Tool::Ellipse | Tool::Line | Tool::Curve => {
                        let source = view.drawing_source(doc.editor).unwrap();
                        let size = view.preview.as_ref().unwrap().size;
                        svg_edit::apply(&source, size, gesture, None)?
                            .map(|change| (source, change))
                    }
                    Tool::Fill | Tool::Eraser => {
                        let hit = view.hit_document_object(doc.editor, gesture.points[0]);
                        hit.and_then(|id| {
                            let source = view.object_source(doc.editor)?;
                            let elements = view.tools.svg_elements.as_ref()?;
                            let change = if gesture.tool == Tool::Fill {
                                elements.recolor(&source, id, gesture.style.color)?
                            } else {
                                elements.change(&source, id, None)?
                            };
                            Some((source, change))
                        })
                    }
                    _ => None,
                };
                if let Some((source, change)) = change {
                    return self.replace_svg(index, &source, change);
                }
            }
            let raster = view.raster.as_mut().unwrap();
            let changed = match gesture.tool {
                Tool::Fill => raster.fill(x, y, gesture.style.color, view.tools.selected),
                Tool::Pick => {
                    view.tools.style.color = raster.sample(x, y)?;
                    false
                }
                _ => raster.draw(gesture, view.tools.selected),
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
        if let Some(pdf) = &mut view.pdf {
            let ids = pdf.selected(from);
            let pixels = match to {
                Some(to) => pdf.transform(&ids, from.transform_to(to))?,
                None => pdf.delete(&ids)?,
            };
            if let Some(pixels) = pixels {
                self.pdf_changed(index, pixels, None)?;
            }
        } else if view.svg {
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
        if let Some(raster) = self.documents[index]
            .image
            .as_mut()
            .and_then(|view| view.raster.as_mut())
        {
            let mut updated = source.to_owned();
            updated.replace_range(change.range, &change.replacement);
            if raster.replace_layers(updated)? {
                self.raster_changed(index)?;
            }
            return Ok(());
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

    fn pdf_changed(
        &mut self,
        index: usize,
        pixels: Pixels,
        element: Option<usize>,
    ) -> io::Result<()> {
        let doc = &mut self.documents[index];
        let view = doc.image.as_mut().unwrap();
        doc.revision = doc.revision.wrapping_add(1);
        view.tools.clear_element_selection();
        view.tools.svg_selected = element.filter(|id| view.object_bounds(*id).is_some());
        view.tools.selected = None;
        view.pending = None;
        view.failed = false;
        let result = view.set_preview(pixels);
        if result.is_ok() {
            view.update_tile(view.canvas(bounds(view.surface), self.dpi), self.dpi);
        }
        repaint(view.surface);
        self.update_document_dirty(index);
        self.update_status();
        self.queue_session_save();
        result
    }

    fn raster_changed(&mut self, index: usize) -> io::Result<()> {
        let doc = &mut self.documents[index];
        let view = doc.image.as_mut().unwrap();
        doc.dirty = view.raster.as_ref().unwrap().dirty();
        doc.revision = doc.revision.wrapping_add(1);
        view.tools.invalidate_layer_selection();
        let result = view.refresh_raster();
        self.refresh_tab();
        self.update_status();
        self.queue_session_save();
        result
    }

    fn image_history(&mut self, index: usize, redo: bool) -> io::Result<()> {
        let view = self.documents[index].image.as_ref().unwrap();
        if view.tools.text.is_some() {
            self.cancel_image_edit(view.surface);
        }
        let doc = &mut self.documents[index];
        let view = doc.image.as_mut().unwrap();
        view.tools.gesture = None;
        view.tools.clear_curve();
        view.tools.clear_guides();
        view.tools.clear_element_selection();
        view.tools.dismiss_shape_menu();
        view.tools.cancel_selection_resize();
        view.tools.selection_drag = None;
        view.tools.selected = None;
        repaint(view.surface);
        if let Some(pdf) = &mut view.pdf {
            if let Some(pixels) = pdf.history(redo)? {
                self.pdf_changed(index, pixels, None)?;
            }
        } else if view.svg {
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

    fn choose_image_size(&mut self, index: usize) -> io::Result<()> {
        let doc = &self.documents[index];
        let view = doc.image.as_ref().unwrap();
        let svg = view.svg;
        let source = svg.then(|| editor_text(doc.editor));
        let size = if let Some(source) = &source {
            view.preview
                .as_ref()
                .filter(|preview| preview.svg_tree.is_some())
                .map(|preview| Ok(preview.size))
                .unwrap_or_else(|| parse_svg(source).map(|tree| svg_size(&tree)))?
        } else if let Some(raster) = &view.raster {
            (
                f64::from(raster.pixels.width()),
                f64::from(raster.pixels.height()),
            )
        } else {
            self.report(i18n::text("image.loading"));
            return Ok(());
        };
        let current = (
            size.0.round().max(1.0) as u32,
            size.1.round().max(1.0) as u32,
        );
        let Some(requested) = ui::image_size_dialog(self.window, current, svg)? else {
            return Ok(());
        };
        if requested == current {
            return Ok(());
        }
        let surface = view.surface;
        if let Some(source) = &source {
            let change = svg_edit::resize(source, size, requested)?;
            self.replace_svg(index, source, change)?;
        } else if !self.documents[index]
            .image
            .as_mut()
            .unwrap()
            .raster
            .as_mut()
            .is_some_and(|raster| raster.resize(requested.0, requested.1))
        {
            return Ok(());
        }
        self.cancel_image_edit(surface);
        let view = self.documents[index].image.as_mut().unwrap();
        view.tools.selected = None;
        view.tools.selection_drag = None;
        view.reset_zoom();
        if svg {
            view.preview = None;
            repaint(surface);
            self.update_image_status();
        } else {
            self.raster_changed(index)?;
        }
        Ok(())
    }

    fn edit_selected_text(&mut self, index: usize) -> io::Result<()> {
        let doc = &self.documents[index];
        let view = doc.image.as_ref().unwrap();
        let Some(id) = view.selected_text() else {
            return Ok(());
        };
        let multiline = view.pdf.is_none();
        let value = if let Some(pdf) = &view.pdf {
            pdf.text(id)?
        } else {
            let Some(source) = view.object_source(doc.editor) else {
                return Ok(());
            };
            let Some(value) = view
                .tools
                .svg_elements
                .as_ref()
                .and_then(|elements| elements.text(&source, id))
            else {
                return Ok(());
            };
            value
        };
        let Some(updated) = ui::edit_image_text_dialog(self.window, value.clone(), multiline)?
        else {
            return Ok(());
        };
        if updated == value {
            return Ok(());
        }
        let doc = &mut self.documents[index];
        let view = doc.image.as_mut().unwrap();
        if let Some(pdf) = &mut view.pdf {
            if let Some(pixels) = pdf.replace_text(id, &updated)? {
                self.pdf_changed(index, pixels, (!updated.is_empty()).then_some(id))?;
            }
        } else {
            let Some(source) = view.object_source(doc.editor) else {
                return Ok(());
            };
            if let Some(change) = view
                .tools
                .svg_elements
                .as_ref()
                .and_then(|elements| elements.replace_text(&source, id, &updated))
            {
                self.change_svg_text(index, id, &source, change)?;
            }
        }
        Ok(())
    }

    fn change_svg_text(
        &mut self,
        index: usize,
        id: usize,
        source: &str,
        change: svg_edit::Change,
    ) -> io::Result<()> {
        self.replace_svg(index, source, change)?;
        let doc = &mut self.documents[index];
        let view = doc.image.as_mut().unwrap();
        view.prepare_svg_elements(doc.editor);
        view.tools.svg_selected = view.object_bounds(id).map(|_| id);
        repaint(view.surface);
        Ok(())
    }

    fn recolor_selected_object(
        &mut self,
        index: usize,
        id: usize,
        color: Rgba<u8>,
    ) -> io::Result<()> {
        let doc = &mut self.documents[index];
        let view = doc.image.as_mut().unwrap();
        if let Some(pdf) = &mut view.pdf {
            let pixels = pdf.recolor(id, color)?;
            self.pdf_changed(index, pixels, Some(id))?;
        } else {
            let Some(source) = view.object_source(doc.editor) else {
                return Ok(());
            };
            if let Some(change) = view
                .tools
                .svg_elements
                .as_ref()
                .and_then(|elements| elements.recolor(&source, id, color))
            {
                self.change_svg_text(index, id, &source, change)?;
            }
        }
        Ok(())
    }

    fn image_button(&mut self, index: usize, button: Button) -> io::Result<()> {
        let view = self.documents[index].image.as_mut().unwrap();
        if view.tool_disabled(button) {
            return Ok(());
        }
        match button {
            Button::Toggle => {
                view.tools.editing = !view.tools.editing;
                view.tools.gesture = None;
                view.tools.selection_drag = None;
                view.tools.cancel_selection_resize();
                view.tools.hover = None;
                view.tools.clear_curve();
                view.tools.clear_guides();
                view.tools.clear_element_selection();
                view.tools.dismiss_shape_menu();
                let canceled = view.tools.insertion.take().is_some();
                let canceled = view.tools.text.take().is_some() || canceled;
                if canceled {
                    view.tools.tool = Tool::Brush;
                }
                view.failed = false;
                if canceled || view.tools.tool == Tool::Curve {
                    let status = if view.tools.editing && view.tools.tool == Tool::Curve {
                        i18n::text("image.curve.help")
                    } else {
                        ""
                    };
                    self.report(status);
                }
            }
            Button::Shapes => {
                if !view.tools.dismiss_shape_menu() {
                    view.tools.shape_menu =
                        SHAPES.iter().position(|&tool| view.tools.shape == tool);
                    if view
                        .tools
                        .shape_menu_layout(bounds(view.surface), self.dpi, view.svg)
                        .is_none()
                    {
                        view.tools.dismiss_shape_menu();
                    }
                }
                view.tools.clear_guides();
                repaint(view.surface);
                return Ok(());
            }
            Button::Tool(Tool::Insert) => {
                return self
                    .open_media_picker(media_picker::Target::Image(self.documents[index].editor));
            }
            Button::Tool(Tool::Text) => {
                if view.preview.is_none() || !view.svg && view.raster.is_none() {
                    self.report(i18n::text("image.loading"));
                    return Ok(());
                }
                if let Some(input) = ui::image_text_dialog(self.window, &text_insert::families())? {
                    self.begin_image_text(index, input)?;
                }
                return Ok(());
            }
            Button::Tool(tool) => {
                self.choose_image_tool(index, tool);
            }
            Button::Resize => return self.choose_image_size(index),
            Button::BringForward | Button::SendBackward => {
                return self.reorder_svg_selection(index, button == Button::BringForward);
            }
            Button::EditText => return self.edit_selected_text(index),
            Button::PreviousPage | Button::NextPage => {
                let step = if button == Button::NextPage { 1 } else { -1 };
                if let Some(pixels) = view.pdf.as_mut().unwrap().navigate(step)? {
                    view.reset_zoom();
                    return self.pdf_changed(index, pixels, None);
                }
                return Ok(());
            }
            Button::Color => {
                let color = view.selected_color().unwrap_or(view.tools.style.color);
                if let Some(id) = view.color_target() {
                    let surface = view.surface;
                    let revision = self.documents[index].revision;
                    picker::open_for_text(self.window, surface, color, self.dpi, move |color| {
                        with_app(|app| {
                            if let Some(index) = app.image_index(surface)
                                && app.documents[index].revision == revision
                                && app.documents[index]
                                    .image
                                    .as_ref()
                                    .and_then(View::color_target)
                                    == Some(id)
                                && let Err(error) = app.recolor_selected_object(index, id, color)
                            {
                                app.show_error(error);
                            }
                        });
                    })?;
                } else {
                    picker::open(self.window, view.surface, color, self.dpi)?;
                }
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
            if (view.pdf.is_none() || view.tools.editing)
                && let Err(error) = self.image_history(index, key == 0x59 || shift)
            {
                self.show_error(error);
            }
            return true;
        }
        if ctrl {
            return false;
        }
        if let Some(active) = view.tools.shape_menu {
            match key {
                0x1b | 0x47 => {
                    view.tools.dismiss_shape_menu();
                }
                13 | 0x20 => {
                    view.tools.dismiss_shape_menu();
                    self.choose_image_tool(index, SHAPES[active]);
                }
                0x26 => view.tools.shape_menu = Some((active + SHAPES.len() - 1) % SHAPES.len()),
                0x28 => view.tools.shape_menu = Some((active + 1) % SHAPES.len()),
                0x24 => view.tools.shape_menu = Some(0),
                0x23 => view.tools.shape_menu = Some(SHAPES.len() - 1),
                _ => {
                    view.tools.dismiss_shape_menu();
                    repaint(surface);
                    return false;
                }
            }
            repaint(surface);
            return true;
        }
        let button = match key {
            0x45 => Button::Toggle,
            0x21 if view.pdf.is_some() => Button::PreviousPage,
            0x22 if view.pdf.is_some() => Button::NextPage,
            _ if !view.tools.editing => return false,
            0x1b if view.tools.resizing_selection() => return self.cancel_image_edit(surface),
            0x1b if view.tools.insertion.is_some()
                || view.tools.text.is_some()
                || !view.tools.curve.is_empty() =>
            {
                return self.cancel_image_edit(surface);
            }
            0x1b => {
                view.tools.gesture = None;
                view.tools.selection_drag = None;
                view.tools.selected = None;
                view.tools.clear_element_selection();
                view.tools.clear_guides();
                repaint(surface);
                self.report("");
                return true;
            }
            13 if view.tools.tool == Tool::Curve => {
                if let Err(error) = self.finish_image_curve(index) {
                    self.show_error(error);
                }
                return true;
            }
            8 if view.tools.tool == Tool::Curve => {
                view.tools.curve.pop();
                view.tools.clear_curve_hover();
                repaint(surface);
                return true;
            }
            0x25..=0x28 | 0x2e
                if view.has_objects()
                    && view.tools.tool == Tool::Select
                    && view.tools.svg_selected.is_some()
                    && view.tools.selection_drag.is_none()
                    && !view.tools.resizing_selection() =>
            {
                let element = view.tools.svg_selected.unwrap();
                let step = if shift { 10.0 } else { 1.0 };
                let delta = match key {
                    0x25 => Some((-step, 0.0)),
                    0x26 => Some((0.0, -step)),
                    0x27 => Some((step, 0.0)),
                    0x28 => Some((0.0, step)),
                    _ => None,
                };
                if let Err(error) = self.edit_selected_element(index, element, delta) {
                    self.show_error(error);
                }
                repaint(surface);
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
            0x71 if view.selected_text().is_some() => Button::EditText,
            0x43 => Button::Color,
            0x48 => Button::Tool(Tool::Pan),
            _ if view.pdf.is_some() => return false,
            0x21 if view.has_objects() && view.tools.tool == Tool::Select => Button::BringForward,
            0x22 if view.has_objects() && view.tools.tool == Tool::Select => Button::SendBackward,
            0x47 => Button::Shapes,
            0x42 => Button::Tool(Tool::Brush),
            0x44 => Button::Tool(Tool::Dots),
            0x4c => Button::Tool(Tool::Line),
            0x56 => Button::Tool(Tool::Curve),
            0x4e => Button::Resize,
            0x52 => Button::Tool(Tool::Rectangle),
            0x4f => Button::Tool(Tool::Ellipse),
            0x46 => Button::Tool(Tool::Fill),
            0x58 => Button::Tool(Tool::Eraser),
            0x49 => Button::Tool(Tool::Insert),
            0x54 => Button::Tool(Tool::Text),
            0xdb => Button::Smaller,
            0xdd => Button::Bigger,
            _ => return false,
        };
        if let Err(error) = self.image_button(index, button) {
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

#[cfg(test)]
impl App {
    pub(in crate::app) fn verify_selection_resize(&mut self, surface: Handle) -> io::Result<()> {
        let index = self.image_index(surface).unwrap();
        let view = self.documents[index].image.as_ref().unwrap();
        let size = view.preview.as_ref().unwrap().size;
        let frame = view.selection_frame(size).expect("a selected region");
        let target = view.image_rect(view.canvas(bounds(surface), self.dpi), size, self.dpi);
        let handle = View::handle_rect(frame, CORNERS[3], target, size, self.dpi);
        let press = Point {
            x: handle.left + handle.width() / 2,
            y: handle.top + handle.height() / 2,
        };
        let end = Point {
            x: press.x - 18,
            y: press.y - 24,
        };
        for cancel in [true, false] {
            assert!(self.image_down(surface, press, Default::default())?);
            self.image_move(surface, end, Default::default());
            let view = self.documents[index].image.as_ref().unwrap();
            assert_ne!(view.tools.selection_resize.as_ref().unwrap().to, frame);
            assert!(!self.documents[index].modified());
            if cancel {
                assert!(self.keyboard_image(surface, 0x1b, false, false, false));
                assert!(
                    self.documents[index]
                        .image
                        .as_ref()
                        .unwrap()
                        .tools
                        .selection_resize
                        .is_none()
                );
            } else {
                self.image_up(surface)?;
            }
        }
        assert!(self.documents[index].modified());
        assert!(self.keyboard_image(surface, 0x5a, true, false, false));
        assert!(!self.documents[index].modified());
        Ok(())
    }

    pub(in crate::app) fn verify_image_shape_menu(&mut self, surface: Handle) -> io::Result<()> {
        let index = self.image_index(surface).unwrap();
        let area = bounds(surface);
        let menu_button = {
            let view = self.documents[index].image.as_ref().unwrap();
            let mut button = None;
            view.tools.layout(
                area,
                self.dpi,
                view.svg,
                view.pdf.is_some(),
                |item, rect| {
                    if item == Button::Shapes {
                        button = Some(Point {
                            x: rect.left + rect.width() / 2,
                            y: rect.top + rect.height() / 2,
                        });
                    }
                },
            );
            button.unwrap()
        };
        let palette = PAINT.get().unwrap();
        let draw = |app: &App, point| {
            rendered_pixel(point, |dc| {
                fill(dc, area, palette.background);
                app.documents[index]
                    .image
                    .as_ref()
                    .unwrap()
                    .paint(dc, area, palette);
            })
        };
        assert!(!self.image_down(surface, menu_button, Default::default())?);
        let menu = self.documents[index]
            .image
            .as_ref()
            .unwrap()
            .tools
            .shape_menu_layout(
                area,
                self.dpi,
                self.documents[index].image.as_ref().unwrap().svg,
            )
            .expect("menu opens under the tool button");
        let sample = Point {
            x: menu.rect.right - menu.padding - 2,
            y: menu.row(0).top + 6,
        };
        assert_eq!(draw(self, sample)?, palette.menu_rgb);
        assert!(!self.image_down(surface, menu_button, Default::default())?);
        assert!(
            self.documents[index]
                .image
                .as_ref()
                .unwrap()
                .tools
                .shape_menu
                .is_none()
        );
        let restored = draw(self, sample)?;
        assert_ne!(restored, palette.menu_rgb);
        assert!(self.keyboard_image(surface, 0x47, false, false, false));
        assert!(self.keyboard_image(surface, 0x28, false, false, false));
        assert!(self.keyboard_image(surface, 13, false, false, false));
        let tool = self.documents[index].image.as_ref().unwrap().tools.tool;
        assert!(tool == Tool::Ellipse);
        assert!(self.keyboard_image(surface, 0x42, false, false, false));
        Ok(())
    }
}

#[cfg(test)]
fn with_shift_held<T>(run: impl FnOnce() -> T) -> T {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetKeyboardState(state: *mut u8) -> i32;
        fn SetKeyboardState(state: *const u8) -> i32;
    }

    struct Restore([u8; 256]);

    impl Drop for Restore {
        fn drop(&mut self) {
            unsafe { SetKeyboardState(self.0.as_ptr()) };
        }
    }

    let mut previous = [0; 256];
    assert_ne!(unsafe { GetKeyboardState(previous.as_mut_ptr()) }, 0);
    let _restore = Restore(previous);
    let mut held = previous;
    held[0x10] |= 0x80;
    assert_ne!(unsafe { SetKeyboardState(held.as_ptr()) }, 0);
    assert!(unsafe { GetKeyState(0x10) < 0 });
    run()
}

#[cfg(test)]
#[test]
fn native_raster_objects_remain_selectable_after_reopening() -> io::Result<()> {
    let _ole = Ole::init()?;
    let class = "MakerRasterLayersTest";
    setup(class, window_proc)?;
    chrome::register()?;
    terminal::register()?;
    let window = main_window(class)?;
    let mut app = App::new(window)?;
    app.detached = true;
    let folder = std::env::temp_dir().join(format!("maker-raster-objects-{}", std::process::id()));
    fs::create_dir(&folder)?;
    let path = folder.join("objects.png");
    let result = (|| -> io::Result<()> {
        let raster = Raster::new(RgbaImage::from_pixel(160, 120, Rgba([255; 4])), false);
        app.add_raster_draft(Some(path.clone()), "objects.png".into(), raster)?;
        let index = app.active.unwrap();
        let surface = app.documents[index].image.as_ref().unwrap().surface;
        assert!(app.keyboard_image(surface, 0x45, false, false, false));
        let style = Style {
            color: Rgba([175, 25, 90, 255]),
            solid: true,
            ..Default::default()
        };
        let at = |app: &App, (x, y): Position| {
            let view = app.documents[app.active.unwrap()].image.as_ref().unwrap();
            let size = view.preview.as_ref().unwrap().size;
            let area = view.canvas(bounds(view.surface), app.dpi);
            let target = view.image_rect(area, size, app.dpi);
            Point {
                x: target.left + (x * target.width() as f64 / size.0).round() as i32,
                y: target.top + (y * target.height() as f64 / size.1).round() as i32,
            }
        };
        app.apply_image_gesture(
            index,
            &Gesture {
                tool: Tool::Rectangle,
                style,
                points: vec![(8.0, 8.0), (35.0, 35.0)],
            },
        )?;
        app.begin_image_text(
            index,
            ui::ImageText {
                value: "Before".into(),
                family: "Arial".into(),
                size: 16,
                weight: 700,
            },
        )?;
        assert!(!app.image_down(surface, at(&app, (65.0, 30.0)), Default::default())?);
        assert!(app.save_document(index, false)?);
        app.remove_document(index, false);
        app.open_path(&path)?;
        let index = app.active.unwrap();
        let surface = app.documents[index].image.as_ref().unwrap().surface;
        assert!(app.keyboard_image(surface, 0x45, false, false, false));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while app.documents[index]
            .image
            .as_ref()
            .unwrap()
            .raster
            .is_none()
        {
            assert!(
                std::time::Instant::now() < deadline,
                "image editing data did not load"
            );
            app.complete_image(surface);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(app.keyboard_image(surface, 0x4d, false, false, false));
        let point = at(&app, (20.0, 20.0));
        app.image_hover(surface, Some(point), Default::default());
        assert!(with_shift_held(|| app.image_down(
            surface,
            point,
            Default::default()
        ))?);
        app.image_up(surface)?;
        let view = app.documents[index].image.as_ref().unwrap();
        let id = view.tools.svg_selected.unwrap();
        assert_eq!(view.selected_color(), Some(style.color));
        let before = view.object_bounds(id).unwrap();
        assert!(app.keyboard_image(surface, 0x27, false, true, false));
        assert!(
            app.documents[index]
                .image
                .as_ref()
                .unwrap()
                .object_bounds(id)
                .unwrap()
                .low
                .0
                > before.low.0
        );
        app.recolor_selected_object(index, id, Rgba([36, 172, 100, 255]))?;
        assert!(app.save_document(index, false)?);
        let stored = project::open(&path)?;
        let source = stored.layer_source().unwrap();
        let elements = svg_edit::Elements::new(&source);
        assert_eq!(elements.text(&source, 0).as_deref(), Some("Before"));
        assert_eq!(elements.element_color(id), Some(Rgba([36, 172, 100, 255])));
        Ok(())
    })();
    unsafe { DestroyWindow(window) };
    if path.exists() {
        fs::remove_file(&path)?;
    }
    let data = folder.join(".maker/image/objects.png");
    if data.is_dir() {
        for file in fs::read_dir(&data)? {
            fs::remove_file(file?.path())?;
        }
        fs::remove_dir(data)?;
        fs::remove_dir(folder.join(".maker/image"))?;
        fs::remove_dir(folder.join(".maker"))?;
    }
    fs::remove_dir(folder)?;
    result
}

#[cfg(test)]
#[test]
fn native_pdf_tab_selects_saves_and_reopens_objects() -> io::Result<()> {
    let _ole = Ole::init()?;
    let class = "MakerPdfEditorTest";
    setup(class, window_proc)?;
    chrome::register()?;
    terminal::register()?;
    let window = main_window(class)?;
    let mut app = App::new(window)?;
    app.detached = true;
    let path = std::env::temp_dir().join(format!("maker-native-pdf-{}.PDF", std::process::id()));
    fs::write(&path, pdf::test_pdf()?)?;
    let result = (|| -> io::Result<()> {
        app.open_path(&path)?;
        let index = app.active.unwrap();
        let view = app.documents[index].image.as_ref().unwrap();
        let surface = view.surface;
        assert!(!view.tools.editing);
        let center = |rect: Rect| Point {
            x: (rect.left + rect.right) / 2,
            y: (rect.top + rect.bottom) / 2,
        };
        let button_point = |app: &App, wanted| {
            let view = app.documents[index].image.as_ref().unwrap();
            let mut point = None;
            view.tools
                .layout(bounds(surface), app.dpi, false, true, |button, rect| {
                    if button == wanted {
                        point = Some(center(rect));
                    }
                });
            point
        };
        assert!(button_point(&app, Button::Tool(Tool::Select)).is_none());
        let original = view.object_bounds(0).unwrap();
        let size = view.preview.as_ref().unwrap().size;
        let target = view.image_rect(view.canvas(bounds(surface), app.dpi), size, app.dpi);
        let point = center(View::region_rect(original, target, size));
        app.image_hover(surface, Some(point), Default::default());
        assert!(app.image_down(surface, point, Default::default())?);
        let view = app.documents[index].image.as_ref().unwrap();
        assert!(view.drag.is_some());
        assert_eq!(view.tools.svg_hover, None);
        assert_eq!(view.selected_text(), None);
        app.image_up(surface)?;
        assert!(!app.documents[index].modified());
        let next = button_point(&app, Button::NextPage).unwrap();
        assert!(!app.image_down(surface, next, Default::default())?);
        assert_eq!(app.documents[index].pdf().unwrap().page(), 1);
        assert!(app.keyboard_image(surface, 0x21, false, false, false));
        assert_eq!(app.documents[index].pdf().unwrap().page(), 0);
        let edit = button_point(&app, Button::Toggle).unwrap();
        assert!(!app.image_down(surface, edit, Default::default())?);
        let view = app.documents[index].image.as_ref().unwrap();
        assert!(view.tools.editing);
        assert!(view.tools.tool == Tool::Select);
        let target = view.image_rect(view.canvas(bounds(surface), app.dpi), size, app.dpi);
        let point = center(View::region_rect(original, target, size));
        let marquee = PointerInput::from_mouse(MK_SHIFT, false);
        app.image_hover(surface, Some(point), marquee);
        assert_eq!(
            app.documents[index].image.as_ref().unwrap().tools.svg_hover,
            None
        );
        assert!(app.image_down(surface, point, marquee)?);
        app.image_up(surface)?;
        assert_eq!(
            app.documents[index].image.as_ref().unwrap().selected_text(),
            None
        );
        with_shift_held(|| app.image_hover(surface, Some(point), Default::default()));
        assert_eq!(
            app.documents[index].image.as_ref().unwrap().tools.svg_hover,
            Some(0)
        );
        assert!(with_shift_held(|| app.image_down(
            surface,
            point,
            Default::default()
        ))?);
        app.image_up(surface)?;
        assert_eq!(
            app.documents[index].image.as_ref().unwrap().selected_text(),
            Some(0)
        );
        assert!(app.keyboard_image(surface, 0x27, false, true, false));
        let moved = app.documents[index]
            .image
            .as_ref()
            .unwrap()
            .object_bounds(0)
            .unwrap();
        assert!(moved.low.0 > original.low.0);
        assert!(app.documents[index].modified());
        app.recolor_selected_object(index, 0, Rgba([50, 20, 120, 190]))?;
        assert!(app.keyboard_image(surface, 0x45, false, false, false));
        assert!(app.keyboard_image(surface, 0x5a, true, false, false));
        assert_eq!(
            app.documents[index].pdf().unwrap().color(0),
            Some(Rgba([50, 20, 120, 190]))
        );
        assert!(app.keyboard_image(surface, 0x22, false, false, false));
        assert_eq!(app.documents[index].pdf().unwrap().page(), 1);
        assert!(app.save_document(index, false)?);
        assert!(!app.documents[index].modified());
        let mut reopened = pdf::Document::open(fs::read(&path)?, false, 0)?;
        reopened.render()?;
        assert_eq!(reopened.text(0)?, "Before");
        assert_eq!(reopened.color(0), Some(Rgba([50, 20, 120, 190])));
        assert!((reopened.bounds(0).unwrap().low.0 - moved.low.0).abs() < 0.01);
        assert_eq!(reopened.pages(), 2);
        Ok(())
    })();
    unsafe { DestroyWindow(window) };
    let cleanup = fs::remove_file(path);
    result.and(cleanup)
}

#[cfg(test)]
#[test]
fn selection_resize_keeps_opposite_corner_and_optional_aspect_ratio() {
    let from = Region::between((20.0, 30.0), (60.0, 50.0)).unwrap();
    let down_right = CORNERS[3];
    let to = resized_frame(from, down_right, (100.0, 90.0), (120.0, 110.0), true, false);
    assert_eq!(to.low, from.low);
    assert_eq!(to.high, (100.0, 90.0));
    let locked = resized_frame(
        from,
        down_right,
        (170.0, 140.0),
        (120.0, 110.0),
        false,
        true,
    );
    let (width, height) = locked.size();
    assert_eq!(locked.low, from.low);
    assert_eq!(width / height, 2.0);
    assert_eq!(locked.high.0, 120.0);
    let crossed = resized_frame(from, CORNERS[0], (70.0, 70.0), (120.0, 110.0), true, false);
    assert_eq!(crossed.high, from.high);
    assert_eq!(crossed.size(), (1.0, 1.0));
}

#[cfg(test)]
#[test]
fn svg_outline_follows_painted_shape_edges() {
    let mut mask = tiny_skia::Pixmap::new(32, 32).unwrap();
    let path = tiny_skia::PathBuilder::from_circle(16.0, 16.0, 8.0).unwrap();
    mask.fill_path(
        &path,
        &tiny_skia::Paint::default(),
        tiny_skia::FillRule::Winding,
        tiny_skia::Transform::identity(),
        None,
    );
    let outline = element_outline(&mask, 1, 0x00ff8800);
    let alpha = |x: usize, y: usize| outline[(y * 32 + x) * 4 + 3];
    assert_eq!(alpha(16, 16), 0);
    assert_eq!(alpha(8, 8), 0);
    assert!((23..=24).any(|x| alpha(x, 16) != 0));
}

#[cfg(test)]
#[test]
fn curve_preview_uses_the_hovered_point_without_adding_it_to_the_draft() {
    let start = (8.0, 24.0);
    let middle = (24.0, 8.0);
    let next = (41.0, 24.0);
    let mut tools = Controls {
        tool: Tool::Curve,
        curve: vec![start, middle],
        curve_hover: Some(next),
        ..Controls::default()
    };
    let preview = tools.curve_preview().unwrap();
    assert_eq!(preview.points, [start, middle, next]);
    assert_eq!(tools.curve, [start, middle]);
    let mut bitmap = tiny_skia::Pixmap::new(48, 32).unwrap();
    preview.draw(&mut bitmap, tiny_skia::Transform::identity(), true);
    for (x, y) in preview.points {
        assert_ne!(bitmap.pixel(x as u32, y as u32).unwrap().alpha(), 0);
    }
    tools.clear_curve_hover();
    assert_eq!(tools.curve_preview().unwrap().points, [start, middle]);
}
