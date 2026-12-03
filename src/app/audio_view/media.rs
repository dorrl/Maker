use super::*;
use std::{ffi::c_void, ptr, sync::atomic::AtomicU64};
use windows::{
    Media::{
        MediaProperties::{AudioEncodingQuality, MediaEncodingProfile},
        Transcoding::MediaTranscoder,
    },
    Storage::StorageFile,
    Win32::{
        Media::MediaFoundation::*,
        System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    },
    core::{HRESULT, HSTRING, Interface, PCWSTR},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum FileFormat {
    Wav,
    Mp3,
    Flac,
    M4a,
    Wma,
    Aac,
}

impl FileFormat {
    pub(in crate::app) fn of(path: &Path) -> Option<Self> {
        let extension = path.extension()?;
        [
            Self::Wav,
            Self::Mp3,
            Self::Flac,
            Self::M4a,
            Self::Wma,
            Self::Aac,
        ]
        .into_iter()
        .find(|format| extension.eq_ignore_ascii_case(format.extension()))
    }

    pub(in crate::app) fn extension(self) -> &'static str {
        match self {
            Self::Wav => "wav",
            Self::Mp3 => "mp3",
            Self::Flac => "flac",
            Self::M4a => "m4a",
            Self::Wma => "wma",
            Self::Aac => "aac",
        }
    }

    pub(in crate::app) fn writable(path: &Path) -> Option<Self> {
        Self::of(path).filter(|format| *format != Self::Aac)
    }

    pub(in crate::app) fn save_dialog(
        self,
        owner: Handle,
        name: &OsStr,
    ) -> io::Result<Option<PathBuf>> {
        let filters = i18n::text("audio.save.filter");
        let index = match self {
            Self::Wav | Self::Aac => 1,
            Self::Mp3 => 2,
            Self::Flac => 3,
            Self::M4a => 4,
            Self::Wma => 5,
        };
        save_file_dialog(owner, name, filters, index, self.extension())
    }

    pub(super) fn decode(self, path: &Path) -> io::Result<Wave> {
        if self == Self::Wav {
            return Wave::open(path);
        }
        let meta = fs::metadata(path)?;
        if !meta.is_file() {
            return Err(io::Error::other(i18n::text("audio.invalid")));
        }
        if meta.len() == 0 {
            return Ok(Wave::blank());
        }
        decode(path)
    }

    pub(super) fn save(self, wave: &Wave, path: &Path) -> io::Result<()> {
        if self == Self::Wav {
            return wave.save(path);
        }
        if wave.frames() == 0 {
            return text::write_atomically(path, |_| Ok(()));
        }
        let temp = TranscodeFiles::new(self)?;
        let input = fs::File::create(&temp.input)?;
        wave.write_file(input)?;
        fs::File::create(&temp.output)?;
        thread::scope(|scope| {
            let worker = thread::Builder::new()
                .name("maker-audio-encode".into())
                .spawn_scoped(scope, || {
                    self.transcode(&temp, wave.rate(), wave.channels())
                })?;
            worker
                .join()
                .map_err(|_| io::Error::other(i18n::text("audio.encode.failed")))?
        })?;
        let mut encoded = fs::File::open(&temp.output)?;
        if encoded.metadata()?.len() == 0 {
            return Err(io::Error::other(i18n::text("audio.encode.failed")));
        }
        text::write_atomically(path, |result| {
            io::copy(&mut encoded, result)?;
            Ok(())
        })
    }

    fn transcode(self, temp: &TranscodeFiles, rate: u32, channels: usize) -> io::Result<()> {
        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) {
                unsafe { RoUninitialize() };
            }
        }
        let encode = || -> windows::core::Result<bool> {
            unsafe {
                RoInitialize(RO_INIT_MULTITHREADED)?;
            }
            let _apartment = Apartment;
            let source = StorageFile::GetFileFromPathAsync(&HSTRING::from(temp.input.as_os_str()))?
                .join()?;
            let output =
                StorageFile::GetFileFromPathAsync(&HSTRING::from(temp.output.as_os_str()))?
                    .join()?;
            let quality = AudioEncodingQuality::High;
            let profile = match self {
                Self::Mp3 => MediaEncodingProfile::CreateMp3(quality)?,
                Self::Flac => MediaEncodingProfile::CreateFlac(quality)?,
                Self::M4a => MediaEncodingProfile::CreateM4a(quality)?,
                Self::Wma => MediaEncodingProfile::CreateWma(quality)?,
                _ => unreachable!("output format is checked before encoding"),
            };
            let audio = profile.Audio()?;
            audio.SetChannelCount(channels as u32)?;
            if self == Self::Flac && (8_000..=192_000).contains(&rate)
                || matches!(rate, 32_000 | 44_100 | 48_000)
            {
                audio.SetSampleRate(rate)?;
            }
            if self == Self::Flac {
                audio.SetBitsPerSample(24)?;
            }
            let transcode = MediaTranscoder::new()?
                .PrepareFileTranscodeAsync(&source, &output, &profile)?
                .join()?;
            if !transcode.CanTranscode()? {
                return Ok(false);
            }
            transcode.TranscodeAsync()?.join()?;
            Ok(true)
        };
        match encode() {
            Ok(true) => Ok(()),
            Ok(false) => Err(io::Error::other(i18n::text("audio.encode.failed"))),
            Err(error) => Err(media_error("audio.encode.error", error)),
        }
    }
}

