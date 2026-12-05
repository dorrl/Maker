use super::*;
use image::{DynamicImage, ImageDecoder, ImageEncoder, ImageReader, Limits};
use std::{
    io::{BufWriter, Cursor, Read, Write},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};

const IMAGE_FILE_LIMIT: u64 = 24 * 1024 * 1024;

pub(super) struct Thumbnail {
    width: i32,
    height: i32,
    bitmap: AlphaBitmap,
}

impl Thumbnail {
    pub fn dimensions(&self) -> (i32, i32) {
        (self.width, self.height)
    }

    pub fn read(path: &Path) -> Option<Rc<Self>> {
        if !is_local_drive(path)
            || !is_image(path)
            || fs::metadata(path).ok()?.len() > IMAGE_FILE_LIMIT
        {
            return None;
        }
        let mut reader = ImageReader::open(path).ok()?;
        reader.limits(image_limits());
        let image = reader.decode().ok()?;
        let image = if image.width() > 384 || image.height() > 256 {
            image.resize(384, 256, image::imageops::FilterType::Lanczos3)
        } else {
            image
        }
        .into_rgba8();
        let (width, height) = (image.width() as i32, image.height() as i32);
        let mut pixels = image.into_raw();
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2);
            let alpha = u16::from(pixel[3]);
            for channel in &mut pixel[..3] {
                *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
            }
        }
        Some(Rc::new(Self {
            width,
            height,
            bitmap: AlphaBitmap::new(width, height, &pixels).ok()?,
        }))
    }

    pub fn fit(&self, width: i32, height: i32) -> (i32, i32) {
        let (w, h) = self.dimensions();
        let scale =
            (f64::from(width.max(0)) / f64::from(w)).min(f64::from(height.max(0)) / f64::from(h));
        (
            (f64::from(w) * scale).round() as i32,
            (f64::from(h) * scale).round() as i32,
        )
    }

    pub fn paint(&self, dc: Handle, area: Rect) {
        let (width, height) = self.fit(area.width(), area.height());
        if width > 0 && height > 0 {
            self.bitmap.draw(
                dc,
                Rect::from_size(
                    area.left + (area.width() - width) / 2,
                    area.top + (area.height() - height) / 2,
                    width,
                    height,
                ),
            );
        }
    }
}

fn image_limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * 1024 * 1024);
    limits
}

fn decode_clipboard(image: ClipboardImage) -> image::ImageResult<DynamicImage> {
    match image {
        ClipboardImage::Png(bytes) => {
            let mut reader = ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Png);
            reader.limits(image_limits());
            reader.decode()
        }
        ClipboardImage::Dib(bytes) => {
            let mut decoder =
                image::codecs::bmp::BmpDecoder::new_without_file_header(Cursor::new(bytes))?;
            decoder.set_limits(image_limits())?;
            DynamicImage::from_decoder(decoder)
        }
    }
}

#[cfg(test)]
#[test]
fn clipboard_images_decode_png_and_native_dib() -> image::ImageResult<()> {
    let image =
        DynamicImage::ImageRgb8(image::RgbImage::from_pixel(3, 2, image::Rgb([11, 70, 185])));
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png)?;
    let mut bmp = Cursor::new(Vec::new());
    image.write_to(&mut bmp, image::ImageFormat::Bmp)?;
    for clipboard in [
        ClipboardImage::Png(png.into_inner()),
        ClipboardImage::Dib(bmp.into_inner()[14..].to_vec()),
    ] {
        let decoded = decode_clipboard(clipboard)?.into_rgb8();
        assert_eq!(decoded.dimensions(), (3, 2));
        assert_eq!(decoded.get_pixel(2, 1).0, [11, 70, 185]);
    }
    Ok(())
}

