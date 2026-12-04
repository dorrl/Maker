use super::*;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(in crate::app) struct DropLocation {
    pub surface: Handle,
    pub frame: usize,
    pub tab: bool,
}

pub(super) enum Gesture {
    Select,
    Clip {
        origin: Point,
        range: Range<usize>,
        revision: u64,
        dragging: bool,
    },
}

impl From<Wave> for Clip {
    fn from(wave: Wave) -> Self {
        Self {
            format: wave.format,
            samples: Arc::new(wave.samples.into_double()),
        }
    }
}

impl View {
    fn import(
        &mut self,
        at: usize,
        clips: impl IntoIterator<Item = io::Result<Clip>>,
    ) -> io::Result<bool> {
        let fresh = self.wave.frames() == 0 && !self.undo.available() && !self.redo.available();
        let mut format = self.wave.format;
        let mut samples = Vec::new();
        for clip in clips {
            let clip = clip?;
            if clip.samples.is_empty() {
                continue;
            }
            if fresh && samples.is_empty() {
                format = clip.format;
            }
            let step = f64::from(clip.format.rate) / f64::from(format.rate);
            let frames = effects::converted_frames(clip.samples.len() / clip.format.channels, step);
            if self.wave.samples.len() + samples.len() + frames * format.channels
                > format.max_samples()
            {
                return Err(wave::too_long());
            }
            if step == 1.0 && clip.format.channels == format.channels {
                if samples.is_empty() {
                    samples = Arc::unwrap_or_clone(clip.samples);
                } else {
                    samples.extend_from_slice(&clip.samples);
                }
            } else {
                effects::append_converted(
                    &mut samples,
                    &clip.samples,
                    clip.format.channels,
                    format.channels,
                    step,
                    frames,
                );
            }
        }
        if samples.is_empty() {
            return Ok(false);
        }
        self.playback = None;
        self.replace_with_format(at..at, samples, format);
        Ok(true)
    }
}

impl App {
    pub(in crate::app) fn insert_audio_file(
        &mut self,
        index: usize,
        frame: usize,
        path: &Path,
    ) -> io::Result<()> {
        let surface = self.documents[index].audio.as_ref().unwrap().surface;
        self.import_audio(
            DropLocation {
                surface,
                frame,
                tab: false,
            },
            std::iter::once_with(|| {
                let wave = open(path)?;
                if wave.frames() == 0 {
                    return Err(io::Error::other(i18n::text("audio.insert.empty")));
                }
                Ok(Clip::from(wave))
            }),
        )
    }

    pub(in crate::app) fn audio_drop_at(&self, point: Point) -> Option<DropLocation> {
        if let Some(index) = self.editor_tab_at(point) {
            let view = self.documents[index].audio.as_ref()?;
            return Some(DropLocation {
                surface: view.surface,
                frame: view.cursor.frame,
                tab: true,
            });
        }
        let index = self.group_document(self.pane_group_at(point)?)?;
        let view = self.documents[index].audio.as_ref()?;
        if !is_shown(view.surface) {
            return None;
        }
        let area = view.waveform_rect(bounds(view.surface), self.dpi);
        let local = map_point(self.window, view.surface, point);
        area.has(local).then(|| DropLocation {
            surface: view.surface,
            frame: view.frame_at(local.x, area),
            tab: false,
        })
    }

    fn accepts_audio_drop(&self, location: DropLocation) -> bool {
        self.audio_index(location.surface).is_some_and(|index| {
            let doc = &self.documents[index];
            !doc.audio.as_ref().unwrap().busy() && !self.audio_transfer_pending(doc.editor)
        })
    }

    pub(in crate::app) fn show_audio_drop(&mut self, location: Option<DropLocation>) {
        let next = location.filter(|&location| self.accepts_audio_drop(location));
        if self.audio_drop == next {
            return;
        }
        let old = std::mem::replace(&mut self.audio_drop, next);
        for drop in old.into_iter().chain(next) {
            if let Some(index) = self.audio_index(drop.surface) {
                let document = &self.documents[index];
                repaint(if drop.tab {
                    self.chrome.tab_handle(document.group)
                } else {
                    drop.surface
                });
            }
        }
    }

    pub(in crate::app) fn drop_audio_files(
        &mut self,
        point: Point,
        paths: &[PathBuf],
    ) -> Option<io::Result<()>> {
        let location = self.audio_drop_at(point)?;
        if paths.is_empty() || !paths.iter().all(|path| supported(path) && !path.is_dir()) {
            return None;
        }
        Some(self.import_audio(
            location,
            paths.iter().map(|path| open(path).map(Clip::from)),
        ))
    }

    pub(in crate::app) fn drop_audio_clip(&mut self, point: Point, clip: Clip) -> io::Result<()> {
        let Some(location) = self.audio_drop_at(point) else {
            return Ok(());
        };
        self.import_audio(location, [Ok(clip)])
    }

