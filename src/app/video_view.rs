use super::*;
use icons::Icon;
use std::sync::{LazyLock, atomic::AtomicUsize};
use windows::Win32::{Foundation::RECT, Media::MediaFoundation::*};

mod controls;
mod gif_player;
mod media;
#[cfg(test)]
mod tests;

use controls::{fullscreen_proc, panel_proc, renderer_proc, surface_proc, timeline_proc};
use media::Media;

pub(super) const READY: u32 = 0x8058;
pub(super) const TIMER: usize = 17;
const OPEN_MEDIA: i32 = 0;
const PANEL: &str = "MakerVideoPanel";
const SCREEN: &str = "MakerVideoScreen";
const RENDERER: &str = "MakerVideoRenderer";
const TIMELINE: &str = "MakerVideoTimeline";
const FULLSCREEN_WINDOW: &str = "MakerVideoFullscreen";
const FIRST_BUTTON: usize = 1;
const VOLUME_SLIDER: usize = FIRST_BUTTON + ACTIONS.len();
const MUTE_INDEX: usize = 3;
const RATES: [f64; 8] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];
const BLACK: u32 = 0;

#[derive(Clone, Copy)]
enum Action {
    Play,
    Back,
    Forward,
    Mute,
    Speed,
    Fullscreen,
    Edit,
}

const ACTIONS: [Action; 7] = [
    Action::Play,
    Action::Back,
    Action::Forward,
    Action::Mute,
    Action::Speed,
    Action::Fullscreen,
    Action::Edit,
];

impl Action {
    fn label(self) -> &'static str {
        i18n::text(match self {
            Self::Play => "audio.play",
            Self::Back => "video.back",
            Self::Forward => "video.forward",
            Self::Mute => "media.mute",
            Self::Speed => "video.speed",
            Self::Fullscreen => "video.fullscreen",
            Self::Edit => "video.edit.title",
        })
    }
}

pub(super) fn supported(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        [
            "mp4", "m4v", "mov", "wmv", "avi", "mkv", "webm", "mpg", "mpeg", "m2ts", "3gp", "gif",
        ]
        .iter()
        .any(|kind| extension.eq_ignore_ascii_case(kind))
    })
}

pub(super) fn opens_as_video(path: &Path) -> bool {
    supported(path) && (!gif_player::is_gif(path) || gif_player::is_animated_or_empty(path))
}

#[derive(Clone, Copy)]
pub(super) struct Playback {
    position: f64,
    rate: f64,
    volume: media_volume::Volume,
}

impl Default for Playback {
    fn default() -> Self {
        Self {
            position: 0.0,
            rate: 1.0,
            volume: media_volume::Volume::default(),
        }
    }
}

impl Playback {
    pub(super) fn restore(position: Selection, scroll: Point) -> Self {
        let rate = f64::from(position.end) / 1000.0;
        let has_settings = RATES.contains(&rate);
        Self {
            position: f64::from(position.start.max(0)) / 1000.0,
            rate: if has_settings { rate } else { 1.0 },
            volume: media_volume::Volume::restore(scroll).unwrap_or_else(|| {
                if has_settings {
                    media_volume::Volume::restore_legacy_video(scroll)
                } else {
                    media_volume::Volume::default()
                }
            }),
        }
    }

    pub(super) fn store(self) -> (Selection, Point) {
        (
            Selection {
                start: (self.position * 1000.0).round() as i32,
                end: (self.rate * 1000.0) as i32,
            },
            self.volume.store(),
        )
    }
}

struct OwnedWindow(Handle);

impl Drop for OwnedWindow {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.0) };
    }
}

pub(super) struct View {
    media: Option<Media>,
    gif: Option<gif_player::Player>,
    owner: Handle,
    panel: OwnedWindow,
    pub(super) surface: Handle,
    renderer: Handle,
    timeline: Handle,
    volume_slider: Handle,
    buttons: [Handle; ACTIONS.len()],
    tips: Tooltips,
    fullscreen: Option<OwnedWindow>,
    token: usize,
    empty: bool,
    playback: Playback,
    duration: f64,
    dimensions: (u32, u32),
    aspect: (u32, u32),
    error: Option<String>,
    playing: bool,
    play_on_open: bool,
    ready: bool,
    seeking: Option<f64>,
    queued_seek: Option<f64>,
    drag: Option<f64>,
    time: Rect,
    size: (i32, i32, i32),
}

