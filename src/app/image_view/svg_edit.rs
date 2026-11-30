use super::{
    edit::{self, Gesture, Position, Tool},
    *,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::RgbaImage;
use std::{fmt::Write, ops::Range};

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
    let mut tagged = source.to_owned();
    let mut ids = Vec::with_capacity(candidates.len());
    for (i, node) in candidates.iter().enumerate().rev() {
        let mut changes = Vec::new();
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
        changes.sort_by_key(|change| std::cmp::Reverse(change.range.start));
        for change in changes {
            tagged.replace_range(change.range, &change.replacement);
        }
        ids.push((*node, id));
    }
    Some((parse_svg(&tagged).ok()?, ids))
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
        let Some(node) = tagged.node_by_id(&id) else {
            continue;
        };
        let Some(bounds) = node.abs_layer_bounding_box() else {
            continue;
        };
        let (x, y) = (point.0 as f32, point.1 as f32);
        if x < bounds.left() || y < bounds.top() || x >= bounds.right() || y >= bounds.bottom() {
            continue;
        }
        sample.fill(tiny_skia::Color::TRANSPARENT);
        let absolute = node.abs_transform();
        let parent = if let usvg::Node::Group(group) = node {
            let Some(inverse) = group.transform().invert() else {
                continue;
            };
            absolute.pre_concat(inverse)
        } else {
            absolute
        };
        let offset = tiny_skia::Transform::from_translate(1.0 - x, 1.0 - y)
            .pre_concat(parent)
            .pre_translate(bounds.x(), bounds.y());
        resvg::render_node(node, offset, &mut sample.as_mut());
        if sample.pixels()[4].alpha() != 0 {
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
        let change = if let Some((dx, dy)) = delta {
            let Some(inverse) = node.abs_transform().invert() else {
                continue;
            };
            let x = f64::from(inverse.sx) * dx + f64::from(inverse.kx) * dy;
            let y = f64::from(inverse.ky) * dx + f64::from(inverse.sy) * dy;
            let translation = format!("translate({x:.6} {y:.6})");
            if let Some(attribute) = element.attribute_node("transform") {
                let range = attribute.range_value();
                let value = &source[range.clone()];
                Change {
                    range,
                    replacement: format!("{value} {translation}"),
                }
            } else {
                let end = opening_end(source, element.range().start);
                let at = end - usize::from(source.as_bytes()[end - 1] == b'/');
                Change {
                    range: at..at,
                    replacement: format!(" transform=\"{translation}\""),
                }
            }
        } else {
            Change {
                range: element.range(),
                replacement: String::new(),
            }
        };
        changes.push(change);
    }
    if changes.is_empty() {
        return Ok(None);
    }
    let start = changes
        .iter()
        .map(|change| change.range.start)
        .min()
        .unwrap();
    let end = changes.iter().map(|change| change.range.end).max().unwrap();
    let mut replacement = source[start..end].to_owned();
    for change in changes {
        replacement.replace_range(
            change.range.start - start..change.range.end - start,
            &change.replacement,
        );
    }
    Ok(Some(Change {
        range: start..end,
        replacement,
    }))
}

fn fill_style(source: &str, node: roxmltree::Node<'_, '_>, style: edit::Style) -> Change {
    let (color, opacity) = color(style);
    let paint = format!(";fill:{color} !important;fill-opacity:{opacity:.4} !important");
    if let Some(attribute) = node.attribute_node("style") {
        let range = attribute.range_value();
        let mut value = source[range.clone()].to_owned();
        value.push_str(&paint);
        Change {
            range,
            replacement: value,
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
