use super::*;
use std::{
    cell::Cell,
    io::{BufReader, BufWriter, Read, Write},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

pub(super) const RATE: u32 = 48_000;
pub(super) const MAX_TRACKS: usize = 32;
const MAX_START: usize = RATE as usize * 86_400;
const MAGIC: &[u8] = b"MakerSound\x01";
const DRAFT: &str = "\0maker-sound:";

pub(in crate::app) fn is_project(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("sound"))
}

pub(in crate::app) fn source_folder(path: &Path) -> Option<&Path> {
    let parent = path.parent()?;
    if is_project(path) && parent.ends_with(Path::new(".maker").join("sound")) {
        parent.parent()?.parent()
    } else {
        Some(parent)
    }
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        i18n::text("audio.project.invalid"),
    )
}

pub(in crate::app) fn project_path(folder: &Path, label: &str) -> io::Result<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let folder = folder.join(".maker").join("sound");
    fs::create_dir_all(&folder)?;
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let label: String = label
        .chars()
        .take(60)
        .map(|c| {
            if c.is_control() || "\\/:*?\"<>|".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    Ok(folder.join(format!(
        "{label}-{time:x}-{}-{id}.sound",
        std::process::id()
    )))
}

pub(in crate::app) struct ProjectData {
    pub(super) tracks: Vec<(String, usize, Wave)>,
    pub(super) active: usize,
}

impl ProjectData {
    pub(super) fn blank(label: String) -> Self {
        Self {
            tracks: vec![(label, 0, Wave::blank())],
            active: 0,
        }
    }

    pub(in crate::app) fn read(path: &Path) -> io::Result<Self> {
        let mut file = BufReader::new(fs::File::open(path)?);
        let mut header = [0; MAGIC.len() + 2];
        file.read_exact(&mut header)?;
        let (count, active) = (
            header[MAGIC.len()] as usize,
            header[MAGIC.len() + 1] as usize,
        );
        if &header[..MAGIC.len()] != MAGIC || count == 0 || count > MAX_TRACKS || active >= count {
            return Err(invalid());
        }
        let mut tracks = Vec::with_capacity(count);
        for _ in 0..count {
            let mut meta = [0; 6];
            file.read_exact(&mut meta)?;
            let start = u32::from_le_bytes(meta[..4].try_into().unwrap()) as usize;
            let len = u16::from_le_bytes(meta[4..].try_into().unwrap()) as usize;
            if start > MAX_START || len > 1024 {
                return Err(invalid());
            }
            let mut label = vec![0; len];
            file.read_exact(&mut label)?;
            let label = String::from_utf8(label).map_err(|_| invalid())?;
            if label.contains('\0') {
                return Err(invalid());
            }
            tracks.push((label, start, Wave::read_track(&mut file)?));
        }
        if file.read(&mut [0])? != 0 {
            return Err(invalid());
        }
        Ok(Self { tracks, active })
    }

    pub(in crate::app) fn from_view(view: &View) -> io::Result<Self> {
        let project = view.project.as_ref().unwrap();
        let wave = view.snapshot_wave()?;
        let tracks = project
            .tracks
            .iter()
            .map(|track| {
                let layer = track
                    .inactive
                    .as_ref()
                    .map_or(wave.as_ref(), |state| &state.wave);
                (track.label.clone(), track.start, layer.clone())
            })
            .collect();
        Ok(Self {
            tracks,
            active: project.active,
        })
    }
}

pub(super) struct Project {
    tracks: Vec<Track>,
    active: usize,
    changed: bool,
    draft_current: Cell<bool>,
}

struct Track {
    label: String,
    start: usize,
    inactive: Option<Inactive>,
}

struct Inactive {
    wave: Wave,
    cursor: Cursor,
    first: usize,
    zoom: f64,
    revision: u64,
    next_revision: u64,
    saved: u64,
    undo: History,
    redo: History,
    cache: Option<CachedAudio>,
}

impl Inactive {
    fn new(wave: Wave) -> Self {
        Self {
            wave,
            cursor: Cursor::default(),
            first: 0,
            zoom: 1.0,
            revision: 0,
            next_revision: 0,
            saved: 0,
            undo: History::default(),
            redo: History::default(),
            cache: None,
        }
    }

    fn swap(&mut self, view: &mut View) {
        use std::mem::swap;
        swap(&mut self.wave, &mut view.wave);
        swap(&mut self.cursor, &mut view.cursor);
        swap(&mut self.first, &mut view.first);
        swap(&mut self.zoom, &mut view.zoom);
        swap(&mut self.revision, &mut view.revision);
        swap(&mut self.next_revision, &mut view.next_revision);
        swap(&mut self.saved, &mut view.saved);
        swap(&mut self.undo, &mut view.undo);
        swap(&mut self.redo, &mut view.redo);
        swap(&mut self.cache, &mut view.cache);
    }
}

impl Project {
    pub(super) fn attach(view: &mut View, label: String) {
        view.project = Some(Self {
            tracks: vec![Track {
                label,
                start: 0,
                inactive: None,
            }],
            active: 0,
            changed: true,
            draft_current: Cell::new(false),
        });
        view.update_tracks();
    }

    pub(super) fn open(
        parent: Handle,
        data: ProjectData,
        dirty: bool,
        state: TabState,
    ) -> io::Result<View> {
        let ProjectData { tracks, active } = data;
        let mut current = Wave::blank();
        let tracks = tracks
            .into_iter()
            .enumerate()
            .map(|(index, (label, start, wave))| {
                let inactive = if index == active {
                    current = wave;
                    None
                } else {
                    Some(Inactive::new(wave))
                };
                Track {
                    label,
                    start,
                    inactive,
                }
            })
            .collect();
        let mut view = View::new(parent, current, false, state)?;
        view.project = Some(Self {
            tracks,
            active,
            changed: dirty,
            draft_current: Cell::new(false),
        });
        view.update_tracks();
        Ok(view)
    }

    pub(super) fn dirty(&self) -> bool {
        self.changed
            || self
                .tracks
                .iter()
                .filter_map(|track| track.inactive.as_ref())
                .any(|track| track.revision != track.saved)
    }

    pub(super) fn mark_saved(&mut self) {
        self.changed = false;
        self.touch();
        for track in self
            .tracks
            .iter_mut()
            .filter_map(|track| track.inactive.as_mut())
        {
            track.saved = track.revision;
        }
    }

    pub(super) fn touch(&self) {
        self.draft_current.set(false);
    }

    pub(super) fn start(&self) -> usize {
        self.tracks[self.active].start
    }

    pub(super) fn set_start(&mut self, seconds: f64) -> io::Result<bool> {
        if !seconds.is_finite() || !(0.0..=86_400.0).contains(&seconds) {
            return Err(io::Error::other(i18n::text("audio.project.start.invalid")));
        }
        let start = (seconds * f64::from(RATE)).round() as usize;
        if start == self.start() {
            return Ok(false);
        }
        self.tracks[self.active].start = start;
        self.changed = true;
        self.touch();
        Ok(true)
    }

    pub(super) fn len(&self) -> usize {
        self.tracks.len()
    }

    pub(super) fn lanes<'a>(
        &'a self,
        current: &'a Wave,
    ) -> impl Iterator<Item = (usize, &'a str, Range<usize>)> {
        self.sources(current).zip(&self.tracks).enumerate().map(
            |(index, ((start, wave), track))| {
                let length = effects::converted_frames(
                    wave.frames(),
                    f64::from(wave.rate()) / f64::from(RATE),
                );
                (index, track.label.as_str(), start..start + length)
            },
        )
    }

    pub(super) fn visible_lanes(&self) -> Range<usize> {
        let first = self
            .active
            .saturating_sub(2)
            .min(self.len().saturating_sub(4));
        first..(first + 4).min(self.len())
    }

    pub(super) fn active(&self) -> usize {
        self.active
    }

    pub(super) fn append(&mut self, label: String, start: usize, wave: Wave) {
        self.tracks.push(Track {
            label,
            start: start.min(MAX_START),
            inactive: Some(Inactive::new(wave)),
        });
        self.changed = true;
        self.touch();
    }

    pub(super) fn write(&self, path: &Path, current: &Wave) -> io::Result<()> {
        text::write_atomically(path, |file| {
            let mut file = BufWriter::new(file);
            file.write_all(MAGIC)?;
            file.write_all(&[self.len() as u8, self.active as u8])?;
            for track in &self.tracks {
                let label = track.label.as_bytes();
                file.write_all(&(track.start as u32).to_le_bytes())?;
                file.write_all(&(label.len() as u16).to_le_bytes())?;
                file.write_all(label)?;
                track
                    .inactive
                    .as_ref()
                    .map_or(current, |state| &state.wave)
                    .write_track(&mut file)?;
            }
            file.flush()
        })
    }

    pub(super) fn sources<'a>(
        &'a self,
        current: &'a Wave,
    ) -> impl Iterator<Item = (usize, &'a Wave)> {
        self.tracks.iter().map(move |track| {
            (
                track.start,
                track.inactive.as_ref().map_or(current, |state| &state.wave),
            )
        })
    }

    pub(super) fn end(&self, current: &Wave) -> usize {
        self.sources(current)
            .filter(|(_, wave)| wave.frames() != 0)
            .map(|(start, wave)| start + to_project(wave.frames(), wave.rate()).max(1))
            .max()
            .unwrap_or(0)
    }

    pub(super) fn range(&self, current: &Wave, cursor: Cursor) -> Range<usize> {
        let range = cursor.range();
        let end = self.end(current);
        let start = (self.start() + to_project(range.start, current.rate())).min(end);
        let end = if range.is_empty() {
            end
        } else {
            (self.start() + to_project(range.end, current.rate())).clamp(start, end)
        };
        start..end
    }
}