impl View {
    fn new(owner: Handle, mut playback: Playback, empty: bool) -> io::Result<Self> {
        static REGISTERED: LazyLock<io::Result<()>> = LazyLock::new(|| {
            register_class(PANEL, panel_proc)?;
            register_class(SCREEN, surface_proc)?;
            register_class(RENDERER, renderer_proc)?;
            register_class(TIMELINE, timeline_proc)?;
            register_class(FULLSCREEN_WINDOW, fullscreen_proc)
        });
        REGISTERED
            .as_ref()
            .map_err(|error| io::Error::other(error.to_string()))?;
        let panel = OwnedWindow(child(owner, 0, PANEL, "", 0x02000000)?); // WS_CLIPCHILDREN
        let surface = child(
            panel.0,
            0,
            SCREEN,
            i18n::text("video.title"),
            WS_TABSTOP | 0x02000000, // WS_CLIPCHILDREN
        )?;
        let renderer = child(surface, 0, RENDERER, "", 0)?;
        let timeline = child(
            panel.0,
            0,
            TIMELINE,
            i18n::text("video.timeline"),
            WS_TABSTOP,
        )?;
        let volume_slider = media_volume::RANGE.create(
            panel.0,
            VOLUME_SLIDER,
            i18n::text("media.playback_volume"),
            f64::from(playback.volume.output()),
            ui::SliderBackground::Chrome,
        )?;
        let tips = Tooltips::new(panel.0);
        if let Some(paint) = PAINT.get() {
            tips.colors(paint.menu_rgb, paint.foreground);
        }
        let mut buttons = [0; ACTIONS.len()];
        for (index, action) in ACTIONS.into_iter().enumerate() {
            let button = child(
                panel.0,
                FIRST_BUTTON + index,
                "BUTTON",
                action.label(),
                BS_OWNERDRAW | BS_NOTIFY | WS_TABSTOP,
            )?;
            chrome::watch_child_button(button, owner);
            buttons[index] = button;
        }
        if empty {
            playback.position = 0.0;
        }
        let view = Self {
            media: None,
            gif: None,
            owner,
            panel,
            surface,
            renderer,
            timeline,
            volume_slider,
            buttons,
            tips,
            fullscreen: None,
            token: 0,
            empty,
            playback,
            duration: 0.0,
            dimensions: (0, 0),
            aspect: (0, 0),
            error: None,
            playing: false,
            play_on_open: false,
            ready: false,
            seeking: None,
            queued_seek: None,
            drag: None,
            time: Rect::default(),
            size: (0, 0, 0),
        };
        view.refresh_buttons();
        Ok(view)
    }