pub(super) fn save_clipboard(image: ClipboardImage) -> io::Result<PathBuf> {
    static NEXT_IMAGE: AtomicU64 = AtomicU64::new(0);
    let image = decode_clipboard(image)
        .map_err(io::Error::other)?
        .into_rgba8();
    let folder = std::env::var_os("LOCALAPPDATA")
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join("Maker")
        .join("codex-attachments");
    fs::create_dir_all(&folder)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let path = folder.join(format!(
        "clipboard-{stamp}-{}-{}.png",
        std::process::id(),
        NEXT_IMAGE.fetch_add(1, Ordering::Relaxed)
    ));
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    let mut writer = BufWriter::new(file);
    let result = image::codecs::png::PngEncoder::new(&mut writer)
        .write_image(
            &image,
            image.width(),
            image.height(),
            image::ExtendedColorType::Rgba8,
        )
        .map_err(io::Error::other)
        .and_then(|()| writer.flush());
    drop(writer);
    if let Err(error) = result {
        let _ = fs::remove_file(&path);
        return Err(error);
    }
    Ok(path)
}

fn is_local_drive(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    matches!(path.components().next(), Some(Component::Prefix(prefix))
        if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
}

pub(super) fn is_image(path: &Path) -> bool {
    let ext = path.extension().and_then(OsStr::to_str).unwrap_or_default();
    ["png", "jpeg", "jpg", "webp", "bmp", "gif", "ico"]
        .iter()
        .any(|choice| ext.eq_ignore_ascii_case(choice))
}

fn describe(path: &Path) -> &'static str {
    if is_image(path) {
        i18n::text("codex.image_attachment")
    } else if video_view::supported(path) {
        i18n::text("codex.video_preview")
    } else {
        i18n::text("codex.file_reference")
    }
}

fn heading(line: &str) -> Option<&str> {
    let line = line.trim();
    let title = line.trim_start_matches('#');
    (title.len() < line.len())
        .then(|| title.strip_prefix(' '))
        .flatten()
}

pub(super) fn replay_prompt(
    text: &str,
    transcript: &mut Transcript,
    seen: &mut Vec<PathBuf>,
) -> bool {
    let text = text.trim_start_matches(|ch: char| ch.is_whitespace() || ch == '\u{feff}');
    let Some((header, body)) = text.split_once('\n') else {
        return false;
    };
    if heading(header) != Some("Files mentioned by the user:") {
        return false;
    }
    let mut metadata = Vec::new();
    let mut prompt = body;
    for line in body.split_inclusive('\n') {
        prompt = &prompt[line.len()..];
        if heading(line) == Some("My request:") {
            for path in metadata {
                if remember(path, seen) {
                    preview_file(path, transcript, true);
                }
            }
            if !prompt.trim().is_empty() {
                transcript.entry(Speaker::User, prompt);
            }
            return true;
        }
        let field = heading(line)
            .and_then(|line| line.split_once(": "))
            .map_or(line, |(_, path)| path);
        let path = Path::new(field.trim().trim_matches(['`', '<', '>']));
        if path.is_absolute() && !metadata.contains(&path) {
            metadata.push(path);
        }
    }
    false
}

fn remember(path: &Path, seen: &mut Vec<PathBuf>) -> bool {
    let normalized = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    if seen.iter().any(|previous| same_path(previous, &normalized)) {
        return false;
    }
    seen.push(normalized);
    true
}

fn preview_file(path: &Path, transcript: &mut Transcript, sent: bool) {
    let text = if is_image(path) || video_view::supported(path) {
        None
    } else {
        local_text(path)
    };
    transcript.local_file(
        path,
        text.as_deref().unwrap_or_else(|| describe(path)),
        sent,
    );
}

pub(super) fn replay_outputs(body: &str, root: &Path, transcript: &mut Transcript) -> bool {
    use pulldown_cmark::{Event, Parser, Tag};
    let Ok(root) = fs::canonicalize(root) else {
        return false;
    };
    let mut files = HashSet::new();
    for event in Parser::new(body) {
        let url = match event {
            Event::Start(Tag::Image { dest_url, .. } | Tag::Link { dest_url, .. }) => dest_url,
            _ => continue,
        };
        let path = terminal::file_url(&url).unwrap_or_else(|| root.join(url.as_ref()));
        if !is_local_drive(&path) {
            continue;
        }
        let Ok(path) = fs::canonicalize(path) else {
            continue;
        };
        if !inside_workspace(&path, &root) || !path.is_file() || !files.insert(path.clone()) {
            continue;
        }
        preview_file(&path, transcript, false);
    }
    !files.is_empty()
}