fn draft_path(path: &Path) -> PathBuf {
    path.with_extension("sound.draft")
}

pub(in crate::app) fn restore(path: &Path, draft: Option<&str>) -> io::Result<(ProjectData, bool)> {
    let marker = draft.and_then(|draft| draft.strip_prefix(DRAFT));
    let draft_active = marker.and_then(|draft| draft.strip_prefix("draft:"));
    let (mut data, dirty) = if draft_active.is_some() {
        match ProjectData::read(&draft_path(path)) {
            Ok(data) => (data, true),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                (ProjectData::read(path)?, false)
            }
            Err(error) => return Err(error),
        }
    } else {
        (ProjectData::read(path)?, false)
    };
    if let Some(active) = draft_active
        .or(marker)
        .and_then(|active| active.parse::<usize>().ok())
        .filter(|&active| active < data.tracks.len())
    {
        data.active = active;
    }
    Ok((data, dirty))
}

impl View {
    pub(in crate::app) fn project_draft(&self, path: &Path) -> io::Result<String> {
        let project = self.project.as_ref().unwrap();
        if !self.dirty() {
            return Ok(format!("{DRAFT}{}", project.active));
        }
        if !project.draft_current.get() {
            let current = self.snapshot_wave()?;
            project.write(&draft_path(path), &current)?;
            project.draft_current.set(true);
        }
        Ok(format!("{DRAFT}draft:{}", project.active))
    }