    fn import_audio(
        &mut self,
        location: DropLocation,
        clips: impl IntoIterator<Item = io::Result<Clip>>,
    ) -> io::Result<()> {
        if !self.accepts_audio_drop(location) {
            return Err(io::Error::other(i18n::text("audio.drop.busy")));
        }
        let index = self.audio_index(location.surface).unwrap();
        let view = self.documents[index].audio.as_mut().unwrap();
        if view.import(location.frame.min(view.wave.frames()), clips)? {
            self.activate(index, true);
            self.audio_changed(index);
        }
        Ok(())
    }

    pub(super) fn start_audio_gesture(
        &mut self,
        window: Handle,
        point: Point,
        extend: bool,
    ) -> bool {
        let Some(index) = self.audio_index(window) else {
            return false;
        };
        let editor = self.documents[index].editor;
        let pending = self.audio_transfer_pending(editor);
        let view = self.documents[index].audio.as_mut().unwrap();
        let area = view.waveform_rect(bounds(window), self.dpi);
        if view.busy() || pending || !area.has(point) {
            return false;
        }
        let stopped = view.playback.take().is_some();
        let frame = view.frame_at(point.x, area);
        let range = view.cursor.range();
        view.gesture = Some(if !extend && range.contains(&frame) {
            Gesture::Clip {
                origin: point,
                range,
                revision: view.revision,
                dragging: false,
            }
        } else {
            view.cursor.frame = frame;
            if !extend {
                view.cursor.anchor = frame;
            }
            Gesture::Select
        });
        view.refresh();
        if stopped {
            self.queue_audio_output();
        }
        true
    }

    pub(super) fn update_audio_gesture(
        &mut self,
        window: Handle,
        point: Point,
        finish: bool,
    ) -> bool {
        let Some(index) = self.audio_index(window) else {
            return false;
        };
        let view = self.documents[index].audio.as_mut().unwrap();
        let Some(mut gesture) = view.gesture.take() else {
            return false;
        };
        let area = view.waveform_rect(bounds(window), self.dpi);
        let frame = view.frame_at(point.x, area);
        let threshold = 6 * self.dpi / 96;
        let mut drop_range = None;
        let mut preview = false;
        match &mut gesture {
            Gesture::Select => view.cursor.frame = frame,
            Gesture::Clip {
                origin,
                range,
                revision,
                dragging,
            } => {
                *dragging |=
                    (point.x - origin.x).abs().max((point.y - origin.y).abs()) >= threshold;
                if *dragging && *revision == view.revision && !view.busy() {
                    if finish {
                        drop_range = Some(range.clone());
                    } else {
                        preview = true;
                    }
                } else if finish && !*dragging {
                    view.cursor = Cursor {
                        anchor: frame,
                        frame,
                    };
                }
            }
        }
        if finish {
            self.clear_dock();
            if let Some(range) = drop_range
                && let Err(error) = self.finish_clip_drop(window, point, range)
            {
                self.report(&error.to_string());
            }
            self.queue_session_save();
        } else {
            view.gesture = Some(gesture);
            if preview {
                if !self.preview_tab_transfer(window, point, dock::TabKind::AudioClip) {
                    let (root, point) = window_at(window, point);
                    let location = (root == self.window)
                        .then(|| self.audio_drop_at(point))
                        .flatten();
                    self.show_audio_drop(location.filter(|drop| drop.surface != window));
                }
            }
        }
        self.documents[index].audio.as_ref().unwrap().refresh();
        true
    }

    fn finish_clip_drop(
        &mut self,
        source: Handle,
        point: Point,
        range: Range<usize>,
    ) -> io::Result<()> {
        let index = self.audio_index(source).unwrap();
        if let Some(target) = self.transfer_target(source, point) {
            let clip = self.documents[index].audio.as_ref().unwrap().clip(range);
            return target
                .send(dock::Transfer::AudioClip(clip), None)
                .map_err(|_| {
                    io::Error::other(i18n::text("ui.could.not.open.in.the.target.window"))
                });
        }
        let (root, point) = window_at(source, point);
        if root == self.window
            && let Some(location) = self.audio_drop_at(point)
        {
            self.copy_audio_selection(index, location, range)?;
        }
        Ok(())
    }

    fn copy_audio_selection(
        &mut self,
        index: usize,
        location: DropLocation,
        range: Range<usize>,
    ) -> io::Result<()> {
        let source = self.documents[index].audio.as_ref().unwrap();
        if source.surface == location.surface {
            return Ok(());
        }
        let clip = source.clip(range);
        self.import_audio(location, [Ok(clip)])
    }

    pub(super) fn cancel_audio_gesture(&mut self, window: Handle) -> bool {
        if !self.clear_audio_gesture(window) {
            return false;
        }
        unsafe { ReleaseCapture() };
        true
    }

