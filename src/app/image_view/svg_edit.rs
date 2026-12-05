use super::{
    edit::{self, Gesture, Position, Tool, curve_segments},
    *,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{Rgba, RgbaImage};
use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
    ops::Range,
};

pub(super) struct Change {
    pub range: Range<usize>,
    pub replacement: String,
}

fn color(style: edit::Style) -> (String, f64) {
    let [r, g, b, a] = style.color.0;
    (format!("#{r:02x}{g:02x}{b:02x}"), f64::from(a) / 255.0)
}

fn svg_shape(gesture: &Gesture) -> Option<String> {
    let (color, opacity) = color(gesture.style);
    let width = gesture.style.width;
    let ((x1, y1), (x2, y2)) = gesture.ends();
    let fill = format!("fill=\"{color}\" fill-opacity=\"{opacity:.4}\"");
    let stroke = format!(
        "fill=\"none\" stroke=\"{color}\" stroke-opacity=\"{opacity:.4}\" stroke-width=\"{width}\" stroke-linecap=\"round\" stroke-linejoin=\"round\""
    );
    Some(match gesture.tool {
        Tool::Brush | Tool::Line if gesture.points.iter().all(|&point| point == (x1, y1)) => {
            format!(
                "<circle cx=\"{x1:.3}\" cy=\"{y1:.3}\" r=\"{}\" {fill}/>",
                f64::from(width) / 2.0
            )
        }
        Tool::Line => {
            format!("<line x1=\"{x1:.3}\" y1=\"{y1:.3}\" x2=\"{x2:.3}\" y2=\"{y2:.3}\" {stroke}/>")
        }
        Tool::Brush => {
            let mut path = format!("M{x1:.3},{y1:.3}");
            for &(x, y) in &gesture.points[1..] {
                let _ = write!(path, " L{x:.3},{y:.3}");
            }
            format!("<path d=\"{path}\" {stroke}/>")
        }
        Tool::Curve if gesture.points.len() > 1 => {
            let mut path = format!("M{x1:.6},{y1:.6}");
            for [(ax, ay), (bx, by), (x, y)] in curve_segments(&gesture.points) {
                let _ = write!(path, " C{ax:.6},{ay:.6} {bx:.6},{by:.6} {x:.6},{y:.6}");
            }
            format!("<path d=\"{path}\" {stroke}/>")
        }
        Tool::Dots => {
            let mut path = String::new();
            for (x, y) in gesture.dots() {
                let x = x * width as i32;
                let y = y * width as i32;
                let _ = write!(path, "M{x},{y}h{width}v{width}h-{width}z ");
            }
            format!(
                "<path d=\"{}\" shape-rendering=\"crispEdges\" {fill}/>",
                path.trim_end()
            )
        }
        Tool::Rectangle | Tool::Ellipse => {
            let ((left, top), (right, bottom)) = gesture.box_bounds();
            let (w, h) = (right - left, bottom - top);
            if w <= 0.0 || h <= 0.0 {
                return None;
            }
            let paint = if gesture.style.solid { fill } else { stroke };
            if gesture.tool == Tool::Rectangle {
                format!(
                    "<rect x=\"{left:.3}\" y=\"{top:.3}\" width=\"{w:.3}\" height=\"{h:.3}\" {paint}/>"
                )
            } else {
                let (rx, ry) = (w / 2.0, h / 2.0);
                format!(
                    "<ellipse cx=\"{:.3}\" cy=\"{:.3}\" rx=\"{rx:.3}\" ry=\"{ry:.3}\" {paint}/>",
                    left + rx,
                    top + ry
                )
            }
        }
        _ => return None,
    })
}

fn opening_end(source: &str, start: usize) -> usize {
    let mut quote = None;
    source
        .as_bytes()
        .iter()
        .enumerate()
        .skip(start + 1)
        .find_map(|(i, &byte)| {
            match (quote, byte) {
                (None, b'>') => return Some(i),
                (None, b'\'' | b'"') => quote = Some(byte),
                (Some(open), close) if open == close => quote = None,
                _ => (),
            }
            None
        })
        .expect("valid XML opening tag")
}

pub(super) fn resize(
    source: &str,
    (old_width, old_height): Position,
    (width, height): (u32, u32),
) -> io::Result<Change> {
    let xml = roxmltree::Document::parse_with_options(
        source,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )
    .map_err(io::Error::other)?;
    let root = xml.root_element();
    let start = root.range().start;
    let end = opening_end(source, start);
    let at = end - usize::from(source.as_bytes()[end - 1] == b'/');
    let mut attributes = String::new();
    let mut changes = Vec::new();
    for (name, value) in [("width", width), ("height", height)] {
        if let Some(attribute) = root.attribute_node(name) {
            changes.push((attribute.range_value(), value.to_string()));
        } else {
            let _ = write!(attributes, " {name}=\"{value}\"");
        }
    }
    if root.attribute("viewBox").is_none() {
        let _ = write!(attributes, " viewBox=\"0 0 {old_width} {old_height}\"");
    }
    let mut replacement = source[start..at].to_owned();
    replacement.push_str(&attributes);
    changes.sort_unstable_by_key(|(range, _)| std::cmp::Reverse(range.start));
    for (range, value) in changes {
        replacement.replace_range(range.start - start..range.end - start, &value);
    }
    Ok(Change {
        range: start..at,
        replacement,
    })
}

fn view_transform(root: roxmltree::Node<'_, '_>, size: Position) -> (f64, f64, f64, f64) {
    let Some(box_value) = root.attribute("viewBox") else {
        return (1.0, 1.0, 0.0, 0.0);
    };
    let dimensions: Vec<f64> = box_value
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse().ok())
        .collect();
    let &[x, y, w, h] = dimensions.as_slice() else {
        return (1.0, 1.0, 0.0, 0.0);
    };
    if w <= 0.0 || h <= 0.0 || !dimensions.iter().all(|part| part.is_finite()) {
        return (1.0, 1.0, 0.0, 0.0);
    }
    let mut aspect = root
        .attribute("preserveAspectRatio")
        .unwrap_or("xMidYMid")
        .split_ascii_whitespace()
        .filter(|field| *field != "defer");
    let alignment = aspect.next().unwrap_or("xMidYMid");
    if alignment == "none" {
        return (w / size.0, h / size.1, x, y);
    }
    let zoom_x = size.0 / w;
    let zoom_y = size.1 / h;
    let scale = if aspect.next() == Some("slice") {
        zoom_x.max(zoom_y)
    } else {
        zoom_x.min(zoom_y)
    };
    let align = |min, max| {
        if min {
            0.0
        } else if max {
            1.0
        } else {
            0.5
        }
    };
    let dx =
        (size.0 - w * scale) * align(alignment.starts_with("xMin"), alignment.starts_with("xMax"));
    let dy = (size.1 - h * scale) * align(alignment.ends_with("YMin"), alignment.ends_with("YMax"));
    (1.0 / scale, 1.0 / scale, x - dx / scale, y - dy / scale)
}

