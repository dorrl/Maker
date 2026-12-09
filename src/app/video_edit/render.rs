use super::*;
use project::{Clip, Effect, Kind, Project, Segment, Store};
use resvg::tiny_skia::{FilterQuality, IntSize, Pixmap, PixmapPaint, Transform};
use std::{
    ffi::OsString,
    io::{Read, Write},
    os::windows::process::CommandExt,
    process::{Child, Command, Stdio},
};

pub(super) const FPS: u32 = 30;

#[derive(Clone, Copy, Default)]
pub(super) struct Source {
    pub(super) length: f64,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) audio: bool,
}

impl Source {
    pub(super) fn size(self, limit: u32) -> (u32, u32) {
        let (w, h) = if self.width == 0 || self.height == 0 {
            (1280, 720)
        } else {
            (self.width, self.height)
        };
        let ratio = (f64::from(limit) / f64::from(w.max(h))).min(1.0);
        let even = |value: u32| ((f64::from(value) * ratio / 2.0).round() as u32 * 2).max(2);
        (even(w), even(h))
    }
}

fn tool(name: &str) -> Command {
    let executable = format!("{name}.exe");
    let mut command = Command::new(
        std::env::current_exe()
            .ok()
            .and_then(|exe| {
                let path = exe.with_file_name(&executable);
                path.is_file().then_some(path)
            })
            .unwrap_or_else(|| PathBuf::from(executable)),
    );
    command.creation_flags(0x08000000);
    command
}

fn launch(error: io::Error) -> io::Error {
    if error.kind() == io::ErrorKind::NotFound {
        io::Error::other(tr("ffmpeg"))
    } else {
        error
    }
}

pub(super) fn probe(path: &Path) -> io::Result<Source> {
    if fs::metadata(path)?.len() == 0 {
        return Ok(Source::default());
    }
    let output = tool("ffprobe")
        .args([
            "-v",
            "error",
            "-show_streams",
            "-show_format",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .map_err(launch)?;
    if !output.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ));
    }
    let data: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    let streams = data["streams"]
        .as_array()
        .ok_or_else(|| io::Error::other(tr("source_error")))?;
    let video = streams
        .iter()
        .find(|stream| stream["codec_type"] == "video")
        .ok_or_else(|| io::Error::other(tr("source_error")))?;
    let mut width = video["width"].as_u64().unwrap_or(0) as u32;
    let mut height = video["height"].as_u64().unwrap_or(0) as u32;
    if video["side_data_list"].as_array().is_some_and(|items| {
        items.iter().any(|item| {
            item["rotation"]
                .as_i64()
                .is_some_and(|angle| angle.abs() % 180 == 90)
        })
    }) {
        std::mem::swap(&mut width, &mut height);
    }
    let length = [&video["duration"], &data["format"]["duration"]]
        .into_iter()
        .filter_map(|value| value.as_str()?.parse::<f64>().ok())
        .find(|&time| time > 0.0 && project::valid_time(time))
        .ok_or_else(|| io::Error::other(tr("source_error")))?;
    Ok(Source {
        length,
        width,
        height,
        audio: streams.iter().any(|stream| stream["codec_type"] == "audio"),
    })
}

