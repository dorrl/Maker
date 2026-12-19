use super::*;
use icons::Icon;
use std::{
    borrow::Cow,
    collections::VecDeque,
    io::{Seek, SeekFrom},
    ops::Range,
    sync::{LazyLock, Mutex},
};

mod device;
mod drag;
mod effects;
mod media;
mod project;
mod wave;
mod waveform;

pub(super) use drag::DropLocation;
use waveform::surface_proc;

pub(super) use media::FileFormat;
pub(super) use project::{ProjectData, is_project, restore as restore_project, source_folder};
use wave::{Precision, SampleSlice, Samples};
pub(super) use wave::{Wave, is_draft, read_draft};
pub(super) const NEW_AUDIO: usize = 710;
pub(super) const SURFACE: usize = 711;
pub(super) const FIRST_BUTTON: usize = 712;
const PLAY: usize = FIRST_BUTTON;
const RECORD: usize = 713;
const CUT: usize = 714;
const COPY: usize = 715;
const PASTE: usize = 716;
const INSERT: usize = 717;
const UNDO: usize = 718;
const REDO: usize = 719;
const APPLY: usize = 720;
pub(super) const LAST_BUTTON: usize = APPLY;
pub(super) const PITCH: usize = 721;
pub(super) const SPEED: usize = 722;
pub(super) const PITCH_LABEL: usize = 723;
pub(super) const SPEED_LABEL: usize = 724;
pub(super) const GAIN: usize = 725;
pub(super) const GAIN_LABEL: usize = 726;
pub(super) const FIRST_SLIDER: usize = 727;
pub(super) const LAST_SLIDER: usize = 729;
pub(super) const VOLUME_SLIDER: usize = 730;
pub(super) const VOLUME_BUTTON: usize = 731;
pub(super) const NEW_PROJECT: usize = 732;
pub(super) const ADD_TRACK: usize = 733;
pub(super) const BLANK_TRACK: usize = 734;
pub(super) const TRACK_LIST: usize = 735;
pub(super) const TRACK_START: usize = 736;
pub(super) const TRACK_START_LABEL: usize = 737;
pub(super) const TIMER: usize = 14;
pub(super) const OUTPUT_TIMER: usize = 15;
pub(super) const READY: u32 = 0x8053;
const OUTPUT_IDLE_MS: u32 = 15_000;
const PEAK_BLOCK: usize = 128;
const HISTORY_SAMPLES: usize = 64 * 1024 * 1024 / size_of::<f64>();

const BUTTONS: [(&str, Icon); 9] = [
    ("audio.play", Icon::Play),
    ("audio.record", Icon::Record),
    ("audio.cut", Icon::Cut),
    ("audio.copy", Icon::Copy),
    ("audio.paste", Icon::Paste),
    ("audio.insert", Icon::AudioInsert),
    ("audio.undo", Icon::Undo),
    ("audio.redo", Icon::Redo),
    ("audio.apply", Icon::Done),
];
const APPLY_INDEX: usize = APPLY - FIRST_BUTTON;

struct Parameter {
    label: usize,
    edit: usize,
    key: &'static str,
    error: &'static str,
    initial: &'static str,
    range: ui::SliderRange,
    width: i32,
    label_width: i32,
}

const PARAMETERS: [Parameter; 3] = [
    Parameter {
        label: GAIN_LABEL,
        edit: GAIN,
        key: "audio.gain",
        error: "audio.gain.invalid",
        initial: "100",
        range: ui::SliderRange {
            min: 0,
            max: 2000,
            decimals: 1,
        },
        width: 183,
        label_width: 44,
    },
    Parameter {
        label: SPEED_LABEL,
        edit: SPEED,
        key: "audio.speed",
        error: "audio.speed.invalid",
        initial: "1.0",
        range: ui::SliderRange {
            min: 50,
            max: 200,
            decimals: 2,
        },
        width: 183,
        label_width: 44,
    },
    Parameter {
        label: PITCH_LABEL,
        edit: PITCH,
        key: "audio.pitch",
        error: "audio.pitch.invalid",
        initial: "0",
        range: ui::SliderRange {
            min: -120,
            max: 120,
            decimals: 1,
        },
        width: 232,
        label_width: 93,
    },
];

#[derive(Clone, Copy, Default)]
struct EffectControls {
    label: Handle,
    slider: Handle,
    edit: Handle,
}

#[derive(Clone)]
pub(super) struct Clip {
    format: wave::Format,
    samples: Arc<Vec<f64>>,
}

static CLIPBOARD: Mutex<Option<Clip>> = Mutex::new(None);

#[derive(Clone, Copy, Default)]
pub(super) struct Cursor {
    pub anchor: usize,
    pub frame: usize,
}

impl Cursor {
    fn range(self) -> Range<usize> {
        self.anchor.min(self.frame)..self.anchor.max(self.frame)
    }

    fn clamp(self, frames: usize) -> Self {
        Self {
            anchor: self.anchor.min(frames),
            frame: self.frame.min(frames),
        }
    }
}

struct Edit {
    start: usize,
    removed: Arc<Vec<f64>>,
    inserted: usize,
    revision: u64,
    selection: Cursor,
    format: wave::Format,
}

#[derive(Default)]
struct History {
    edits: VecDeque<Edit>,
    samples: usize,
}

impl History {
    fn push(&mut self, edit: Edit) {
        self.samples += edit.removed.capacity();
        self.edits.push_back(edit);
        while self.edits.len() > 1 && (self.samples > HISTORY_SAMPLES || self.edits.len() > 32) {
            self.samples -= self.edits.pop_front().unwrap().removed.capacity();
        }
    }

    fn pop(&mut self) -> Option<Edit> {
        let edit = self.edits.pop_back()?;
        self.samples -= edit.removed.capacity();
        Some(edit)
    }

    fn available(&self) -> bool {
        !self.edits.is_empty()
    }
}

struct Recording {
    capture: device::Capture,
    at: usize,
}

struct CachedAudio {
    file: fs::File,
    samples: usize,
    precision: Precision,
    undo: Vec<usize>,
    redo: Vec<usize>,
}

#[derive(Clone, Copy, Default)]
pub(super) struct TabState {
    pub cursor: Cursor,
    pub volume: media_volume::Volume,
}

pub(super) struct View {
    pub surface: Handle,
    pub wave: Wave,
    pub cursor: Cursor,
    buttons: [Handle; BUTTONS.len()],
    volume_button: Handle,
    volume_slider: Handle,
    volume: media_volume::Volume,
    project: Option<project::Project>,
    add_track: Handle,
    blank_track: Handle,
    track_list: Handle,
    track_start: Handle,
    track_start_label: Handle,
    settings: [EffectControls; PARAMETERS.len()],
    tips: Tooltips,
    peaks: Vec<[(f32, f32); 2]>,
    first: usize,
    zoom: f64,
    gesture: Option<drag::Gesture>,
    playback: Option<device::Playback>,
    recording: Option<Recording>,
    effect: Option<(Range<usize>, mpsc::Receiver<io::Result<Vec<f64>>>)>,
    revision: u64,
    next_revision: u64,
    saved: u64,
    undo: History,
    redo: History,
    cache: Option<CachedAudio>,
}

pub(super) fn supported(path: &Path) -> bool {
    FileFormat::of(path).is_some()
}

pub(super) fn open(path: &Path) -> io::Result<Wave> {
    FileFormat::of(path)
        .ok_or_else(|| io::Error::other(i18n::text("audio.invalid")))?
        .decode(path)
}

pub(super) fn blank_file(path: &Path) -> io::Result<Vec<u8>> {
    if FileFormat::of(path) == Some(FileFormat::Wav) {
        wave::blank_file()
    } else {
        Ok(Vec::new())
    }
}

pub(super) fn export_file(source: &Path, target: &Path) -> io::Result<()> {
    let format = FileFormat::writable(target)
        .ok_or_else(|| io::Error::other(i18n::text("audio.save.format")))?;
    format.save(&open(source)?, target)
}

impl View {
    pub(super) fn export(&self, target: &Path) -> io::Result<()> {
        let format = FileFormat::writable(target)
            .ok_or_else(|| io::Error::other(i18n::text("audio.save.format")))?;
        let wave = self.snapshot_wave()?;
        if let Some(project) = &self.project {
            format.save(&project::mix(project, &wave)?, target)
        } else {
            format.save(&wave, target)
        }
    }

