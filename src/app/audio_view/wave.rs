use super::*;
use std::{
    io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    ops::Range,
};

// Keep decoded samples and session drafts within the workspace's memory and size limits.
pub(super) const MAX_SAMPLES: usize = 24_000_000;
const DRAFT_PREFIX: &str = "\0maker-audio-wav:";
const SUBFORMAT_SUFFIX: &[u8] = &[0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71];

#[derive(Clone, Copy)]
pub(super) struct Format {
    pub rate: u32,
    pub channels: usize,
    bits: u16,
    float: bool,
    valid_bits: u16,
    channel_mask: Option<u32>,
}

#[derive(Clone)]
pub(in crate::app) struct Wave {
    pub(super) format: Format,
    pub(super) samples: Samples,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Precision {
    Single,
    Double,
}

impl Precision {
    pub fn bytes(self) -> usize {
        match self {
            Self::Single => size_of::<f32>(),
            Self::Double => size_of::<f64>(),
        }
    }
}

#[derive(Clone, Debug)]
pub(super) enum Samples {
    Single(Vec<f32>),
    Double(Vec<f64>),
    Mapped(Arc<tab_cache::Mapped>, Precision),
}

pub(super) enum SampleSlice<'a> {
    Single(&'a [f32]),
    Double(&'a [f64]),
}

impl Samples {
    fn with_capacity(precision: Precision, len: usize) -> Self {
        match precision {
            Precision::Single => Self::Single(Vec::with_capacity(len)),
            Precision::Double => Self::Double(Vec::with_capacity(len)),
        }
    }

    pub fn precision(&self) -> Precision {
        match self {
            Self::Single(_) => Precision::Single,
            Self::Double(_) => Precision::Double,
            Self::Mapped(_, precision) => *precision,
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Self::Single(samples) => samples.len(),
            Self::Double(samples) => samples.len(),
            Self::Mapped(data, precision) => data.bytes().len() / precision.bytes(),
        }
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn byte_capacity(&self) -> usize {
        match self {
            Self::Single(samples) => samples.capacity() * size_of::<f32>(),
            Self::Double(samples) => samples.capacity() * size_of::<f64>(),
            Self::Mapped(..) => 0,
        }
    }

    pub fn at(&self, index: usize) -> f64 {
        match self {
            Self::Single(samples) => f64::from(samples[index]),
            Self::Double(samples) => samples[index],
            Self::Mapped(..) => match self.slice(index..index + 1) {
                SampleSlice::Single(samples) => f64::from(samples[0]),
                SampleSlice::Double(samples) => samples[0],
            },
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = f64> + '_ {
        (0..self.len()).map(|index| self.at(index))
    }

    #[cfg(test)]
    pub fn values(&self) -> Vec<f64> {
        self.copy_range(0..self.len())
    }

    pub fn slice(&self, range: Range<usize>) -> SampleSlice<'_> {
        match self {
            Self::Single(samples) => SampleSlice::Single(&samples[range]),
            Self::Double(samples) => SampleSlice::Double(&samples[range]),
            Self::Mapped(data, precision) => {
                let bytes = data.bytes();
                let len = bytes.len() / precision.bytes();
                // The view is page-aligned and was written as this native float type.
                // All possible bit patterns are valid for both types.
                unsafe {
                    match precision {
                        Precision::Single => {
                            let samples = std::slice::from_raw_parts(bytes.as_ptr().cast(), len);
                            SampleSlice::Single(&samples[range])
                        }
                        Precision::Double => {
                            let samples = std::slice::from_raw_parts(bytes.as_ptr().cast(), len);
                            SampleSlice::Double(&samples[range])
                        }
                    }
                }
            }
        }
    }

    pub fn copy_range(&self, range: Range<usize>) -> Vec<f64> {
        match self.slice(range) {
            SampleSlice::Single(samples) => samples.iter().copied().map(f64::from).collect(),
            SampleSlice::Double(samples) => samples.to_vec(),
        }
    }

    pub fn into_double(self) -> Vec<f64> {
        match self {
            Self::Single(samples) => samples.into_iter().map(f64::from).collect(),
            Self::Double(samples) => samples,
            mapped @ Self::Mapped(..) => mapped.copy_range(0..mapped.len()),
        }
    }

    pub fn edit(&mut self) -> &mut Vec<f64> {
        if !matches!(self, Self::Double(_)) {
            let old = std::mem::replace(self, Self::Double(Vec::new()));
            *self = Self::Double(old.into_double());
        }
        let Self::Double(samples) = self else {
            unreachable!()
        };
        samples
    }

    pub fn write_cache(&self, mut file: impl Write) -> io::Result<()> {
        match self {
            Self::Single(samples) => file.write_all(unsafe { float_cache_bytes(samples) }),
            Self::Double(samples) => write_double_samples(file, samples),
            Self::Mapped(data, _) => file.write_all(data.bytes()),
        }
    }

    pub fn map(file: fs::File, len: usize, precision: Precision) -> io::Result<Self> {
        if len == 0 {
            return Ok(Self::with_capacity(precision, 0));
        }
        let mapped = tab_cache::Mapped::open(file, len * precision.bytes())?;
        Ok(Self::Mapped(Arc::new(mapped), precision))
    }

    pub fn page(&mut self) -> io::Result<()> {
        if self.byte_capacity() >= tab_cache::MIN_BYTES {
            let mut file = tab_cache::file()?;
            self.write_cache(&mut file)?;
            *self = Self::map(file, self.len(), self.precision())?;
        }
        Ok(())
    }

    pub fn backing_file(&self) -> io::Result<Option<fs::File>> {
        match self {
            Self::Mapped(data, _) => data.backing_file().map(Some),
            _ => Ok(None),
        }
    }
}

pub(super) fn write_double_samples(mut file: impl Write, samples: &[f64]) -> io::Result<()> {
    file.write_all(unsafe { float_cache_bytes(samples) })
}

pub(super) fn read_double_samples(mut file: impl Read, len: usize) -> io::Result<Vec<f64>> {
    unsafe { read_float_cache(&mut file, len) }
}

// Safety: T must be f32 or f64. Both are initialized and have no padding.
unsafe fn float_cache_bytes<T>(samples: &[T]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(samples.as_ptr().cast(), std::mem::size_of_val(samples)) }
}

// Safety: T must be f32 or f64 so every bit pattern is valid.
unsafe fn read_float_cache<T: Copy + Default>(
    file: &mut impl Read,
    len: usize,
) -> io::Result<Vec<T>> {
    let mut samples = vec![T::default(); len];
    // All bit patterns are valid f32 and f64 values.
    let bytes = unsafe {
        std::slice::from_raw_parts_mut(samples.as_mut_ptr().cast(), len * size_of::<T>())
    };
    file.read_exact(bytes)?;
    Ok(samples)
}

impl From<Vec<f64>> for Samples {
    fn from(samples: Vec<f64>) -> Self {
        Self::Double(samples)
    }
}

pub(super) fn too_long() -> io::Error {
    io::Error::other(i18n::text("audio.limit"))
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, i18n::text("audio.invalid"))
}

impl Format {
    pub fn max_samples(self) -> usize {
        if self.bits == 64 {
            16_000_000
        } else {
            MAX_SAMPLES
        }
    }