    pub(super) fn keyboard_controls(&self) -> impl Iterator<Item = Handle> + '_ {
        [self.surface, self.timeline]
            .into_iter()
            .chain(self.buttons[..=MUTE_INDEX].iter().copied())
            .chain([self.volume_slider])
            .chain(self.buttons[MUTE_INDEX + 1..].iter().copied())
    }

    pub(super) fn saved(&self) -> Playback {
        Playback {
            position: self.position(),
            ..self.playback
        }
    }

    fn position(&self) -> f64 {
        self.queued_seek.or(self.seeking).unwrap_or_else(|| {
            self.media
                .as_ref()
                .filter(|_| self.ready)
                .map_or(self.playback.position, |media| {
                    let time = unsafe { media.engine.GetCurrentTime() };
                    if time.is_finite() {
                        time.max(0.0)
                    } else {
                        self.playback.position
                    }
                })
        })
    }

    fn status(&self) -> String {
        let (width, height) = self.dimensions;
        if self.empty {
            i18n::text("video.empty").into()
        } else if width != 0 && height != 0 {
            format!("{}  ·  {width} × {height}", i18n::text("video.title"))
        } else {
            i18n::text("video.title").into()
        }
    }

    fn layout(&mut self, area: Option<Rect>, dpi: i32) {
        if let Some(window) = &self.fullscreen {
            let area = bounds(window.0);
            self.place_panel(area, dpi);
        } else if let Some(area) = area.filter(|area| area.width() > 0 && area.height() > 0) {
            self.place_panel(area, dpi);
            show(self.panel.0, true);
        } else {
            show(self.panel.0, false);
            if self.token != 0 {
                self.suspend();
            }
            return;
        }
        if !self.empty && self.token == 0 {
            self.request_open();
        }
    }

    fn request_open(&mut self) {
        static NEXT_TOKEN: AtomicUsize = AtomicUsize::new(1);
        self.token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
        self.error = None;
        self.refresh_buttons();
        repaint(self.surface);
        unsafe { PostMessageW(self.owner, READY, self.token, OPEN_MEDIA as isize) };
    }

    fn place_panel(&mut self, area: Rect, dpi: i32) {
        let (width, height) = (area.width(), area.height());
        place(self.panel.0, area.left, area.top, width, height);
        if self.size == (width, height, dpi) {
            return;
        }
        self.size = (width, height, dpi);
        if self.empty {
            let controls = (36 * dpi / 96).min(height);
            place(self.surface, 0, 0, width, height - controls);
            show(self.surface, true);
            let edit = self.buttons[ACTIONS.len() - 1];
            place(
                edit,
                5,
                height - controls,
                (142 * dpi / 96).min(width - 10),
                (controls - 4).max(0),
            );
            show(edit, true);
            repaint(self.surface);
            return;
        }
        let px = |value: i32| (value * dpi / 96).max(1);
        let controls = px(36).min(height * 2 / 3);
        let progress = px(24).min(height - controls);
        let video_height = height - controls - progress;
        let margin = px(9).min(width / 8);
        let gap = px(3).min(width / 32);
        let available = width - margin * 2 - gap * (ACTIONS.len() as i32 - 1);
        let volume_width = if available >= px(252) {
            (available - px(204) - gap).min(px(88))
        } else {
            0
        };
        let button_span = if volume_width > 0 {
            available - volume_width - gap
        } else {
            available
        };
        let compact = button_span < px(366);
        let time_width = px(130).min(width * 2 / 5);
        let timeline_width = width - time_width - margin * 2;
        self.time = Rect::from_size(margin + timeline_width, video_height, time_width, progress);
        batch_child_layout(self.panel.0, || {
            place(self.surface, 0, 0, width, video_height);
            show(self.surface, video_height > 0);
            place(
                self.timeline,
                margin,
                video_height,
                timeline_width,
                progress,
            );
            show(self.timeline, progress > 0 && timeline_width > 0);
            let mut left = margin;
            for (index, &button) in self.buttons.iter().enumerate() {
                let button_width = if compact {
                    let count = ACTIONS.len() as i32;
                    button_span * (index as i32 + 1) / count - button_span * index as i32 / count
                } else if matches!(ACTIONS[index], Action::Speed) {
                    px(52)
                } else if matches!(ACTIONS[index], Action::Edit) {
                    px(114)
                } else if index == MUTE_INDEX {
                    px(64)
                } else {
                    px(34)
                };
                let x = if index == self.buttons.len() - 1 {
                    width - margin - button_width
                } else {
                    left
                };
                place(
                    button,
                    x,
                    video_height + progress,
                    button_width,
                    (controls - px(5)).max(0),
                );
                show(button, button_width > 0 && controls > px(5));
                left += button_width + gap;
                if index == MUTE_INDEX && volume_width > 0 {
                    place(
                        self.volume_slider,
                        left,
                        video_height + progress,
                        volume_width,
                        (controls - px(5)).max(0),
                    );
                    left += volume_width + gap;
                }
            }
            show(self.volume_slider, volume_width > 0 && controls > px(5));
        });
        self.update_video_rect();
        repaint(self.panel.0);
        repaint(self.timeline);
        repaint(self.surface);
    }

    fn suspend(&mut self) {
        self.playback = self.saved();
        self.token = 0;
        self.playing = false;
        self.ready = false;
        self.seeking = None;
        self.queued_seek = None;
        self.drag = None;
        self.media = None;
        self.gif = None;
        show(self.renderer, false);
        self.refresh_buttons();
    }

    fn open(&mut self, path: &Path) {
        self.error = None;
        if gif_player::is_gif(path) {
            match gif_player::Player::open(self.owner, self.token, path.to_owned()) {
                Ok(player) => self.gif = Some(player),
                Err(error) => self.fail(error.to_string()),
            }
            return;
        }
        match Media::open(self.owner, self.renderer, self.token, path) {
            Ok(media) => {
                self.media = Some(media);
                self.update_volume();
            }
            Err(error) => self.fail(error.to_string()),
        }
    }

    fn gif_event(&mut self) -> io::Result<()> {
        let Some(gif) = &mut self.gif else {
            return Ok(());
        };
        if !gif.receive(self.playback.position)? {
            return Ok(());
        }
        if !self.ready
            && let Some(info) = &gif.info
        {
            self.duration = info.duration();
            self.dimensions = info.dimensions;
            self.aspect = info.dimensions;
            self.playback.position = self.playback.position.min(self.duration);
            self.ready = true;
            self.refresh_buttons();
            self.refresh_progress();
        }
        self.gif.as_mut().unwrap().request(self.playback.position);
        repaint(self.surface);
        Ok(())
    }

    fn fail(&mut self, message: String) {
        let token = self.token;
        self.suspend();
        // Keep the failed view idle until the user explicitly retries or leaves the tab.
        self.token = token;
        self.error = Some(message);
        self.refresh_buttons();
        repaint(self.surface);
    }

    fn event(&mut self, event: MF_MEDIA_ENGINE_EVENT) -> windows::core::Result<()> {
        let Some(media) = &self.media else {
            return Ok(());
        };
        let engine = &media.engine;
        unsafe {
            match event {
                MF_MEDIA_ENGINE_EVENT_ERROR => {
                    let code = engine
                        .GetError()
                        .and_then(|error| error.GetExtendedErrorCode())
                        .err();
                    let detail = code.map_or_else(String::new, |error| {
                        format!(" ({:#010x})", error.code().0 as u32)
                    });
                    self.fail(format!("{}{detail}", i18n::text("video.codec")));
                    return Ok(());
                }
                MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA => {
                    if !engine.HasVideo().as_bool() {
                        self.fail(i18n::text("video.no_track").into());
                        return Ok(());
                    }
                    self.read_dimensions();
                    self.ready = true;
                    self.read_duration();
                    if self.playback.position > 0.0 {
                        self.seek(self.playback.position)?;
                    }
                }
                MF_MEDIA_ENGINE_EVENT_FORMATCHANGE => self.read_dimensions(),
                MF_MEDIA_ENGINE_EVENT_DURATIONCHANGE => self.read_duration(),
                MF_MEDIA_ENGINE_EVENT_PLAYING
                | MF_MEDIA_ENGINE_EVENT_PAUSE
                | MF_MEDIA_ENGINE_EVENT_ENDED => {
                    self.playing = !engine.IsPaused().as_bool() && !engine.IsEnded().as_bool();
                }
                MF_MEDIA_ENGINE_EVENT_SEEKED if !engine.IsSeeking().as_bool() => {
                    self.seeking = None;
                    if let Some(next) = self.queued_seek.take() {
                        self.seek(next)?;
                    }
                }
                _ => {}
            }
        }
        self.playback.position = self.position();
        self.refresh_buttons();
        self.refresh_progress();
        repaint(self.surface);
        repaint(self.renderer);
        Ok(())
    }

    fn read_dimensions(&mut self) {
        let engine = &self.media.as_ref().unwrap().engine;
        let (mut width, mut height) = (0, 0);
        let (mut x, mut y) = (0, 0);
        unsafe {
            let _ = engine.GetNativeVideoSize(Some(&mut width), Some(&mut height));
            let _ = engine.GetVideoAspectRatio(Some(&mut x), Some(&mut y));
        }
        self.dimensions = (width, height);
        self.aspect = if x > 0 && y > 0 {
            (x, y)
        } else {
            self.dimensions
        };
        self.update_video_rect();
    }

    fn read_duration(&mut self) {
        let duration = unsafe { self.media.as_ref().unwrap().engine.GetDuration() };
        self.duration = if duration.is_finite() {
            duration.max(0.0)
        } else {
            0.0
        };
    }

    fn update_video_rect(&self) {
        if let Some(media) = &self.media
            && let Some(frame) = fit_video(bounds(self.surface), self.aspect)
        {
            // Center the playback window itself so the renderer always draws at its own origin.
            let (width, height) = (frame.right - frame.left, frame.bottom - frame.top);
            place(self.renderer, frame.left, frame.top, width, height);
            let destination = RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            };
            let _ = unsafe {
                media
                    .engine
                    .UpdateVideoStream(None, Some(&destination), None)
            };
            show(self.renderer, true);
            repaint(self.renderer);
        } else {
            show(self.renderer, false);
        }
    }

    fn seek(&mut self, time: f64) -> windows::core::Result<()> {
        if self.ready
            && let Some(gif) = &mut self.gif
        {
            self.playback.position = time.clamp(0.0, self.duration);
            gif.reset_clock(self.playback.position, self.playing);
            gif.request(self.playback.position);
            self.refresh_progress();
            return Ok(());
        }
        if let Some(media) = &self.media
            && self.ready
            && self.duration > 0.0
        {
            let target = time.clamp(0.0, self.duration);
            if self.seeking.is_some() && unsafe { media.engine.IsSeeking().as_bool() } {
                self.queued_seek = Some(target);
            } else {
                unsafe { media.engine.SetCurrentTime(target)? };
                self.queued_seek = None;
                self.seeking = Some(target);
            }
            self.refresh_progress();
        }
        Ok(())
    }

    fn toggle_play(&mut self) -> windows::core::Result<()> {
        if self.ready
            && let Some(gif) = &mut self.gif
        {
            self.playing = !self.playing;
            if self.playing && self.playback.position >= self.duration {
                self.playback.position = 0.0;
                gif.restart_loops();
                self.refresh_progress();
            }
            let gif = self.gif.as_mut().unwrap();
            gif.reset_clock(self.playback.position, self.playing);
            gif.request(self.playback.position);
            self.refresh_buttons();
            return Ok(());
        }
        if let Some(media) = &self.media
            && self.ready
        {
            let engine = &media.engine;
            unsafe {
                if self.playing {
                    engine.Pause()?;
                } else {
                    engine.Play()?;
                    // Some sources reset the playback rate after loading their topology.
                    if self.playback.rate != engine.GetPlaybackRate() {
                        engine.SetPlaybackRate(self.playback.rate)?;
                    }
                }
            }
            self.playing = !self.playing;
            self.refresh_buttons();
        }
        Ok(())
    }

    fn set_rate(&mut self, rate: f64) -> windows::core::Result<()> {
        if !self.ready {
            return Ok(());
        }
        if let Some(media) = &self.media {
            unsafe { media.engine.SetPlaybackRate(rate)? };
        }
        if let Some(gif) = &mut self.gif {
            gif.reset_clock(self.playback.position, self.playing);
        }
        self.playback.rate = rate;
        self.refresh_buttons();
        Ok(())
    }

    fn update_volume(&self) {
        if let Some(media) = &self.media {
            let volume = f64::from(self.playback.volume.output()) / 100.0;
            unsafe {
                let _ = media.engine.SetVolume(volume);
            }
        }
    }

    pub(super) fn refresh_volume(&self) {
        self.update_volume();
        self.refresh_volume_controls();
    }

    fn refresh_volume_controls(&self) {
        media_volume::refresh_controls(
            self.playback.volume,
            self.buttons[MUTE_INDEX],
            self.volume_slider,
            &self.tips,
        );
    }

    fn toggle_fullscreen(&mut self, dpi: i32) -> io::Result<()> {
        if let Some(window) = self.fullscreen.take() {
            if unsafe { SetParent(self.panel.0, self.owner) } == 0 {
                self.fullscreen = Some(window);
                return Err(io::Error::last_os_error());
            }
            drop(window);
            unsafe { SetForegroundWindow(self.owner) };
        } else {
            let window = OwnedWindow(tool_window(
                FULLSCREEN_WINDOW,
                Action::Fullscreen.label(),
                self.owner,
                Point { x: 240, y: 160 },
            )?);
            if !fullscreen(window.0, None) {
                return Err(io::Error::last_os_error());
            }
            if unsafe { SetParent(self.panel.0, window.0) } == 0 {
                return Err(io::Error::last_os_error());
            }
            self.fullscreen = Some(window);
            self.layout(None, dpi);
            let window = self.fullscreen.as_ref().unwrap().0;
            show(window, true);
            unsafe { SetForegroundWindow(window) };
        }
        self.refresh_buttons();
        unsafe { SetFocus(self.surface) };
        Ok(())
    }

    fn refresh_buttons(&self) {
        for (index, &button) in self.buttons.iter().enumerate() {
            let (label, enabled) = match ACTIONS[index] {
                Action::Play if self.error.is_some() => (i18n::text("video.retry").into(), true),
                Action::Play => (
                    if self.playing {
                        i18n::text("video.pause")
                    } else {
                        ACTIONS[index].label()
                    }
                    .into(),
                    self.ready,
                ),
                Action::Back | Action::Forward => (
                    ACTIONS[index].label().into(),
                    self.ready && self.duration > 0.0,
                ),
                Action::Mute => {
                    enable_control(button, self.ready && self.gif.is_none());
                    continue;
                }
                Action::Speed => (format!("{}×", self.playback.rate), self.ready),
                Action::Fullscreen => (
                    if self.fullscreen.is_some() {
                        i18n::text("video.exit_fullscreen")
                    } else {
                        ACTIONS[index].label()
                    }
                    .into(),
                    true,
                ),
                Action::Edit => (Action::Edit.label().into(), true),
            };
            if caption(button) != label {
                title(button, &label);
            }
            enable_control(button, enabled);
            if matches!(ACTIONS[index], Action::Speed) {
                self.tips.control(button, Action::Speed.label());
            } else {
                self.tips.control(button, &label);
            }
            repaint(button);
        }
        enable_control(self.volume_slider, self.ready && self.gif.is_none());
        self.refresh_volume_controls();
        enable_control(self.timeline, self.ready && self.duration > 0.0);
    }

    fn refresh_progress(&self) {
        repaint(self.timeline);
        repaint_rect(self.panel.0, self.time);
    }

    fn display_position(&self) -> f64 {
        self.drag
            .or(self.queued_seek)
            .or(self.seeking)
            .unwrap_or(self.playback.position)
    }

    fn drag_position(&self, x: i32) -> f64 {
        let (start, end) = track(bounds(self.timeline), self.size.2);
        let fraction = f64::from(x.clamp(start, end) - start) / f64::from((end - start).max(1));
        self.duration * fraction
    }

    fn paint_panel(&self, dc: Handle, area: Rect, paint: Paint) {
        fill(dc, area, paint.chrome);
        if self.duration > 0.0 {
            let time = format!(
                "{} / {}",
                timestamp(self.display_position()),
                timestamp(self.duration)
            );
            draw_label(dc, self.time, &time, paint.font, paint.foreground, true);
        }
    }

    fn paint_surface(&self, dc: Handle, area: Rect, paint: Paint) {
        fill_color(dc, area, BLACK);
        if let Some(bitmap) = self.gif.as_ref().and_then(|gif| gif.bitmap.as_ref())
            && let Some(frame) = fit_video(area, self.aspect)
        {
            bitmap.draw_smooth(
                dc,
                Rect {
                    left: frame.left,
                    top: frame.top,
                    right: frame.right,
                    bottom: frame.bottom,
                },
            );
        }
        let message = if self.empty {
            Some(i18n::text("video.empty"))
        } else {
            self.error
                .as_deref()
                .or_else(|| (!self.ready).then(|| i18n::text("video.loading")))
        };
        if let Some(message) = message {
            let inset = (paint.dpi / 6).min(area.width() / 4);
            let text = Rect::from_size(inset, 0, area.width() - inset * 2, area.height());
            draw_label(dc, text, message, paint.font, rgb(240, 240, 240), true);
        }
    }

    fn paint_timeline(&self, dc: Handle, area: Rect, paint: Paint) {
        fill(dc, area, paint.chrome);
        let (start, end) = track(area, self.size.2);
        let middle = area.height() / 2;
        let line = (self.size.2 / 32).max(2).min(area.height());
        let bar = Rect::from_size(start, middle - line / 2, end - start, line);
        fill_rounded(dc, bar, line, paint.thumb_rgb);
        if self.duration > 0.0 && self.ready {
            let position = self.display_position();
            let progress = (f64::from(bar.width()) * (position / self.duration).clamp(0.0, 1.0))
                .round() as i32;
            fill_rounded(
                dc,
                Rect::from_size(bar.left, bar.top, progress, line),
                line,
                paint.accent,
            );
            let radius = (self.size.2 / 18).max(3).min(area.height() / 2).min(start);
            let focused = unsafe { GetFocus() } == self.timeline;
            let knob = Rect::from_size(
                start + progress - radius,
                middle - radius,
                radius * 2,
                radius * 2,
            );
            fill_rounded(
                dc,
                knob,
                radius * 2,
                if focused {
                    paint.foreground
                } else {
                    paint.accent
                },
            );
        }
    }
}