const INLINE_LIMIT: u64 = 64 * 1024;
const FILE_PREFIX: &str = "Attached file: ";

fn local_text(path: &Path) -> Option<String> {
    if !is_local_drive(path) {
        return None;
    }
    let file = fs::File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > INLINE_LIMIT {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(INLINE_LIMIT + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > INLINE_LIMIT {
        return None;
    }
    text::decode(&bytes).ok().map(|(source, _)| source)
}

#[derive(Clone)]
pub(super) struct Attachment {
    pub path: PathBuf,
    pub name: String,
    pub thumbnail: Option<Rc<Thumbnail>>,
    kind: Kind,
}

#[derive(Clone)]
enum Kind {
    Text(String),
    Image,
    Reference,
}

impl Attachment {
    pub fn read(path: PathBuf) -> io::Result<Self> {
        let path = std::path::absolute(path)?;
        let metadata = fs::metadata(&path)?;
        if !metadata.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                i18n::text("codex.attachment_file_only"),
            ));
        }
        let extension = path
            .extension()
            .and_then(OsStr::to_str)
            .unwrap_or_default()
            .to_ascii_lowercase();
        let kind = if matches!(extension.as_str(), "png" | "jpg" | "jpeg" | "webp") {
            Kind::Image
        } else if metadata.len() <= INLINE_LIMIT {
            match text::read(&path) {
                Ok((source, _)) if !source.contains('\0') => Kind::Text(source),
                _ => Kind::Reference,
            }
        } else {
            Kind::Reference
        };
        let name = file_name(&path).into_owned();
        let thumbnail = Thumbnail::read(&path);
        Ok(Self {
            path,
            name,
            kind,
            thumbnail,
        })
    }

    pub fn language(&self) -> Language {
        Language::from_path(&self.path)
    }

    pub fn preview(&self) -> &str {
        match &self.kind {
            Kind::Text(source) => source,
            Kind::Image => i18n::text("codex.image_attachment"),
            Kind::Reference => describe(&self.path),
        }
    }

    pub fn wire(&self) -> Value {
        let path = self.path.to_string_lossy();
        let text = match &self.kind {
            Kind::Text(source) => format!("{FILE_PREFIX}{path}\n{source}"),
            Kind::Image => return json!({"type":"localImage","path":self.path}),
            Kind::Reference => format!("{FILE_PREFIX}{path}"),
        };
        json!({"type":"text","text":text,"text_elements":[]})
    }
}

pub(super) fn replay(
    part: &Value,
    transcript: &mut Transcript,
    seen: &mut Vec<PathBuf>,
    sent: bool,
) -> bool {
    match string(&part["type"]) {
        "localImage" | "image" => {
            let path = Path::new(string(&part["path"]));
            if path.is_absolute() {
                if remember(path, seen) {
                    preview_file(path, transcript, sent);
                }
            } else {
                transcript.file(i18n::text("codex.image_attachment"), "", Language::Plain);
            }
            true
        }
        "mention" => {
            let path = Path::new(string(&part["path"]));
            let name = part["name"]
                .as_str()
                .unwrap_or_else(|| string(&part["path"]));
            transcript.file(
                name,
                i18n::text("codex.file_reference"),
                Language::from_path(path),
            );
            true
        }
        "resource" | "resource_link" => {
            let resource = part.get("resource").unwrap_or(part);
            let uri = string(&resource["uri"]);
            let path = Path::new(uri);
            let name = resource["name"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| file_name(path).into_owned());
            let preview = resource["text"]
                .as_str()
                .unwrap_or_else(|| i18n::text("codex.file_reference"));
            transcript.file(&name, preview, Language::from_path(path));
            true
        }
        "text" => {
            let Some(marked) = string(&part["text"]).strip_prefix(FILE_PREFIX) else {
                return replay_prompt(string(&part["text"]), transcript, seen);
            };
            let (file, body) = marked.split_once('\n').unzip();
            let file = file.unwrap_or(marked).trim_end_matches('\r');
            let path = Path::new(file);
            if remember(path, seen) {
                if let Some(body) = body {
                    transcript.local_file(path, body, sent);
                } else {
                    preview_file(path, transcript, sent);
                }
            }
            true
        }
        _ => false,
    }
}