fn insert(
    source: &str,
    root: roxmltree::Node<'_, '_>,
    size: Position,
    shape: &str,
    behind: bool,
) -> Change {
    let (sx, sy, dx, dy) = view_transform(root, size);
    let shape = format!(
        "\n  <g xmlns=\"http://www.w3.org/2000/svg\" transform=\"matrix({sx:.10} 0 0 {sy:.10} {dx:.6} {dy:.6})\">\n    {shape}\n  </g>\n"
    );
    let range = root.range();
    let open = opening_end(source, range.start);
    if source.as_bytes()[open - 1] == b'/' {
        let name = source[range.start + 1..open - 1]
            .split_ascii_whitespace()
            .next()
            .unwrap();
        return Change {
            range: open - 1..open + 1,
            replacement: format!(">{shape}</{name}>"),
        };
    }
    let at = if behind {
        open + 1
    } else {
        range.start + source[range.clone()].rfind("</").expect("closing SVG tag")
    };
    Change {
        range: at..at,
        replacement: shape,
    }
}

pub(super) fn insert_text(source: &str, size: Position, shape: &str) -> io::Result<Change> {
    let xml = roxmltree::Document::parse_with_options(
        source,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )
    .map_err(io::Error::other)?;
    Ok(insert(source, xml.root_element(), size, shape, false))
}

fn tagged_shapes<'a, 'input>(
    source: &str,
    root: roxmltree::Node<'a, 'input>,
    fill: bool,
) -> Option<(Arc<usvg::Tree>, Vec<(roxmltree::Node<'a, 'input>, String)>)> {
    let candidates: Vec<_> = root
        .descendants()
        .filter(|node| {
            node.is_element()
                && node.tag_name().namespace() == root.tag_name().namespace()
                && node.range().start >= root.range().start
                && node.range().end <= root.range().end
                && matches!(
                    node.tag_name().name(),
                    "rect"
                        | "circle"
                        | "ellipse"
                        | "polygon"
                        | "polyline"
                        | "path"
                        | "line"
                        | "use"
                        | "image"
                        | "text"
                )
                && (!fill || !matches!(node.tag_name().name(), "line" | "use" | "image"))
                && node.ancestors().skip(1).all(|p| {
                    matches!(p.tag_name().name(), "svg" | "g" | "a" | "switch") || !p.is_element()
                })
        })
        .collect();
    if candidates.is_empty() {
        return None;
    }
    let mut prefix = "maker-hit-".to_owned();
    while source.contains(&prefix) {
        prefix.push('x');
    }
    let mut changes = Vec::new();
    let mut ids = Vec::with_capacity(candidates.len());
    for (i, node) in candidates.iter().enumerate().rev() {
        if fill {
            changes.push(fill_style(
                source,
                *node,
                edit::Style {
                    color: image::Rgba([255; 4]),
                    ..Default::default()
                },
            ));
        }
        let id = if let Some(id) = node.attribute("id").filter(|id| !id.is_empty()) {
            id.to_owned()
        } else {
            let id = format!("{prefix}{i}");
            let start = node.range().start + 1;
            let end = source[start..]
                .find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')
                .unwrap();
            if let Some(attribute) = node.attribute_node("id") {
                changes.push(Change {
                    range: attribute.range_value(),
                    replacement: id.clone(),
                });
            } else {
                let at = start + end;
                changes.push(Change {
                    range: at..at,
                    replacement: format!(" id=\"{id}\""),
                });
            }
            id
        };
        ids.push((*node, id));
    }
    changes.sort_by_key(|change| change.range.start);
    let mut tagged = String::with_capacity(source.len() + ids.len() * 24);
    let mut cursor = 0;
    for change in changes {
        tagged.push_str(&source[cursor..change.range.start]);
        tagged.push_str(&change.replacement);
        cursor = change.range.end;
    }
    tagged.push_str(&source[cursor..]);
    Some((parse_svg(&tagged).ok()?, ids))
}

fn render_element(
    node: &usvg::Node,
    transform: tiny_skia::Transform,
    target: &mut tiny_skia::Pixmap,
) -> Option<()> {
    let absolute = node.abs_transform();
    let Some(bounds) = node.abs_layer_bounding_box() else {
        let usvg::Node::Path(path) = node else {
            return None;
        };
        let stroke = path.stroke().filter(|_| path.is_visible())?;
        let mut paint = tiny_skia::Paint::default();
        paint.set_color_rgba8(255, 255, 255, stroke.opacity().to_u8());
        target.stroke_path(
            path.data(),
            &paint,
            &stroke.to_tiny_skia(),
            transform.pre_concat(absolute),
            None,
        );
        return Some(());
    };
    let parent = if let usvg::Node::Group(group) = node {
        absolute.pre_concat(group.transform().invert()?)
    } else {
        absolute
    };
    let transform = transform
        .pre_concat(parent)
        .pre_translate(bounds.x(), bounds.y());
    resvg::render_node(node, transform, &mut target.as_mut())
}

fn element_hit(node: &usvg::Node, (x, y): Position, sample: &mut tiny_skia::Pixmap) -> bool {
    let (x, y) = (x as f32, y as f32);
    let inside = |bounds: tiny_skia::Rect| {
        x >= bounds.left() && y >= bounds.top() && x < bounds.right() && y < bounds.bottom()
    };
    if !inside(node.abs_stroke_bounding_box())
        && !node
            .abs_layer_bounding_box()
            .is_some_and(|bounds| inside(bounds.to_rect()))
    {
        return false;
    }
    sample.fill(tiny_skia::Color::TRANSPARENT);
    render_element(
        node,
        tiny_skia::Transform::from_translate(1.0 - x, 1.0 - y),
        sample,
    )
    .is_some()
        && sample.pixels()[4].alpha() != 0
}

struct ElementLocation {
    range: Range<usize>,
    transform: Option<Range<usize>>,
    insert_attribute: usize,
    image: bool,
    use_node: bool,
}

impl ElementLocation {
    fn new(source: &str, element: roxmltree::Node<'_, '_>) -> Self {
        let range = element.range();
        let end = opening_end(source, range.start);
        Self {
            range,
            transform: element
                .attribute_node("transform")
                .map(|attribute| attribute.range_value()),
            insert_attribute: end - usize::from(source.as_bytes()[end - 1] == b'/'),
            image: element.has_tag_name("image"),
            use_node: element.has_tag_name("use"),
        }
    }

    fn change(&self, source: &str, node: &usvg::Node, delta: Option<Position>) -> Option<Change> {
        let Some((dx, dy)) = delta else {
            return Some(Change {
                range: self.range.clone(),
                replacement: String::new(),
            });
        };
        let inverse = node.abs_transform().invert()?;
        let x = f64::from(inverse.sx) * dx + f64::from(inverse.kx) * dy;
        let y = f64::from(inverse.ky) * dx + f64::from(inverse.sy) * dy;
        let translation = format!("translate({x:.6} {y:.6})");
        self.add_transform(source, &translation)
    }