    fn new(parent: Handle, wave: Wave, dirty: bool, state: TabState) -> io::Result<Self> {
        const CLASS: &str = "MakerAudioWaveform";
        static REGISTERED: LazyLock<io::Result<()>> =
            LazyLock::new(|| register_class(CLASS, surface_proc));
        REGISTERED
            .as_ref()
            .map_err(|error| io::Error::other(error.to_string()))?;
        let mut view = Self {
            surface: child(
                parent,
                SURFACE,
                CLASS,
                i18n::text("audio.waveform"),
                WS_TABSTOP,
            )?,
            cursor: state.cursor.clamp(wave.frames()),
            wave,
            buttons: [0; BUTTONS.len()],
            volume_button: 0,
            volume_slider: 0,
            volume: state.volume,
            project: None,
            add_track: 0,
            blank_track: 0,
            track_list: 0,
            track_start: 0,
            track_start_label: 0,
            settings: [EffectControls::default(); PARAMETERS.len()],
            tips: Tooltips::new(parent),
            peaks: Vec::new(),
            first: 0,
            zoom: 1.0,
            gesture: None,
            playback: None,
            recording: None,
            effect: None,
            revision: u64::from(dirty),
            next_revision: u64::from(dirty),
            saved: 0,
            undo: History::default(),
            redo: History::default(),
            cache: None,
        };
        for (index, (slot, (key, _))) in view.buttons.iter_mut().zip(BUTTONS).enumerate() {
            *slot = child(
                parent,
                FIRST_BUTTON + index,
                "BUTTON",
                i18n::text(key),
                BS_OWNERDRAW | WS_TABSTOP | 0x4000,
            )?;
            chrome::watch_control(*slot, true);
        }
        view.volume_button = child(
            parent,
            VOLUME_BUTTON,
            "BUTTON",
            i18n::text("media.mute"),
            BS_OWNERDRAW | WS_TABSTOP | BS_NOTIFY,
        )?;
        chrome::watch_control(view.volume_button, true);
        view.volume_slider = media_volume::RANGE.create(
            parent,
            VOLUME_SLIDER,
            i18n::text("media.playback_volume"),
            f64::from(view.volume.output()),
            ui::SliderBackground::Editor,
        )?;
        view.refresh_volume_controls();
        for (slot, id, key) in [
            (&mut view.add_track, ADD_TRACK, "audio.project.add"),
            (&mut view.blank_track, BLANK_TRACK, "audio.project.blank"),
        ] {
            *slot = child(
                parent,
                id,
                "BUTTON",
                i18n::text(key),
                BS_OWNERDRAW | WS_TABSTOP | BS_NOTIFY,
            )?;
            chrome::watch_control(*slot, true);
        }
        view.track_list = child(
            parent,
            TRACK_LIST,
            "COMBOBOX",
            "",
            WS_TABSTOP | WS_VSCROLL | 3,
        )?;
        view.track_start = ui::input(
            parent,
            TRACK_START,
            "",
            WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL | 1,
        )?;
        send(view.track_start, 0x00c5, 14, 0);
        view.track_start_label = child(
            parent,
            TRACK_START_LABEL,
            "STATIC",
            i18n::text("audio.project.start"),
            SS_OWNERDRAW | SS_NOTIFY,
        )?;
        for (index, (controls, spec)) in view.settings.iter_mut().zip(PARAMETERS).enumerate() {
            controls.label = child(
                parent,
                spec.label,
                "STATIC",
                i18n::text(spec.key),
                SS_OWNERDRAW | SS_NOTIFY,
            )?;
            controls.slider = spec.range.create(
                parent,
                FIRST_SLIDER + index,
                i18n::text(spec.key),
                spec.initial.parse().expect("numeric effect default"),
                ui::SliderBackground::Editor,
            )?;
            controls.edit = ui::input(
                parent,
                spec.edit,
                spec.initial,
                WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL | 1, // ES_CENTER
            )?;
            send(controls.edit, 0x00c5, 12, 0); // EM_SETLIMITTEXT for a standard edit control.
        }
        view.rebuild_peaks();
        let _ = view.wave.samples.page();
        Ok(view)
    }

    pub fn dirty(&self) -> bool {
        self.revision != self.saved || self.project.as_ref().is_some_and(project::Project::dirty)
    }

    pub(super) fn is_project(&self) -> bool {
        self.project.is_some()
    }

    pub fn busy(&self) -> bool {
        self.effect.is_some() || self.recording.is_some()
    }

    pub(super) fn page_samples(&mut self) -> io::Result<()> {
        if self.cache.is_none() && !self.busy() && self.playback.is_none() {
            self.wave.samples.page()?;
        }
        Ok(())
    }

    pub(super) fn suspend(&mut self) -> io::Result<()> {
        let bytes = self.wave.samples.len() * self.wave.samples.precision().bytes()
            + (self.undo.samples + self.redo.samples) * size_of::<f64>();
        if self.cache.is_some()
            || self.busy()
            || self.playback.is_some()
            || bytes < tab_cache::MIN_BYTES
        {
            return Ok(());
        }
        if !self.undo.available()
            && !self.redo.available()
            && let Some(file) = self.wave.samples.backing_file()?
        {
            self.cache = Some(CachedAudio {
                file,
                samples: self.wave.samples.len(),
                precision: self.wave.samples.precision(),
                undo: Vec::new(),
                redo: Vec::new(),
            });
            self.wave.samples = Samples::Single(Vec::new());
            return Ok(());
        }
        let mut file = tab_cache::file()?;
        self.wave.samples.write_cache(&mut file)?;
        let mut store_history = |history: &History| -> io::Result<Vec<usize>> {
            history
                .edits
                .iter()
                .map(|edit| {
                    wave::write_double_samples(&mut file, &edit.removed)?;
                    Ok(edit.removed.len())
                })
                .collect()
        };
        let undo = store_history(&self.undo)?;
        let redo = store_history(&self.redo)?;
        self.cache = Some(CachedAudio {
            file,
            samples: self.wave.samples.len(),
            precision: self.wave.samples.precision(),
            undo,
            redo,
        });
        self.wave.samples = Samples::Single(Vec::new());
        for history in [&mut self.undo, &mut self.redo] {
            for edit in &mut history.edits {
                edit.removed = Arc::new(Vec::new());
            }
            history.samples = 0;
        }
        // The compact waveform peaks remain available without retaining PCM or history.
        Ok(())
    }

    pub(super) fn wake(&mut self) -> io::Result<()> {
        let Some(cache) = &self.cache else {
            return Ok(());
        };
        let mut file = &cache.file;
        let samples = Samples::map(cache.file.try_clone()?, cache.samples, cache.precision)?;
        file.seek(SeekFrom::Start(
            (cache.samples * cache.precision.bytes()) as u64,
        ))?;
        let load = |lengths: &[usize]| -> io::Result<Vec<Vec<f64>>> {
            lengths
                .iter()
                .map(|&len| wave::read_double_samples(file, len))
                .collect()
        };
        let undo = load(&cache.undo)?;
        let redo = load(&cache.redo)?;
        for (history, samples) in [(&mut self.undo, undo), (&mut self.redo, redo)] {
            for (edit, samples) in history.edits.iter_mut().zip(samples) {
                history.samples += samples.capacity();
                edit.removed = Arc::new(samples);
            }
        }
        self.wave.samples = samples;
        self.cache = None;
        Ok(())
    }

