use super::*;

pub(super) const CHANGED: u32 = 0x8059;
pub(super) const RANGE: ui::SliderRange = ui::SliderRange {
    min: 0,
    max: 100,
    decimals: 0,
};
const SESSION_FLAG: i32 = 2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Volume {
    level: Option<u32>,
    muted: bool,
}

impl Volume {
    fn level(self, default: u32) -> u32 {
        self.level.unwrap_or(default)
    }

    pub(super) fn output(self) -> u32 {
        if self.muted {
            0
        } else {
            self.level(Settings::playback_volume())
        }
    }

    pub(super) fn set(&mut self, level: u32) {
        self.level = Some(level.min(100));
        self.muted = false;
    }

    pub(super) fn adjust(&mut self, step: i32) {
        self.set(
            self.level(Settings::playback_volume())
                .saturating_add_signed(step),
        );
    }

    pub(super) fn toggle_mute(&mut self) {
        if self.level(Settings::playback_volume()) == 0 {
            self.set(10);
        } else {
            self.muted = !self.muted;
        }
    }

    pub(super) fn store(self) -> Point {
        Point {
            x: self.level.map_or(-1, |level| level as i32),
            y: SESSION_FLAG | i32::from(self.muted),
        }
    }

    pub(super) fn restore(saved: Point) -> Option<Self> {
        if saved.y & !1 != SESSION_FLAG || !(-1..=100).contains(&saved.x) {
            return None;
        }
        Some(Self {
            level: u32::try_from(saved.x).ok(),
            muted: saved.y & 1 != 0,
        })
    }

    pub(super) fn restore_legacy_video(saved: Point) -> Self {
        let relative = saved.x.clamp(0, 100) as u32;
        Self {
            level: (relative < 100).then(|| (relative * Settings::playback_volume() + 50) / 100),
            muted: saved.y != 0,
        }
    }
}

pub(super) fn refresh_controls(volume: Volume, button: Handle, slider: Handle, tips: &Tooltips) {
    let level = volume.output();
    let action = i18n::text(if level == 0 {
        "media.unmute"
    } else {
        "media.mute"
    });
    let text = format!("{level}% · {action}");
    if caption(button) != text {
        title(button, &text);
        repaint(button);
    }
    tips.control(button, &text);
    let slider_text = format!("{} · {level}%", i18n::text("media.playback_volume"));
    if caption(slider) != slider_text {
        title(slider, &slider_text);
    }
    tips.control(slider, &slider_text);
    RANGE.set_position(slider, f64::from(level));
}

pub(super) fn paint_button(item: &DrawItem, palette: Paint, background: Handle) {
    fill(item.dc, item.rect, background);
    let tint = chrome::button_tint(item, palette, palette.control_rgb, false);
    fill_rounded(item.dc, item.rect, (palette.dpi / 24).max(2), tint);
    let color = if item.state & 4 != 0 {
        palette.muted
    } else {
        palette.foreground
    };
    let label = caption(item.window);
    let level = label.split_whitespace().next().unwrap_or_default();
    let icon = if level == "0%" {
        icons::Icon::Muted
    } else {
        icons::Icon::Volume
    };
    let side = (palette.dpi / 5)
        .min(item.rect.width())
        .min(item.rect.height());
    let with_text = item.rect.width() >= palette.dpi * 54 / 96;
    let left = item.rect.left
        + if with_text {
            (palette.dpi / 16).max(2)
        } else {
            (item.rect.width() - side) / 2
        };
    let area = Rect::from_size(
        left,
        item.rect.top + (item.rect.height() - side) / 2,
        side,
        side,
    );
    icons::paint(item.dc, area, icon, color);
    if with_text {
        draw_label(
            item.dc,
            Rect {
                left: area.right,
                ..item.rect
            },
            level,
            palette.font,
            color,
            true,
        );
    }
}

impl App {
    pub(super) fn refresh_media_volumes(&self) {
        for doc in &self.documents {
            if let Some(view) = &doc.audio {
                view.refresh_volume_controls();
            }
            if let Some(view) = &doc.video {
                view.refresh_volume();
            }
        }
    }
}

#[cfg(test)]
#[test]
fn playback_volume_inherits_until_the_tab_sets_its_own_level() {
    let mut first = Volume::default();
    let mut second = first;
    assert_eq!(first.level(30), 30);
    first.set(75);
    assert_eq!(first.level(30), 75);
    assert_eq!(first.level(50), 75);
    assert_eq!(second.level(50), 50);
    first.toggle_mute();
    assert_eq!(first.output(), 0);
    assert_eq!(Volume::restore(first.store()), Some(first));
    first.toggle_mute();
    assert_eq!(first.output(), 75);
    second.set(0);
    assert_eq!(second.level(50), 0);
    assert_eq!(first.output(), 75);
    assert_eq!(
        Volume::restore(Volume::default().store()),
        Some(Volume::default())
    );
    assert_eq!(Volume::restore(Point::default()), None);
}