impl Drop for View {
    fn drop(&mut self) {
        self.media = None;
        self.gif = None;
    }
}

fn fit_video(area: Rect, (x, y): (u32, u32)) -> Option<RECT> {
    if x == 0 || y == 0 || area.width() <= 0 || area.height() <= 0 {
        return None;
    }
    let (x, y) = (i64::from(x), i64::from(y));
    let (width, height) = (i64::from(area.width()), i64::from(area.height()));
    let (width, height) = if width * y <= height * x {
        (width, (width * y / x).max(1))
    } else {
        ((height * x / y).max(1), height)
    };
    let left = area.left + (area.width() - width as i32) / 2;
    let top = area.top + (area.height() - height as i32) / 2;
    Some(RECT {
        left,
        top,
        right: left + width as i32,
        bottom: top + height as i32,
    })
}

fn track(area: Rect, dpi: i32) -> (i32, i32) {
    let margin = (dpi / 14).max(2).min(area.width() / 2);
    (margin, area.width() - margin)
}

fn timestamp(seconds: f64) -> String {
    let seconds = seconds as u64;
    if seconds >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    } else {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }
}

impl App {
    pub(super) fn open_rendered_preview(&mut self, path: &Path) -> io::Result<()> {
        self.open_path(path)?;
        if let Some(view) = self
            .active
            .and_then(|index| self.documents[index].video.as_mut())
        {
            view.play_on_open = true;
        }
        Ok(())
    }