    fn snapshot_wave(&self) -> io::Result<Cow<'_, Wave>> {
        if let Some(cache) = &self.cache {
            Ok(Cow::Owned(Wave {
                format: self.wave.format,
                samples: Samples::map(cache.file.try_clone()?, cache.samples, cache.precision)?,
            }))
        } else {
            Ok(Cow::Borrowed(&self.wave))
        }
    }

    pub(super) fn session_draft(&self) -> io::Result<String> {
        if self.cache.is_some() {
            self.snapshot_wave()?.draft()
        } else {
            self.wave.draft()
        }
    }

    pub fn keyboard_controls(&self) -> impl Iterator<Item = Handle> + '_ {
        self.buttons[..2]
            .iter()
            .copied()
            .chain([self.volume_button, self.volume_slider])
            .chain(self.buttons[2..APPLY_INDEX].iter().copied())
            .chain(
                self.settings
                    .iter()
                    .flat_map(|control| [control.slider, control.edit]),
            )
            .chain([
                self.buttons[APPLY_INDEX],
                self.add_track,
                self.blank_track,
                self.track_list,
                self.track_start,
                self.surface,
            ])
    }

    fn contains(&self, window: Handle) -> bool {
        self.keyboard_controls().any(|child| child == window)
    }

    pub(super) fn tab_state(&self) -> TabState {
        TabState {
            cursor: self.cursor,
            volume: self.volume,
        }
    }

    pub(super) fn refresh_volume_controls(&self) {
        media_volume::refresh_controls(
            self.volume,
            self.volume_button,
            self.volume_slider,
            &self.tips,
        );
    }

    fn layout(&mut self, area: Option<Rect>, palette: Paint) {
        let Some(area) = area.filter(|area| area.width() > 0 && area.height() > 0) else {
            for window in self
                .keyboard_controls()
                .chain(self.settings.iter().map(|control| control.label))
                .chain([self.track_start_label])
            {
                show(window, false);
            }
            self.playback = None;
            return;
        };
        let px = |unit| unit * palette.dpi / 96;
        let padding = px(8).min(area.width() / 10);
        let left = area.left + padding;
        let right = area.right - padding;
        let mut x = left;
        let mut y = area.top + padding;
        let height = px(30);
        let slot = |x: &mut i32, y: &mut i32, width: i32, group_width: i32, group_gap: bool| {
            let width = width.min(right - left).max(1);
            let needed = group_width.min(right - left).max(width);
            if *x + needed > right && *x > left {
                *x = left;
                *y += height + px(4);
            }
            let slot = Rect::from_size(*x, *y, width, height);
            *x += width + px(if group_gap { 11 } else { 4 });
            slot
        };
        let place_control = |window, rect: Rect| {
            if send(window, 0x0031, 0, 0) != palette.font {
                set_font(window, palette.font);
            }
            place(window, rect.left, rect.top, rect.width(), rect.height());
            show(
                window,
                rect.width() > 0 && rect.bottom + px(34) <= area.bottom,
            );
        };
        for (index, &button) in self.buttons[..APPLY_INDEX].iter().enumerate() {
            let id = FIRST_BUTTON + index;
            if id == CUT {
                let volume = slot(&mut x, &mut y, px(148), px(148), true);
                let split = volume.left + px(64).min(volume.width());
                place_control(
                    self.volume_button,
                    Rect {
                        right: split,
                        ..volume
                    },
                );
                place_control(
                    self.volume_slider,
                    Rect {
                        left: split,
                        ..volume
                    },
                );
            }
            let group_width = match id {
                PLAY | UNDO => height * 2 + px(4),
                CUT => height * 3 + px(8),
                _ => height,
            };
            place_control(
                button,
                slot(
                    &mut x,
                    &mut y,
                    height,
                    group_width,
                    matches!(id, RECORD | PASTE | INSERT | REDO),
                ),
            );
        }
        x = left;
        y += height + px(4);
        for (controls, spec) in self.settings.iter().zip(PARAMETERS) {
            let width = px(spec.width);
            let trailing = if spec.edit == PITCH {
                height + px(4)
            } else {
                0
            };
            let rect = slot(&mut x, &mut y, width, width + trailing, true);
            let edit_width = px(52).min(rect.width() / 3);
            let label_width = px(spec.label_width).min(rect.width() / 2);
            let split_left = rect.left + label_width;
            let split_right = rect.right - edit_width;
            place_control(
                controls.label,
                Rect {
                    right: split_left,
                    ..rect
                },
            );
            place_control(
                controls.slider,
                Rect {
                    left: split_left,
                    right: split_right,
                    ..rect
                },
            );
            place_control(
                controls.edit,
                Rect {
                    left: split_right,
                    ..rect
                },
            );
        }
        place_control(
            self.buttons[APPLY_INDEX],
            slot(&mut x, &mut y, height, height, false),
        );
        x = left;
        y += height + px(4);
        place_control(
            self.add_track,
            slot(&mut x, &mut y, height, height * 2 + px(4), false),
        );
        place_control(self.blank_track, slot(&mut x, &mut y, height, height, true));
        if self.project.is_some() {
            let rect = slot(&mut x, &mut y, px(230), px(230), true);
            place_control(self.track_list, rect);
            place(
                self.track_list,
                rect.left,
                rect.top,
                rect.width(),
                height + px(190),
            );
            let start = slot(&mut x, &mut y, px(145), px(145), false);
            let split = start.left + px(82).min(start.width() / 2);
            place_control(
                self.track_start_label,
                Rect {
                    right: split,
                    ..start
                },
            );
            place_control(
                self.track_start,
                Rect {
                    left: split,
                    ..start
                },
            );
        } else {
            for window in [self.track_list, self.track_start, self.track_start_label] {
                show(window, false);
            }
        }
        let top = (y + height + padding).min((area.bottom - px(30)).max(area.top));
        place(
            self.surface,
            area.left,
            top,
            area.width(),
            area.bottom - top,
        );
        show(self.surface, true);
        self.tips.colors(palette.menu_rgb, palette.foreground);
        self.refresh_volume_controls();
        self.refresh();
    }

    fn refresh(&self) {
        let locked = self.busy();
        let has_selection = !self.cursor.range().is_empty();
        let has_play_range = !self.play_range().is_empty();
        for (window, enabled) in self.buttons.into_iter().zip([
            !locked && (has_play_range || self.playback.is_some()),
            self.recording.is_some()
                || !locked && self.wave.samples.len() < self.wave.max_samples(),
            !locked && has_selection,
            !locked && has_selection,
            !locked,
            !locked,
            !locked && self.undo.available(),
            !locked && self.redo.available(),
            !locked && has_selection,
        ]) {
            if (unsafe { IsWindowEnabled(window) } != 0) != enabled {
                enable_control(window, enabled);
            }
        }
        for (index, (&window, (key, _))) in self.buttons.iter().zip(BUTTONS).enumerate() {
            let key = match FIRST_BUTTON + index {
                PLAY if self.playback.is_some() => "audio.stop",
                RECORD if self.recording.is_some() => "audio.finish.recording",
                _ => key,
            };
            let label = i18n::text(key);
            if caption(window) != label {
                title(window, label);
                repaint(window);
            }
            self.tips.control(window, label);
        }
        for (controls, spec) in self.settings.iter().zip(PARAMETERS) {
            let text = i18n::text(spec.key);
            if caption(controls.label) != text {
                title(controls.label, text);
                title(controls.slider, text);
                repaint(controls.label);
            }
            for handle in [controls.label, controls.slider, controls.edit] {
                self.tips.control(handle, text);
                enable_control(handle, !locked);
            }
        }
        for (window, key) in [
            (self.add_track, "audio.project.add"),
            (self.blank_track, "audio.project.blank"),
            (self.track_list, "audio.project.track"),
            (self.track_start, "audio.project.start"),
        ] {
            self.tips.control(window, i18n::text(key));
            let can_add = self
                .project
                .as_ref()
                .is_none_or(|project| project.len() < project::MAX_TRACKS);
            let is_add = window == self.add_track || window == self.blank_track;
            enable_control(window, !locked && (!is_add || can_add));
        }
        repaint(self.surface);
    }

    fn rebuild_peaks(&mut self) {
        let channels = self.wave.channels();
        fn peaks(samples: &[impl effects::Sample], channels: usize) -> Vec<[(f32, f32); 2]> {
            samples
                .chunks(PEAK_BLOCK * channels)
                .map(|samples| {
                    let mut peaks = [(0.0_f32, 0.0_f32); 2];
                    for frame in samples.chunks_exact(channels) {
                        for (channel, &sample) in frame.iter().enumerate() {
                            let sample = sample.amplitude() as f32;
                            peaks[channel].0 = peaks[channel].0.min(sample);
                            peaks[channel].1 = peaks[channel].1.max(sample);
                        }
                    }
                    peaks
                })
                .collect()
        }
        self.peaks = match self.wave.samples.slice(0..self.wave.samples.len()) {
            SampleSlice::Single(samples) => peaks(samples, channels),
            SampleSlice::Double(samples) => peaks(samples, channels),
        };
    }

    fn replace(&mut self, region: Range<usize>, samples: Vec<f64>) {
        self.replace_with_format(region, samples, self.wave.format);
    }

    fn replace_with_format(
        &mut self,
        region: Range<usize>,
        samples: Vec<f64>,
        format: wave::Format,
    ) {
        if region.is_empty() && samples.is_empty() {
            return;
        }
        self.next_revision += 1;
        let end = region.start + samples.len() / format.channels;
        let cursor = Cursor {
            anchor: region.start,
            frame: end,
        };
        let edit = self.swap(region, samples, self.next_revision, cursor, format);
        self.undo.push(edit);
        self.redo = History::default();
        self.after_edit();
    }

    fn swap(
        &mut self,
        region: Range<usize>,
        samples: Vec<f64>,
        revision: u64,
        selection: Cursor,
        format: wave::Format,
    ) -> Edit {
        let channels = self.wave.channels();
        let inserted = samples.len() / format.channels;
        let track = &mut self.wave.samples;
        let removed = if region.start == 0 && region.end * channels == track.len() {
            std::mem::replace(track, samples.into()).into_double()
        } else {
            let track = track.edit();
            let removed = track
                .splice(region.start * channels..region.end * channels, samples)
                .collect();
            if track.len() <= track.capacity() / 2 && track.capacity() - track.len() >= 1024 * 1024
            {
                track.shrink_to_fit();
            }
            removed
        };
        Edit {
            start: region.start,
            removed: Arc::new(removed),
            inserted,
            revision: std::mem::replace(&mut self.revision, revision),
            selection: std::mem::replace(&mut self.cursor, selection),
            format: std::mem::replace(&mut self.wave.format, format),
        }
    }

    fn history(&mut self, redo: bool) {
        let old = if redo {
            self.redo.pop()
        } else {
            self.undo.pop()
        };
        if let Some(edit) = old {
            let inverse = self.swap(
                edit.start..edit.start + edit.inserted,
                Arc::unwrap_or_clone(edit.removed),
                edit.revision,
                edit.selection,
                edit.format,
            );
            if redo {
                self.undo.push(inverse);
            } else {
                self.redo.push(inverse);
            }
            self.after_edit();
        }
    }

    fn after_edit(&mut self) {
        if let Some(project) = &self.project {
            project.touch();
        }
        self.rebuild_peaks();
        self.reveal_cursor();
    }

    fn play_range(&self) -> Range<usize> {
        if let Some(project) = &self.project {
            return project.range(&self.wave, self.cursor);
        }
        let range = self.cursor.range();
        if range.is_empty() {
            self.cursor.frame..self.wave.frames()
        } else {
            range
        }
    }

    fn output_format(&self) -> (u32, usize) {
        if self.project.is_some() {
            (project::RATE, 2)
        } else {
            (self.wave.rate(), self.wave.channels())
        }
    }

    fn playhead(&self) -> Option<usize> {
        let frame = self.playback.as_ref().map(device::Playback::position)?;
        if let Some(project) = &self.project {
            let relative = frame.checked_sub(project.start())?;
            Some(project::scale_frame(
                relative,
                project::RATE,
                self.wave.rate(),
            ))
        } else {
            Some(frame)
        }
    }

    fn status(&self) -> String {
        let channels = i18n::text(if self.wave.channels() == 1 {
            "audio.mono"
        } else {
            "audio.stereo"
        });
        format!(
            "{channels} · {} Hz · {}",
            self.wave.rate(),
            timestamp(self.wave.frames(), self.wave.rate())
        )
    }

    fn visible_frames(&self) -> usize {
        let frames = self.wave.frames().max(1);
        ((frames as f64 / self.zoom).ceil() as usize).clamp(frames.min(16), frames)
    }

    fn set_first(&mut self, first: usize) {
        self.first = first.min(self.wave.frames().saturating_sub(self.visible_frames()));
    }

    fn reveal_cursor(&mut self) {
        let visible = self.visible_frames();
        let first = self
            .first
            .clamp(self.cursor.frame.saturating_sub(visible), self.cursor.frame);
        self.set_first(first);
    }
}