    fn read(bytes: &[u8]) -> io::Result<Self> {
        if bytes.len() < 16 {
            return Err(invalid());
        }
        let word = |offset| u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap());
        let dword = |offset| u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
        let (mut tag, channels, rate, bits) = (word(0), usize::from(word(2)), dword(4), word(14));
        let (valid_bits, channel_mask) = if tag == 0xfffe {
            if bytes.len() < 40 || word(16) < 22 || bytes[26..40] != *SUBFORMAT_SUFFIX {
                return Err(invalid());
            }
            tag = word(24);
            (word(18), Some(dword(20)))
        } else {
            (bits, None)
        };
        if !(1..=2).contains(&channels)
            || !(1_000..=384_000).contains(&rate)
            || !matches!((tag, bits), (1, 8 | 16 | 24 | 32) | (3, 32 | 64))
            || valid_bits == 0
            || valid_bits > bits
            || tag == 3 && valid_bits != bits
            || usize::from(word(12)) != channels * usize::from(bits / 8)
        {
            return Err(invalid());
        }
        Ok(Self {
            rate,
            channels,
            bits,
            float: tag == 3,
            valid_bits,
            channel_mask,
        })
    }
}

impl Wave {
    pub(super) fn write_track(&self, mut file: impl Write) -> io::Result<()> {
        let format = self.format;
        let mut header = [0; 40];
        header[..2].copy_from_slice(&0xfffe_u16.to_le_bytes());
        header[2..4].copy_from_slice(&(format.channels as u16).to_le_bytes());
        header[4..8].copy_from_slice(&format.rate.to_le_bytes());
        let alignment = format.channels as u16 * (format.bits / 8);
        header[12..14].copy_from_slice(&alignment.to_le_bytes());
        header[14..16].copy_from_slice(&format.bits.to_le_bytes());
        header[16..18].copy_from_slice(&22_u16.to_le_bytes());
        header[18..20].copy_from_slice(&format.valid_bits.to_le_bytes());
        header[20..24].copy_from_slice(&format.channel_mask.unwrap_or(0).to_le_bytes());
        header[24..26].copy_from_slice(&(if format.float { 3_u16 } else { 1 }).to_le_bytes());
        header[26..].copy_from_slice(SUBFORMAT_SUFFIX);
        file.write_all(&header)?;
        file.write_all(&[
            u8::from(format.channel_mask.is_some()),
            self.samples.precision().bytes() as u8,
        ])?;
        file.write_all(&(self.samples.len() as u32).to_le_bytes())?;
        self.samples.write_cache(file)
    }