    pub(super) fn save_project(&mut self, path: &Path) -> io::Result<()> {
        let current = self.snapshot_wave()?;
        self.project.as_ref().unwrap().write(path, &current)?;
        self.project.as_mut().unwrap().mark_saved();
        self.saved = self.revision;
        let _ = fs::remove_file(draft_path(path));
        Ok(())
    }

    pub(super) fn select_track(&mut self, index: usize) -> io::Result<bool> {
        let Some(project) = &self.project else {
            return Ok(false);
        };
        if index == project.active || index >= project.len() || self.busy() {
            return Ok(false);
        }
        self.playback = None;
        self.suspend()?;
        let wave = if self.cache.is_some() {
            Some(self.snapshot_wave()?.into_owned())
        } else {
            None
        };
        let mut project = self.project.take().unwrap();
        let mut track = project.tracks[index].inactive.take().unwrap();
        track.swap(self);
        if let Err(error) = self.wake() {
            track.swap(self);
            if let Some(wave) = wave {
                self.wave = wave;
            }
            project.tracks[index].inactive = Some(track);
            self.project = Some(project);
            self.update_track_selection();
            let _ = self.wake();
            return Err(error);
        }
        if let Some(wave) = wave {
            track.wave = wave;
        }
        project.tracks[project.active].inactive = Some(track);
        project.active = index;
        self.project = Some(project);
        // The inactive track keeps its PCM mapped for playback, even when its history is paged out.
        self.rebuild_peaks();
        self.update_track_selection();
        Ok(true)
    }