impl Drop for View {
    fn drop(&mut self) {
        for window in self
            .keyboard_controls()
            .chain(self.settings.iter().map(|control| control.label))
            .chain([self.track_start_label])
            .filter(|&window| window != 0)
        {
            unsafe { DestroyWindow(window) };
        }
    }
}

fn timestamp(frame: usize, rate: u32) -> String {
    let ms = (frame as u64 * 1000 + u64::from(rate) / 2) / u64::from(rate);
    format!("{:02}:{:02}.{:03}", ms / 60_000, ms / 1000 % 60, ms % 1000)
}

pub(super) fn paint_control(item: &DrawItem, palette: Paint) {
    let id = item.id as usize;
    if id == VOLUME_BUTTON {
        media_volume::paint_button(item, palette, palette.background);
        return;
    }
    let px = |unit: i32| (unit * palette.dpi / 96).max(1);
    fill(item.dc, item.rect, palette.background);
    if id == TRACK_START_LABEL {
        draw_label(
            item.dc,
            item.rect,
            i18n::text("audio.project.start"),
            palette.font,
            palette.muted,
            false,
        );
        return;
    }
    if matches!(id, PITCH_LABEL | SPEED_LABEL | GAIN_LABEL) {
        let (icon, unit) = match id {
            PITCH_LABEL => (Icon::Pitch, i18n::text("audio.pitch.unit")),
            SPEED_LABEL => (Icon::Speed, "×"),
            _ => (Icon::Volume, "%"),
        };
        let glyph = Rect {
            right: (item.rect.left + px(25)).min(item.rect.right),
            ..item.rect
        };
        paint_icon(item.dc, glyph, icon, px(20), palette.foreground);
        if glyph.right < item.rect.right {
            draw_label(
                item.dc,
                Rect {
                    left: glyph.right,
                    ..item.rect
                },
                unit,
                palette.font,
                palette.muted,
                false,
            );
        }
        return;
    }
    let (icon, active) = match id {
        PLAY if caption(item.window) == i18n::text("audio.stop") => (Icon::Stop, true),
        RECORD if caption(item.window) == i18n::text("audio.finish.recording") => {
            (Icon::Stop, true)
        }
        ADD_TRACK => (Icon::AddTrack, false),
        BLANK_TRACK => (Icon::Plus, false),
        _ => (BUTTONS[id - FIRST_BUTTON].1, false),
    };
    let tint = chrome::button_tint(item, palette, palette.control_rgb, active);
    fill_rounded(item.dc, item.rect, px(4), tint);
    let color = if unsafe { IsWindowEnabled(item.window) } == 0 {
        palette.muted
    } else if id == RECORD {
        palette.highlight(Color::DiffRemoved)
    } else if active || id == APPLY {
        palette.accent
    } else {
        palette.foreground
    };
    paint_icon(item.dc, item.rect, icon, px(20), color);
}

fn paint_icon(dc: Handle, area: Rect, icon: Icon, size: i32, color: u32) {
    let side = size.min(area.width()).min(area.height());
    icons::paint(
        dc,
        Rect::from_size(
            area.left + (area.width() - side) / 2,
            area.top + (area.height() - side) / 2,
            side,
            side,
        ),
        icon,
        color,
    );
}

impl View {
    fn clip(&self, range: Range<usize>) -> Clip {
        let channels = self.wave.channels();
        Clip {
            format: self.wave.format,
            samples: Arc::new(
                self.wave
                    .samples
                    .copy_range(range.start * channels..range.end * channels),
            ),
        }
    }

    fn copy(&self, range: Range<usize>) {
        let clip = self.clip(range);
        if let Ok(mut clipboard) = CLIPBOARD.lock() {
            *clipboard = Some(clip);
        }
    }

    fn cut(&mut self, range: Range<usize>) {
        self.replace(range, Vec::new());
        if let Some(edit) = self.undo.edits.back()
            && let Ok(mut clipboard) = CLIPBOARD.lock()
        {
            *clipboard = Some(Clip {
                format: edit.format,
                samples: Arc::clone(&edit.removed),
            });
        }
    }

    fn paste(&mut self, range: Range<usize>) -> io::Result<()> {
        let Some(clip) = CLIPBOARD
            .lock()
            .ok()
            .and_then(|clipboard| clipboard.clone())
        else {
            return Err(io::Error::other(i18n::text("audio.clipboard.empty")));
        };
        let step = f64::from(clip.format.rate) / f64::from(self.wave.rate());
        let frames = effects::converted_frames(clip.samples.len() / clip.format.channels, step);
        let channels = self.wave.channels();
        if (self.wave.frames() - range.len() + frames) * channels > self.wave.max_samples() {
            return Err(wave::too_long());
        }
        let inserted = if step == 1.0 && clip.format.channels == channels {
            Arc::unwrap_or_clone(clip.samples)
        } else {
            effects::convert(&clip.samples, clip.format.channels, channels, step, frames)
        };
        self.replace(range, inserted);
        Ok(())
    }