    pub(super) fn read_track(mut file: impl Read) -> io::Result<Self> {
        let mut header = [0; 46];
        file.read_exact(&mut header)?;
        let mut format = Format::read(&header[..40])?;
        if header[40] == 0 {
            format.channel_mask = None;
        }
        let precision = match header[41] {
            4 => Precision::Single,
            8 => Precision::Double,
            _ => return Err(invalid()),
        };
        let len = u32::from_le_bytes(header[42..].try_into().unwrap()) as usize;
        if len > format.max_samples() || len % format.channels != 0 {
            return Err(invalid());
        }
        let bytes = len * precision.bytes();
        let samples = if bytes >= tab_cache::MIN_BYTES {
            let mut cache = tab_cache::file()?;
            if io::copy(&mut file.take(bytes as u64), &mut cache)? != bytes as u64 {
                return Err(invalid());
            }
            Samples::map(cache, len, precision)?
        } else {
            unsafe {
                match precision {
                    Precision::Single => Samples::Single(read_float_cache(&mut file, len)?),
                    Precision::Double => Samples::Double(read_float_cache(&mut file, len)?),
                }
            }
        };
        Ok(Self { format, samples })
    }

    pub(super) fn blank() -> Self {
        Self {
            format: Format {
                rate: 48_000,
                channels: 1,
                bits: 16,
                float: false,
                valid_bits: 16,
                channel_mask: None,
            },
            samples: Samples::Single(Vec::new()),
        }
    }

    pub(super) fn decoded(rate: u32, channels: usize) -> io::Result<Self> {
        if !(1..=2).contains(&channels) || !(1_000..=384_000).contains(&rate) {
            return Err(invalid());
        }
        Ok(Self {
            format: Format {
                rate,
                channels,
                bits: 32,
                float: true,
                valid_bits: 32,
                channel_mask: None,
            },
            samples: Samples::Single(Vec::new()),
        })
    }