struct TranscodeFiles {
    directory: PathBuf,
    input: PathBuf,
    output: PathBuf,
}

impl TranscodeFiles {
    fn new(format: FileFormat) -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let directory =
                std::env::temp_dir().join(format!("Maker-audio-{}-{id}", std::process::id()));
            match fs::create_dir(&directory) {
                Ok(()) => {
                    return Ok(Self {
                        input: directory.join("input.wav"),
                        output: directory.join("output").with_extension(format.extension()),
                        directory,
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
    }
}

impl Drop for TranscodeFiles {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.input);
        let _ = fs::remove_file(&self.output);
        let _ = fs::remove_dir(&self.directory);
    }
}

fn media_error(key: &'static str, error: windows::core::Error) -> io::Error {
    io::Error::other(i18n::message(key, &[error.to_string()]))
}

struct DecoderApi {
    startup: unsafe extern "system" fn(u32, u32) -> HRESULT,
    shutdown: unsafe extern "system" fn() -> HRESULT,
    create_type: unsafe extern "system" fn(*mut *mut c_void) -> HRESULT,
    create_reader: unsafe extern "system" fn(PCWSTR, *mut c_void, *mut *mut c_void) -> HRESULT,
}

impl DecoderApi {
    fn load() -> Option<Self> {
        // Load only when opening non-WAV audio so Windows without Media Foundation can still run Maker.
        let platform = system_library("mfplat.dll");
        let reader = system_library("mfreadwrite.dll");
        if platform == 0 || reader == 0 {
            return None;
        }
        macro_rules! entry {
            ($module:expr, $name:literal, $ty:ty) => {{
                let address = unsafe { GetProcAddress($module, concat!($name, "\0").as_ptr()) };
                if address.is_null() {
                    return None;
                }
                unsafe { std::mem::transmute::<*mut c_void, $ty>(address) }
            }};
        }
        Some(Self {
            startup: entry!(
                platform,
                "MFStartup",
                unsafe extern "system" fn(u32, u32) -> HRESULT
            ),
            shutdown: entry!(
                platform,
                "MFShutdown",
                unsafe extern "system" fn() -> HRESULT
            ),
            create_type: entry!(
                platform,
                "MFCreateMediaType",
                unsafe extern "system" fn(*mut *mut c_void) -> HRESULT
            ),
            create_reader: entry!(
                reader,
                "MFCreateSourceReaderFromURL",
                unsafe extern "system" fn(PCWSTR, *mut c_void, *mut *mut c_void) -> HRESULT
            ),
        })
    }
}

struct MediaFoundation(&'static DecoderApi);

impl Drop for MediaFoundation {
    fn drop(&mut self) {
        let _ = unsafe { (self.0.shutdown)() };
    }
}

fn decode(path: &Path) -> io::Result<Wave> {
    static API: LazyLock<Option<DecoderApi>> = LazyLock::new(DecoderApi::load);
    let api = API
        .as_ref()
        .ok_or_else(|| io::Error::other(i18n::text("audio.codec.unavailable")))?;
    let _ole = Ole::init()?;
    let path = HSTRING::from(std::path::absolute(path)?.as_os_str());
    let decode_error = |error| media_error("audio.decode.error", error);
    unsafe {
        (api.startup)(MF_VERSION, MFSTARTUP_FULL)
            .ok()
            .map_err(decode_error)?;
    }
    let _foundation = MediaFoundation(api);
    let (reader, media_type) = unsafe {
        let mut raw = ptr::null_mut();
        (api.create_reader)(PCWSTR(path.as_ptr()), ptr::null_mut(), &mut raw)
            .ok()
            .map_err(decode_error)?;
        let reader = IMFSourceReader::from_raw(raw);
        let mut raw = ptr::null_mut();
        (api.create_type)(&mut raw).ok().map_err(decode_error)?;
        (reader, IMFMediaType::from_raw(raw))
    };
    let stream = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
    let configure = || -> windows::core::Result<()> {
        unsafe {
            let input = reader.GetCurrentMediaType(stream)?;
            media_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            if input.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS).unwrap_or(2) > 2 {
                media_type.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
            }
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            reader.SetStreamSelection(stream, true)?;
            media_type.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float)?;
            if reader
                .SetCurrentMediaType(stream, None, &media_type)
                .is_err()
            {
                media_type.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
                media_type.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                reader.SetCurrentMediaType(stream, None, &media_type)?;
            }
        }
        Ok(())
    };
    configure().map_err(decode_error)?;
    let current = || unsafe {
        let format = reader.GetCurrentMediaType(stream).map_err(decode_error)?;
        let rate = format
            .GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)
            .map_err(decode_error)?;
        let channels = format
            .GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)
            .map_err(decode_error)? as usize;
        let bits = format
            .GetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE)
            .map_err(decode_error)?;
        let subtype = format.GetGUID(&MF_MT_SUBTYPE).map_err(decode_error)?;
        if subtype != MFAudioFormat_Float && subtype != MFAudioFormat_PCM
            || !matches!(
                (subtype == MFAudioFormat_Float, bits),
                (true, 32) | (false, 16)
            )
        {
            return Err(io::Error::other(i18n::text("audio.invalid")));
        }
        Ok((rate, channels, bits as usize / 8))
    };
    let output = current()?;
    let (rate, channels, width) = output;
    let mut wave = Wave::decoded(rate, channels)?;
    let limit = wave.max_samples();
    let wave::Samples::Single(samples) = &mut wave.samples else {
        unreachable!("media decoder produces 16-bit PCM or 32-bit float");
    };
    loop {
        let mut flags = 0;
        let mut sample = None;
        unsafe { reader.ReadSample(stream, 0, None, Some(&mut flags), None, Some(&mut sample)) }
            .map_err(decode_error)?;
        if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0
            || flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0
                && current()? != output
        {
            return Err(io::Error::other(i18n::text("audio.invalid")));
        }
        if let Some(sample) = sample {
            let buffer = unsafe { sample.ConvertToContiguousBuffer() }.map_err(decode_error)?;
            let (mut bytes, mut length) = (ptr::null_mut(), 0);
            unsafe { buffer.Lock(&mut bytes, None, Some(&mut length)) }.map_err(decode_error)?;
            let result = (|| {
                let length = length as usize;
                if length == 0 {
                    return Ok(());
                }
                if bytes.is_null() || length % (width * channels) != 0 {
                    return Err(io::Error::other(i18n::text("audio.invalid")));
                }
                if samples.len() + length / width > limit {
                    return Err(wave::too_long());
                }
                let data = unsafe { std::slice::from_raw_parts(bytes, length) };
                samples.extend(data.chunks_exact(width).map(|bytes| {
                    if width == 4 {
                        let sample = f32::from_le_bytes(bytes.try_into().unwrap());
                        if sample.is_finite() { sample } else { 0.0 }
                    } else {
                        f32::from(i16::from_le_bytes(bytes.try_into().unwrap())) / 32768.0
                    }
                }));
                Ok(())
            })();
            let unlocked = unsafe { buffer.Unlock() }.map_err(decode_error);
            result.and(unlocked)?;
        }
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
            break;
        }
    }
    samples.shrink_to_fit();
    Ok(wave)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires Windows Media Foundation codecs"]
    fn windows_codecs_save_and_reopen_audio() -> io::Result<()> {
        let mut source = Wave::blank();
        source.format.rate = 44_100;
        source.format.channels = 2;
        for frame in 0..44_100 {
            let note = (std::f64::consts::TAU * f64::from(frame) / 100.0).sin();
            source.samples.edit().extend([note * 0.5, note * 0.25]);
        }
        for format in [
            FileFormat::Mp3,
            FileFormat::Flac,
            FileFormat::M4a,
            FileFormat::Wma,
        ] {
            let temp = TranscodeFiles::new(format)?;
            format.save(&source, &temp.output).map_err(|error| {
                io::Error::other(format!("{} save: {error}", format.extension()))
            })?;
            let decoded = open(&temp.output).map_err(|error| {
                io::Error::other(format!("{} open: {error}", format.extension()))
            })?;
            assert_eq!(decoded.channels(), 2, "{}", format.extension());
            assert_eq!(decoded.rate(), 44_100, "{}", format.extension());
            assert!(
                decoded.frames().abs_diff(source.frames()) < 4_410,
                "{}: {} frames",
                format.extension(),
                decoded.frames()
            );
            assert!(decoded.samples.iter().any(|sample| sample > 0.2));
            if format == FileFormat::Mp3 {
                // Imported samples use floating-point WAV as the encoder's intermediate format.
                format.save(&decoded, &temp.output)?;
                assert!(open(&temp.output)?.frames() > 0);
            }
        }
        Ok(())
    }
}
