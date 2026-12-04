use super::*;

pub(super) fn waveform_rect(area: Rect, dpi: i32) -> Rect {
    let inset = (10 * dpi / 96).min(area.width() / 8);
    let strip = (24 * dpi / 96).min(area.height() / 4);
    Rect::from_size(
        area.left + inset,
        area.top + strip,
        area.width() - 2 * inset,
        area.height() - 2 * strip,
    )
}

impl View {
    fn lanes_rect(&self, area: Rect, dpi: i32) -> Option<Rect> {
        let project = self.project.as_ref()?;
        let row = (22 * dpi / 96).max(1);
        let lanes = project.visible_lanes().len() as i32;
        if area.height() < lanes * row + 80 * dpi / 96 {
            return None;
        }
        let inset = (10 * dpi / 96).min(area.width() / 8);
        Some(Rect::from_size(
            area.left + inset,
            area.top,
            area.width() - 2 * inset,
            row * lanes,
        ))
    }

    pub(super) fn track_at(&self, point: Point, area: Rect, dpi: i32) -> Option<usize> {
        let lanes = self
            .lanes_rect(area, dpi)
            .filter(|lanes| lanes.has(point))?;
        let tracks = self.project.as_ref()?.visible_lanes();
        let row = lanes.height() / tracks.len() as i32;
        Some(tracks.start + ((point.y - lanes.top) / row) as usize)
    }

    pub(super) fn waveform_rect(&self, mut area: Rect, dpi: i32) -> Rect {
        if let Some(lanes) = self.lanes_rect(area, dpi) {
            area.top = lanes.bottom;
        }
        waveform_rect(area, dpi)
    }

    fn paint_lanes(&self, dc: Handle, area: Rect, palette: Paint) {
        let Some(project) = &self.project else {
            return;
        };
        let Some(lanes) = self.lanes_rect(area, palette.dpi) else {
            return;
        };
        let tracks = project.visible_lanes();
        let row = lanes.height() / tracks.len() as i32;
        let split = lanes.left + (146 * palette.dpi / 96).min(lanes.width() / 2);
        let end = project
            .lanes(&self.wave)
            .map(|(_, _, range)| range.end)
            .max()
            .unwrap_or(0)
            .max(1);
        let x = |frame: usize| {
            split + (frame.min(end) as u64 * (lanes.right - split) as u64 / end as u64) as i32
        };
        for (index, name, range) in project
            .lanes(&self.wave)
            .skip(tracks.start)
            .take(tracks.len())
        {
            let top = lanes.top + (index - tracks.start) as i32 * row;
            let active = index == project.active();
            let background = Rect::from_size(lanes.left, top, lanes.width(), row - 1);
            fill(
                dc,
                background,
                if active {
                    palette.control
                } else {
                    palette.panel
                },
            );
            draw_label(
                dc,
                Rect {
                    left: lanes.left + 4,
                    right: split - 4,
                    ..background
                },
                name,
                palette.font,
                if active {
                    palette.foreground
                } else {
                    palette.muted
                },
                false,
            );
            if !range.is_empty() {
                let left = x(range.start);
                let right = x(range.end).max(left + 1).min(lanes.right);
                fill_color(
                    dc,
                    Rect::from_size(left, top + row / 4, right - left, row / 2),
                    if active {
                        palette.accent
                    } else {
                        palette.muted
                    },
                );
            }
        }
        let cursor = project.start() + project::to_project(self.cursor.frame, self.wave.rate());
        let playhead = self
            .playback
            .as_ref()
            .map_or(cursor, device::Playback::position);
        let caret = x(playhead).min(lanes.right - 1);
        if caret >= split {
            fill_color(
                dc,
                Rect::from_size(caret, lanes.top, 1, lanes.height()),
                palette.foreground,
            );
        }
    }

    pub(super) fn frame_at(&self, x: i32, area: Rect) -> usize {
        let width = area.width().saturating_sub(1).max(1) as usize;
        let offset = (x - area.left).clamp(0, width as i32) as usize;
        (self.first + (offset * self.visible_frames() + width / 2) / width).min(self.wave.frames())
    }

    pub(super) fn x_at(&self, frame: usize, area: Rect) -> i32 {
        area.left
            + (frame.saturating_sub(self.first) * area.width().saturating_sub(1) as usize
                / self.visible_frames()) as i32
    }