    pub(super) fn rate(&self) -> u32 {
        self.format.rate
    }
    pub(super) fn channels(&self) -> usize {
        self.format.channels
    }
    pub(super) fn frames(&self) -> usize {
        self.samples.len() / self.channels()
    }
    pub(super) fn max_samples(&self) -> usize {
        self.format.max_samples()
    }

    fn read(reader: impl Read + Seek, length: u64) -> io::Result<Self> {
        Self::read_riff(reader, length, |reader, _, offset| {
            reader.seek(SeekFrom::Start(offset)).map(|_| ())
        })
    }

    fn read_riff<R: Read>(
        mut reader: R,
        length: u64,
        reposition: impl Fn(&mut R, u64, u64) -> io::Result<()>,
    ) -> io::Result<Self> {
        let mut riff = [0; 12];
        reader.read_exact(&mut riff)?;
        if &riff[..4] != b"RIFF" || &riff[8..] != b"WAVE" {
            return Err(invalid());
        }
        let end = 8 + u64::from(u32::from_le_bytes(riff[4..8].try_into().unwrap()));
        if end < 12 || end > length {
            return Err(invalid());
        }
        let mut offset = 12;
        let mut position = 12;
        let (mut format, mut data) = (None, None);
        while offset + 8 <= end {
            if position != offset {
                reposition(&mut reader, position, offset)?;
            }
            let mut chunk = [0; 8];
            reader.read_exact(&mut chunk)?;
            let size = u64::from(u32::from_le_bytes(chunk[4..].try_into().unwrap()));
            offset += 8;
            position = offset;
            if offset + size > end {
                return Err(invalid());
            }
            match &chunk[..4] {
                b"fmt " if format.is_none() => {
                    let mut bytes = [0; 40];
                    let bytes = &mut bytes[..size.min(40) as usize];
                    reader.read_exact(bytes)?;
                    position += bytes.len() as u64;
                    format = Some(Format::read(bytes)?);
                }
                b"data" if data.is_none() => data = Some((offset, size as usize)),
                _ => {}
            }
            if format.is_some() && data.is_some() {
                break;
            }
            offset += size + size % 2;
        }
        let (format, (offset, size)) = format.zip(data).ok_or_else(invalid)?;
        let width = usize::from(format.bits / 8);
        if size % (width * format.channels) != 0 {
            return Err(invalid());
        }
        if size / width > format.max_samples() {
            return Err(too_long());
        }
        // Single precision stores every PCM sample up to 24 bits and every
        // 32-bit float exactly. Keep wider source samples at full precision.
        let precision = if format.bits <= 24 || (format.float && width == 4) {
            Precision::Single
        } else {
            Precision::Double
        };
        let mut samples = Samples::with_capacity(precision, size / width);
        let mut bytes = [0; 32 * 1024];
        if position != offset {
            reposition(&mut reader, position, offset)?;
        }
        let mut remaining = size;
        while remaining != 0 {
            let count = remaining.min(bytes.len() / width * width);
            reader.read_exact(&mut bytes[..count])?;
            let decoded = bytes[..count].chunks_exact(width).map(|sample| {
                let value = match (format.float, width) {
                    (true, 4) => f64::from(f32::from_le_bytes(sample.try_into().unwrap())),
                    (true, 8) => f64::from_le_bytes(sample.try_into().unwrap()),
                    (_, 1) => (f64::from(sample[0]) - 128.0) / 128.0,
                    (_, 2) => f64::from(i16::from_le_bytes(sample.try_into().unwrap())) / 32768.0,
                    (_, 3) => {
                        f64::from(i32::from_le_bytes([0, sample[0], sample[1], sample[2]]))
                            / 2147483648.0
                    }
                    (_, 4) => {
                        f64::from(i32::from_le_bytes(sample.try_into().unwrap())) / 2147483648.0
                    }
                    _ => unreachable!(),
                };
                if value.is_finite() { value } else { 0.0 }
            });
            match &mut samples {
                Samples::Single(samples) => samples.extend(decoded.map(|value| value as f32)),
                Samples::Double(samples) => samples.extend(decoded),
                Samples::Mapped(..) => unreachable!("decoding uses an owned sample buffer"),
            }
            remaining -= count;
        }
        Ok(Self { format, samples })
    }