    pub(super) fn clear_audio_gesture(&mut self, window: Handle) -> bool {
        let Some(index) = self.audio_index(window) else {
            return false;
        };
        if self.documents[index]
            .audio
            .as_mut()
            .unwrap()
            .gesture
            .take()
            .is_none()
        {
            return false;
        }
        self.clear_dock();
        true
    }

    #[cfg(test)]
    pub(in crate::app) fn verify_audio_drag(&mut self) -> io::Result<()> {
        let prefix = format!("maker-drag-audio-{}", std::process::id());
        let path = std::env::temp_dir().join(format!("{prefix}-source.wav"));
        let blank = std::env::temp_dir().join(format!("{prefix}-blank.wav"));
        let broken = std::env::temp_dir().join(format!("{prefix}-broken.wav"));
        let mut original = Wave::blank();
        original.format.rate = 44_100;
        original.format.channels = 2;
        let samples = vec![0.125, -0.125, 0.25, -0.25, 0.5, -0.5, 0.75, -0.75];
        original.samples = samples.clone().into();
        original.save(&path)?;
        fs::write(&broken, b"invalid")?;
        self.open_path(&path)?;
        let source = self.active.unwrap();
        self.new_document()?;
        let target = self.active.unwrap();
        assert!(self.save_blank_audio(target, blank.clone())?);
        assert_eq!(Wave::open(&blank)?.frames(), 0);

        let target_audio = self.documents[target].audio.as_ref().unwrap().surface;
        let source_audio = self.documents[source].audio.as_ref().unwrap().surface;
        self.activate(source, false);
        let strip = self.chrome.tab_handle(self.documents[target].group);
        let tab = self.tab_cell(target).unwrap();
        let point = map_point(
            strip,
            self.window,
            Point {
                x: tab.left + tab.width() / 2,
                y: tab.top + tab.height() / 2,
            },
        );
        let location = self
            .audio_drop_at(point)
            .expect("inactive audio tab is a drop target");
        assert_eq!(location.surface, target_audio);
        assert!(location.tab);
        self.show_audio_drop(Some(location));
        assert!(self.audio_drop == Some(location));
        self.clear_dock();
        assert!(self.audio_drop.is_none());

        let view = self.documents[source].audio.as_mut().unwrap();
        view.cursor = Cursor {
            anchor: 1,
            frame: 3,
        };
        let area = waveform::waveform_rect(bounds(source_audio), self.dpi);
        let start = Point {
            x: view.x_at(2, area),
            y: area.top + area.height() / 2,
        };
        assert!(self.start_audio_gesture(source_audio, start, false));
        let view = self.documents[source].audio.as_ref().unwrap();
        assert!(matches!(&view.gesture, Some(Gesture::Clip { range, .. }) if *range == (1..3)));
        let clip = view.clip(view.cursor.range());
        assert!(self.clear_audio_gesture(source_audio));
        self.drop_audio_clip(point, clip)?;
        assert_eq!(self.active, Some(target));
        let view = self.documents[target].audio.as_ref().unwrap();
        assert_eq!(view.wave.samples.values(), samples[2..6]);
        assert_eq!(view.wave.channels(), 2);
        assert_eq!(view.wave.rate(), 44_100);
        assert_eq!(
            self.documents[source]
                .audio
                .as_ref()
                .unwrap()
                .wave
                .samples
                .values(),
            samples
        );

        let area = waveform::waveform_rect(bounds(target_audio), self.dpi);
        let insertion = map_point(
            target_audio,
            self.window,
            Point {
                x: view.x_at(1, area),
                y: area.top + area.height() / 2,
            },
        );
        let result = self
            .drop_audio_files(insertion, &[path.clone(), broken.clone()])
            .unwrap();
        assert!(result.is_err());
        assert_eq!(
            self.documents[target]
                .audio
                .as_ref()
                .unwrap()
                .wave
                .samples
                .values(),
            samples[2..6]
        );
        self.drop_audio_files(insertion, std::slice::from_ref(&path))
            .unwrap()?;
        let view = self.documents[target].audio.as_mut().unwrap();
        assert_eq!(
            view.wave.samples.values(),
            [&samples[2..4], &samples[..], &samples[4..6]].concat()
        );
        view.history(false);
        assert_eq!(view.wave.samples.values(), samples[2..6]);
        view.history(false);
        assert_eq!(view.wave.frames(), 0);
        assert_eq!(view.wave.channels(), 1);
        assert_eq!(view.wave.rate(), 48_000);
        view.history(true);
        assert_eq!(view.wave.samples.values(), samples[2..6]);
        assert_eq!(view.wave.channels(), 2);

        self.remove_document(target, false);
        self.remove_document(source, false);
        for path in [path, blank, broken] {
            fs::remove_file(path)?;
        }
        Ok(())
    }
}