    fn apply(&mut self, parent: Handle, range: Range<usize>) -> io::Result<()> {
        let parameter = |index: usize| {
            let spec = &PARAMETERS[index];
            spec.range
                .read(self.settings[index].edit)
                .ok_or_else(|| io::Error::other(i18n::text(spec.error)))
        };
        let gain = parameter(0)? / 100.0;
        let speed = parameter(1)?;
        let semitones = parameter(2)?;
        if semitones == 0.0 && speed == 1.0 && gain == 1.0 {
            return Ok(());
        }
        let channels = self.wave.channels();
        let rate = self.wave.rate();
        let frames = effects::converted_frames(range.len(), speed);
        if (self.wave.frames() - range.len() + frames) * channels > self.wave.max_samples() {
            return Err(wave::too_long());
        }
        let input = self
            .wave
            .samples
            .copy_range(range.start * channels..range.end * channels);
        let surface = self.surface;
        let (send, receive) = mpsc::channel();
        thread::Builder::new()
            .name("maker-audio-effects".into())
            .spawn(move || {
                let result = effects::apply(input, channels, rate, semitones, speed, gain);
                let _ = send.send(result);
                unsafe { PostMessageW(parent, READY, surface as usize, 0) };
            })?;
        self.effect = Some((range, receive));
        Ok(())
    }

    fn insert_recording(&mut self, at: usize, rate: u32, samples: Vec<i16>) {
        if samples.is_empty() {
            return;
        }
        let step = f64::from(rate) / f64::from(self.wave.rate());
        let channels = self.wave.channels();
        let frames = effects::converted_frames(samples.len(), step);
        let inserted = effects::convert(&samples, 1, channels, step, frames);
        drop(samples);
        self.replace(at..at, inserted);
    }
}

impl App {
    fn audio_output_format(&self) -> Option<(u32, usize)> {
        let view = self
            .active
            .and_then(|index| self.documents[index].audio.as_ref())?;
        (!view.play_range().is_empty() && !view.busy() && !self.audio_is_playing())
            .then(|| view.output_format())
    }

    pub(super) fn queue_audio_output(&self) {
        let format = self.audio_output_format();
        if let Some(format) = format {
            let ready = device::output_ready(format);
            if !ready {
                device::release_idle_output();
            }
            unsafe {
                SetTimer(
                    self.window,
                    OUTPUT_TIMER,
                    if ready { OUTPUT_IDLE_MS } else { 60 },
                    0,
                )
            };
        } else {
            self.release_audio_output();
        }
    }

    pub(super) fn release_audio_output(&self) {
        unsafe { KillTimer(self.window, OUTPUT_TIMER) };
        device::release_idle_output();
    }

    pub(super) fn audio_output_tick(&self) {
        unsafe { KillTimer(self.window, OUTPUT_TIMER) };
        if device::has_idle_output() {
            device::release_idle_output();
        } else if let Some(format) = self.audio_output_format() {
            device::warm_output(format);
            if device::has_idle_output() {
                unsafe { SetTimer(self.window, OUTPUT_TIMER, OUTPUT_IDLE_MS, 0) };
            }
        }
    }

    pub(super) fn new_audio(&mut self) -> io::Result<()> {
        let label = format!("{}.wav", self.blank_name());
        self.add_audio_document(
            None,
            label,
            Wave::blank(),
            true,
            TabState::default(),
            self.active_new_tab(),
        )
    }

    pub(super) fn new_sound_project(&mut self) -> io::Result<()> {
        let name = self.blank_name();
        let path = self.make_project_path(None, &name)?;
        self.add_sound_document(
            path,
            format!("{name}.sound"),
            ProjectData::blank(track_name(1)),
            true,
            TabState::default(),
            self.active_new_tab(),
        )
    }

    fn make_project_path(&self, source: Option<&Path>, label: &str) -> io::Result<PathBuf> {
        let root = self
            .root
            .as_deref()
            .or_else(|| source.and_then(project::source_folder));
        if let Some(root) = root {
            project::project_path(root, label)
        } else {
            project::project_path(&std::env::current_dir()?, label)
        }
    }

    pub(super) fn add_sound_document(
        &mut self,
        path: PathBuf,
        label: String,
        data: ProjectData,
        dirty: bool,
        state: TabState,
        replace: Option<usize>,
    ) -> io::Result<()> {
        let audio = project::Project::open(self.window, data, dirty, state)?;
        self.add_document_with_media(
            Some(path),
            label,
            "",
            Encoding::default(),
            Some(DocumentMedia::Audio(audio)),
            replace,
        )
    }

    pub(super) fn duplicate_sound_project(
        &mut self,
        source: &Path,
        label: String,
        data: ProjectData,
        state: TabState,
    ) -> io::Result<()> {
        let name = Path::new(&label)
            .file_stem()
            .unwrap_or(source.as_os_str())
            .to_string_lossy();
        let path = self.make_project_path(Some(source), &name)?;
        self.add_sound_document(path, label, data, true, state, None)
    }

    pub(super) fn add_audio_track(
        &mut self,
        index: usize,
        path: Option<&Path>,
        start: usize,
    ) -> io::Result<()> {
        let document = &self.documents[index];
        let view = document.audio.as_ref().unwrap();
        if view.busy() || self.audio_transfer_pending(document.editor) {
            return Err(io::Error::other(i18n::text("audio.processing")));
        }
        let count = view.project.as_ref().map_or(1, project::Project::len);
        if count >= project::MAX_TRACKS {
            return Err(io::Error::other(i18n::text("audio.project.limit")));
        }
        let (label, wave) = if let Some(path) = path {
            (file_name(path).into_owned(), open(path)?)
        } else {
            (track_name(count + 1), Wave::blank())
        };
        let new_path = if view.is_project() {
            None
        } else {
            let name = Path::new(&document.label)
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy();
            Some((
                self.make_project_path(document.path.as_deref(), &name)?,
                format!("{name}.sound"),
            ))
        };
        let document = &mut self.documents[index];
        let view = document.audio.as_mut().unwrap();
        let promoted = new_path.is_some();
        if let Some((path, label)) = new_path {
            project::Project::attach(view, document.label.clone());
            document.path = Some(path);
            document.label = label;
            document.disk_stamp = None;
            document.failed_disk_stamp = None;
            document.external_change = false;
        }
        view.project.as_mut().unwrap().append(label, start, wave);
        view.update_tracks();
        let result = view.select_track(count);
        self.layout_audio();
        self.audio_changed(index);
        if promoted {
            self.refresh_tab();
            self.update_status();
        }
        result.map(|_| ())
    }

    pub(super) fn choose_audio_track(&mut self, window: Handle) {
        let Some(index) = self.audio_index(window) else {
            return;
        };
        let selection = send(window, 0x0147, 0, 0); // CB_GETCURSEL
        if selection >= 0 {
            self.select_audio_track(index, selection as usize);
        }
    }

    fn select_audio_track(&mut self, index: usize, track: usize) {
        if self.audio_transfer_pending(self.documents[index].editor) {
            self.documents[index]
                .audio
                .as_ref()
                .unwrap()
                .update_track_selection();
            return;
        }
        let view = self.documents[index].audio.as_mut().unwrap();
        match view.select_track(track) {
            Ok(true) => self.audio_changed(index),
            Ok(false) => view.update_track_selection(),
            Err(error) => self.report(&error.to_string()),
        }
    }

    pub(super) fn change_audio_track_start(&mut self, window: Handle) {
        let Some(index) = self.audio_index(window) else {
            return;
        };
        if self.audio_transfer_pending(self.documents[index].editor) {
            return;
        }
        let view = self.documents[index].audio.as_mut().unwrap();
        let input = caption(window);
        let result = input.trim().replace(',', ".").parse().unwrap_or(f64::NAN);
        let Some(project) = &mut view.project else {
            return;
        };
        let previous = project.start();
        let result = project.set_start(result);
        if project.start() != previous {
            view.playback = None;
        }
        view.update_track_start();
        match result {
            Ok(true) => self.audio_changed(index),
            Ok(false) => {}
            Err(error) => self.report(&error.to_string()),
        }
    }

    pub(super) fn reload_external_audio(&mut self, index: usize, path: &Path) -> io::Result<()> {
        let state = self.documents[index].audio.as_ref().unwrap().tab_state();
        let audio = if is_project(path) {
            project::Project::open(self.window, ProjectData::read(path)?, false, state)?
        } else {
            View::new(self.window, open(path)?, false, state)?
        };
        self.documents[index].audio = Some(audio);
        self.queue_audio_output();
        Ok(())
    }

