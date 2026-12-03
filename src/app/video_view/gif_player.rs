use super::*;
use image::{AnimationDecoder, ImageDecoder, codecs::gif::GifDecoder};
use std::{
    io::{BufReader, Seek},
    time::Instant,
};

pub(super) const READY_EVENT: i32 = -1;
const MAX_PIXELS: u64 = 4096 * 4096;
const MAX_FRAMES: usize = 1_000_000;

pub(super) fn is_gif(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("gif"))
}

pub(super) fn is_animated_or_empty(path: &Path) -> bool {
    let Ok(file) = fs::File::open(path) else {
        return false;
    };
    if file.metadata().is_ok_and(|metadata| metadata.len() == 0) {
        return true;
    }
    metadata_reader(file).is_ok_and(|mut decoder| {
        (0..2).all(|_| decoder.next_frame_info().is_ok_and(|frame| frame.is_some()))
    })
}

fn metadata_reader(file: fs::File) -> io::Result<gif::Decoder<fs::File>> {
    let mut options = gif::DecodeOptions::new();
    options.skip_frame_decoding(true);
    options.read_info(file).map_err(io::Error::other)
}

pub(super) struct Info {
    pub(super) dimensions: (u32, u32),
    ends: Vec<u64>,
    repeat: gif::Repeat,
}

impl Info {
    pub(super) fn duration(&self) -> f64 {
        self.ends.last().copied().unwrap_or(0) as f64 / 1000.0
    }

    fn frame_at(&self, seconds: f64) -> usize {
        self.ends
            .partition_point(|&end| end as f64 <= seconds * 1000.0)
            .min(self.ends.len() - 1)
    }
}

enum Event {
    Opened(Info),
    Frame(usize, Vec<u8>),
}

pub(super) struct Player {
    requests: mpsc::SyncSender<usize>,
    events: mpsc::Receiver<io::Result<Event>>,
    cancelled: Arc<AtomicBool>,
    pub(super) info: Option<Info>,
    pub(super) bitmap: Option<AlphaBitmap>,
    frame: Option<usize>,
    pending: bool,
    clock: Option<(Instant, f64)>,
    repeats: Option<u64>,
}