    pub(super) fn reload_external_video(&mut self, index: usize, size: u64) -> io::Result<()> {
        let doc = &mut self.documents[index];
        let playback = doc.video.as_ref().unwrap().saved();
        let view = View::new(self.window, playback, size == 0)?;
        doc.video = Some(Box::new(view));
        Ok(())
    }

    pub(super) fn add_video_document(
        &mut self,
        path: PathBuf,
        label: String,
        playback: Playback,
        replace: Option<usize>,
    ) -> io::Result<()> {
        let metadata = fs::metadata(&path)?;
        if !metadata.is_file() {
            return Err(io::Error::other(i18n::text("video.codec")));
        }
        let view = View::new(self.window, playback, metadata.len() == 0)?;
        self.add_document_with_media(
            Some(path),
            label,
            "",
            Encoding::default(),
            Some(DocumentMedia::Video(Box::new(view))),
            replace,
        )
    }

    pub(super) fn save_blank_video(&mut self, index: usize, path: PathBuf) -> io::Result<bool> {
        self.save_blank_media_file(&path, &[])?;
        let label = file_name(&path).into_owned();
        self.add_video_document(path, label, Playback::default(), Some(index))?;
        self.report(i18n::text("ui.saved"));
        self.request_git_refresh();
        Ok(true)
    }