    pub(super) fn add_audio_document(
        &mut self,
        path: Option<PathBuf>,
        label: String,
        wave: Wave,
        dirty: bool,
        state: TabState,
        replace: Option<usize>,
    ) -> io::Result<()> {
        let audio = View::new(self.window, wave, dirty, state)?;
        self.add_document_with_media(
            path,
            label,
            "",
            Encoding::default(),
            Some(DocumentMedia::Audio(audio)),
            replace,
        )
    }

    fn audio_index(&self, window: Handle) -> Option<usize> {
        self.documents
            .iter()
            .position(|doc| doc.audio.as_ref().is_some_and(|view| view.contains(window)))
    }

    pub(super) fn audio_volume_from_slider(&mut self, slider: Handle) {
        if let Some(index) = self.audio_index(slider) {
            let level = media_volume::RANGE.position(slider) as u32;
            self.change_audio_volume(index, |volume| {
                if volume.output() != level {
                    volume.set(level);
                }
            });
        }
    }

    pub(super) fn toggle_audio_mute(&mut self, button: Handle) {
        if let Some(index) = self.audio_index(button) {
            self.change_audio_volume(index, media_volume::Volume::toggle_mute);
        }
    }

    fn change_audio_volume(
        &mut self,
        index: usize,
        change: impl FnOnce(&mut media_volume::Volume),
    ) {
        let view = self.documents[index].audio.as_mut().unwrap();
        let previous = view.volume;
        change(&mut view.volume);
        view.refresh_volume_controls();
        if previous != view.volume {
            self.queue_session_save();
        }
    }

    pub(super) fn focus_audio(&mut self, window: Handle) {
        if let Some(index) = self.audio_index(window)
            && self.active != Some(index)
        {
            self.activate(index, false);
        }
    }

    pub(super) fn focus_audio_field(&mut self, label: Handle) {
        let edit = self
            .documents
            .iter()
            .filter_map(|doc| doc.audio.as_ref())
            .find_map(|view| {
                view.settings
                    .iter()
                    .find_map(|control| (control.label == label).then_some(control.edit))
            });
        if let Some(edit) = edit {
            self.focus_audio(edit);
            unsafe { SetFocus(edit) };
        }
    }

    pub(super) fn update_audio_parameter(&self, handle: Handle, from_slider: bool) {
        let Some(index) = self.audio_index(handle) else {
            return;
        };
        let view = self.documents[index].audio.as_ref().unwrap();
        if let Some((control, spec)) = view.settings.iter().zip(PARAMETERS).find(|(control, _)| {
            if from_slider {
                control.slider == handle
            } else {
                control.edit == handle
            }
        }) {
            if from_slider {
                spec.range.sync_from_slider(control.slider, control.edit);
            } else {
                spec.range.sync_from_input(control.edit, control.slider);
            }
        }
    }

    pub(super) fn layout_audio(&mut self) {
        let Some(palette) = PAINT.get() else {
            return;
        };
        for index in 0..self.documents.len() {
            if self.documents[index].audio.is_none() {
                continue;
            }
            let group = self.documents[index].group;
            let area =
                (self.group_document(group) == Some(index)).then(|| self.pane_content(group));
            self.documents[index]
                .audio
                .as_mut()
                .unwrap()
                .layout(area, palette);
        }
    }

    pub(super) fn update_audio_status(&self) {
        if let Some(view) = self
            .active
            .and_then(|index| self.documents[index].audio.as_ref())
        {
            title(self.location, &view.status());
        }
    }

    pub(super) fn audio_command(&mut self, window: Handle, id: usize) {
        let Some(index) = self.audio_index(window) else {
            return;
        };
        if self.active != Some(index) {
            self.activate(index, false);
        }
        if let Err(error) = self.audio_action(index, id) {
            self.report(&error.to_string());
        }
        let view = self.documents[index].audio.as_ref().unwrap();
        if view.buttons.contains(&window) && unsafe { GetFocus() } == window {
            unsafe { SetFocus(view.surface) };
        }
        self.audio_changed(index);
    }