    pub(in crate::app) fn open(path: &Path) -> io::Result<Self> {
        let file = fs::File::open(path)?;
        let length = file.metadata()?.len();
        Self::read(BufReader::new(file), length)
    }

    fn write(&self, writer: &mut impl Write) -> io::Result<()> {
        let format = self.format;
        let width = usize::from(format.bits / 8);
        let data_size = (self.samples.len() * width) as u32;
        let fact_size = if format.float { 12 } else { 0 };
        let fmt_size = if format.channel_mask.is_some() {
            40
        } else if format.float {
            18
        } else {
            16
        };
        let padding = data_size % 2;
        let block = (format.channels * usize::from(format.bits / 8)) as u16;
        let tag: u16 = if format.float { 3 } else { 1 };
        writer.write_all(b"RIFF")?;
        writer.write_all(&(20 + fmt_size + fact_size + data_size + padding).to_le_bytes())?;
        writer.write_all(b"WAVEfmt ")?;
        writer.write_all(&fmt_size.to_le_bytes())?;
        let header_tag = if format.channel_mask.is_some() {
            0xfffe
        } else {
            tag
        };
        writer.write_all(&header_tag.to_le_bytes())?;
        writer.write_all(&(format.channels as u16).to_le_bytes())?;
        writer.write_all(&format.rate.to_le_bytes())?;
        writer.write_all(&(format.rate * u32::from(block)).to_le_bytes())?;
        writer.write_all(&block.to_le_bytes())?;
        writer.write_all(&format.bits.to_le_bytes())?;
        if let Some(mask) = format.channel_mask {
            writer.write_all(&22u16.to_le_bytes())?;
            writer.write_all(&format.valid_bits.to_le_bytes())?;
            writer.write_all(&mask.to_le_bytes())?;
            writer.write_all(&tag.to_le_bytes())?;
            writer.write_all(SUBFORMAT_SUFFIX)?;
        } else if format.float {
            writer.write_all(&0u16.to_le_bytes())?;
        }
        if fact_size != 0 {
            writer.write_all(b"fact\x04\0\0\0")?;
            writer.write_all(&(self.frames() as u32).to_le_bytes())?;
        }
        writer.write_all(b"data")?;
        writer.write_all(&data_size.to_le_bytes())?;
        for sample in self.samples.iter() {
            if format.float && width == 8 {
                writer.write_all(&sample.to_le_bytes())?;
            } else if format.float {
                writer.write_all(
                    &(sample.clamp(-f64::from(f32::MAX), f64::from(f32::MAX)) as f32).to_le_bytes(),
                )?;
            } else {
                let scale = 1i64 << (format.valid_bits - 1);
                let value = ((sample * scale as f64).round() as i64).clamp(-scale, scale - 1);
                let value = value << (format.bits - format.valid_bits);
                if width == 1 {
                    writer.write_all(&[(value + 128) as u8])?;
                } else {
                    writer.write_all(&value.to_le_bytes()[..width])?;
                }
            }
        }
        if padding != 0 {
            writer.write_all(&[0])?;
        }
        Ok(())
    }

    pub(super) fn save(&self, path: &Path) -> io::Result<()> {
        text::write_atomically(path, |file| self.write_file(file))
    }

    pub(super) fn write_file(&self, file: impl Write) -> io::Result<()> {
        let mut writer = BufWriter::new(file);
        self.write(&mut writer)?;
        writer.flush()
    }