    pub(super) fn update_tracks(&self) {
        let Some(project) = &self.project else {
            return;
        };
        send(self.track_list, 0x014b, 0, 0); // CB_RESETCONTENT
        for track in &project.tracks {
            let label: Vec<_> = track.label.encode_utf16().chain([0]).collect();
            send(self.track_list, 0x0143, 0, label.as_ptr() as isize); // CB_ADDSTRING
        }
        self.update_track_selection();
    }

    pub(super) fn update_track_selection(&self) {
        if let Some(project) = &self.project {
            send(self.track_list, 0x014e, project.active, 0); // CB_SETCURSEL
            self.update_track_start();
        }
    }

    pub(super) fn update_track_start(&self) {
        if let Some(project) = &self.project {
            title(
                self.track_start,
                &format!("{:.5}", project.start() as f64 / f64::from(RATE)),
            );
        }
    }
}

pub(super) fn to_project(frame: usize, rate: u32) -> usize {
    scale_frame(frame, rate, RATE)
}

pub(super) fn scale_frame(frame: usize, from: u32, to: u32) -> usize {
    ((frame as u64 * u64::from(to) + u64::from(from) / 2) / u64::from(from)) as usize
}

pub(super) struct Mixer {
    tracks: Vec<RenderTrack>,
}

struct RenderTrack {
    range: Range<usize>,
    resampler: effects::Resampler,
}

impl Mixer {
    pub(super) fn new(project: &Project, wave: &Wave, rate: u32) -> Self {
        let tracks = project
            .sources(wave)
            .map(|(start, wave)| {
                let start = scale_frame(start, RATE, rate);
                let step = f64::from(wave.rate()) / f64::from(rate);
                let frames = effects::converted_frames(wave.frames(), step);
                RenderTrack {
                    range: start..start + frames,
                    resampler: effects::Resampler::new(step),
                }
            })
            .collect();
        Self { tracks }
    }

    pub(super) fn frame<'a>(
        &self,
        sources: impl Iterator<Item = (usize, &'a Wave)>,
        frame: usize,
    ) -> [f64; 2] {
        let mut sum = [0.0, 0.0];
        for (track, (_, wave)) in self.tracks.iter().zip(sources) {
            if track.range.contains(&frame) {
                let channels = wave.channels();
                let [left, right] = sample(
                    &track.resampler,
                    &wave.samples.slice(0..wave.samples.len()),
                    channels,
                    frame - track.range.start,
                );
                sum[0] += left;
                sum[1] += if channels == 1 { left } else { right };
            }
        }
        sum.map(|value| {
            if value.is_nan() {
                0.0
            } else {
                value.clamp(-1.0, 1.0)
            }
        })
    }
}

pub(super) fn sample(
    resampler: &effects::Resampler,
    input: &SampleSlice<'_>,
    channels: usize,
    frame: usize,
) -> [f64; 2] {
    match input {
        SampleSlice::Single(input) => resampler.frame(input, channels, frame),
        SampleSlice::Double(input) => resampler.frame(input, channels, frame),
    }
}

pub(super) fn mix(project: &Project, wave: &Wave) -> io::Result<Wave> {
    let mut mixed = Wave::decoded(RATE, 2)?;
    let frames = project.end(wave);
    if frames > mixed.max_samples() / 2 {
        return Err(wave::too_long());
    }
    let mixer = Mixer::new(project, wave, RATE);
    mixed.samples = Samples::Single(
        (0..frames)
            .flat_map(|frame| {
                mixer
                    .frame(project.sources(wave), frame)
                    .map(|sample| sample as f32)
            })
            .collect(),
    );
    Ok(mixed)
}