    fn peak(&self, range: Range<usize>, channel: usize) -> (f64, f64) {
        let mut peak = (0.0_f64, 0.0_f64);
        let channels = self.wave.channels();
        let overview = range.len() >= PEAK_BLOCK * 2;
        let mut frame = range.start;
        while frame < range.end {
            let block = frame / PEAK_BLOCK;
            let boundary = (block + 1) * PEAK_BLOCK;
            let (next, (low, high)) =
                if overview || frame % PEAK_BLOCK == 0 && boundary <= range.end {
                    let (low, high) = self.peaks[block][channel];
                    (boundary, (f64::from(low), f64::from(high)))
                } else {
                    let sample = self.wave.samples.at(frame * channels + channel);
                    (frame + 1, (sample, sample))
                };
            peak.0 = peak.0.min(low);
            peak.1 = peak.1.max(high);
            frame = next;
        }
        (peak.0.clamp(-1.0, 1.0), peak.1.clamp(-1.0, 1.0))
    }

    fn paint(&self, dc: Handle, area: Rect, palette: Paint, drop_at: Option<usize>) {
        self.paint_lanes(dc, area, palette);
        let wave = self.waveform_rect(area, palette.dpi);
        if wave.width() == 0 || wave.height() == 0 {
            return;
        }
        let visible = self.visible_frames();
        let end = self.first + visible;
        let channels = self.wave.channels();
        let range = self.cursor.range();
        fill(dc, wave, palette.panel);
        if !range.is_empty() && range.start < end && range.end > self.first {
            let left = self.x_at(range.start, wave);
            let right = (self.x_at(range.end.min(end), wave) + 1).min(wave.right);
            fill(
                dc,
                Rect {
                    left,
                    right,
                    ..wave
                },
                palette.selected,
            );
        }
        let divisions = (wave.width() / (110 * palette.dpi / 96).max(1)).clamp(1, 12);
        for tick in 0..=divisions {
            let frame = self.first + visible * tick as usize / divisions as usize;
            let x = self.x_at(frame, wave);
            fill(
                dc,
                Rect::from_size(x, wave.top, 1, wave.height()),
                palette.border,
            );
            if tick != divisions && self.wave.frames() > 0 {
                draw_label(
                    dc,
                    Rect::from_size(
                        x + 3,
                        area.top,
                        wave.width() / divisions - 3,
                        wave.top - area.top,
                    ),
                    &timestamp(frame, self.wave.rate()),
                    palette.font,
                    palette.muted,
                    false,
                );
            }
        }
        for channel in 0..channels {
            let top = wave.top + wave.height() * channel as i32 / channels as i32;
            let bottom = wave.top + wave.height() * (channel as i32 + 1) / channels as i32;
            let center = (top + bottom) / 2;
            let amplitude = ((bottom - top) / 2 - 3).max(0) as f64;
            fill(
                dc,
                Rect::from_size(wave.left, center, wave.width(), 1),
                palette.border,
            );
            if self.wave.frames() == 0 {
                continue;
            }
            for x in wave.left..wave.right {
                let start = self.first + (x - wave.left) as usize * visible / wave.width() as usize;
                let next =
                    self.first + (x + 1 - wave.left) as usize * visible / wave.width() as usize;
                let (low, high) =
                    self.peak(start..next.max(start + 1).min(self.wave.frames()), channel);
                let upper = center - (high * amplitude).round() as i32;
                let lower = center - (low * amplitude).round() as i32;
                if upper != lower {
                    fill(
                        dc,
                        Rect::from_size(x, upper, 1, lower - upper + 1),
                        palette.accent_brush,
                    );
                }
            }
        }
        let playhead = if self.playback.is_some() {
            self.playhead()
        } else {
            Some(self.cursor.frame)
        };
        if let Some(playhead) =
            playhead.filter(|frame| (self.first..=end.min(self.wave.frames())).contains(frame))
            && self.wave.frames() != 0
        {
            fill_color(
                dc,
                Rect::from_size(self.x_at(playhead, wave), wave.top, 1, wave.height()),
                palette.foreground,
            );
        }
        if let Some(frame) = drop_at {
            let x = self
                .x_at(frame, wave)
                .clamp(wave.left, (wave.right - 2).max(wave.left));
            fill(
                dc,
                Rect::from_size(x, wave.top, 2.min(wave.width()), wave.height()),
                palette.accent_brush,
            );
        }
        let label = if let Some(frame) = drop_at {
            i18n::message("audio.drop.at", &[timestamp(frame, self.wave.rate())])
        } else if let Some(recording) = &self.recording {
            i18n::message(
                "audio.recording.status",
                &[
                    timestamp(recording.at, self.wave.rate()),
                    timestamp(recording.capture.frames(), recording.capture.rate()),
                ],
            )
        } else if self.effect.is_some() {
            i18n::text("audio.processing").to_owned()
        } else if let Some(playback) = &self.playback
            && self.is_project()
        {
            i18n::message(
                "audio.cursor",
                &[timestamp(playback.position(), project::RATE)],
            )
        } else if self.wave.frames() == 0 {
            i18n::text("audio.empty").to_owned()
        } else if range.is_empty() || self.playback.is_some() {
            i18n::message(
                "audio.cursor",
                &[timestamp(
                    playhead.unwrap_or(self.cursor.frame),
                    self.wave.rate(),
                )],
            )
        } else {
            i18n::message(
                "audio.selection",
                &[
                    timestamp(range.start, self.wave.rate()),
                    timestamp(range.end, self.wave.rate()),
                    timestamp(range.len(), self.wave.rate()),
                ],
            )
        };
        let color = if self.recording.is_some() {
            palette.highlight(Color::DiffRemoved)
        } else {
            palette.muted
        };
        draw_label(
            dc,
            Rect::from_size(
                wave.left,
                wave.bottom,
                wave.width(),
                area.bottom - wave.bottom,
            ),
            &label,
            palette.font,
            color,
            false,
        );
    }

