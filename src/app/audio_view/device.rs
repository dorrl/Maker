use super::{effects, wave::Wave, *};
use std::{
    cell::UnsafeCell,
    mem::size_of,
    ops::Range,
    ptr,
    sync::atomic::AtomicUsize,
    time::{Duration, Instant},
};

const MAPPER: u32 = u32::MAX;
const DONE: u32 = 1;
const STARTUP_BUFFERS: usize = 3;
const OUTPUT_BUFFER_MS: usize = 20;
const INPUT_BUFFER_MS: usize = 40;
const HEADER_SIZE: u32 = size_of::<Header>() as u32;

#[repr(C)]
struct Format {
    tag: u16,
    channels: u16,
    rate: u32,
    bytes_per_second: u32,
    alignment: u16,
    bits: u16,
    extra: u16,
}

#[repr(C)]
struct Header {
    data: *mut i16,
    length: u32,
    recorded: u32,
    user: usize,
    flags: u32,
    loops: u32,
    next: *mut Header,
    reserved: usize,
}

#[repr(C)]
struct Position {
    kind: u32,
    value: u32,
    extra: u32,
}

type Open = unsafe extern "system" fn(*mut Handle, u32, *const Format, usize, usize, u32) -> u32;
type HeaderCall = unsafe extern "system" fn(Handle, *mut Header, u32) -> u32;
type DeviceCall = unsafe extern "system" fn(Handle) -> u32;

#[link(name = "winmm")]
unsafe extern "system" {
    fn waveInOpen(
        device: *mut Handle,
        id: u32,
        format: *const Format,
        callback: usize,
        instance: usize,
        flags: u32,
    ) -> u32;
    fn waveInPrepareHeader(device: Handle, header: *mut Header, size: u32) -> u32;
    fn waveInUnprepareHeader(device: Handle, header: *mut Header, size: u32) -> u32;
    fn waveInAddBuffer(device: Handle, header: *mut Header, size: u32) -> u32;
    fn waveInStart(device: Handle) -> u32;
    fn waveInReset(device: Handle) -> u32;
    fn waveInClose(device: Handle) -> u32;
    fn waveOutOpen(
        device: *mut Handle,
        id: u32,
        format: *const Format,
        callback: usize,
        instance: usize,
        flags: u32,
    ) -> u32;
    fn waveOutPrepareHeader(device: Handle, header: *mut Header, size: u32) -> u32;
    fn waveOutUnprepareHeader(device: Handle, header: *mut Header, size: u32) -> u32;
    fn waveOutWrite(device: Handle, header: *mut Header, size: u32) -> u32;
    fn waveOutReset(device: Handle) -> u32;
    fn waveOutClose(device: Handle) -> u32;
    fn waveOutGetPosition(device: Handle, position: *mut Position, size: u32) -> u32;
}

struct Calls {
    open: Open,
    prepare: HeaderCall,
    unprepare: HeaderCall,
    submit: HeaderCall,
    reset: DeviceCall,
    close: DeviceCall,
    error: &'static str,
    count: usize,
    block_ms: usize,
}

const INPUT: Calls = Calls {
    open: waveInOpen,
    prepare: waveInPrepareHeader,
    unprepare: waveInUnprepareHeader,
    submit: waveInAddBuffer,
    reset: waveInReset,
    close: waveInClose,
    error: "audio.input.error",
    count: 8,
    block_ms: INPUT_BUFFER_MS,
};
const OUTPUT: Calls = Calls {
    open: waveOutOpen,
    prepare: waveOutPrepareHeader,
    unprepare: waveOutUnprepareHeader,
    submit: waveOutWrite,
    reset: waveOutReset,
    close: waveOutClose,
    error: "audio.output.error",
    count: 6,
    block_ms: OUTPUT_BUFFER_MS,
};

struct Buffer {
    header: Box<UnsafeCell<Header>>,
    _samples: Box<[UnsafeCell<i16>]>,
    prepared: bool,
    queued: bool,
}