pub(super) fn audio_length(path: &Path) -> Option<f64> {
    let output = tool("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .ok()?;
    let value: f64 = std::str::from_utf8(&output.stdout)
        .ok()?
        .trim()
        .parse()
        .ok()?;
    (output.status.success() && value > 0.0 && project::valid_time(value)).then_some(value)
}

fn scale((width, height): (u32, u32)) -> String {
    format!(
        "scale={width}:{height}:flags=lanczos:force_original_aspect_ratio=decrease,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2,setsar=1"
    )
}

pub(super) fn frame(
    source: &Path,
    facts: Source,
    time: f64,
    size: (u32, u32),
) -> io::Result<Vec<u8>> {
    if time >= facts.length {
        return Ok(black(size));
    }
    let output = tool("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-threads",
            "2",
            "-ss",
            &format!("{time:.6}"),
            "-i",
        ])
        .arg(source)
        .args([
            "-an",
            "-sn",
            "-vf",
            &scale(size),
            "-frames:v",
            "1",
            "-pix_fmt",
            "rgba",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .output()
        .map_err(launch)?;
    if output.status.success() && output.stdout.len() == frame_bytes(size) {
        Ok(output.stdout)
    } else if output.status.success() {
        Ok(black(size))
    } else {
        Err(io::Error::other(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ))
    }
}

fn frame_bytes((width, height): (u32, u32)) -> usize {
    width as usize * height as usize * 4
}

pub(super) fn black(size: (u32, u32)) -> Vec<u8> {
    let mut pixels = vec![0; frame_bytes(size)];
    for pixel in pixels.chunks_exact_mut(4) {
        pixel[3] = 255;
    }
    pixels
}

pub(super) fn asset(store: &Store, clip: &Clip) -> io::Result<Option<Pixmap>> {
    let image = match &clip.kind {
        Kind::Image { asset } => {
            let mut reader = image::ImageReader::open(store.asset(asset))?.with_guessed_format()?;
            let mut limits = image::Limits::default();
            limits.max_alloc = Some(128 * 1024 * 1024);
            reader.limits(limits);
            reader
                .decode()
                .map_err(io::Error::other)?
                .thumbnail(1920, 1920)
                .into_rgba8()
        }
        Kind::Text {
            value,
            family,
            size,
            weight,
            color: [r, g, b],
        } => {
            let fields = ui::ImageText {
                value: value.clone(),
                family: family.clone(),
                size: *size,
                weight: *weight,
            };
            image_view::text_insert::TextLayer::new(&fields, image::Rgba([*r, *g, *b, 255]))?
                .rasterize((1920, 1920))?
        }
        _ => return Ok(None),
    };
    let size = IntSize::from_wh(image.width(), image.height())
        .ok_or_else(|| io::Error::other(tr("source_error")))?;
    let mut pixels = image.into_raw();
    for pixel in pixels.chunks_exact_mut(4) {
        let alpha = u16::from(pixel[3]);
        for channel in &mut pixel[..3] {
            *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
        }
    }
    Ok(Pixmap::from_vec(pixels, size))
}

pub(super) fn composite(
    project: &Project,
    assets: &[Option<Pixmap>],
    time: f64,
    size: (u32, u32),
    pixels: Vec<u8>,
) -> Vec<u8> {
    let (width, height) = size;
    let mut canvas = Pixmap::from_vec(pixels, IntSize::from_wh(width, height).unwrap())
        .expect("video frame dimensions");
    let paint = PixmapPaint {
        quality: FilterQuality::Bicubic,
        ..Default::default()
    };
    for (clip, asset) in project.clips.iter().zip(assets) {
        if time < clip.start || time >= clip.end {
            continue;
        }
        let Some(asset) = asset else { continue };
        let pose = clip.pose(time);
        let scale = pose.width as f32 * width as f32 / asset.width() as f32;
        let (s, c) = (pose.angle as f32).to_radians().sin_cos();
        let (s, c) = (s * scale, c * scale);
        let (cx, cy) = (asset.width() as f32 / 2.0, asset.height() as f32 / 2.0);
        let transform = Transform::from_row(
            c,
            s,
            -s,
            c,
            pose.x as f32 * width as f32 - c * cx + s * cy,
            pose.y as f32 * height as f32 - s * cx - c * cy,
        );
        canvas.draw_pixmap(0, 0, asset.as_ref(), &paint, transform, None);
    }
    let mut pixels = canvas.take();
    if let Some((effect, clip)) = project.clips.iter().rev().find_map(|clip| match clip.kind {
        Kind::Section { effect, .. }
            if effect != Effect::None && time >= clip.start && time < clip.end =>
        {
            Some((effect, clip))
        }
        _ => None,
    }) {
        let fade = ((time - clip.start).min(clip.end - time) / 0.5).clamp(0.0, 1.0) as f32;
        for pixel in pixels.chunks_exact_mut(4) {
            let [r, g, b] = [
                f32::from(pixel[0]),
                f32::from(pixel[1]),
                f32::from(pixel[2]),
            ];
            let gray = r * 0.2126 + g * 0.7152 + b * 0.0722;
            let rgb = match effect {
                Effect::Gray => [gray; 3],
                Effect::Sepia => [gray * 1.15, gray, gray * 0.77],
                Effect::Bright => [r + 32.0, g + 32.0, b + 32.0],
                Effect::Fade => [r * fade, g * fade, b * fade],
                Effect::None => [r, g, b],
            };
            for (channel, value) in pixel.iter_mut().zip(rgb) {
                *channel = value.round() as u8;
            }
        }
    }
    pixels
}

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub(super) fn export(
    source: &Path,
    facts: Source,
    project: &Project,
    store: &Store,
    output: &Path,
    quick: bool,
    cancelled: &AtomicBool,
    progress: &std::sync::atomic::AtomicU32,
) -> io::Result<()> {
    let size = facts.size(if quick { 640 } else { 3840 });
    let length = project.duration(facts.length);
    let segments = project.segments(length, facts.length);
    let assets = project
        .clips
        .iter()
        .map(|clip| asset(store, clip))
        .collect::<io::Result<Vec<_>>>()?;
    let frames = segments
        .iter()
        .map(|segment| frame_count(*segment))
        .sum::<usize>();
    fs::create_dir_all(&store.0)?;
    let temp = store.0.join(format!(
        ".render-{}-{}.mp4",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let cleanup = Temp(temp.clone());
    let mut encoder = tool("ffmpeg");
    encoder.args([
        "-nostdin",
        "-v",
        "error",
        "-y",
        "-f",
        "rawvideo",
        "-pixel_format",
        "rgba",
        "-video_size",
        &format!("{}x{}", size.0, size.1),
        "-framerate",
        &FPS.to_string(),
        "-i",
        "pipe:0",
    ]);
    let (audio, filter) = audio_filter(source, facts, project, store, &segments, length);
    encoder
        .args(audio)
        .args([
            "-filter_complex",
            &filter,
            "-map",
            "0:v:0",
            "-map",
            "[sound]",
            "-c:v",
            "libx264",
            "-preset",
            if quick { "ultrafast" } else { "fast" },
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-t",
            &format!("{:.6}", frames as f64 / f64::from(FPS)),
            "-movflags",
            "+faststart",
        ])
        .arg(&temp)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut encoder = Process(encoder.spawn().map_err(launch)?);
    let mut input = encoder.0.stdin.take().unwrap();
    let mut errors = encoder.0.stderr.take().unwrap();
    let log = thread::spawn(move || {
        let mut log = String::new();
        let _ = errors.read_to_string(&mut log);
        log
    });
    let mut done = 0;
    let render = (|| {
        for segment in segments {
            let count = frame_count(segment);
            let mut decoder = if segment.start < facts.length {
                let filter = format!(
                    "setpts=(PTS-STARTPTS)/{},fps={FPS},{},tpad=stop_mode=clone:stop_duration=0.1",
                    segment.rate,
                    scale(size)
                );
                Some(Process(
                    tool("ffmpeg")
                        .args([
                            "-nostdin",
                            "-v",
                            "error",
                            "-filter_threads",
                            "1",
                            "-threads",
                            "2",
                            "-ss",
                            &format!("{:.6}", segment.start),
                            "-t",
                            &format!("{:.6}", segment.end - segment.start),
                            "-i",
                        ])
                        .arg(source)
                        .args([
                            "-an",
                            "-sn",
                            "-vf",
                            &filter,
                            "-frames:v",
                            &count.to_string(),
                            "-pix_fmt",
                            "rgba",
                            "-f",
                            "rawvideo",
                            "pipe:1",
                        ])
                        .stdout(Stdio::piped())
                        .stderr(Stdio::null())
                        .spawn()
                        .map_err(launch)?,
                ))
            } else {
                None
            };
            let mut last = black(size);
            let mut has_frame = false;
            for index in 0..count {
                if cancelled.load(Ordering::Relaxed) {
                    return Err(io::Error::new(io::ErrorKind::Interrupted, tr("cancelled")));
                }
                if let Some(process) = &mut decoder {
                    let mut pixels = vec![0; frame_bytes(size)];
                    match process.0.stdout.as_mut().unwrap().read_exact(&mut pixels) {
                        Ok(()) => {
                            last = pixels;
                            has_frame = true;
                        }
                        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof && has_frame => {
                            decoder = None;
                        }
                        Err(error) => return Err(error),
                    }
                }
                let time = (segment.start + index as f64 * segment.rate / f64::from(FPS))
                    .min(segment.end - 0.000_001);
                input.write_all(&composite(project, &assets, time, size, last.clone()))?;
                done += 1;
                progress.store((done * 100 / frames.max(1)) as u32, Ordering::Relaxed);
            }
        }
        Ok(())
    })();
    drop(input);
    if render
        .as_ref()
        .is_err_and(|error| error.kind() != io::ErrorKind::BrokenPipe)
    {
        let _ = encoder.0.kill();
    }
    let status = encoder.0.wait()?;
    let detail = log.join().unwrap_or_default();
    if !status.success() && !detail.trim().is_empty() {
        return Err(io::Error::other(detail));
    }
    render?;
    if !status.success() {
        return Err(io::Error::other(tr("export_error")));
    }
    let mut input = fs::File::open(&cleanup.0)?;
    text::write_atomically(output, |file| io::copy(&mut input, file).map(|_| ()))
}

fn frame_count(segment: Segment) -> usize {
    (segment.duration() * f64::from(FPS)).round().max(1.0) as usize
}

fn audio_filter(
    source: &Path,
    facts: Source,
    project: &Project,
    store: &Store,
    segments: &[Segment],
    length: f64,
) -> (Vec<OsString>, String) {
    let mut args = Vec::<OsString>::new();
    let mut graph = Vec::new();
    let mut inputs = vec!["[silence]".to_owned()];
    let mut index = 1;
    graph.push(format!(
        "anullsrc=r=48000:cl=stereo,atrim=duration={length:.6}[silence]"
    ));
    if facts.audio {
        args.extend(["-i".into(), source.as_os_str().to_owned()]);
        graph.push(format!("[{index}:a:0]aresample=48000,aformat=channel_layouts=stereo,asetpts=PTS-STARTPTS[original]"));
        inputs.push("[original]".into());
        index += 1;
    }
    for clip in &project.clips {
        let Kind::Audio {
            asset,
            offset,
            volume,
            fade,
        } = &clip.kind
        else {
            continue;
        };
        let span = clip.end - clip.start;
        let fade = fade.min(span / 2.0);
        let mut chain = format!(
            "[{index}:a:0]aresample=48000,aformat=channel_layouts=stereo,atrim=start={offset:.6}:duration={span:.6},asetpts=PTS-STARTPTS,volume={volume:.6}"
        );
        if fade > 0.0 {
            chain.push_str(&format!(
                ",afade=t=in:d={fade:.6},afade=t=out:st={:.6}:d={fade:.6}",
                span - fade
            ));
        }
        chain.push_str(&format!(
            ",adelay={}:all=1[a{index}]",
            (clip.start * 1000.0).round() as u64
        ));
        graph.push(chain);
        inputs.push(format!("[a{index}]"));
        args.extend(["-i".into(), store.asset(asset).into_os_string()]);
        index += 1;
    }
    graph.push(format!("{}amix=inputs={}:duration=first:normalize=0,alimiter=limit=0.95:level=0:latency=1,asplit={}[{}]", inputs.concat(), inputs.len(), segments.len(), (0..segments.len()).map(|i| format!("part{i}")).collect::<Vec<_>>().join("][")));
    for (i, segment) in segments.iter().enumerate() {
        let rate = segment.rate;
        let mut pace = String::new();
        if rate < 0.5 {
            pace.push_str(&format!(",atempo=0.5,atempo={}", rate / 0.5));
        } else if rate > 2.0 {
            pace.push_str(&format!(",atempo=2,atempo={}", rate / 2.0));
        } else if rate != 1.0 {
            pace.push_str(&format!(",atempo={rate}"));
        }
        let duration = frame_count(*segment) as f64 / f64::from(FPS);
        graph.push(format!("[part{i}]atrim=start={:.6}:end={:.6},asetpts=PTS-STARTPTS{pace},apad,atrim=duration={duration:.6}[out{i}]", segment.start, segment.end));
    }
    graph.push(format!(
        "{}concat=n={}:v=0:a=1[sound]",
        (0..segments.len())
            .map(|i| format!("[out{i}]"))
            .collect::<String>(),
        segments.len()
    ));
    (args, graph.join(";"))
}

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
