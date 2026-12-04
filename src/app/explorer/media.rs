use super::*;
use audio_view::FileFormat;
use image::ImageFormat;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Raster(ImageFormat),
    Audio(FileFormat),
}

impl Kind {
    pub(super) fn of(path: &Path) -> Option<Self> {
        if image_view::is_raster(path) {
            path.extension()
                .and_then(ImageFormat::from_extension)
                .map(Self::Raster)
        } else {
            FileFormat::of(path).map(Self::Audio)
        }
    }

    fn check_target(self, target: &Path) -> io::Result<()> {
        let (valid, error) = match self {
            Self::Raster(_) => (
                image_view::writable_format(target).is_some(),
                "image.save.format",
            ),
            Self::Audio(_) => (FileFormat::writable(target).is_some(), "audio.save.format"),
        };
        if valid {
            Ok(())
        } else {
            Err(io::Error::other(i18n::text(error)))
        }
    }

    fn choose_destination(self, owner: Handle, source: &Path) -> io::Result<Option<PathBuf>> {
        let suggestion = source.with_extension("");
        match self {
            Self::Raster(format) => {
                let (index, extension) = if format == ImageFormat::Png {
                    (2, "jpg")
                } else {
                    (1, "png")
                };
                let suggestion = if suggestion.extension().is_some() {
                    source.with_extension(extension)
                } else {
                    suggestion
                };
                save_file_dialog(
                    owner,
                    suggestion.as_os_str(),
                    i18n::text("image.save.filter"),
                    index,
                    extension,
                )
            }
            Self::Audio(format) => {
                let output = if format == FileFormat::Wav {
                    FileFormat::Mp3
                } else {
                    FileFormat::Wav
                };
                let suggestion = if suggestion.extension().is_some() {
                    source.with_extension(output.extension())
                } else {
                    suggestion
                };
                output.save_dialog(owner, suggestion.as_os_str())
            }
        }
    }

    fn export(self, source: &Path, target: &Path) -> io::Result<()> {
        if Self::of(target) == Some(self) {
            if matches!(self, Self::Raster(_)) {
                return image_view::project::copy(source, target);
            }
            let mut original = fs::File::open(source)?;
            return text::write_atomically(target, |file| {
                io::copy(&mut original, file).map(|_| ())
            });
        }
        match self {
            Self::Raster(_) => image_view::export_raster(source, target),
            Self::Audio(_) => audio_view::export_file(source, target),
        }
    }
}

impl App {
    pub(super) fn export_explorer_media(&mut self, source: &Path) -> io::Result<()> {
        let Some(kind) = Kind::of(source).filter(|_| source.is_file()) else {
            return Ok(());
        };
        let Some(target) = kind.choose_destination(self.window, source)? else {
            return Ok(());
        };
        kind.check_target(&target)?;
        let resolved = target.canonicalize().unwrap_or_else(|_| target.clone());
        if same_path(source, &target) || same_path(&source.canonicalize()?, &resolved) {
            return Err(io::Error::other(i18n::text("explorer.media.same_path")));
        }
        if self
            .find_open_path(&target)
            .or_else(|| self.find_open_path(&resolved))
            .is_some()
        {
            return Err(io::Error::other(i18n::text(
                "ui.this.file.is.already.open.in.another",
            )));
        }
        self.write_explorer_media_copy(source, &target, kind)?;
        self.files_stale = true;
        self.show_files("");
        self.request_git_refresh();
        self.report(i18n::text("ui.saved"));
        Ok(())
    }

    fn write_explorer_media_copy(
        &mut self,
        source: &Path,
        target: &Path,
        kind: Kind,
    ) -> io::Result<()> {
        if let Some(index) = self.find_open_path(source) {
            self.finish_audio(index)?;
            if self.documents[index].modified() {
                self.wake_tab(index)?;
                let document = &self.documents[index];
                if let Some(audio) = &document.audio {
                    return audio.export(target);
                }
                if let Some(image) = document.image.as_ref().filter(|_| document.is_raster()) {
                    return image.save_raster(Some(source), target);
                }
            }
        }
        kind.export(source, target)
    }
}