impl Buffer {
    fn new(count: usize) -> Self {
        let samples: Box<[_]> = (0..count).map(|_| UnsafeCell::new(0i16)).collect();
        let header = Box::new(UnsafeCell::new(Header {
            data: samples.as_ptr().cast::<i16>().cast_mut(),
            length: (count * 2) as u32,
            recorded: 0,
            user: 0,
            flags: 0,
            loops: 0,
            next: ptr::null_mut(),
            reserved: 0,
        }));
        Self {
            header,
            _samples: samples,
            prepared: false,
            queued: false,
        }
    }

    fn done(&self) -> bool {
        // The driver updates flags while this header is queued.
        unsafe { ptr::addr_of!((*self.header.get()).flags).read_volatile() & DONE != 0 }
    }
}

struct Device {
    handle: Handle,
    calls: &'static Calls,
    buffers: Vec<Buffer>,
    rate: u32,
    channels: usize,
    frames_per_buffer: usize,
}

impl Device {
    fn open(calls: &'static Calls, formats: &[(u32, usize)]) -> io::Result<Self> {
        let mut error = 0;
        for &(rate, channels) in formats {
            let alignment = (channels * 2) as u16;
            let format = Format {
                tag: 1,
                channels: channels as u16,
                rate,
                bytes_per_second: rate * u32::from(alignment),
                alignment,
                bits: 16,
                extra: 0,
            };
            let mut handle = 0;
            error = unsafe { (calls.open)(&mut handle, MAPPER, &format, 0, 0, 0) };
            if error == 0 {
                let frames_per_buffer = rate as usize * calls.block_ms / 1000;
                let mut device = Self {
                    handle,
                    calls,
                    buffers: Vec::with_capacity(calls.count),
                    rate,
                    channels,
                    frames_per_buffer,
                };
                for _ in 0..calls.count {
                    let mut buffer = Buffer::new(frames_per_buffer * channels);
                    device.check(unsafe {
                        (calls.prepare)(handle, buffer.header.get(), HEADER_SIZE)
                    })?;
                    buffer.prepared = true;
                    device.buffers.push(buffer);
                }
                return Ok(device);
            }
        }
        Err(Self::error(calls, error))
    }

    fn error(calls: &Calls, code: u32) -> io::Error {
        io::Error::other(i18n::message(calls.error, &[code.to_string()]))
    }

    fn check(&self, code: u32) -> io::Result<()> {
        if code == 0 {
            Ok(())
        } else {
            Err(Self::error(self.calls, code))
        }
    }

    fn queue(&mut self, index: usize) -> io::Result<()> {
        let header = self.buffers[index].header.get();
        self.check(unsafe { (self.calls.submit)(self.handle, header, HEADER_SIZE) })?;
        self.buffers[index].queued = true;
        Ok(())
    }

    fn reset(&self) -> io::Result<()> {
        self.check(unsafe { (self.calls.reset)(self.handle) })
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        if self.buffers.iter().any(|buffer| buffer.queued) {
            let _ = self.reset();
        }
        for buffer in self.buffers.drain(..) {
            if buffer.prepared
                && unsafe { (self.calls.unprepare)(self.handle, buffer.header.get(), HEADER_SIZE) }
                    != 0
            {
                // A device that still owns the buffer must never see freed memory.
                std::mem::forget(buffer);
            }
        }
        unsafe { (self.calls.close)(self.handle) };
    }
}

type OutputFormat = (u32, usize);

struct IdleOutput {
    format: OutputFormat,
    device: Device,
    parked: Instant,
}

thread_local! {
    // Each Maker window has its own UI thread and keeps at most one prepared output.
    static IDLE_OUTPUT: RefCell<Option<IdleOutput>> = const { RefCell::new(None) };
}

fn open_output(format: OutputFormat) -> io::Result<Device> {
    Device::open(&OUTPUT, &[format, (48_000, 2), (44_100, 2)])
}

pub(super) fn output_ready(format: OutputFormat) -> bool {
    IDLE_OUTPUT.with_borrow(|idle| {
        idle.as_ref().is_some_and(|idle| {
            idle.format == format && idle.parked.elapsed() < Duration::from_secs(15)
        })
    })
}