    fn add_transform(&self, source: &str, transform: &str) -> Option<Change> {
        Some(if let Some(range) = &self.transform {
            let current = source.get(range.clone())?;
            Change {
                range: range.clone(),
                replacement: format!("{current} {transform}"),
            }
        } else {
            let at = self.insert_attribute;
            Change {
                range: at..at,
                replacement: format!(" transform=\"{transform}\""),
            }
        })
    }
}

#[derive(Clone, Copy)]
pub(super) enum Selection {
    Element(usize),
    Area(edit::Region),
}

#[derive(Default)]
pub(super) struct Elements {
    tree: Option<Arc<usvg::Tree>>,
    entries: Vec<(ElementLocation, Option<Vec<usize>>)>,
}

impl Elements {
    pub fn new(source: &str) -> Self {
        let Ok(xml) = roxmltree::Document::parse_with_options(
            source,
            roxmltree::ParsingOptions {
                allow_dtd: true,
                ..Default::default()
            },
        ) else {
            return Self::default();
        };
        let Some((tree, candidates)) = tagged_shapes(source, xml.root_element(), false) else {
            return Self::default();
        };
        let mut entries: Vec<_> = candidates
            .iter()
            .map(|(element, _)| (ElementLocation::new(source, *element), None))
            .collect();
        let wanted: HashMap<_, _> = candidates
            .iter()
            .enumerate()
            .map(|(index, (_, id))| (id.as_str(), index))
            .collect();
        fn index_group(
            group: &usvg::Group,
            path: &mut Vec<usize>,
            wanted: &HashMap<&str, usize>,
            entries: &mut [(ElementLocation, Option<Vec<usize>>)],
        ) {
            if group.opacity().get() == 0.0 {
                return;
            }
            for (child, node) in group.children().iter().enumerate() {
                path.push(child);
                if let Some(&index) = wanted.get(node.id()) {
                    entries[index].1 = Some(path.clone());
                }
                if let usvg::Node::Group(group) = node {
                    index_group(group, path, wanted, entries);
                }
                path.pop();
            }
        }
        index_group(tree.root(), &mut Vec::new(), &wanted, &mut entries);
        Self {
            tree: Some(tree),
            entries,
        }
    }

    fn node_with_parent(&self, element: usize) -> Option<(&usvg::Node, &usvg::Group)> {
        let (last, parents) = self.entries.get(element)?.1.as_ref()?.split_last()?;
        let mut group = self.tree.as_ref()?.root();
        for &parent in parents {
            let usvg::Node::Group(next) = group.children().get(parent)? else {
                return None;
            };
            group = next;
        }
        Some((group.children().get(*last)?, group))
    }

    fn node(&self, element: usize) -> Option<&usvg::Node> {
        self.node_with_parent(element).map(|(node, _)| node)
    }

    pub fn hit(&self, point: Position) -> Option<usize> {
        let mut sample = tiny_skia::Pixmap::new(3, 3)?;
        (0..self.entries.len()).find(|&element| {
            self.node(element)
                .is_some_and(|node| element_hit(node, point, &mut sample))
        })
    }

    pub fn hit_near(&self, point: Position, pixels_per_unit: Position) -> Option<usize> {
        if let Some(element) = self.hit(point) {
            return Some(element);
        }
        let radius = OBJECT_PICK_RADIUS;
        let side = radius * 2 + 1;
        let max_distance = radius * radius;
        let (sx, sy) = (pixels_per_unit.0 as f32, pixels_per_unit.1 as f32);
        let (x, y) = (point.0 as f32, point.1 as f32);
        let center = radius as f32 + 0.5;
        let transform =
            tiny_skia::Transform::from_row(sx, 0.0, 0.0, sy, center - x * sx, center - y * sy);
        let margin_x = radius as f32 / sx;
        let margin_y = radius as f32 / sy;
        let mut sample = tiny_skia::Pixmap::new(side, side)?;
        (0..self.entries.len())
            .filter_map(|element| {
                let node = self.node(element)?;
                let bounds = node.abs_stroke_bounding_box();
                let near = |bounds: tiny_skia::Rect| {
                    x >= bounds.left() - margin_x
                        && x <= bounds.right() + margin_x
                        && y >= bounds.top() - margin_y
                        && y <= bounds.bottom() + margin_y
                };
                if !near(bounds)
                    && !node
                        .abs_layer_bounding_box()
                        .is_some_and(|bounds| near(bounds.to_rect()))
                {
                    return None;
                }
                sample.fill(tiny_skia::Color::TRANSPARENT);
                render_element(node, transform, &mut sample)?;
                let distance = sample
                    .pixels()
                    .iter()
                    .enumerate()
                    .filter_map(|(index, pixel)| {
                        if pixel.alpha() == 0 {
                            return None;
                        }
                        let index = index as u32;
                        let dx = (index % side).abs_diff(radius);
                        let dy = (index / side).abs_diff(radius);
                        let distance = dx * dx + dy * dy;
                        (distance <= max_distance).then_some(distance)
                    })
                    .min();
                // A word space is selectable even when it is far from either glyph.
                let distance = distance.or_else(|| {
                    let usvg::Node::Text(text) = node else {
                        return None;
                    };
                    let visible =
                        text.chunks()
                            .iter()
                            .flat_map(|chunk| chunk.spans())
                            .any(|span| {
                                span.is_visible()
                                    && (span.fill().is_some_and(|fill| fill.opacity().get() > 0.0)
                                        || span
                                            .stroke()
                                            .is_some_and(|stroke| stroke.opacity().get() > 0.0))
                            });
                    (visible
                        && x >= bounds.left()
                        && x <= bounds.right()
                        && y >= bounds.top()
                        && y <= bounds.bottom())
                    .then_some(max_distance + 1)
                })?;
                Some((element, distance))
            })
            .min_by_key(|&(_, distance)| distance)
            .map(|(element, _)| element)
    }

    pub fn bounds(&self, element: usize) -> Option<edit::Region> {
        let bounds = self.node(element)?.abs_stroke_bounding_box();
        edit::Region::between(
            (f64::from(bounds.left()), f64::from(bounds.top())),
            (f64::from(bounds.right()), f64::from(bounds.bottom())),
        )
    }

    pub fn is_text(&self, element: usize) -> bool {
        matches!(self.node(element), Some(usvg::Node::Text(_)))
    }