    pub(super) fn zoom_at(&mut self, x: i32, wheel: f64, pan: bool, area: Rect) {
        let visible = self.visible_frames();
        if pan {
            let distance = (visible as f64 / 5.0 * wheel).round() as isize;
            self.set_first(self.first.saturating_add_signed(-distance));
            return;
        }
        let anchor = self.frame_at(x, area);
        self.zoom = (self.zoom * 1.5_f64.powf(wheel))
            .clamp(1.0, (self.wave.frames() as f64 / 16.0).max(1.0));
        let width = area.width().saturating_sub(1).max(1);
        let fraction = f64::from((x - area.left).clamp(0, width)) / f64::from(width);
        self.set_first(
            anchor.saturating_sub((fraction * self.visible_frames() as f64).round() as usize),
        );
    }
}

pub(super) extern "system" fn surface_proc(
    window: Handle,
    message: u32,
    wp: usize,
    lp: isize,
) -> isize {
    match message {
        WM_PAINT | WM_PRINTCLIENT => {
            let draw = |dc, area| {
                if let Some(palette) = PAINT.get() {
                    fill(dc, area, palette.background);
                    with_app(|app| {
                        if let Some(index) = app.audio_index(window) {
                            app.documents[index].audio.as_ref().unwrap().paint(
                                dc,
                                area,
                                palette,
                                app.audio_drop
                                    .filter(|drop| !drop.tab && drop.surface == window)
                                    .map(|drop| drop.frame),
                            );
                        }
                    });
                }
            };
            if message == WM_PAINT {
                buffered_paint(window, draw);
            } else {
                draw(wp as Handle, bounds(window));
            }
        }
        WM_ERASEBKGND => return 1,
        WM_SETFOCUS => {
            with_app(|app| app.focus_audio(window));
        }
        WM_LBUTTONDOWN => {
            unsafe { SetFocus(window) };
            let point = Point::packed(lp);
            let started = with_app(|app| {
                if let Some(index) = app.audio_index(window)
                    && let Some(track) = app.documents[index].audio.as_ref().unwrap().track_at(
                        point,
                        bounds(window),
                        app.dpi,
                    )
                {
                    app.select_audio_track(index, track);
                    false
                } else {
                    app.start_audio_gesture(window, point, wp & 4 != 0)
                }
            })
            .unwrap_or(false);
            if started {
                unsafe { SetCapture(window) };
            }
        }
        WM_MOUSEMOVE | WM_LBUTTONUP => {
            let moved = with_app(|app| {
                app.update_audio_gesture(window, Point::packed(lp), message == WM_LBUTTONUP)
            })
            .unwrap_or(false);
            if moved && message == WM_LBUTTONUP {
                unsafe { ReleaseCapture() };
            }
        }
        WM_CAPTURECHANGED => {
            with_app(|app| app.clear_audio_gesture(window));
        }
        WM_MOUSEWHEEL => {
            let point = map_point(0, window, Point::packed(lp));
            let wheel = f64::from((wp >> 16) as i16) / 120.0;
            with_app(|app| {
                if let Some(index) = app.audio_index(window) {
                    let view = app.documents[index].audio.as_mut().unwrap();
                    if view.gesture.is_none() {
                        let area = view.waveform_rect(bounds(window), app.dpi);
                        view.zoom_at(point.x, wheel, wp & 4 != 0, area);
                        repaint(window);
                    }
                }
            });
        }
        _ => return unsafe { DefWindowProcW(window, message, wp, lp) },
    }
    0
}
