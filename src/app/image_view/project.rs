use super::{edit, parse_svg, svg_edit, tiny_skia, usvg, *};
use image::{ImageFormat, Pixel, Rgba, RgbaImage};
use std::io::{BufReader, Read, Seek, Write};
use std::sync::OnceLock;

const MAGIC: &[u8] = b"Maker image\x01";

pub(super) struct Layers {
    pub source: Arc<str>,
    tree: OnceLock<Arc<usvg::Tree>>,
}

impl Layers {
    pub fn new(source: Arc<str>) -> io::Result<Self> {
        let tree = parse_svg(&source)?;
        Ok(Self {
            source,
            tree: OnceLock::from(tree),
        })
    }

    pub fn restored(source: Arc<str>) -> Self {
        Self {
            source,
            tree: OnceLock::new(),
        }
    }

    pub fn release_preview(&mut self) {
        self.tree.take();
    }

    pub fn tree(&self) -> io::Result<Arc<usvg::Tree>> {
        if let Some(tree) = self.tree.get() {
            return Ok(Arc::clone(tree));
        }
        let parsed = parse_svg(&self.source)?;
        Ok(Arc::clone(self.tree.get_or_init(|| parsed)))
    }

    pub fn blank((w, h): (u32, u32)) -> String {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\" preserveAspectRatio=\"none\"></svg>"
        )
    }

    pub fn resized(&self, (w, h): (u32, u32), size: (u32, u32)) -> io::Result<Self> {
        let mut source = self.source.to_string();
        let change = svg_edit::resize(&source, (w as f64, h as f64), size)?;
        source.replace_range(change.range, &change.replacement);
        Self::new(source.into())
    }

    pub fn composite(
        &self,
        base: &mut RgbaImage,
        transform: tiny_skia::Transform,
    ) -> io::Result<()> {
        let tree = self.tree()?;
        let mut overlay = tiny_skia::Pixmap::new(base.width(), base.height())
            .ok_or_else(|| io::Error::other(i18n::text("image.error")))?;
        resvg::render(&tree, transform, &mut overlay.as_mut());
        for (target, ink) in base.pixels_mut().zip(overlay.pixels()) {
            if ink.alpha() != 0 {
                let ink = ink.demultiply();
                target.blend(&Rgba([ink.red(), ink.green(), ink.blue(), ink.alpha()]));
            }
        }
        Ok(())
    }
}

pub(super) fn write_data(writer: &mut (impl Write + Seek), raster: &Raster) -> io::Result<()> {
    let source = raster
        .layers
        .as_ref()
        .map_or("", |layers| layers.source.as_ref());
    writer.write_all(MAGIC)?;
    writer.write_all(&(source.len() as u32).to_le_bytes())?;
    writer.write_all(source.as_bytes())?;
    // The PNG encoder writes sequentially. ImageReader sees the PNG portion as its own stream.
    edit::encode(writer, &raster.pixels, ImageFormat::Png)
}

pub(super) fn read_data(mut reader: impl Read, dirty: bool) -> io::Result<Raster> {
    let mut magic = [0; MAGIC.len()];
    reader.read_exact(&mut magic)?;
    let mut length = [0; 4];
    reader.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length) as usize;
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            i18n::text("image.project.invalid"),
        )
    };
    if magic != MAGIC || length > SVG_SOURCE_LIMIT {
        return Err(invalid());
    }
    let mut source = vec![0; length];
    reader.read_exact(&mut source)?;
    let source = String::from_utf8(source).map_err(|_| invalid())?;
    let mut png = Vec::new();
    let max_png = 144 * 1024 * 1024;
    reader.take(max_png + 1).read_to_end(&mut png)?;
    if png.len() as u64 > max_png {
        return Err(invalid());
    }
    let pixels = edit::read_raster(image::ImageReader::with_format(
        io::Cursor::new(png),
        ImageFormat::Png,
    ))?;
    let mut raster = Raster::new(pixels, dirty);
    if !source.is_empty() {
        let layers = Layers::new(source.into())?;
        if svg_size(layers.tree()?.as_ref())
            != (raster.pixels.width() as f64, raster.pixels.height() as f64)
        {
            return Err(invalid());
        }
        raster.layers = Some(layers);
    }
    raster.project = true;
    Ok(raster)
}

fn directory(path: &Path) -> io::Result<PathBuf> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, i18n::text("image.error")))?;
    Ok(path.with_file_name(".maker").join("image").join(name))
}