    pub(super) fn layout_videos(&mut self) {
        for index in 0..self.documents.len() {
            if self.documents[index].video.is_some() {
                let group = self.documents[index].group;
                let area =
                    (self.group_document(group) == Some(index)).then(|| self.pane_content(group));
                self.documents[index]
                    .video
                    .as_mut()
                    .unwrap()
                    .layout(area, self.dpi);
            }
        }
        self.update_video_timer();
    }

    pub(super) fn release_video_files(&mut self, paths: &[PathBuf]) -> bool {
        let mut released = false;
        for doc in &mut self.documents {
            if let Some(view) = &mut doc.video
                && (view.media.is_some() || view.gif.is_some())
                && doc
                    .path
                    .as_ref()
                    .is_some_and(|path| paths.iter().any(|source| path.starts_with(source)))
            {
                view.suspend();
                released = true;
            }
        }
        released
    }

    pub(super) fn update_video_status(&self) {
        if let Some(view) = self
            .active
            .and_then(|index| self.documents[index].video.as_ref())
        {
            title(self.location, &view.status());
        }
    }

    pub(super) fn apply_video_preferences(&self, paint: Paint) {
        for view in self.documents.iter().filter_map(|doc| doc.video.as_ref()) {
            view.update_volume();
            view.tips.colors(paint.menu_rgb, paint.foreground);
            view.refresh_buttons();
            repaint(view.panel.0);
            repaint(view.timeline);
            repaint(view.volume_slider);
            repaint(view.surface);
        }
    }