impl Player {
    pub(super) fn open(owner: Handle, token: usize, path: PathBuf) -> io::Result<Self> {
        let (requests, inbox) = mpsc::sync_channel(1);
        let (outbox, events) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&cancelled);
        thread::Builder::new()
            .name("maker-gif".into())
            .spawn(move || {
                let send = |event| {
                    !stop.load(Ordering::Relaxed)
                        && outbox.send(event).is_ok()
                        && unsafe { PostMessageW(owner, READY, token, READY_EVENT as isize) } != 0
                };
                if let Err(error) = decode(path, inbox, &stop, |event| send(Ok(event))) {
                    send(Err(error));
                }
            })?;
        Ok(Self {
            requests,
            events,
            cancelled,
            info: None,
            bitmap: None,
            frame: None,
            pending: false,
            clock: None,
            repeats: Some(0),
        })
    }

    pub(super) fn receive(&mut self, time: f64) -> io::Result<bool> {
        match self.events.try_recv() {
            Ok(Ok(Event::Opened(info))) => {
                self.info = Some(info);
                self.restart_loops();
            }
            Ok(Ok(Event::Frame(index, pixels))) => {
                self.pending = false;
                let info = self.info.as_ref().unwrap();
                // Keep the prior frame on screen if a newer seek was requested in the meantime.
                if self.bitmap.is_none() || index == info.frame_at(time) || self.clock.is_some() {
                    let (width, height) = info.dimensions;
                    self.bitmap = Some(AlphaBitmap::new(width as i32, height as i32, &pixels)?);
                    self.frame = Some(index);
                }
            }
            Ok(Err(error)) => return Err(error),
            Err(_) => return Ok(false),
        }
        Ok(true)
    }

    pub(super) fn request(&mut self, time: f64) {
        if !self.pending
            && let Some(info) = &self.info
        {
            let target = info.frame_at(time);
            if Some(target) != self.frame {
                self.pending = self.requests.try_send(target).is_ok();
            }
        }
    }

    pub(super) fn restart_loops(&mut self) {
        self.repeats = match self.info.as_ref().unwrap().repeat {
            gif::Repeat::Finite(count) => Some(u64::from(count)),
            gif::Repeat::Infinite => None,
        };
    }

    pub(super) fn reset_clock(&mut self, time: f64, playing: bool) {
        self.clock = playing.then(|| (Instant::now(), time));
    }

    pub(super) fn tick(&mut self, rate: f64) -> (f64, bool) {
        self.advance(rate, Instant::now())
    }

    fn advance(&mut self, rate: f64, now: Instant) -> (f64, bool) {
        let (start, position) = self.clock.expect("GIF is playing");
        let elapsed = now.saturating_duration_since(start).as_secs_f64() * rate + position;
        let duration = self.info.as_ref().unwrap().duration();
        if elapsed < duration {
            return (elapsed, false);
        }
        let loops = (elapsed / duration) as u64;
        if let Some(remaining) = &mut self.repeats {
            if loops > *remaining {
                self.clock = None;
                return (duration, true);
            }
            *remaining -= loops;
        }
        let time = elapsed % duration;
        self.clock = Some((now, time));
        (time, false)
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

fn decode(
    path: PathBuf,
    requests: mpsc::Receiver<usize>,
    cancelled: &AtomicBool,
    send: impl Fn(Event) -> bool,
) -> io::Result<()> {
    let file = fs::File::open(path)?;
    let mut metadata = metadata_reader(file.try_clone()?)?;
    let dimensions = (u32::from(metadata.width()), u32::from(metadata.height()));
    if u64::from(dimensions.0) * u64::from(dimensions.1) > MAX_PIXELS {
        return Err(io::Error::other(i18n::text("video.gif_limit")));
    }
    let mut ends = Vec::new();
    let mut elapsed = 0u64;
    while let Some(frame) = metadata.next_frame_info().map_err(io::Error::other)? {
        if cancelled.load(Ordering::Relaxed) {
            return Ok(());
        }
        if ends.len() == MAX_FRAMES {
            return Err(io::Error::other(i18n::text("video.gif_limit")));
        }
        elapsed += u64::from(frame.delay.max(1)) * 10;
        ends.push(elapsed);
    }
    if ends.is_empty() {
        return Err(io::Error::other(i18n::text("video.no_track")));
    }
    if !send(Event::Opened(Info {
        dimensions,
        ends,
        repeat: metadata.repeat(),
    })) {
        return Ok(());
    }
    drop(metadata);
    let mut frames = frames_from_start(&file)?;
    let mut next = 0;
    while let Ok(target) = requests.recv() {
        if target < next {
            frames = frames_from_start(&file)?;
            next = 0;
        }
        while next <= target {
            if cancelled.load(Ordering::Relaxed) {
                return Ok(());
            }
            let frame = frames
                .next()
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::UnexpectedEof, i18n::text("video.codec"))
                })?
                .map_err(io::Error::other)?;
            if next == target {
                let mut pixels = frame.into_buffer().into_raw();
                for pixel in pixels.chunks_exact_mut(4) {
                    if pixel[3] == 0 {
                        pixel[..3].fill(0);
                    }
                    pixel.swap(0, 2);
                }
                if !send(Event::Frame(target, pixels)) {
                    return Ok(());
                }
            }
            next += 1;
        }
    }
    Ok(())
}

fn frames_from_start(file: &fs::File) -> io::Result<image::Frames<'static>> {
    let mut input = BufReader::new(file.try_clone()?);
    input.rewind()?;
    let mut decoder = GifDecoder::new(input).map_err(io::Error::other)?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_PIXELS * 12);
    decoder.set_limits(limits).map_err(io::Error::other)?;
    Ok(decoder.into_frames())
}

#[cfg(test)]
#[test]
fn playback_clock_honors_encoded_repetitions_and_rate() {
    use std::time::Duration;

    let (requests, _request_receiver) = mpsc::sync_channel(1);
    let (_event_sender, events) = mpsc::channel();
    let mut player = Player {
        requests,
        events,
        cancelled: Arc::new(AtomicBool::new(false)),
        info: Some(Info {
            dimensions: (1, 1),
            ends: vec![500, 1000],
            repeat: gif::Repeat::Finite(1),
        }),
        bitmap: None,
        frame: None,
        pending: false,
        clock: None,
        repeats: Some(0),
    };
    let start = Instant::now();
    player.restart_loops();
    player.clock = Some((start, 0.0));
    assert_eq!(
        player.advance(2.0, start + Duration::from_millis(250)),
        (0.5, false)
    );
    assert_eq!(
        player.advance(2.0, start + Duration::from_millis(625)),
        (0.25, false)
    );
    assert_eq!(
        player.advance(2.0, start + Duration::from_millis(1000)),
        (1.0, true)
    );
    player.info.as_mut().unwrap().repeat = gif::Repeat::Infinite;
    player.restart_loops();
    player.clock = Some((start, 0.0));
    assert_eq!(
        player.advance(1.0, start + Duration::from_millis(3250)),
        (0.25, false)
    );
}