pub(super) fn rename(source: &Path, target: &Path) -> io::Result<()> {
    let Some(kind) = Kind::of(source) else {
        return move_path(source, target);
    };
    if source.is_dir() {
        return move_path(source, target);
    }
    let raster = matches!(kind, Kind::Raster(_));
    if Kind::of(target) == Some(kind) {
        return if raster {
            image_view::project::rename(source, target)
        } else {
            move_path(source, target)
        };
    }
    if kind == Kind::Raster(ImageFormat::Gif) && video_view::opens_as_video(source) {
        return Err(io::Error::other(i18n::text("explorer.media.animated_gif")));
    }
    kind.check_target(target)?;
    if target.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            i18n::text("explorer.media.exists"),
        ));
    }
    let original = fs::symlink_metadata(source)?;
    if !original.is_file() || original.permissions().readonly() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            i18n::text("explorer.media.unwritable"),
        ));
    }
    let staged = reserve_conversion_path(target)?;
    let result = (|| {
        kind.export(source, &staged)?;
        let current = fs::symlink_metadata(source)?;
        if !current.is_file()
            || current.len() != original.len()
            || current.modified()? != original.modified()?
        {
            return Err(io::Error::other(i18n::text("explorer.media.changed")));
        }
        let source_data = if raster {
            let data = image_view::project::data_path(source)?;
            image_view::project::rename(&staged, target)?;
            data
        } else {
            None
        };
        if !raster {
            move_path(&staged, target)?;
        }
        if let Err(error) = fs::remove_file(source) {
            let target_data = raster
                .then(|| image_view::project::data_path(target).ok().flatten())
                .flatten();
            if let Err(rollback) = fs::remove_file(target) {
                return Err(io::Error::other(i18n::message(
                    "explorer.media.rollback",
                    &[error.to_string(), rollback.to_string()],
                )));
            }
            if let Some(target_data) = target_data {
                let _ = fs::remove_file(target_data);
            }
            return Err(error);
        }
        if let Some(source_data) = source_data {
            let _ = fs::remove_file(source_data);
        }
        Ok(())
    })();
    if raster {
        image_view::project::discard_staging(&staged);
    }
    if result.is_err() {
        let _ = fs::remove_file(&staged);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raster_conversion_preserves_pixels_and_failed_renames_preserve_files() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("maker-image-convert-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let source = dir.join("source.png");
        let copy = dir.join("copy.webp");
        let target = dir.join("renamed.bmp");
        let invalid = dir.join("invalid.png");
        let pixels = image::RgbaImage::from_pixel(3, 2, image::Rgba([15, 70, 110, 255]));
        pixels.save(&source).map_err(io::Error::other)?;
        let original = fs::read(&source)?;

        Kind::of(&source).unwrap().export(&source, &copy)?;
        let bytes = fs::read(&copy)?;
        assert_eq!(image::guess_format(&bytes).unwrap(), ImageFormat::WebP);
        assert_eq!(image::load_from_memory(&bytes).unwrap().to_rgba8(), pixels);
        assert_eq!(fs::read(&source)?, original);
        assert_eq!(
            rename(&source, &copy).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert!(rename(&source, &dir.join("source.mp3")).is_err());
        assert_eq!(fs::read(&source)?, original);
        assert_eq!(fs::read(&copy)?, bytes);

        fs::write(&invalid, b"invalid image")?;
        assert!(rename(&invalid, &target).is_err());
        assert_eq!(fs::read(&invalid)?, b"invalid image");
        assert!(!target.exists());
        assert_eq!(fs::read_dir(&dir)?.count(), 3);

        rename(&source, &target)?;
        assert!(!source.exists());
        let bytes = fs::read(&target)?;
        assert_eq!(image::guess_format(&bytes).unwrap(), ImageFormat::Bmp);
        assert_eq!(image::load_from_memory(&bytes).unwrap().to_rgba8(), pixels);

        for path in [copy, target, invalid] {
            fs::remove_file(path)?;
        }
        fs::remove_dir(dir)
    }

    #[test]
    #[ignore = "requires Windows Media Foundation codecs"]
    fn audio_rename_encodes_flac_and_exports_back_to_wav() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("maker-audio-convert-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let source = dir.join("original.wav");
        let flac = dir.join("renamed.flac");
        let copy = dir.join("copy.wav");
        let rate = 44_100_u32;
        let length = rate * 4;
        let mut wav = Vec::new();
        wav.extend(b"RIFF");
        wav.extend((length + 36).to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
        wav.extend(rate.to_le_bytes());
        wav.extend((rate * 4).to_le_bytes());
        wav.extend(b"\x04\0\x10\0data");
        wav.extend(length.to_le_bytes());
        for frame in 0..rate {
            let sample = if frame % 100 < 50 {
                10_000_i16
            } else {
                -10_000_i16
            };
            wav.extend(sample.to_le_bytes());
            wav.extend(sample.to_le_bytes());
        }
        fs::write(&source, &wav)?;
        rename(&source, &flac)?;
        assert!(!source.exists());
        let encoded = fs::read(&flac)?;
        assert!(encoded.starts_with(b"fLaC"));
        Kind::of(&flac).unwrap().export(&flac, &copy)?;
        let restored = fs::read(&copy)?;
        assert!(restored.starts_with(b"RIFF"));
        assert_eq!(&restored[8..12], b"WAVE");
        assert_eq!(fs::read(&flac)?, encoded);
        fs::remove_file(copy)?;
        fs::remove_file(flac)?;
        fs::remove_dir(dir)
    }
}

fn reserve_conversion_path(target: &Path) -> io::Result<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    loop {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let temp = target
            .with_file_name(format!(".maker-convert-{}-{id}", std::process::id()))
            .with_extension(target.extension().unwrap_or_default());
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
        {
            Ok(_) => return Ok(temp),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
}