pub(super) fn has_idle_output() -> bool {
    IDLE_OUTPUT.with_borrow(|idle| idle.is_some())
}

pub(super) fn warm_output(format: OutputFormat) {
    if !output_ready(format) {
        release_idle_output();
        if let Ok(device) = open_output(format) {
            park_output(format, device);
        }
    }
}

pub(super) fn release_idle_output() {
    let idle = IDLE_OUTPUT.with_borrow_mut(Option::take);
    drop(idle);
}

fn park_output(format: OutputFormat, device: Device) {
    let _ = IDLE_OUTPUT.try_with(|idle| {
        let entry = IdleOutput {
            format,
            device,
            parked: Instant::now(),
        };
        let previous = idle.replace(Some(entry));
        drop(previous);
    });
}

pub(super) struct Playback {
    device: Option<Device>,
    format: OutputFormat,
    source: Range<usize>,
    resampler: effects::Resampler,
    mixer: Option<project::Mixer>,
    step: f64,
    cursor: usize,
    total: usize,
    played: usize,
}

impl Playback {
    pub fn start(
        wave: &Wave,
        source: Range<usize>,
        volume: u32,
        project: Option<&project::Project>,
    ) -> io::Result<Self> {
        let format = if project.is_some() {
            (project::RATE, 2)
        } else {
            (wave.rate(), wave.channels())
        };
        let warm = output_ready(format);
        let idle = IDLE_OUTPUT.with_borrow_mut(Option::take).filter(|_| warm);
        if let Some(idle) = idle {
            if let Ok(playback) =
                Self::start_with_device(wave, source.clone(), format, idle.device, volume, project)
            {
                return Ok(playback);
            }
            release_idle_output();
        }
        Self::start_with_device(wave, source, format, open_output(format)?, volume, project)
    }

    fn start_with_device(
        wave: &Wave,
        source: Range<usize>,
        format: OutputFormat,
        device: Device,
        volume: u32,
        project: Option<&project::Project>,
    ) -> io::Result<Self> {
        let step = f64::from(format.0) / f64::from(device.rate);
        let total = effects::converted_frames(source.len(), step);
        let mixer = project.map(|project| project::Mixer::new(project, wave, device.rate));
        let mut playback = Self {
            device: Some(device),
            format,
            source,
            resampler: effects::Resampler::new(if mixer.is_some() { 1.0 } else { step }),
            mixer,
            step,
            cursor: 0,
            total,
            played: 0,
        };
        playback.submit(wave, STARTUP_BUFFERS, volume, project)?;
        Ok(playback)
    }

    pub fn pump(
        &mut self,
        wave: &Wave,
        volume: u32,
        project: Option<&project::Project>,
    ) -> io::Result<bool> {
        self.submit(wave, usize::MAX, volume, project)
    }

    fn submit(
        &mut self,
        wave: &Wave,
        slots: usize,
        volume: u32,
        project: Option<&project::Project>,
    ) -> io::Result<bool> {
        let device = self.device.as_mut().unwrap();
        let channels = self.format.1;
        let output_channels = device.channels;
        let scale = f64::from(volume) / 100.0 * 32768.0;
        let input = project.is_none().then(|| {
            wave.samples
                .slice(self.source.start * channels..self.source.end * channels)
        });
        let mix_start = project::scale_frame(self.source.start, self.format.0, device.rate);
        for index in 0..slots.min(device.buffers.len()) {
            let buffer = &mut device.buffers[index];
            if buffer.queued {
                if !buffer.done() {
                    continue;
                }
                self.played +=
                    unsafe { (*buffer.header.get()).length as usize } / (output_channels * 2);
                buffer.queued = false;
            }
            let frames = (self.total - self.cursor).min(device.frames_per_buffer);
            if frames == 0 {
                continue;
            }
            unsafe {
                let header = &mut *buffer.header.get();
                header.length = (frames * output_channels * 2) as u32;
                for frame in 0..frames {
                    let source_frame = self.cursor + frame;
                    let [left, right] = if let Some(project) = project {
                        self.mixer
                            .as_ref()
                            .unwrap()
                            .frame(project.sources(wave), mix_start + source_frame)
                    } else {
                        project::sample(
                            &self.resampler,
                            input.as_ref().unwrap(),
                            channels,
                            source_frame,
                        )
                    };
                    let to_pcm = |sample: f64| (sample * scale).round() as i16;
                    header.data.add(frame * output_channels).write(to_pcm(left));
                    if output_channels == 2 {
                        header
                            .data
                            .add(frame * 2 + 1)
                            .write(to_pcm(if channels == 1 { left } else { right }));
                    }
                }
            }
            if let Err(error) = device.queue(index) {
                self.device = None;
                return Err(error);
            }
            self.cursor += frames;
        }
        Ok(self.played == self.total)
    }