    pub(super) fn video_event(&mut self, token: usize, event: i32) {
        let Some(index) = self.documents.iter().position(|doc| {
            doc.video
                .as_ref()
                .is_some_and(|view| token != 0 && view.token == token)
        }) else {
            return;
        };
        let doc = &mut self.documents[index];
        let view = doc.video.as_mut().unwrap();
        if event == OPEN_MEDIA {
            view.open(doc.path.as_deref().unwrap());
            repaint(view.surface);
        } else if event == gif_player::READY_EVENT {
            let was_ready = view.ready;
            if let Err(error) = view.gif_event() {
                view.fail(i18n::message("video.open_error", &[error.to_string()]));
            }
            if was_ready && view.ready {
                return;
            }
        } else {
            let result = view.event(MF_MEDIA_ENGINE_EVENT(event));
            if view.ready && view.play_on_open {
                view.play_on_open = false;
                let _ = view.toggle_play();
            }
            self.video_result(result);
        }
        self.update_video_status();
        self.update_video_timer();
    }

    fn video_index(&self, window: Handle) -> Option<usize> {
        self.documents.iter().position(|doc| {
            doc.video.as_ref().is_some_and(|view| {
                is_child(view.panel.0, window)
                    || view
                        .fullscreen
                        .as_ref()
                        .is_some_and(|fullscreen| fullscreen.0 == window)
            })
        })
    }

    fn focus_video(&mut self, window: Handle) {
        if let Some(index) = self.video_index(window)
            && self.active != Some(index)
        {
            self.activate(index, false);
        }
    }

    fn video_result(&self, result: windows::core::Result<()>) {
        if let Err(error) = result {
            self.report(&i18n::message("video.action_error", &[error.to_string()]));
        }
    }

    fn update_video_timer(&mut self) {
        let interval = self
            .documents
            .iter()
            .filter_map(|doc| doc.video.as_ref())
            .filter(|view| view.playing)
            .map(|view| if view.gif.is_some() { 15 } else { 120 })
            .min()
            .unwrap_or(0);
        if interval == self.video_timer_interval {
            return;
        }
        if interval == 0 {
            unsafe { KillTimer(self.window, TIMER) };
            self.video_timer_interval = 0;
        } else if unsafe { SetTimer(self.window, TIMER, interval, 0) } != 0 {
            self.video_timer_interval = interval;
        }
    }