    pub fn regions(&self) -> impl Iterator<Item = edit::Region> + '_ {
        (0..self.entries.len()).filter_map(|id| self.bounds(id))
    }

    pub fn colorable(&self, element: usize) -> bool {
        matches!(
            self.node(element),
            Some(usvg::Node::Text(_) | usvg::Node::Path(_))
        )
    }

    pub fn element_color(&self, element: usize) -> Option<Rgba<u8>> {
        let (paint, opacity) = match self.node(element)? {
            usvg::Node::Text(_) => return self.text_color(element),
            usvg::Node::Path(path) => {
                if let Some(fill) = path.fill() {
                    (fill.paint(), fill.opacity())
                } else {
                    let stroke = path.stroke()?;
                    (stroke.paint(), stroke.opacity())
                }
            }
            _ => return None,
        };
        let usvg::Paint::Color(color) = paint else {
            return None;
        };
        Some(Rgba([
            color.red,
            color.green,
            color.blue,
            (opacity.get() * 255.0).round() as u8,
        ]))
    }

    pub fn recolor(&self, source: &str, element: usize, color: Rgba<u8>) -> Option<Change> {
        match self.node(element)? {
            usvg::Node::Text(_) => self.recolor_text(source, element, color),
            usvg::Node::Path(path) => {
                let location = &self.entries.get(element)?.0;
                let xml = parse_editable_xml(source)?;
                let node = xml
                    .descendants()
                    .find(|node| node.is_element() && node.range() == location.range)?;
                let property = if path.fill().is_some() {
                    "fill"
                } else {
                    "stroke"
                };
                Some(paint_style(
                    source,
                    node,
                    property,
                    edit::Style {
                        color,
                        ..Default::default()
                    },
                ))
            }
            _ => None,
        }
    }

    pub fn text_color(&self, element: usize) -> Option<Rgba<u8>> {
        let usvg::Node::Text(text) = self.node(element)? else {
            return None;
        };
        let fill = text
            .chunks()
            .iter()
            .flat_map(|chunk| chunk.spans())
            .find_map(|span| span.fill())?;
        let usvg::Paint::Color(color) = fill.paint() else {
            return None;
        };
        Some(Rgba([
            color.red,
            color.green,
            color.blue,
            (fill.opacity().get() * 255.0).round() as u8,
        ]))
    }

    fn text_node<'a, 'input>(
        &self,
        xml: &'a roxmltree::Document<'input>,
        element: usize,
    ) -> Option<roxmltree::Node<'a, 'input>> {
        let range = &self.entries.get(element)?.0.range;
        xml.descendants()
            .find(|node| node.has_tag_name("text") && node.range() == *range)
    }

    pub fn text(&self, source: &str, element: usize) -> Option<String> {
        let xml = parse_editable_xml(source)?;
        let node = self.text_node(&xml, element)?;
        Some(
            text_rows(node)
                .into_iter()
                .map(TextRow::content)
                .collect::<Vec<_>>()
                .join("\n"),
        )
    }

    pub fn replace_text(&self, source: &str, element: usize, value: &str) -> Option<Change> {
        let xml = parse_editable_xml(source)?;
        let node = self.text_node(&xml, element)?;
        let rows = text_rows(node);
        let value = value.replace("\r\n", "\n").replace('\r', "\n");
        let mut lines = value.split('\n');
        let mut changes = Vec::new();
        for row in &rows {
            if let Some(value) = lines.next() {
                replace_row(source, *row, value, &mut changes)?;
            } else if row.node != node {
                changes.push(Change {
                    range: row.node.range(),
                    replacement: String::new(),
                });
            }
        }
        let x = rows
            .first()
            .and_then(|row| row.node.attribute("x"))
            .or_else(|| node.attribute("x"))
            .unwrap_or("0");
        let mut extra = String::new();
        let tag = source[node.range().start + 1..opening_end(source, node.range().start)]
            .split_ascii_whitespace()
            .next()?;
        let prefix = tag.strip_suffix("text")?;
        for line in lines {
            let _ = write!(
                extra,
                "<{prefix}tspan x=\"{}\" dy=\"1.25em\">{}</{prefix}tspan>",
                text_insert::escape(x),
                text_insert::escape(line)
            );
        }
        if !extra.is_empty() {
            let end = node.range().start + source[node.range()].rfind("</")?;
            changes.push(Change {
                range: end..end,
                replacement: extra,
            });
        }
        combine_changes(source, changes)
    }

    pub fn recolor_text(&self, source: &str, element: usize, color: Rgba<u8>) -> Option<Change> {
        let xml = parse_editable_xml(source)?;
        let node = self.text_node(&xml, element)?;
        let style = edit::Style {
            color,
            ..Default::default()
        };
        // Explicit colors on nested spans override inherited colors on the text element.
        let changes = node
            .descendants()
            .filter(|child| {
                child.is_element()
                    && child.tag_name().namespace() == node.tag_name().namespace()
                    && matches!(child.tag_name().name(), "text" | "tspan" | "textPath")
            })
            .map(|child| fill_style(source, child, style))
            .collect();
        combine_changes(source, changes)
    }

    pub fn change(&self, source: &str, element: usize, delta: Option<Position>) -> Option<Change> {
        self.entries
            .get(element)?
            .0
            .change(source, self.node(element)?, delta)
    }

    fn selected(&self, selection: Selection) -> impl Iterator<Item = usize> + '_ {
        (0..self.entries.len()).filter(move |&index| match selection {
            Selection::Element(id) => index == id && self.node(index).is_some(),
            Selection::Area(region) => self
                .bounds(index)
                .is_some_and(|bounds| region.encloses(bounds)),
        })
    }

    pub fn element_at(&self, source_start: usize) -> Option<usize> {
        self.entries
            .iter()
            .position(|(entry, path)| entry.range.start == source_start && path.is_some())
    }

    pub fn resize(
        &self,
        source: &str,
        selection: Selection,
        from: edit::Region,
        to: edit::Region,
    ) -> Option<Change> {
        let canvas = from.transform_to(to);
        let changes = self
            .selected(selection)
            .filter_map(|id| {
                let location = &self.entries[id].0;
                let (node, parent) = self.node_with_parent(id)?;
                // Images add a fitted intrinsic transform and use elements add x/y and viewBox.
                let basis = if location.image || location.use_node {
                    parent.abs_transform()
                } else {
                    node.abs_transform()
                };
                let local = basis.invert()?.pre_concat(canvas).pre_concat(basis);
                let matrix = format!(
                    "matrix({:.9} {:.9} {:.9} {:.9} {:.9} {:.9})",
                    local.sx, local.ky, local.kx, local.sy, local.tx, local.ty
                );
            if location.use_node {
                // The wrapper transforms the positioned instance, preserving its reference and x/y.
                let range = location.range.clone();
                let original = source.get(range.clone())?;
                Some(Change {
                    range,
                    replacement: format!("<g xmlns=\"http://www.w3.org/2000/svg\" transform=\"{matrix}\">{original}</g>"),
                })
            } else {
                location.add_transform(source, &matrix)
            }
            })
            .collect();
        combine_changes(source, changes)
    }

    pub fn reorder(
        &self,
        source: &str,
        selection: Selection,
        forward: bool,
    ) -> io::Result<Option<(Change, Option<usize>)>> {
        let xml = roxmltree::Document::parse_with_options(
            source,
            roxmltree::ParsingOptions {
                allow_dtd: true,
                ..Default::default()
            },
        )
        .map_err(io::Error::other)?;
        let root = xml.root_element();
        let namespace = root.tag_name().namespace();
        let graphic = |node: &roxmltree::Node<'_, '_>| {
            node.is_element()
                && node.tag_name().namespace() == namespace
                && node.parent_element().is_some_and(|parent| {
                    node.range().start > parent.range().start
                        && node.range().end < parent.range().end
                })
                && matches!(
                    node.tag_name().name(),
                    "g" | "a"
                        | "svg"
                        | "switch"
                        | "rect"
                        | "circle"
                        | "ellipse"
                        | "polygon"
                        | "polyline"
                        | "path"
                        | "line"
                        | "use"
                        | "image"
                        | "text"
                )
        };
        let mut chosen: HashSet<_> = self
            .selected(selection)
            .map(|id| self.entries[id].0.range.start)
            .collect();
        let tracked = match selection {
            Selection::Element(id) => self
                .entries
                .get(id)
                .map(|(location, _)| location.range.start),
            Selection::Area(_) => None,
        };
        let nodes: Vec<_> = root
            .descendants()
            .filter(roxmltree::Node::is_element)
            .collect();
        // Keep groups intact, including the transform groups created when drawing in Maker.
        for &group in nodes
            .iter()
            .rev()
            .filter(|node| graphic(node) && matches!(node.tag_name().name(), "g" | "a"))
        {
            let mut children = group.children().filter(&graphic).peekable();
            if children.peek().is_some()
                && children.all(|child| chosen.contains(&child.range().start))
            {
                chosen.insert(group.range().start);
            }
        }
        let mut plans = HashMap::new();
        for parent in nodes {
            if parent.has_tag_name("switch")
                || parent
                    .ancestors()
                    .any(|node| chosen.contains(&node.range().start))
            {
                continue;
            }
            let children: Vec<_> = parent.children().filter(&graphic).collect();
            if children.len() < 2
                || !children
                    .iter()
                    .any(|child| chosen.contains(&child.range().start))
            {
                continue;
            }
            let mut reordered = children.clone();
            let selected = |node: roxmltree::Node<'_, '_>| chosen.contains(&node.range().start);
            if forward {
                for index in (0..reordered.len() - 1).rev() {
                    if selected(reordered[index]) && !selected(reordered[index + 1]) {
                        reordered.swap(index, index + 1);
                    }
                }
            } else {
                for index in 1..reordered.len() {
                    if selected(reordered[index]) && !selected(reordered[index - 1]) {
                        reordered.swap(index, index - 1);
                    }
                }
            }
            if children != reordered {
                plans.insert(
                    parent.range().start,
                    children
                        .into_iter()
                        .zip(reordered)
                        .map(|(child, reordered)| (child.range().start, reordered))
                        .collect::<HashMap<_, _>>(),
                );
            }
        }
        if plans.is_empty() {
            return Ok(None);
        }
        let range = root.range();
        let mut output = String::with_capacity(range.len());
        let mut relocated = None;
        write_ordered(source, root, &plans, tracked, &mut output, &mut relocated);
        Ok(Some((
            Change {
                range: range.clone(),
                replacement: output,
            },
            relocated.map(|position| range.start + position),
        )))
    }

    pub fn render(
        &self,
        element: usize,
        transform: tiny_skia::Transform,
        target: &mut tiny_skia::Pixmap,
    ) -> Option<()> {
        render_element(self.node(element)?, transform, target)
    }
}