    pub fn position(&self) -> usize {
        let device = self.device.as_ref().unwrap();
        let mut position = Position {
            kind: 2,
            value: 0,
            extra: 0,
        };
        let status = unsafe {
            waveOutGetPosition(device.handle, &mut position, size_of::<Position>() as u32)
        };
        let reported = if status != 0 {
            0
        } else {
            match position.kind {
                1 => position.value as usize * device.rate as usize / 1000,
                2 => position.value as usize,
                4 => position.value as usize / (2 * device.channels),
                _ => 0,
            }
        };
        let frame = self.played.max(reported).min(self.total);
        (self.source.start + (frame as f64 * self.step) as usize).min(self.source.end)
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        if let Some(mut device) = self.device.take()
            && device.reset().is_ok()
        {
            for buffer in &mut device.buffers {
                buffer.queued = false;
            }
            park_output(self.format, device);
        }
    }
}

struct InputStream {
    device: Device,
    next: usize,
    limit: usize,
    samples: Vec<i16>,
}

impl InputStream {
    fn start(target_rate: u32, max_frames: usize) -> io::Result<Self> {
        let mut device = Device::open(&INPUT, &[(48_000, 1), (44_100, 1), (16_000, 1)])?;
        let limit = ((max_frames as u64 * u64::from(device.rate) / u64::from(target_rate))
            as usize)
            .min(super::wave::MAX_SAMPLES);
        if limit == 0 {
            return Err(super::wave::too_long());
        }
        for index in 0..device.buffers.len() {
            device.queue(index)?;
        }
        device.check(unsafe { waveInStart(device.handle) })?;
        Ok(Self {
            device,
            next: 0,
            limit,
            samples: Vec::new(),
        })
    }

    fn pump(&mut self, requeue: bool) -> io::Result<bool> {
        for _ in 0..self.device.buffers.len() {
            let buffer = &mut self.device.buffers[self.next];
            if !buffer.queued || !buffer.done() {
                break;
            }
            unsafe {
                let header = &mut *buffer.header.get();
                let count = (header.recorded.min(header.length) as usize / 2)
                    .min(self.limit - self.samples.len());
                self.samples
                    .extend((0..count).map(|offset| header.data.add(offset).read()));
                header.recorded = 0;
            }
            buffer.queued = false;
            if self.samples.len() == self.limit {
                return Ok(true);
            }
            if requeue {
                self.device.queue(self.next)?;
            }
            self.next = (self.next + 1) % self.device.buffers.len();
        }
        Ok(false)
    }

    fn finish(&mut self) -> io::Result<()> {
        self.device.reset()?;
        self.pump(false)?;
        Ok(())
    }
}

pub(super) struct Capture {
    rate: u32,
    frames: Arc<AtomicUsize>,
    stop: mpsc::Sender<()>,
    result: mpsc::Receiver<Captured>,
}

pub(super) struct Captured {
    pub samples: Vec<i16>,
    pub status: io::Result<bool>,
}