    pub(in crate::app) fn draft(&self) -> io::Result<String> {
        use base64::{engine::general_purpose::STANDARD, write::EncoderStringWriter};
        let bytes = self.samples.len() * usize::from(self.format.bits / 8) + 96;
        let mut draft =
            String::with_capacity(DRAFT_PREFIX.len() + base64::encoded_len(bytes, true).unwrap());
        draft.push_str(DRAFT_PREFIX);
        let encoder = EncoderStringWriter::from_consumer(draft, &STANDARD);
        let mut writer = BufWriter::with_capacity(32 * 1024, encoder);
        self.write(&mut writer)?;
        let encoder = writer.into_inner().map_err(|error| error.into_error())?;
        Ok(encoder.into_inner())
    }
}

pub(in crate::app) fn is_draft(draft: &str) -> bool {
    draft.starts_with(DRAFT_PREFIX)
}

pub(in crate::app) fn read_draft(draft: &str) -> io::Result<Wave> {
    use base64::{engine::general_purpose::STANDARD, read::DecoderReader};
    let encoded = draft
        .strip_prefix(DRAFT_PREFIX)
        .ok_or_else(invalid)?
        .as_bytes();
    if !encoded.len().is_multiple_of(4) {
        return Err(invalid());
    }
    let padding = if encoded.ends_with(b"==") {
        2
    } else {
        usize::from(encoded.ends_with(b"="))
    };
    let length = (encoded.len() / 4 * 3 - padding) as u64;
    let mut reader = DecoderReader::new(encoded, &STANDARD);
    let wave = Wave::read_riff(&mut reader, length, |reader, position, offset| {
        let skip = offset.checked_sub(position).ok_or_else(invalid)?;
        if io::copy(&mut reader.take(skip), &mut io::sink())? != skip {
            return Err(invalid());
        }
        Ok(())
    })?;
    io::copy(&mut reader, &mut io::sink())?;
    Ok(wave)
}

pub(in crate::app) fn blank_file() -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    Wave::blank().write(&mut bytes)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_round_trip_preserves_bit_depth_channel_layout_and_draft() -> io::Result<()> {
        for (bits, valid_bits, float, channel_mask) in [
            (8, 8, false, None),
            (16, 16, false, None),
            (24, 20, false, Some(3)),
            (32, 32, false, Some(3)),
            (32, 32, true, Some(3)),
            (64, 64, true, None),
        ] {
            let half = match (bits, float) {
                (32, false) => 0.5 + 2.0_f64.powi(-31),
                (64, true) => 0.5 + f64::EPSILON,
                _ => 0.5,
            };
            let wave = Wave {
                format: Format {
                    rate: 44_100,
                    channels: 2,
                    bits,
                    float,
                    valid_bits,
                    channel_mask,
                },
                samples: vec![-1.0, half, -0.25, 0.0, 0.25, 0.75].into(),
            };
            let draft = wave.draft()?;
            assert!(is_draft(&draft));
            {
                use base64::{Engine, engine::general_purpose::STANDARD};
                let mut bytes = Vec::new();
                wave.write(&mut bytes)?;
                assert_eq!(draft, format!("{DRAFT_PREFIX}{}", STANDARD.encode(bytes)));
            }
            let restored = read_draft(&draft)?;
            assert_eq!(restored.samples.values(), wave.samples.values());
            let bytes_per_sample = if bits == 64 || bits == 32 && !float {
                8
            } else {
                4
            };
            assert_eq!(
                restored.samples.byte_capacity(),
                restored.samples.len() * bytes_per_sample
            );
            assert_eq!(restored.format.channel_mask, channel_mask);
            assert_eq!(restored.format.valid_bits, valid_bits);
            assert_eq!(restored.format.bits, bits);
            assert_eq!(restored.format.float, float);
            assert_eq!(restored.rate(), 44_100);
            assert_eq!(restored.channels(), 2);
        }
        let blank = blank_file()?;
        assert_eq!(
            Wave::read(io::Cursor::new(&blank), blank.len() as u64)?.frames(),
            0
        );
        assert!(
            Wave::read(
                io::Cursor::new(&blank[..blank.len() - 1]),
                blank.len() as u64 - 1
            )
            .is_err()
        );
        Ok(())
    }
}