type LayerOrder<'a, 'input> = HashMap<usize, HashMap<usize, roxmltree::Node<'a, 'input>>>;

fn write_ordered<'a, 'input>(
    source: &str,
    node: roxmltree::Node<'a, 'input>,
    plans: &LayerOrder<'a, 'input>,
    tracked: Option<usize>,
    output: &mut String,
    relocated: &mut Option<usize>,
) {
    let range = node.range();
    if tracked == Some(range.start) {
        *relocated = Some(output.len());
    }
    let mut cursor = range.start;
    let plan = plans.get(&range.start);
    for child in node.children().filter(roxmltree::Node::is_element) {
        let slot = child.range();
        if slot.start < cursor || slot.end > range.end {
            continue;
        }
        output.push_str(&source[cursor..slot.start]);
        let ordered = plan
            .and_then(|plan| plan.get(&slot.start))
            .copied()
            .unwrap_or(child);
        write_ordered(source, ordered, plans, tracked, output, relocated);
        cursor = slot.end;
    }
    output.push_str(&source[cursor..range.end]);
}

fn picked_shape<'a, 'input>(
    source: &str,
    root: roxmltree::Node<'a, 'input>,
    point: Position,
    fill: bool,
) -> Option<roxmltree::Node<'a, 'input>> {
    let (tagged, candidates) = tagged_shapes(source, root, fill)?;
    let mut sample = tiny_skia::Pixmap::new(3, 3)?;
    for (source, id) in candidates {
        if tagged
            .node_by_id(&id)
            .is_some_and(|node| element_hit(node, point, &mut sample))
        {
            return Some(source);
        }
    }
    None
}

pub(super) fn edit_region(
    source: &str,
    region: edit::Region,
    delta: Option<Position>,
) -> io::Result<Option<Change>> {
    let xml = roxmltree::Document::parse_with_options(
        source,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )
    .map_err(io::Error::other)?;
    let Some((tree, candidates)) = tagged_shapes(source, xml.root_element(), false) else {
        return Ok(None);
    };
    let mut changes = Vec::new();
    for (element, id) in candidates {
        let Some(node) = tree.node_by_id(&id) else {
            continue;
        };
        let bounds = node.abs_stroke_bounding_box();
        if f64::from(bounds.left()) < region.low.0
            || f64::from(bounds.top()) < region.low.1
            || f64::from(bounds.right()) > region.high.0
            || f64::from(bounds.bottom()) > region.high.1
        {
            continue;
        }
        if let Some(change) = ElementLocation::new(source, element).change(source, node, delta) {
            changes.push(change);
        }
    }
    Ok(combine_changes(source, changes))
}

fn parse_editable_xml(source: &str) -> Option<roxmltree::Document<'_>> {
    roxmltree::Document::parse_with_options(
        source,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )
    .ok()
}

#[derive(Clone, Copy)]
struct TextRow<'a, 'input> {
    node: roxmltree::Node<'a, 'input>,
    end: usize,
}

impl<'a, 'input> TextRow<'a, 'input> {
    fn text_nodes(self) -> impl Iterator<Item = roxmltree::Node<'a, 'input>> {
        self.node
            .descendants()
            .filter(move |node| node.is_text() && node.range().start < self.end)
    }

    fn content(self) -> String {
        self.text_nodes().filter_map(|node| node.text()).collect()
    }
}