    fn audio_action(&mut self, index: usize, id: usize) -> io::Result<()> {
        if self.audio_transfer_pending(self.documents[index].editor) {
            return Ok(());
        }
        let view = self.documents[index].audio.as_ref().unwrap();
        if view.busy() {
            return if id == RECORD && view.recording.is_some() {
                self.finish_audio(index)
            } else {
                Ok(())
            };
        }
        if id == INSERT {
            return self.open_media_picker(media_picker::Target::Audio {
                editor: self.documents[index].editor,
                frame: view.cursor.range().start,
            });
        }
        if matches!(id, ADD_TRACK | BLANK_TRACK) {
            let start = view.project.as_ref().map_or(0, project::Project::start)
                + project::to_project(view.cursor.range().start, view.wave.rate());
            if id == BLANK_TRACK {
                return self.add_audio_track(index, None, start);
            }
            return self.open_media_picker(media_picker::Target::AudioTrack {
                editor: self.documents[index].editor,
                start,
            });
        }
        if matches!(id, PLAY | RECORD) {
            let was_playing = view.playback.is_some();
            for doc in &mut self.documents {
                if let Some(view) = &mut doc.audio
                    && view.playback.take().is_some()
                {
                    view.refresh();
                }
            }
            if id == PLAY && was_playing {
                return Ok(());
            }
            if self.documents.iter().any(|doc| {
                doc.audio
                    .as_ref()
                    .is_some_and(|view| view.recording.is_some())
            }) {
                return Err(io::Error::other(i18n::text("audio.finish.first")));
            }
            if unsafe { SetTimer(self.window, TIMER, 30, 0) } == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        let view = self.documents[index].audio.as_mut().unwrap();
        let range = view.cursor.range();
        if id != COPY {
            view.playback = None;
        }
        match id {
            PLAY => {
                let range = view.play_range();
                if !range.is_empty() {
                    view.playback = Some(device::Playback::start(
                        &view.wave,
                        range,
                        view.volume.output(),
                        view.project.as_ref(),
                    )?);
                }
            }
            RECORD => {
                let at = range.start;
                let remaining =
                    (view.wave.max_samples() - view.wave.samples.len()) / view.wave.channels();
                view.recording = Some(Recording {
                    capture: device::Capture::start(view.wave.rate(), remaining)?,
                    at,
                });
            }
            COPY if !range.is_empty() => view.copy(range),
            CUT if !range.is_empty() => view.cut(range),
            0x2e if !range.is_empty() => view.replace(range, Vec::new()),
            PASTE => view.paste(range)?,
            UNDO | REDO => view.history(id == REDO),
            APPLY if !range.is_empty() => view.apply(self.window, range)?,
            _ => {}
        }
        Ok(())
    }

    pub(super) fn keyboard_audio(
        &mut self,
        window: Handle,
        key: i32,
        ctrl: bool,
        shift: bool,
        alt: bool,
    ) -> bool {
        let Some(index) = self.audio_index(window).filter(|_| !alt) else {
            return false;
        };
        if key == 27 && self.cancel_audio_gesture(window) {
            return true;
        }
        let view = self.documents[index].audio.as_mut().unwrap();
        if window == view.track_start {
            if key == 13 {
                self.change_audio_track_start(window);
                return true;
            }
            if key == 27 {
                view.update_track_start();
                return true;
            }
            return false;
        }
        if window == view.track_list {
            return false;
        }
        if !ctrl && (window == view.surface || window == view.volume_button) {
            match key {
                0x26 | 0x28 => {
                    let step = if key == 0x26 { 5 } else { -5 };
                    self.change_audio_volume(index, |volume| volume.adjust(step));
                    return true;
                }
                0x4d => {
                    self.change_audio_volume(index, media_volume::Volume::toggle_mute);
                    return true;
                }
                13 if window == view.volume_button => {
                    self.change_audio_volume(index, media_volume::Volume::toggle_mute);
                    return true;
                }
                _ => {}
            }
        }
        if view
            .settings
            .iter()
            .any(|control| control.edit == window || control.slider == window)
        {
            if key == 13 && !ctrl {
                self.audio_command(window, APPLY);
                return true;
            }
            return false;
        }
        let command = if ctrl {
            match key {
                0x58 => CUT,
                0x43 => COPY,
                0x56 => PASTE,
                0x5a if !shift => UNDO,
                0x5a | 0x59 => REDO,
                _ => 0,
            }
        } else if window == view.surface {
            match key {
                0x20 => PLAY,
                0x2d => INSERT,
                0x2e => 0x2e,
                0x52 => RECORD,
                _ => 0,
            }
        } else {
            0
        };
        if command != 0 {
            self.audio_command(window, command);
            return true;
        }
        if window != view.surface {
            return false;
        }
        if !ctrl && key == 27 && view.playback.take().is_some() {
            view.refresh();
            self.queue_audio_output();
            return true;
        }
        let frame = view.cursor.frame;
        let frames = view.wave.frames();
        let wave = view.waveform_rect(bounds(window), self.dpi);
        let step = if ctrl {
            1
        } else {
            (view.visible_frames() / wave.width().max(1) as usize).max(1)
        };
        match key {
            0x41 if ctrl && !view.busy() => {
                view.cursor = Cursor {
                    anchor: 0,
                    frame: frames,
                }
            }
            0x23..=0x25 | 0x27 | 27 if !view.busy() => {
                view.cursor.frame = match key {
                    0x23 => frames,
                    0x24 => 0,
                    0x25 => frame.saturating_sub(step),
                    0x27 => (frame + step).min(frames),
                    _ => frame,
                };
                if !shift || key == 27 {
                    view.cursor.anchor = view.cursor.frame;
                }
                view.reveal_cursor();
            }
            0x30 | 0x60 if !ctrl => {
                view.zoom = 1.0;
                view.set_first(0);
            }
            0x6b | 0xbb | 0x6d | 0xbd if !ctrl => {
                let direction = if matches!(key, 0x6b | 0xbb) {
                    1.0
                } else {
                    -1.0
                };
                view.zoom_at(
                    view.x_at(frame, wave).clamp(wave.left, wave.right),
                    direction,
                    false,
                    wave,
                );
            }
            _ => return false,
        }
        view.refresh();
        self.queue_session_save();
        true
    }

    fn audio_changed(&mut self, index: usize) {
        self.documents[index].audio.as_ref().unwrap().refresh();
        self.update_document_dirty(index);
        self.update_audio_status();
        self.queue_audio_output();
        self.queue_session_save();
        self.schedule_tab_cache();
    }

    pub(super) fn complete_audio(&mut self, window: Handle) {
        let Some(index) = self.audio_index(window) else {
            return;
        };
        let view = self.documents[index].audio.as_mut().unwrap();
        let Some((range, pending)) = view.effect.as_ref() else {
            return;
        };
        let result = match pending.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err(io::Error::other(i18n::text("audio.effect.error")))
            }
        };
        let range = range.clone();
        view.effect = None;
        match result {
            Ok(samples) => view.replace(range, samples),
            Err(error) => self.show_error(error),
        }
        self.audio_changed(index);
    }

    pub(super) fn finish_audio(&mut self, index: usize) -> io::Result<()> {
        let Some(view) = &mut self.documents[index].audio else {
            return Ok(());
        };
        if view.effect.is_some() {
            return Err(io::Error::other(i18n::text("audio.processing")));
        }
        let Some(recording) = view.recording.take() else {
            return Ok(());
        };
        match recording.capture.finish() {
            Ok(captured) => self.complete_recording(index, recording, captured),
            Err(error) => {
                self.audio_changed(index);
                Err(error)
            }
        }
    }

    fn complete_recording(
        &mut self,
        index: usize,
        recording: Recording,
        captured: device::Captured,
    ) -> io::Result<()> {
        let view = self.documents[index].audio.as_mut().unwrap();
        view.insert_recording(recording.at, recording.capture.rate(), captured.samples);
        self.audio_changed(index);
        if captured.status? {
            self.report(&wave::too_long().to_string());
        }
        Ok(())
    }

    pub(super) fn audio_tick(&mut self) {
        let mut running = false;
        let mut playback_finished = false;
        for index in 0..self.documents.len() {
            let Some(view) = &mut self.documents[index].audio else {
                continue;
            };
            if let Some(playback) = &mut view.playback {
                let result = playback.pump(&view.wave, view.volume.output(), view.project.as_ref());
                running |= matches!(result, Ok(false));
                if matches!(result, Ok(false)) {
                    repaint(view.surface);
                } else {
                    view.playback = None;
                    playback_finished = true;
                    view.refresh();
                    if let Err(error) = result {
                        self.report(&error.to_string());
                    }
                }
            }
            let view = self.documents[index].audio.as_mut().unwrap();
            if let Some(recording) = &view.recording {
                if let Some(captured) = recording.capture.poll() {
                    let recording = view.recording.take().unwrap();
                    if let Err(error) = self.complete_recording(index, recording, captured) {
                        self.report(&error.to_string());
                    }
                } else {
                    running = true;
                    repaint(view.surface);
                }
            }
        }
        if !running {
            unsafe { KillTimer(self.window, TIMER) };
        }
        if playback_finished && device::has_idle_output() {
            self.queue_audio_output();
        }
        if playback_finished {
            self.schedule_tab_cache();
        }
    }

    pub(super) fn audio_is_playing(&self) -> bool {
        self.documents.iter().any(|doc| {
            doc.audio
                .as_ref()
                .is_some_and(|view| view.playback.is_some())
        })
    }

    pub(super) fn save_audio(&mut self, index: usize, save_as: bool) -> io::Result<bool> {
        self.finish_audio(index)?;
        if !save_as && !self.confirm_disk_write(index)? {
            return Ok(false);
        }
        let document = &self.documents[index];
        let view = document.audio.as_ref().unwrap();
        if view.is_project() {
            if save_as {
                let suggestion = Path::new(&document.label).with_extension("wav");
                let Some(path) =
                    FileFormat::Wav.save_dialog(self.window, suggestion.as_os_str())?
                else {
                    return Ok(false);
                };
                if self.find_open_path(&path).is_some() {
                    return Err(io::Error::other(i18n::text(
                        "ui.this.file.is.already.open.in.another",
                    )));
                }
                view.export(&path)?;
                self.report(i18n::text("ui.saved"));
                self.request_git_refresh();
                return Ok(true);
            }
            if view.dirty() {
                let document = &mut self.documents[index];
                document
                    .audio
                    .as_mut()
                    .unwrap()
                    .save_project(document.path.as_deref().unwrap())?;
                document.capture_disk_stamp();
                self.audio_changed(index);
                self.refresh_tab();
                self.report(i18n::text("ui.saved"));
                self.request_git_refresh();
            }
            return Ok(true);
        }
        let existing = document
            .path
            .as_ref()
            .filter(|path| FileFormat::writable(path).is_some());
        if !save_as && !view.dirty() && existing.is_some() {
            return Ok(true);
        }
        let path = if let Some(path) = existing.filter(|_| !save_as) {
            path.clone()
        } else {
            let default = existing
                .and_then(|path| FileFormat::writable(path))
                .unwrap_or(FileFormat::Wav);
            let suggestion = Path::new(&document.label).with_extension(default.extension());
            let Some(path) = default.save_dialog(self.window, suggestion.as_os_str())? else {
                return Ok(false);
            };
            path
        };
        let format = FileFormat::writable(&path)
            .ok_or_else(|| io::Error::other(i18n::text("audio.save.format")))?;
        if self.find_open_path(&path).is_some_and(|open| open != index) {
            return Err(io::Error::other(i18n::text(
                "ui.this.file.is.already.open.in.another",
            )));
        }
        format.save(&view.wave, &path)?;
        let document = &mut self.documents[index];
        let view = document.audio.as_mut().unwrap();
        view.saved = view.revision;
        document.label = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned();
        document.path = Some(path);
        document.capture_disk_stamp();
        self.sync_file_watches();
        self.audio_changed(index);
        self.refresh_tab();
        self.update_status();
        self.report(i18n::text("ui.saved"));
        self.request_git_refresh();
        Ok(true)
    }

    pub(super) fn save_blank_audio(&mut self, index: usize, path: PathBuf) -> io::Result<bool> {
        let doc = &self.documents[index];
        if doc.path.is_some() || editor_size(doc.editor) != 0 {
            return Err(io::Error::other(i18n::text("audio.save.text")));
        }
        if FileFormat::writable(&path).is_none() {
            return Err(io::Error::other(i18n::text("audio.save.format")));
        }
        let view = View::new(self.window, Wave::blank(), true, TabState::default())?;
        let doc = &mut self.documents[index];
        doc.path = Some(path);
        doc.capture_disk_stamp();
        doc.audio = Some(view);
        if let Err(error) = self.save_audio(index, false) {
            let doc = &mut self.documents[index];
            doc.path = None;
            doc.audio = None;
            return Err(error);
        }
        send(self.documents[index].editor, EM_SETREADONLY, 1, 0);
        self.layout();
        if self.active == Some(index) {
            self.focus_editor();
        }
        Ok(true)
    }

    #[cfg(test)]
    pub(super) fn verify_audio_editing(&mut self) -> io::Result<()> {
        let path =
            std::env::temp_dir().join(format!("maker-audio-{}-한글.WAV", std::process::id()));
        let mut original = Wave::blank();
        original.samples = vec![0.0, 0.125, 0.25, 0.375, 0.5, 0.625, 0.75, 0.875].into();
        original.save(&path)?;
        self.open_path(&path)?;
        let index = self.active.unwrap();
        let doc = &self.documents[index];
        let surface = doc.audio.as_ref().unwrap().surface;
        assert!(is_shown(surface));
        assert!(!is_shown(doc.editor));
        let view = self.documents[index].audio.as_mut().unwrap();
        let palette = PAINT.get().unwrap();
        for width in [300, 620].map(|width| width * palette.dpi / 96) {
            view.layout(
                Some(Rect::from_size(0, 0, width, 280 * palette.dpi / 96)),
                palette,
            );
            for (button, (key, _)) in view.buttons.into_iter().zip(BUTTONS) {
                assert!(is_shown(button));
                assert_eq!(bounds(button).width(), bounds(button).height());
                assert_eq!(caption(button), i18n::text(key));
            }
            let controls: Vec<_> = view
                .keyboard_controls()
                .filter(|&control| control != surface && is_shown(control))
                .chain(view.settings.map(|control| control.label))
                .map(|control| relative_rect(control, self.window))
                .collect();
            for (position, rect) in controls.iter().enumerate() {
                assert!(
                    rect.right <= width && rect.bottom <= relative_rect(surface, self.window).top
                );
                assert!(controls[..position].iter().all(|other| {
                    rect.right <= other.left
                        || other.right <= rect.left
                        || rect.bottom <= other.top
                        || other.bottom <= rect.top
                }));
            }
        }
        view.cursor = Cursor {
            anchor: 5,
            frame: 2,
        };
        let volume_slider = view.volume_slider;
        let default_volume = Settings::playback_volume();
        assert_eq!(
            media_volume::RANGE.position(volume_slider),
            f64::from(default_volume)
        );
        let local_volume = if default_volume == 37 { 73 } else { 37 };
        media_volume::RANGE.set_position(volume_slider, f64::from(local_volume));
        self.audio_volume_from_slider(volume_slider);
        let view = self.documents[index].audio.as_ref().unwrap();
        assert_eq!(view.volume.output(), local_volume);
        assert_eq!(view.wave.samples.values(), original.samples.values());
        assert!(!view.dirty());
        assert_eq!(Settings::playback_volume(), default_volume);
        self.layout();
        self.audio_changed(index);
        let controls = self.documents[index].audio.as_ref().unwrap().settings;
        for (control, typed, position, moved) in [
            (controls[0], "50", 500, "75.0"),
            (controls[1], "1,25", 125, "1.50"),
            (controls[2], "-2.5", -25, "-3.5"),
        ] {
            title(control.edit, typed);
            self.update_audio_parameter(control.edit, false);
            assert_eq!(send(control.slider, 0x0400, 0, 0), position);
            send(
                control.slider,
                0x0405,
                1,
                match position {
                    500 => 750,
                    125 => 150,
                    _ => -35,
                },
            );
            self.update_audio_parameter(control.slider, true);
            assert_eq!(caption(control.edit), moved);
        }
        for (control, value) in controls.into_iter().zip(["50", "1", "0"]) {
            title(control.edit, value);
            self.update_audio_parameter(control.edit, false);
        }
        self.audio_action(index, APPLY)?;
        let started = std::time::Instant::now();
        while self.documents[index]
            .audio
            .as_ref()
            .unwrap()
            .effect
            .is_some()
        {
            assert!(
                started.elapsed() < std::time::Duration::from_secs(5),
                "audio adjustment did not finish"
            );
            self.complete_audio(surface);
            thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(
            self.documents[index]
                .audio
                .as_ref()
                .unwrap()
                .wave
                .samples
                .values(),
            [0.0, 0.125, 0.125, 0.1875, 0.25, 0.625, 0.75, 0.875]
        );
        assert!(self.keyboard_audio(surface, 0x5a, true, false, false));
        assert_eq!(
            self.documents[index]
                .audio
                .as_ref()
                .unwrap()
                .wave
                .samples
                .values(),
            original.samples.values()
        );
        assert!(self.keyboard_audio(surface, 0x58, true, false, false));
        assert!(self.documents[index].dirty);
        fn current(app: &App, index: usize) -> &View {
            app.documents[index].audio.as_ref().unwrap()
        }
        assert_eq!(
            current(self, index).wave.samples.values(),
            [0.0, 0.125, 0.625, 0.75, 0.875]
        );
        assert!(self.keyboard_audio(surface, 0x5a, true, false, false));
        assert_eq!(
            current(self, index).wave.samples.values(),
            original.samples.values()
        );
        assert!(!self.documents[index].dirty);
        assert!(self.keyboard_audio(surface, 0x59, true, false, false));
        assert_eq!(current(self, index).cursor.frame, 2);

        self.perform(NEW_AUDIO)?;
        let pasted = self.active.unwrap();
        assert_eq!(current(self, pasted).volume.output(), default_volume);
        assert_eq!(current(self, index).volume.output(), local_volume);
        let target = self.documents[pasted].audio.as_ref().unwrap().surface;
        assert!(self.keyboard_audio(target, 0x56, true, false, false));
        assert_eq!(
            self.documents[pasted]
                .audio
                .as_ref()
                .unwrap()
                .wave
                .samples
                .values(),
            [0.25, 0.375, 0.5]
        );
        self.remove_document(pasted, false);

        let view = self.documents[index].audio.as_mut().unwrap();
        view.insert_recording(2, 48_000, vec![-8192, -4096]);
        assert_eq!(
            view.wave.samples.values(),
            [0.0, 0.125, -0.25, -0.125, 0.625, 0.75, 0.875]
        );
        assert_eq!(view.cursor.range(), 2..4);
        assert_eq!(
            read_draft(&view.wave.draft()?)?.samples.values(),
            view.wave.samples.values()
        );
        self.save_document(index, false)?;
        assert_eq!(
            Wave::open(&path)?.samples.values(),
            current(self, index).wave.samples.values()
        );
        assert!(!self.documents[index].dirty);
        self.remove_document(index, false);
        fs::remove_file(path)?;
        Ok(())
    }
}