#[cfg(test)]
impl App {
    pub(in crate::app) fn verify_sound_project(&mut self) -> io::Result<()> {
        let folder = std::env::temp_dir().join(format!("maker-sound-test-{}", std::process::id()));
        let path = project_path(&folder, "오디오")?;
        assert_eq!(
            path.parent(),
            Some(folder.join(".maker").join("sound").as_path())
        );
        let mut first = Wave::blank();
        first.samples = vec![0.25, 0.25, 0.25].into();
        let mut second = Wave::decoded(RATE, 2)?;
        second.samples = vec![0.5, -0.25, 0.5, -0.25].into();
        let source = path.with_file_name("source.wav");
        second.save(&source)?;
        self.add_sound_document(
            path.clone(),
            "오디오".into(),
            ProjectData {
                tracks: vec![("첫 음원".into(), 0, first)],
                active: 0,
            },
            true,
            TabState::default(),
            None,
        )?;
        let index = self.active.unwrap();
        let track_list = self.documents[index].audio.as_ref().unwrap().track_list;
        assert!(is_shown(track_list));
        self.add_audio_track(index, Some(&source), 1)?;
        let view = self.documents[index].audio.as_mut().unwrap();
        assert_eq!(send(track_list, 0x0147, 0, 0), 1);
        assert_eq!(view.project.as_ref().unwrap().start(), 1);
        assert_eq!(
            mix(view.project.as_ref().unwrap(), &view.wave)?
                .samples
                .values(),
            [0.25, 0.25, 0.75, 0.0, 0.75, 0.0]
        );
        view.replace(1..2, vec![0.1253, -0.1253]);
        send(track_list, 0x014e, 0, 0);
        self.choose_audio_track(track_list);
        let view = self.documents[index].audio.as_mut().unwrap();
        assert_eq!(view.wave.samples.values(), [0.25, 0.25, 0.25]);
        view.replace(0..1, vec![0.4375]);
        view.select_track(1)?;
        assert_eq!(view.wave.samples.values(), [0.5, -0.25, 0.1253, -0.1253]);
        view.history(false);
        assert_eq!(view.wave.samples.values(), [0.5, -0.25, 0.5, -0.25]);
        view.history(true);
        let draft = view.project_draft(&path)?;
        let (data, dirty) = restore(&path, Some(&draft))?;
        assert!(dirty);
        assert_eq!(data.active, 1);
        assert_eq!(data.tracks[0].2.samples.values(), [0.4375, 0.25, 0.25]);
        assert_eq!(
            data.tracks[1].2.samples.values(),
            [0.5, -0.25, 0.1253, -0.1253]
        );
        self.save_audio(index, false)?;
        assert!(!draft_path(&path).exists());
        assert!(!self.documents[index].modified());
        let export = path.with_file_name("mix.wav");
        self.documents[index]
            .audio
            .as_ref()
            .unwrap()
            .export(&export)?;
        let values = Wave::open(&export)?.samples.values();
        let expected = [0.4375, 0.4375, 0.75, 0.0, 0.3753, 0.1247];
        for (actual, expected) in values.iter().zip(expected) {
            assert!((actual - expected).abs() < 1e-6);
        }
        assert_eq!(values.len(), expected.len());
        assert_eq!(
            Wave::open(&source)?.samples.values(),
            [0.5, -0.25, 0.5, -0.25]
        );
        self.remove_document(index, false);
        self.open_path(&path)?;
        let index = self.active.unwrap();
        let view = self.documents[index].audio.as_ref().unwrap();
        assert_eq!(view.project.as_ref().unwrap().len(), 2);
        assert_eq!(view.project.as_ref().unwrap().start(), 1);
        assert_eq!(view.wave.samples.values(), [0.5, -0.25, 0.1253, -0.1253]);
        self.remove_document(index, false);
        for file in [&path, &source, &export] {
            fs::remove_file(file)?;
        }
        fs::remove_dir(path.parent().unwrap())?;
        fs::remove_dir(folder.join(".maker"))?;
        fs::remove_dir(folder)?;
        Ok(())
    }
}