fn text_rows<'a, 'input>(text: roxmltree::Node<'a, 'input>) -> Vec<TextRow<'a, 'input>> {
    let children: Vec<_> = text
        .children()
        .filter(|node| {
            node.is_element()
                || node.is_text() && !node.text().unwrap_or_default().trim().is_empty()
        })
        .collect();
    let is_span = |node: roxmltree::Node<'_, '_>| {
        node.has_tag_name("tspan") && node.tag_name().namespace() == text.tag_name().namespace()
    };
    let tail = children
        .iter()
        .rposition(|&node| !is_span(node) || !(node.has_attribute("y") || node.has_attribute("dy")))
        .map_or(0, |last| last + 1);
    let head = if tail == 0 || tail == 1 && is_span(children[0]) {
        0
    } else {
        tail
    };
    let end = children
        .get(head)
        .map_or(text.range().end, |node| node.range().start);
    let root = (head > 0 || children.is_empty()).then_some(TextRow { node: text, end });
    root.into_iter()
        .chain(children[head..].iter().map(|&node| TextRow {
            node,
            end: node.range().end,
        }))
        .collect()
}

fn replace_row(
    source: &str,
    row: TextRow<'_, '_>,
    value: &str,
    changes: &mut Vec<Change>,
) -> Option<()> {
    let original = row.content();
    if original == value {
        return Some(());
    }
    let prefix = original
        .chars()
        .zip(value.chars())
        .take_while(|(a, b)| a == b)
        .map(|(ch, _)| ch.len_utf8())
        .sum::<usize>();
    let suffix = original[prefix..]
        .chars()
        .rev()
        .zip(value[prefix..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(ch, _)| ch.len_utf8())
        .sum::<usize>();
    let end = original.len() - suffix;
    let mut inserted = false;
    let mut offset = 0;
    for node in row.text_nodes() {
        let part = node.text().unwrap_or_default();
        let next = offset + part.len();
        if (prefix < next || prefix == next && next == original.len()) && end >= offset {
            let mut edited = part.to_owned();
            let range = prefix.saturating_sub(offset)..end.saturating_sub(offset).min(part.len());
            edited.replace_range(
                range,
                if inserted {
                    ""
                } else {
                    &value[prefix..value.len() - suffix]
                },
            );
            inserted = true;
            if part != edited {
                if node.range().start <= row.node.range().start || node.range().end > row.end {
                    return None;
                }
                changes.push(Change {
                    range: node.range(),
                    replacement: text_insert::escape(&edited),
                });
            }
        }
        offset = next;
    }
    if !inserted && !value.is_empty() {
        let end = opening_end(source, row.node.range().start);
        let escaped = text_insert::escape(value);
        if source.as_bytes()[end - 1] == b'/' {
            let name = source[row.node.range().start + 1..end]
                .split(|c: char| c.is_whitespace() || c == '/')
                .next()
                .unwrap_or("tspan");
            changes.push(Change {
                range: end - 1..end + 1,
                replacement: format!(">{escaped}</{name}>"),
            });
        } else {
            changes.push(Change {
                range: end + 1..end + 1,
                replacement: escaped,
            });
        }
    }
    Some(())
}

fn combine_changes(source: &str, mut changes: Vec<Change>) -> Option<Change> {
    changes.sort_by_key(|change| std::cmp::Reverse(change.range.start));
    let start = changes.iter().map(|change| change.range.start).min()?;
    let end = changes.iter().map(|change| change.range.end).max()?;
    let mut replacement = source[start..end].to_owned();
    for change in changes {
        replacement.replace_range(
            change.range.start - start..change.range.end - start,
            &change.replacement,
        );
    }
    Some(Change {
        range: start..end,
        replacement,
    })
}

fn fill_style(source: &str, node: roxmltree::Node<'_, '_>, style: edit::Style) -> Change {
    paint_style(source, node, "fill", style)
}

fn paint_style(
    source: &str,
    node: roxmltree::Node<'_, '_>,
    property: &str,
    style: edit::Style,
) -> Change {
    let (color, opacity) = color(style);
    let alpha = format!("{property}-opacity");
    let paint = format!(";{property}:{color} !important;{alpha}:{opacity:.4} !important");
    if let Some(attribute) = node.attribute_node("style") {
        let range = attribute.range_value();
        let mut value = attribute
            .value()
            .split(';')
            .filter(|declaration| {
                !declaration
                    .split_once(':')
                    .is_some_and(|(name, _)| name.trim() == property || name.trim() == alpha)
            })
            .collect::<Vec<_>>()
            .join(";");
        value.push_str(&paint);
        Change {
            range,
            replacement: text_insert::escape(&value).replace('\'', "&apos;"),
        }
    } else {
        let open = opening_end(source, node.range().start);
        let at = open - usize::from(source.as_bytes()[open - 1] == b'/');
        Change {
            range: at..at,
            replacement: format!(" style=\"{}\"", &paint[1..]),
        }
    }
}

pub(super) fn apply(
    source: &str,
    size: Position,
    gesture: &Gesture,
    asset: Option<&RgbaImage>,
) -> io::Result<Option<Change>> {
    let xml = roxmltree::Document::parse_with_options(
        source,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )
    .map_err(io::Error::other)?;
    let root = xml.root_element();
    if root.tag_name().name() != "svg" {
        return Ok(None);
    }
    let (x, y) = gesture.points[0];
    if matches!(gesture.tool, Tool::Fill | Tool::Eraser) {
        if let Some(node) = picked_shape(source, root, (x, y), gesture.tool == Tool::Fill) {
            return Ok(Some(if gesture.tool == Tool::Eraser {
                Change {
                    range: node.range(),
                    replacement: String::new(),
                }
            } else {
                fill_style(source, node, gesture.style)
            }));
        }
        if gesture.tool == Tool::Eraser {
            return Ok(None);
        }
        let (color, opacity) = color(gesture.style);
        let (w, h) = size;
        let shape = format!(
            "<rect x=\"0\" y=\"0\" width=\"{w:.3}\" height=\"{h:.3}\" fill=\"{color}\" fill-opacity=\"{opacity:.4}\"/>"
        );
        return Ok(Some(insert(source, root, size, &shape, true)));
    }
    let shape = if gesture.tool == Tool::Insert {
        let Some(asset) = asset else {
            return Ok(None);
        };
        let (_, (right, bottom)) = gesture.ends();
        let (w, h) = (right - x, bottom - y);
        if w <= 0.0 || h <= 0.0 {
            return Ok(None);
        }
        let encoded = STANDARD.encode(edit::png(asset)?);
        let opacity = f64::from(gesture.style.color[3]) / 255.0;
        format!(
            "<image xmlns:xlink=\"http://www.w3.org/1999/xlink\" x=\"{x:.6}\" y=\"{y:.6}\" width=\"{w:.6}\" height=\"{h:.6}\" preserveAspectRatio=\"none\" opacity=\"{opacity:.4}\" xlink:href=\"data:image/png;base64,{encoded}\"/>"
        )
    } else {
        let Some(shape) = svg_shape(gesture) else {
            return Ok(None);
        };
        shape
    };
    Ok(Some(insert(source, root, size, &shape, false)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resizing_keeps_svg_elements_vector_in_transformed_groups() -> io::Result<()> {
        let asset = RgbaImage::from_pixel(2, 3, image::Rgba([50, 150, 50, 255]));
        let encoded = STANDARD.encode(edit::png(&asset)?);
        let source = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="180" height="140">
            <defs><rect id="definition" width="12" height="8"/></defs>
            <g transform="translate(12 14) rotate(14)">
                <rect id="shape" x="10" y="6" width="21" height="14" transform="skewX(8)"/>
                <image id="embedded" x="40" y="8" width="16" height="24" transform="rotate(6)" xlink:href="data:image/png;base64,{encoded}"/>
                <use id="instance" x="74" y="14" transform="rotate(20)" xlink:href="#definition"/>
            </g>
        </svg>"##
        );
        for markup in [
            "<rect id=\"shape\"",
            "<image id=\"embedded\"",
            "<use id=\"instance\"",
        ] {
            let start = source.find(markup).unwrap();
            let elements = Elements::new(&source);
            let id = elements.element_at(start).unwrap();
            let from = elements.bounds(id).unwrap();
            let (w, h) = from.size();
            let to = edit::Region {
                low: (from.low.0 - 3.0, from.low.1 + 7.0),
                high: (from.low.0 - 3.0 + 1.6 * w, from.low.1 + 7.0 + 0.6 * h),
            };
            let change = elements
                .resize(&source, Selection::Element(id), from, to)
                .unwrap();
            let mut resized = source.clone();
            resized.replace_range(change.range, &change.replacement);
            let bounds = Elements::new(&resized).bounds(id).unwrap();
            assert!(resized.contains(markup));
            assert!(
                (bounds.low.0 - to.low.0).abs() < 0.01,
                "{markup}: {bounds:?} vs {to:?}"
            );
            assert!(
                (bounds.low.1 - to.low.1).abs() < 0.01,
                "{markup}: {bounds:?} vs {to:?}"
            );
            assert!(
                (bounds.high.0 - to.high.0).abs() < 0.01,
                "{markup}: {bounds:?} vs {to:?}"
            );
            assert!(
                (bounds.high.1 - to.high.1).abs() < 0.01,
                "{markup}: {bounds:?} vs {to:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn layer_order_moves_groups_one_step_and_tracks_the_selected_element() -> io::Result<()> {
        let source = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="80">
    <g transform="translate(12 12)"><rect width="36" height="30"/></g>
    <!-- keep -->
    <defs><circle id="definition" r="3"/></defs>
    <g transform="translate(12 12)"><circle cx="12" cy="12" r="10"/></g>
    <g transform="translate(75 64)"><path d="M0 0 H7 V7 Z"/></g>
</svg>"#;
        let elements = Elements::new(source);
        let rect = elements.element_at(source.find("<rect").unwrap()).unwrap();
        assert_ne!(elements.hit((24.0, 24.0)), Some(rect));
        assert!(
            elements
                .reorder(source, Selection::Element(rect), false)?
                .is_none()
        );
        let (change, selected) = elements
            .reorder(source, Selection::Element(rect), true)?
            .unwrap();
        let mut reordered = source.to_owned();
        reordered.replace_range(change.range, &change.replacement);
        assert!(reordered.contains("<!-- keep -->"));
        assert!(reordered.contains("<defs><circle id=\"definition\" r=\"3\"/></defs>"));
        assert!(reordered.find("<rect").unwrap() < reordered.find("<path").unwrap());
        let elements = Elements::new(&reordered);
        let rect = elements.element_at(selected.unwrap()).unwrap();
        assert_eq!(elements.hit((24.0, 24.0)), Some(rect));
        let (change, _) = elements
            .reorder(&reordered, Selection::Element(rect), false)?
            .unwrap();
        reordered.replace_range(change.range, &change.replacement);
        assert_eq!(reordered, source);
        Ok(())
    }

    #[test]
    fn picks_the_topmost_painted_svg_element_and_edits_it_individually() {
        let source = r#"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="90">
            <g transform="translate(10 15) scale(2)">
                <rect id="behind" width="20" height="20"/>
                <circle id="ring" cx="10" cy="10" r="7" fill="none" stroke="red" stroke-width="2"/>
            </g>
            <rect visibility="hidden" width="120" height="90"/>
            <line x1="70" x2="105" y1="62" y2="62" stroke="black" stroke-width="2"/>
            <g opacity="0"><rect width="120" height="90"/></g>
        </svg>"#;
        let elements = Elements::new(source);
        let ring = elements.hit((44.0, 35.0)).expect("painted ring");
        let behind = elements
            .hit((30.0, 35.0))
            .expect("rectangle inside the hollow ring");
        assert_ne!(ring, behind);
        assert!(elements.hit((80.0, 45.0)).is_none());
        assert!(elements.hit((83.0, 62.0)).is_some());
        let shift = elements.change(source, ring, Some((20.0, 8.0))).unwrap();
        let mut moved = source.to_owned();
        moved.replace_range(shift.range, &shift.replacement);
        assert!(moved.contains("translate(10.000000 4.000000)"));
        let moved_elements = Elements::new(&moved);
        assert_eq!(moved_elements.hit((64.0, 43.0)), Some(ring));
        let delete = moved_elements.change(&moved, ring, None).unwrap();
        moved.replace_range(delete.range, &delete.replacement);
        assert!(moved.contains("id=\"behind\""));
        assert!(!moved.contains("id=\"ring\""));
    }

    #[test]
    fn selection_tolerates_nearby_ink_and_spaces_in_text() {
        let source = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100">
            <path stroke="black" d="M10 20H50"/>
            <path stroke="blue" d="M10 26H50"/>
            <circle cx="100" cy="50" r="20" fill="none" stroke="red"/>
            <text x="128" y="70" font-family="Arial" font-size="16" letter-spacing="24">AB</text>
        </svg>"#;
        let elements = Elements::new(source);
        let first_line = elements.hit((20.0, 20.0)).unwrap();
        let second_line = elements.hit((20.0, 26.0)).unwrap();
        assert_ne!(first_line, second_line);
        assert_eq!(
            elements.hit_near((20.0, 20.0), (1.0, 1.0)),
            Some(first_line)
        );
        assert_eq!(
            elements.hit_near((20.0, 22.0), (1.0, 1.0)),
            Some(first_line)
        );
        assert_eq!(
            elements.hit_near((20.0, 24.0), (1.0, 1.0)),
            Some(second_line)
        );
        assert_eq!(elements.hit_near((20.0, 23.0), (3.0, 3.0)), None);
        assert_eq!(elements.hit_near((100.0, 50.0), (1.0, 1.0)), None);
        let gap = (151.0, 63.0);
        assert_eq!(elements.hit(gap), None);
        assert!(elements.is_text(elements.hit_near(gap, (1.0, 1.0)).unwrap()));
    }

    #[test]
    fn svg_resize_keeps_coordinate_system_and_vector_contents() -> io::Result<()> {
        let shape = r#"<path d="M6 8 C7 4 16 7 17 18"/>"#;
        for view_box in ["", " viewBox='4 5 32 24'"] {
            let source = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" height='24' width='32'{view_box}>{shape}</svg>"#
            );
            let change = resize(&source, (32.0, 24.0), (16, 12))?;
            let mut resized = source;
            resized.replace_range(change.range, &change.replacement);
            assert_eq!(svg_size(parse_svg(&resized)?.as_ref()), (16.0, 12.0));
            let xml = roxmltree::Document::parse(&resized).map_err(io::Error::other)?;
            let expected_box = if view_box.is_empty() {
                "0 0 32 24"
            } else {
                "4 5 32 24"
            };
            assert_eq!(xml.root_element().attribute("viewBox"), Some(expected_box));
            assert!(resized.contains(shape));
        }
        Ok(())
    }

    fn edit_source(
        source: &str,
        gesture: &Gesture,
        asset: Option<&RgbaImage>,
    ) -> io::Result<String> {
        let size = svg_size(parse_svg(source)?.as_ref());
        let change = apply(source, size, gesture, asset)?.expect("SVG change");
        let mut output = source.to_owned();
        output.replace_range(change.range, &change.replacement);
        Ok(output)
    }

    #[test]
    fn svg_fills_existing_shapes_and_keeps_new_content_vector() -> io::Result<()> {
        let source = r#"<svg xmlns="http://www.w3.org/2000/svg" width="160" height="80" viewBox="20 50 80 40">
          <g transform="translate(2 3)"><rect x="30" y="55" width="20" height="20" fill="blue"/></g>
        </svg>"#;
        let style = edit::Style {
            color: image::Rgba([255, 0, 0, 128]),
            width: 4,
            solid: false,
        };
        let filled = edit_source(
            source,
            &Gesture {
                tool: Tool::Fill,
                style,
                points: vec![(50.0, 40.0)],
            },
            None,
        )?;
        assert!(
            filled.contains("fill=\"blue\" style=\"fill:#ff0000 !important;fill-opacity:0.5020")
        );
        let drawn = edit_source(
            &filled,
            &Gesture {
                tool: Tool::Line,
                style,
                points: vec![(90.0, 10.0), (130.0, 40.0)],
            },
            None,
        )?;
        assert!(drawn.contains("<line x1=\"90.000\""));
        let result = render_svg(parse_svg(&drawn)?, 160)?;
        let pixel = |x: usize, y: usize| &result.bgra[(y * 160 + x) * 4..(y * 160 + x) * 4 + 4];
        assert_eq!(pixel(50, 40), [0, 0, 128, 128]);
        assert_eq!(pixel(110, 25), [0, 0, 128, 128]);

        let asset = RgbaImage::from_pixel(2, 2, image::Rgba([0, 255, 0, 128]));
        let empty = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"/>"#;
        let inserted = edit_source(
            empty,
            &Gesture {
                tool: Tool::Insert,
                style,
                points: vec![(3.0, 3.0), (7.0, 7.0)],
            },
            Some(&asset),
        )?;
        assert!(inserted.contains("xlink:href=\"data:image/png;base64,"));
        assert!(inserted.contains("width=\"4.000000\" height=\"4.000000\""));
        let result = render_svg(parse_svg(&inserted)?, 32)?;
        assert!(
            result
                .bgra
                .chunks_exact(4)
                .any(|pixel| pixel[1] > 0 && (62..=65).contains(&pixel[3]))
        );
        Ok(())
    }

    #[test]
    fn marquee_moves_and_deletes_only_enclosed_svg_elements() -> io::Result<()> {
        let source = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100" viewBox="10 20 50 50">
        <g transform="translate(2 0)"><rect id="a" x="15" y="25" width="5" height="4"/>
        <!-- keep this --><ellipse id="b" cx="20" cy="34" rx="2" ry="2"/></g>
        <rect id="stay" x="22" y="22" width="10" height="6"/></svg>"#;
        let region = edit::Region::between((12.0, 8.0), (31.0, 34.0)).unwrap();
        let change = edit_region(source, region, Some((20.0, 25.0)))?.expect("two movable shapes");
        let mut moved = source.to_owned();
        moved.replace_range(change.range, &change.replacement);
        assert_eq!(
            moved
                .matches(r#"transform="translate(10.000000 12.500000)""#)
                .count(),
            2
        );
        assert!(moved.contains(r#"<rect id="stay" x="22" y="22" width="10" height="6"/>"#));
        let (region, _) = region.moved((20.0, 25.0), (100.0, 100.0), false);
        let change = edit_region(&moved, region, None)?.expect("two removable shapes");
        moved.replace_range(change.range, &change.replacement);
        assert!(!moved.contains("id=\"a\""));
        assert!(!moved.contains("id=\"b\""));
        assert!(moved.contains("<!-- keep this -->"));
        assert!(moved.contains("id=\"stay\""));
        parse_svg(&moved)?;
        Ok(())
    }
}
#[test]
fn selected_svg_text_retains_position_and_accepts_repeated_recoloring() {
    let mut source = r#"<svg xmlns="http://www.w3.org/2000/svg" width="320" height="140"><text font-family="Segoe UI" font-weight="700" font-size="24" transform="translate(15 8)" xml:space="preserve"><tspan x="10" y="28" style="fill: red !important; letter-spacing:1px">Before &amp; after</tspan><tspan x="10" y="58">Next</tspan></text></svg>"#.to_owned();
    let elements = Elements::new(&source);
    assert!(elements.is_text(0));
    assert_eq!(
        elements.text(&source, 0).as_deref(),
        Some("Before & after\nNext")
    );
    let edited = "수정 < & after\nNext\nLast";
    let change = elements.replace_text(&source, 0, edited).unwrap();
    source.replace_range(change.range, &change.replacement);
    assert!(source.contains("font-weight=\"700\""));
    assert!(source.contains("transform=\"translate(15 8)\""));
    assert!(source.contains("y=\"28\""));
    assert!(source.contains("letter-spacing:1px"));
    for color in [Rgba([22, 52, 82, 128]), Rgba([31, 89, 234, 255])] {
        let elements = Elements::new(&source);
        assert_eq!(elements.text(&source, 0).as_deref(), Some(edited));
        let change = elements.recolor_text(&source, 0, color).unwrap();
        source.replace_range(change.range, &change.replacement);
        assert_eq!(Elements::new(&source).text_color(0), Some(color));
    }
}

#[cfg(test)]
#[test]
fn svg_text_added_lines_can_be_edited_again_in_a_prefixed_document() {
    let mut source = r#"<s:svg xmlns:s="http://www.w3.org/2000/svg" width="240" height="180"><s:text x="12" y="34">One</s:text></s:svg>"#.to_owned();
    for (before, after) in [
        ("One", "First\nSecond"),
        ("First\nSecond", "Changed\nAgain\nThird"),
        ("Changed\nAgain\nThird", "Last"),
    ] {
        let elements = Elements::new(&source);
        assert_eq!(elements.text(&source, 0).as_deref(), Some(before));
        let change = elements.replace_text(&source, 0, after).unwrap();
        source.replace_range(change.range, &change.replacement);
        assert_eq!(
            Elements::new(&source).text(&source, 0).as_deref(),
            Some(after)
        );
    }
}