fn track_name(number: usize) -> String {
    i18n::message("audio.project.number", &[number.to_string()])
}

#[cfg(test)]
#[test]
fn cached_audio_preserves_samples_and_undo_history() -> io::Result<()> {
    let _ole = Ole::init()?;
    let class = "MakerAudioCacheTest";
    setup(class, window_proc)?;
    let window = main_window(class)?;
    let mut wave = Wave::blank();
    let original = vec![0.25, -0.5, 0.125, 0.0].repeat(10_000);
    wave.samples = Samples::Single(original.iter().map(|&value| value as f32).collect());
    let mut view = View::new(window, wave, false, TabState::default())?;
    assert_eq!(view.wave.samples.byte_capacity(), 0);
    assert_eq!(view.wave.samples.values(), original);
    view.suspend()?;
    assert!(view.wave.samples.is_empty() && view.cache.is_some());
    view.wake()?;
    assert_eq!(view.wave.samples.byte_capacity(), 0);
    assert_eq!(view.wave.samples.values(), original);
    view.replace(1..4, vec![0.75, -0.125, 0.5]);
    let edited = view.wave.samples.values();
    view.suspend()?;
    assert!(view.wave.samples.is_empty() && view.cache.is_some());
    assert!(
        view.peaks.capacity() * size_of::<[(f32, f32); 2]>() < edited.len() * size_of::<f64>() / 4
    );
    assert!(view.dirty());
    assert_eq!(read_draft(&view.session_draft()?)?.samples.values(), edited);
    view.wake()?;
    assert_eq!(view.wave.samples.values(), edited);
    view.history(false);
    assert_eq!(view.wave.samples.values(), original);
    assert!(!view.dirty());
    drop(view);
    unsafe { DestroyWindow(window) };
    Ok(())
}