impl Capture {
    pub fn start(target_rate: u32, max_frames: usize) -> io::Result<Self> {
        let (started, ready) = mpsc::sync_channel(1);
        let (stop, request) = mpsc::channel();
        let (finished, result) = mpsc::channel();
        let frames = Arc::new(AtomicUsize::new(0));
        let progress = Arc::clone(&frames);
        thread::Builder::new()
            .name("maker-audio-capture".into())
            .spawn(move || {
                let mut input = match InputStream::start(target_rate, max_frames) {
                    Ok(input) => input,
                    Err(error) => {
                        let _ = started.send(Err(error));
                        return;
                    }
                };
                if started.send(Ok(input.device.rate)).is_err() {
                    return;
                }
                let status = loop {
                    match input.pump(true) {
                        Ok(false) => progress.store(input.samples.len(), Ordering::Relaxed),
                        status => break status,
                    }
                    if !matches!(
                        request.recv_timeout(Duration::from_millis(15)),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ) {
                        break Ok(false);
                    }
                };
                let finish = input.finish();
                let samples = std::mem::take(&mut input.samples);
                drop(input);
                let _ = finished.send(Captured {
                    samples,
                    status: status.and_then(|limit| finish.map(|()| limit)),
                });
            })?;
        let rate = ready.recv().map_err(|_| capture_failed())??;
        Ok(Self {
            rate,
            frames,
            stop,
            result,
        })
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn frames(&self) -> usize {
        self.frames.load(Ordering::Relaxed)
    }

    pub fn poll(&self) -> Option<Captured> {
        match self.result.try_recv() {
            Ok(captured) => Some(captured),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Captured {
                samples: Vec::new(),
                status: Err(capture_failed()),
            }),
        }
    }

    pub fn finish(&self) -> io::Result<Captured> {
        let _ = self.stop.send(());
        self.result.recv().map_err(|_| capture_failed())
    }
}

fn capture_failed() -> io::Error {
    io::Error::other(i18n::text("audio.capture.error"))
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "system" fn open(
        handle: *mut Handle,
        _: u32,
        _: *const Format,
        _: usize,
        _: usize,
        _: u32,
    ) -> u32 {
        unsafe { handle.write(1) };
        0
    }

    unsafe extern "system" fn buffer(_: Handle, _: *mut Header, _: u32) -> u32 {
        0
    }

    unsafe extern "system" fn control(_: Handle) -> u32 {
        0
    }

    #[test]
    fn playback_queues_short_startup_blocks_and_reuses_the_prepared_output() -> io::Result<()> {
        const MOCK: Calls = Calls {
            open,
            prepare: buffer,
            unprepare: buffer,
            submit: buffer,
            reset: control,
            close: control,
            ..OUTPUT
        };
        let mut wave = Wave::blank();
        wave.samples = wave::Samples::Single(vec![0.25; 12_000]);
        let format = (wave.rate(), wave.channels());
        let mut playback = Playback::start_with_device(
            &wave,
            0..wave.frames(),
            format,
            Device::open(&MOCK, &[format])?,
            50,
            None,
        )?;
        let block = 960;
        assert_eq!(playback.cursor, STARTUP_BUFFERS * block);
        let first_sample = |playback: &Playback, index: usize| unsafe {
            (*playback.device.as_ref().unwrap().buffers[index]
                .header
                .get())
            .data
            .read()
        };
        assert_eq!(first_sample(&playback, 0), 4096);
        assert!(!playback.pump(&wave, 0, None)?);
        assert_eq!(first_sample(&playback, STARTUP_BUFFERS), 0);
        assert_eq!(playback.cursor, OUTPUT.count * block);
        drop(playback);
        assert!(output_ready(format));
        let playback = Playback::start(&wave, 120..240, 100, None)?;
        assert_eq!(first_sample(&playback, 0), 8192);
        let device = playback.device.as_ref().unwrap();
        assert_eq!(device.handle, 1);
        assert_eq!(playback.cursor, 120);
        assert_eq!(
            device.buffers.iter().filter(|buffer| buffer.queued).count(),
            1
        );
        drop(playback);
        release_idle_output();
        assert!(!has_idle_output());
        Ok(())
    }
}