fn stamp(file: &mut fs::File) -> io::Result<String> {
    file.rewind()?;
    let mut crc = crc32fast::Hasher::new();
    let mut length = 0_u64;
    let mut block = [0; 64 * 1024];
    loop {
        let count = file.read(&mut block)?;
        if count == 0 {
            break;
        }
        length += count as u64;
        crc.update(&block[..count]);
    }
    file.rewind()?;
    Ok(format!("{length:x}-{:08x}.mki", crc.finalize()))
}

fn stored(path: &Path, file: &mut fs::File) -> io::Result<Option<(String, fs::File)>> {
    let directory = directory(path)?;
    if !directory.is_dir() {
        return Ok(None);
    }
    let name = stamp(file)?;
    match fs::File::open(directory.join(&name)) {
        Ok(data) => Ok(Some((name, data))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

pub(super) fn open(path: &Path) -> io::Result<Raster> {
    let mut original = fs::File::open(path)?;
    if let Some((_, data)) = stored(path, &mut original)? {
        return read_data(BufReader::new(data), false);
    }
    let reader = image::ImageReader::new(BufReader::new(original)).with_guessed_format()?;
    Ok(Raster::new(edit::read_raster(reader)?, false))
}

enum Data<'a> {
    Raster(&'a Raster),
    Stored(fs::File),
}

impl Data<'_> {
    fn write(self, file: &mut fs::File) -> io::Result<()> {
        match self {
            Self::Raster(raster) => write_data(file, raster),
            Self::Stored(mut source) => io::copy(&mut source, file).map(|_| ()),
        }
    }
}

fn lock(directory: &Path) -> io::Result<fs::File> {
    fs::create_dir_all(directory)?;
    let lock = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join("write.lock"))?;
    lock.lock()?;
    Ok(lock)
}

fn publish(target: &Path, output: &mut fs::File, data: Option<Data<'_>>) -> io::Result<()> {
    let directory = directory(target)?;
    if data.is_none() && !directory.is_dir() {
        return text::write_atomically(target, |file| io::copy(output, file).map(|_| ()));
    }
    let _lock = lock(&directory)?;
    let key = stamp(output)?;
    let old = match fs::File::open(target) {
        Ok(mut original) => Some(stamp(&mut original)?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    let sidecar = directory.join(&key);
    // Each data file belongs to one exact export. Publish it first so a failed image replace
    // leaves the original image and its editing data paired.
    let has_data = data.is_some();
    let existed = sidecar.exists();
    if let Some(data) = data {
        text::write_atomically(&sidecar, |file| data.write(file))?;
        if old.as_deref() == Some(&key) {
            return Ok(());
        }
    }
    if let Err(error) = text::write_atomically(target, |file| io::copy(output, file).map(|_| ())) {
        if has_data && !existed {
            let _ = fs::remove_file(&sidecar);
        }
        return Err(error);
    }
    if !has_data && existed {
        fs::remove_file(&sidecar)?;
    }
    if let Some(old) = old.filter(|old| old != &key) {
        let _ = fs::remove_file(directory.join(old));
    }
    Ok(())
}

pub(super) fn save(raster: &Raster, path: &Path) -> io::Result<()> {
    let format =
        writable_format(path).ok_or_else(|| io::Error::other(i18n::text("image.save.format")))?;
    let mut output = tab_cache::file()?;
    if raster.layers.is_some() {
        edit::encode(&mut output, &raster.composite()?, format)?;
    } else {
        edit::encode(&mut output, &raster.pixels, format)?;
    }
    output.rewind()?;
    let needs_data = raster.dirty() || raster.project || format == ImageFormat::Jpeg;
    publish(
        path,
        &mut output,
        needs_data.then_some(Data::Raster(raster)),
    )
}

pub(in crate::app) fn copy(source: &Path, target: &Path) -> io::Result<()> {
    let mut original = fs::File::open(source)?;
    let data = stored(source, &mut original)?.map(|(_, file)| Data::Stored(file));
    publish(target, &mut original, data)
}

pub(in crate::app) fn rename(source: &Path, target: &Path) -> io::Result<()> {
    if same_path(source, target) || target.exists() {
        return move_path(source, target);
    }
    let mut original = fs::File::open(source)?;
    let data = stored(source, &mut original)?;
    drop(original);
    let Some((key, data)) = data else {
        return move_path(source, target);
    };
    let destination = directory(target)?;
    let _lock = lock(&destination)?;
    if target.exists() {
        return move_path(source, target);
    }
    let old = directory(source)?.join(&key);
    let new = destination.join(key);
    let existed = new.exists();
    text::write_atomically(&new, |file| Data::Stored(data).write(file))?;
    let result = move_path(source, target);
    if result.is_ok() {
        let _ = fs::remove_file(old);
    } else if !existed {
        let _ = fs::remove_file(new);
    }
    result
}

pub(in crate::app) fn data_path(path: &Path) -> io::Result<Option<PathBuf>> {
    let mut image = fs::File::open(path)?;
    let Some((key, _)) = stored(path, &mut image)? else {
        return Ok(None);
    };
    Ok(Some(directory(path)?.join(key)))
}

pub(in crate::app) fn initialize(path: &Path) -> io::Result<()> {
    let directory = directory(path)?;
    let _lock = lock(&directory)?;
    let mut file = fs::File::open(path)?;
    let data = directory.join(stamp(&mut file)?);
    if data.is_file() {
        return Ok(());
    }
    let raster = Raster::new(edit::load_raster(path)?, false);
    text::write_atomically(&data, |file| write_data(file, &raster))
}

pub(in crate::app) fn discard_staging(path: &Path) {
    if let Ok(Some(data)) = data_path(path) {
        let _ = fs::remove_file(data);
    }
    if let Ok(directory) = directory(path) {
        let _ = fs::remove_file(directory.join("write.lock"));
        let _ = fs::remove_dir(directory);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_sidecar_preserves_layers_through_conversion_and_rejects_an_external_replacement()
    -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("maker-image-layers-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let source = dir.join("source.png");
        let jpeg = dir.join("converted.jpg");
        let png = dir.join("restored.png");
        let backup = dir.join("copy.png");
        let renamed = dir.join("renamed.png");
        let base = RgbaImage::from_pixel(40, 32, Rgba([40, 80, 120, 110]));
        let mut raster = Raster::new(base.clone(), false);
        let outline = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="32" viewBox="0 0 40 32" preserveAspectRatio="none"><rect x="5" y="6" width="10" height="12" fill="red"/><text x="3" y="28" font-family="Arial" font-size="10">Before</text></svg>"#;
        assert!(raster.replace_layers(outline.into())?);
        let saved = raster.composite()?;
        assert_eq!(*saved.get_pixel(6, 7), Rgba([255, 0, 0, 255]));
        raster.save(&source)?;
        assert!(
            data_path(&source)?
                .unwrap()
                .starts_with(dir.join(".maker/image/source.png"))
        );
        assert_eq!(edit::load_raster(&source)?, saved);
        assert_eq!(open(&source)?.layer_source().as_deref(), Some(outline));
        copy(&source, &backup)?;
        assert_eq!(fs::read(&source)?, fs::read(&backup)?);
        assert_eq!(open(&backup)?.layer_source().as_deref(), Some(outline));
        rename(&backup, &renamed)?;
        assert!(!backup.exists());
        assert_eq!(open(&renamed)?.layer_source().as_deref(), Some(outline));
        open(&source)?.save(&jpeg)?;
        assert_eq!(edit::load_raster(&jpeg)?.get_pixel(0, 0)[3], 255);
        let converted = open(&jpeg)?;
        assert_eq!(converted.pixels, base);
        assert_eq!(converted.layer_source().as_deref(), Some(outline));
        converted.save(&png)?;
        assert_eq!(edit::load_raster(&png)?, saved);
        assert_eq!(open(&png)?.layer_source().as_deref(), Some(outline));
        let mut draft = read_draft(&raster.draft()?)?;
        assert_eq!(draft.layer_source().as_deref(), Some(outline));
        assert!(draft.resize(80, 32));
        assert_eq!(*draft.composite()?.get_pixel(13, 7), Rgba([255, 0, 0, 255]));
        assert!(draft.history(false));
        assert_eq!(draft.composite()?, saved);
        assert!(raster.history(false));
        assert!(!raster.dirty());
        assert_eq!(raster.composite()?, base);
        assert!(raster.history(true));
        assert_eq!(raster.composite()?, saved);
        let foreign = RgbaImage::from_pixel(40, 32, Rgba([16, 10, 213, 255]));
        foreign.save(&source).map_err(io::Error::other)?;
        let changed = open(&source)?;
        assert!(changed.layers.is_none());
        assert_eq!(changed.pixels, foreign);
        for path in [source, jpeg, png, renamed] {
            fs::remove_file(path)?;
        }
        // These are the temporary directories created by this test.
        for name in [
            "source.png",
            "converted.jpg",
            "restored.png",
            "copy.png",
            "renamed.png",
        ] {
            let data = dir.join(".maker/image").join(name);
            for file in fs::read_dir(&data)? {
                fs::remove_file(file?.path())?;
            }
            fs::remove_dir(data)?;
        }
        fs::remove_dir(dir.join(".maker/image"))?;
        fs::remove_dir(dir.join(".maker"))?;
        fs::remove_dir(dir)
    }
}
