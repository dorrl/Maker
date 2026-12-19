use super::*;
use image::{ImageReader, Limits};
use std::io::{Cursor, Read};
use std::path::{Component, Prefix};

pub(super) struct Image {
    pub src: String,
    pub alt: String,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub in_table: bool,
}

pub(super) fn dimension(attr: &str) -> Option<i32> {
    attr.trim()
        .trim_end_matches("px")
        .parse()
        .ok()
        .filter(|n| (1..=16384).contains(n))
}

impl Image {
    pub fn new(src: &str, in_table: bool) -> Self {
        Self {
            src: src.to_owned(),
            alt: String::new(),
            width: None,
            height: None,
            in_table,
        }
    }

    pub fn write(
        &self,
        out: &mut String,
        picture: Option<&Picture>,
        available: i32,
        budget: &mut usize,
    ) {
        let Some(picture) = picture.filter(|picture| picture.hex.len() <= *budget) else {
            let label = if self.alt.is_empty() {
                self.src
                    .split(['?', '#'])
                    .next()
                    .unwrap_or_default()
                    .rsplit('/')
                    .next()
                    .unwrap_or_default()
            } else {
                &self.alt
            };
            if !label.is_empty() {
                out.push_str(r"{\i\cf5 [");
                escape(out, label);
                out.push_str("]}");
            }
            return;
        };
        *budget -= picture.hex.len();
        let ratio = f64::from(picture.height) / f64::from(picture.width);
        let width = self.width.map(f64::from).unwrap_or_else(|| {
            self.height
                .map_or(f64::from(picture.width), |h| f64::from(h) / ratio)
        });
        let height = self.height.map_or(width * ratio, f64::from);
        // HTML dimensions use 96 CSS pixels per inch. Rich Edit measures in twips.
        let scale = 15.0_f64
            .min(f64::from(available) / width)
            .min(30000.0 / height);
        let w = (width * scale).round().max(1.0) as i32;
        let h = (height * scale).round().max(1.0) as i32;
        let _ = write!(
            out,
            r"{{\pict\pngblip\picw{}\pich{}\picwgoal{w}\pichgoal{h} {}}}",
            picture.width, picture.height, picture.hex
        );
    }
}

pub(in crate::app::data_view) struct Picture {
    width: u32,
    height: u32,
    hex: String,
}

impl Picture {
    fn decode(bytes: Vec<u8>) -> Option<Self> {
        let (width, height, png) = if image::guess_format(&bytes).is_ok() {
            let mut reader = ImageReader::new(Cursor::new(bytes))
                .with_guessed_format()
                .ok()?;
            let mut limits = Limits::default();
            limits.max_image_width = Some(8192);
            limits.max_image_height = Some(8192);
            limits.max_alloc = Some(64 * 1024 * 1024);
            reader.limits(limits);
            let image = reader.decode().ok()?;
            let (width, height) = (image.width(), image.height());
            let image = if width > 1600 || height > 1200 {
                image.resize(1600, 1200, image::imageops::FilterType::Triangle)
            } else {
                image
            };
            let mut data = Cursor::new(Vec::new());
            image.write_to(&mut data, image::ImageFormat::Png).ok()?;
            (width, height, data.into_inner())
        } else {
            let tree = image_view::parse_svg(std::str::from_utf8(&bytes).ok()?).ok()?;
            let size = tree.size();
            let scale = (1600.0 / size.width()).min(1200.0 / size.height()).min(2.0);
            let target = size.scale_by(scale)?.to_int_size();
            let mut pixels = resvg::tiny_skia::Pixmap::new(target.width(), target.height())?;
            resvg::render(
                &tree,
                resvg::tiny_skia::Transform::from_scale(scale, scale),
                &mut pixels.as_mut(),
            );
            (
                size.to_int_size().width(),
                size.to_int_size().height(),
                pixels.encode_png().ok()?,
            )
        };
        let mut hex = String::with_capacity(png.len() * 2);
        const HEX: &[u8] = b"0123456789abcdef";
        for byte in png {
            hex.push(HEX[usize::from(byte >> 4)] as char);
            hex.push(HEX[usize::from(byte & 15)] as char);
        }
        Some(Self { width, height, hex })
    }
}

fn read(src: &str, base: &Path) -> Option<Vec<u8>> {
    if src.starts_with("https://") {
        let url = if let Some(path) = src.strip_prefix("https://github.com/")
            && let Some((project, file)) = path.split_once("/blob/")
        {
            format!("https://raw.githubusercontent.com/{project}/{file}")
        } else {
            src.to_owned()
        };
        return browser::markdown_image(&url);
    }
    let (relative, _) = local_target(src)?;
    let path = base.join(relative);
    if !matches!(path.components().next(), Some(Component::Prefix(prefix))
        if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
    {
        return None;
    }
    const MAX_BYTES: u64 = 16 * 1024 * 1024;
    let meta = path.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= MAX_BYTES).then_some(bytes)
}

pub(in crate::app::data_view) fn load(
    sources: Vec<String>,
    base: &Path,
    mut deliver: impl FnMut(HashMap<String, Picture>, bool) -> bool,
) {
    let mut budget = model::MAX_OUTPUT;
    let mut pictures = HashMap::new();
    let mut last = std::time::Instant::now();
    for src in sources {
        if let Some(picture) = read(&src, base).and_then(Picture::decode)
            && picture.hex.len() <= budget
        {
            budget -= picture.hex.len();
            pictures.insert(src, picture);
        }
        if last.elapsed() > std::time::Duration::from_millis(400) {
            if !deliver(std::mem::take(&mut pictures), false) {
                return;
            }
            last = std::time::Instant::now();
        }
    }
    deliver(pictures, true);
}