    pub(super) fn video_tick(&mut self) {
        for view in self
            .documents
            .iter_mut()
            .filter_map(|doc| doc.video.as_mut())
            .filter(|view| view.playing)
        {
            let position = if let Some(gif) = &mut view.gif {
                let (position, ended) = gif.tick(view.playback.rate);
                gif.request(position);
                if ended {
                    view.playing = false;
                    view.refresh_buttons();
                }
                position
            } else {
                view.position()
            };
            if position != view.playback.position {
                view.playback.position = position;
                view.refresh_progress();
            }
        }
        self.update_video_timer();
    }

    fn video_action(&mut self, window: Handle, action: Action) {
        let Some(index) = self.video_index(window) else {
            return;
        };
        self.focus_video(window);
        let view = self.documents[index].video.as_mut().unwrap();
        if matches!(action, Action::Edit) {
            if view.fullscreen.is_some() {
                let _ = view.toggle_fullscreen(self.dpi);
            }
            if view.playing {
                let _ = view.toggle_play();
            }
            if let Err(error) = self.open_video_editor(index) {
                self.show_error(error);
            }
            self.layout();
            return;
        }
        if view.empty {
            return;
        }
        let result = match action {
            Action::Play if view.error.is_some() => {
                view.request_open();
                return;
            }
            Action::Play => view.toggle_play(),
            Action::Back => view.seek(view.position() - 10.0),
            Action::Forward => view.seek(view.position() + 10.0),
            Action::Mute => {
                if view.gif.is_none() {
                    view.playback.volume.toggle_mute();
                    view.refresh_volume();
                }
                Ok(())
            }
            Action::Fullscreen => {
                if let Err(error) = view.toggle_fullscreen(self.dpi) {
                    self.report(&error.to_string());
                }
                self.layout();
                return;
            }
            Action::Speed | Action::Edit => return,
        };
        self.video_result(result);
        self.update_video_timer();
        self.queue_session_save();
    }

    pub(super) fn keyboard_video(
        &mut self,
        target: Handle,
        key: i32,
        modifiers: KeyModifiers,
    ) -> bool {
        let Some(index) = self.video_index(target) else {
            return false;
        };
        let view = self.documents[index].video.as_mut().unwrap();
        if view.empty {
            return false;
        }
        let fullscreen = view.fullscreen.is_some();
        if modifiers.ctrl || modifiers.alt {
            return fullscreen && !modifiers.alt;
        }
        if target == view.volume_slider && matches!(key, 0x21..=0x25 | 0x27) {
            return false;
        }
        let button = view.buttons.iter().position(|&button| button == target);
        match key {
            9 if fullscreen => {
                let controls: Vec<_> = view
                    .keyboard_controls()
                    .filter(|&window| unsafe {
                        IsWindowVisible(window) != 0 && IsWindowEnabled(window) != 0
                    })
                    .collect();
                if let Some(current) = controls.iter().position(|&window| window == target) {
                    let step = if modifiers.shift {
                        controls.len() - 1
                    } else {
                        1
                    };
                    unsafe { SetFocus(controls[(current + step) % controls.len()]) };
                }
            }
            0x1b if fullscreen => self.video_action(target, Action::Fullscreen),
            0x46 | 0x7a => self.video_action(target, Action::Fullscreen), // F, F11
            0x20 if button.is_none() => self.video_action(target, Action::Play),
            0x4b => self.video_action(target, Action::Play), // K
            0x25 | 0x4a => self.video_action(target, Action::Back), // Left, J
            0x27 | 0x4c => self.video_action(target, Action::Forward), // Right, L
            0x4d => self.video_action(target, Action::Mute), // M
            0x26 | 0x28 => {
                if view.gif.is_none() {
                    let step = if key == 0x26 { 5 } else { -5 };
                    view.playback.volume.adjust(step);
                    view.refresh_volume();
                    self.queue_session_save();
                }
            }
            0x24 | 0x23 | 0x30..=0x39 => {
                let fraction = match key {
                    0x24 => 0.0,
                    0x23 => 1.0,
                    _ => f64::from(key - 0x30) / 10.0,
                };
                let result = view.seek(view.duration * fraction);
                self.video_result(result);
                self.queue_session_save();
            }
            13 if button.is_some() => {
                let button = button.unwrap();
                if matches!(ACTIONS[button], Action::Speed) {
                    // Dispatch the menu after releasing the app borrow.
                    unsafe {
                        PostMessageW(view.panel.0, WM_COMMAND, FIRST_BUTTON + button, target)
                    };
                } else {
                    self.video_action(target, ACTIONS[button]);
                }
            }
            _ => return false,
        }
        true
    }
}
