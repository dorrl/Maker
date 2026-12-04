use super::{edit::Position, *};
use image::{Rgba, RgbaImage};
use std::{collections::BTreeSet, fmt::Write};

pub(in crate::app) fn families() -> Vec<String> {
    svg_fonts()
        .faces()
        .filter_map(|face| face.families.first().map(|(name, _)| name.clone()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

pub(super) fn escape(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\0'..='\x08' | '\x0b' | '\x0c' | '\x0e'..='\x1f' | '\u{fffe}' | '\u{ffff}' => {
                escaped.push('\u{fffd}');
            }
            _ => escaped.push(ch),
        }
    }
    escaped
}

fn shape(input: &ui::ImageText, [r, g, b, alpha]: [u8; 4]) -> String {
    let family = escape(&input.family.replace('\\', "\\\\").replace('\'', "\\'"));
    let opacity = f64::from(alpha) / 255.0;
    let mut shape = format!(
        "<text xml:space=\"preserve\" font-family=\"'{family}', sans-serif\" font-size=\"{}\" font-weight=\"{}\" fill=\"#{r:02x}{g:02x}{b:02x}\" fill-opacity=\"{opacity:.6}\">",
        input.size, input.weight
    );
    for (index, line) in input.value.lines().enumerate() {
        let baseline = f64::from(input.size) * (1.0 + index as f64 * 1.25);
        let line = escape(&line.replace('\t', "    "));
        let _ = write!(shape, "<tspan x=\"0\" y=\"{baseline:.2}\">{line}</tspan>");
    }
    shape.push_str("</text>");
    shape
}

pub(in crate::app) struct TextLayer {
    shape: String,
    tree: Arc<usvg::Tree>,
    origin: Position,
    size: (u32, u32),
}

impl TextLayer {
    pub fn new(input: &ui::ImageText, color: Rgba<u8>) -> io::Result<Self> {
        let shape = shape(input, color.0);
        let tree = parse_svg(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1\" height=\"1\">{shape}</svg>"
        ))?;
        let bbox = tree.root().abs_stroke_bounding_box();
        let (left, top) = (bbox.left().floor(), bbox.top().floor());
        let width = (bbox.right().ceil() - left) as u32;
        let height = (bbox.bottom().ceil() - top) as u32;
        if tree.root().children().is_empty() || width == 0 || height == 0 {
            return Err(io::Error::other(i18n::text("image.text.empty")));
        }
        Ok(Self {
            shape,
            tree,
            origin: (-f64::from(left), -f64::from(top)),
            size: (width, height),
        })
    }

    fn render(&self, size: (u32, u32), scale: f64) -> io::Result<tiny_skia::Pixmap> {
        let (width, height) = size;
        let extent = |value| (f64::from(value) * scale).ceil() as u32;
        let mut pixels = tiny_skia::Pixmap::new(extent(width), extent(height))
            .ok_or_else(|| io::Error::other(i18n::text("image.error")))?;
        let (x, y) = self.origin;
        let scale = scale as f32;
        let transform = tiny_skia::Transform::from_row(
            scale,
            0.0,
            0.0,
            scale,
            x as f32 * scale,
            y as f32 * scale,
        );
        resvg::render(&self.tree, transform, &mut pixels.as_mut());
        Ok(pixels)
    }

    pub fn preview(&self, limit: Position) -> io::Result<(AlphaBitmap, Position)> {
        let width = self.size.0.min(limit.0.ceil() as u32);
        let height = self.size.1.min(limit.1.ceil() as u32);
        let scale = (1024.0 / f64::from(width.max(height))).min(1.0);
        let preview = self.render((width, height), scale)?;
        let (w, h) = (preview.width(), preview.height());
        let mut bgra = preview.take();
        for pixel in bgra.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        let bitmap = AlphaBitmap::new(w as i32, h as i32, &bgra)?;
        Ok((bitmap, (f64::from(width), f64::from(height))))
    }

    pub fn rasterize(&self, limit: (u32, u32)) -> io::Result<RgbaImage> {
        let size = (self.size.0.min(limit.0), self.size.1.min(limit.1));
        let pixels = self.render(size, 1.0)?;
        let mut image = RgbaImage::new(size.0, size.1);
        for (output, input) in image.pixels_mut().zip(pixels.pixels()) {
            let color = input.demultiply();
            *output = Rgba([color.red(), color.green(), color.blue(), color.alpha()]);
        }
        Ok(image)
    }

    pub fn svg(&self, point: Position) -> String {
        let x = point.0 + self.origin.0;
        let y = point.1 + self.origin.1;
        format!(
            "<g transform=\"translate({x:.6} {y:.6})\">{}</g>",
            self.shape
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_layer_renders_weight_and_preserves_editable_svg_text() -> io::Result<()> {
        let mut input = ui::ImageText {
            value: "한글 & <text>\r\nMaker".to_owned(),
            family: "Arial".to_owned(),
            size: 32,
            weight: 700,
        };
        assert!(families().contains(&input.family));
        let bold = TextLayer::new(&input, Rgba([24, 132, 218, 128]))?;
        let image = bold.rasterize((400, 160))?;
        assert!(image.height() > 32);
        assert!(
            image
                .pixels()
                .any(|pixel| pixel[3] == 128 && pixel[2] > 200)
        );
        assert!(image.pixels().all(|pixel| pixel[3] <= 128));
        input.weight = 400;
        let regular = TextLayer::new(&input, Rgba([24, 132, 218, 128]))?.rasterize((400, 160))?;
        let coverage =
            |image: &RgbaImage| image.pixels().map(|pixel| u64::from(pixel[3])).sum::<u64>();
        assert!(coverage(&image) > coverage(&regular));

        let source = r#"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="160" viewBox="20 40 200 80"/>"#;
        let change = svg_edit::insert_text(source, (400.0, 160.0), &bold.svg((21.0, 31.0)))?;
        let mut updated = source.to_owned();
        updated.replace_range(change.range, &change.replacement);
        let document = roxmltree::Document::parse(&updated).map_err(io::Error::other)?;
        let text = document
            .descendants()
            .find(|node| node.has_tag_name("text"))
            .unwrap();
        assert_eq!(text.attribute("font-family"), Some("'Arial', sans-serif"));
        assert_eq!(text.attribute("font-weight"), Some("700"));
        let lines = text
            .children()
            .filter_map(|line| line.text())
            .collect::<Vec<_>>();
        assert_eq!(lines, ["한글 & <text>", "Maker"]);
        let rendered = render_svg(parse_svg(&updated)?, 400)?;
        let pixel = |x: usize, y: usize| rendered.bgra[(y * 400 + x) * 4 + 3];
        assert_eq!(pixel(0, 0), 0);
        assert!((31..100).any(|y| (21..300).any(|x| pixel(x, y) == 128)));
        Ok(())
    }
}
