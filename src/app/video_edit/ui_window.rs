use super::*;

pub(super) const CLASS: &str = "MakerVideoEditor";
const CANVAS: &str = "MakerVideoEditCanvas";
pub(super) const TIMER: usize = 1;
const IMAGE: usize = 101;
const DRAW: usize = 102;
const TEXT: usize = 103;
const AUDIO: usize = 104;
const SECTION: usize = 105;
const SAVE: usize = 106;
const PLAY: usize = 107;
const EXPORT: usize = 108;
const CANCEL: usize = 109;
const APPLY: usize = 110;
const REMOVE: usize = 111;
const EDIT_ASSET: usize = 112;
const KEY_ADD: usize = 113;
const KEY_PREV: usize = 114;
const KEY_NEXT: usize = 115;
const KEY_REMOVE: usize = 116;
const RAISE: usize = 117;
const LOWER: usize = 118;
const FIRST_FIELD: usize = 200;
const TIMELINE: usize = 32;
const CLIPS: usize = 33;
const RULER_HEIGHT: i32 = 28;
const LANE_HEIGHT: i32 = 27;
const KEY_TIME_TOLERANCE: f64 = 0.0001;
const BUTTONS: &[(usize, &str)] = &[
    (IMAGE, "image"),
    (DRAW, "draw"),
    (TEXT, "text"),
    (AUDIO, "audio"),
    (SECTION, "section"),
    (SAVE, "save"),
    (PLAY, "play"),
    (EXPORT, "export"),
    (CANCEL, "cancel"),
    (APPLY, "apply"),
    (REMOVE, "remove"),
    (EDIT_ASSET, "edit_asset"),
    (KEY_ADD, "key_add"),
    (KEY_PREV, "key_prev"),
    (KEY_NEXT, "key_next"),
    (KEY_REMOVE, "key_remove"),
    (RAISE, "raise"),
    (LOWER, "lower"),
];

pub(super) struct Controls {
    pub(super) preview: Handle,
    pub(super) timeline: Handle,
    pub(super) status: Handle,
    summary: Handle,
    clips: Handle,
    effect: Handle,
    buttons: Vec<(usize, Handle)>,
    fields: [(Handle, Handle); 16],
}

impl Controls {
    pub(super) fn create(window: Handle) -> io::Result<Self> {
        let mut buttons = Vec::new();
        for &(id, name) in BUTTONS {
            buttons.push((
                id,
                child(window, id, "BUTTON", tr(name), BS_OWNERDRAW | WS_TABSTOP)?,
            ));
        }
        let mut fields = [(0, 0); 16];
        for (index, field) in fields.iter_mut().enumerate() {
            field.0 = child(window, 0, "STATIC", "", SS_CENTERIMAGE | SS_NOPREFIX)?;
            field.1 = ui::input(
                window,
                FIRST_FIELD + index,
                "",
                WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL,
            )?;
        }
        Ok(Self {
            preview: child(window, 31, CANVAS, tr("preview"), WS_TABSTOP)?,
            timeline: child(window, TIMELINE, CANVAS, tr("timeline"), WS_TABSTOP)?,
            status: child(window, 0, "STATIC", "", SS_CENTERIMAGE | SS_NOPREFIX)?,
            summary: child(window, 0, "STATIC", "", SS_CENTERIMAGE | SS_NOPREFIX)?,
            clips: child(window, CLIPS, "COMBOBOX", "", 3 | WS_TABSTOP | WS_VSCROLL)?,
            effect: child(window, 0, "COMBOBOX", "", 3 | WS_TABSTOP | WS_VSCROLL)?,
            buttons,
            fields,
        })
    }

    fn button(&self, id: usize) -> Handle {
        self.buttons.iter().find(|&&(key, _)| key == id).unwrap().1
    }
}

pub(super) fn register() -> io::Result<()> {
    register_class(CLASS, procedure)?;
    register_class(CANVAS, canvas_proc)
}

struct Timeline {
    left: i32,
    right: i32,
    length: f64,
}

impl Timeline {
    fn new(area: Rect, length: f64) -> Self {
        let left = area.left + 96.min(area.width().max(1) - 1);
        Self {
            left,
            right: (area.right - 10).max(left + 1),
            length,
        }
    }

    fn x(&self, time: f64) -> i32 {
        self.left + (time / self.length * f64::from(self.right - self.left)).round() as i32
    }

    fn time(&self, x: i32) -> f64 {
        let position = x.clamp(self.left, self.right) - self.left;
        f64::from(position) / f64::from(self.right - self.left) * self.length
    }

    fn clip(&self, clip: &Clip) -> Rect {
        let left = self.x(clip.start);
        let top = RULER_HEIGHT + lane(clip) * LANE_HEIGHT + 2;
        Rect::from_size(left, top, (self.x(clip.end) - left).max(3), LANE_HEIGHT - 4)
    }
}

fn last_visible_key(clip: &Clip) -> usize {
    clip.keys
        .partition_point(|key| key.time <= clip.end - clip.start)
        .saturating_sub(1)
}

fn key_preview_time(clip: &Clip, index: usize) -> f64 {
    (clip.start + clip.keys[index].time).min(clip.end.next_down())
}

fn inside(rect: Rect, point: Point) -> bool {
    (rect.left..rect.right).contains(&point.x) && (rect.top..rect.bottom).contains(&point.y)
}

fn same_pose(a: Pose, b: Pose) -> bool {
    [a.x, a.y, a.width, a.angle] == [b.x, b.y, b.width, b.angle]
}

fn inspector_number(value: f64) -> String {
    format!("{value:.3}")
}

fn inspector_text(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace("\r\n", "\n")
        .replace('\n', "\\n")
}

fn read_inspector_text(value: &str) -> String {
    let mut chars = value.chars();
    let mut result = String::with_capacity(value.len());
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.as_str().chars().next() {
                Some('n') => {
                    chars.next();
                    result.push('\n');
                    continue;
                }
                Some('\\') => {
                    chars.next();
                }
                _ => {}
            }
        }
        result.push(c);
    }
    result
}

impl Editor {
    pub(super) fn layout(&self) {
        let area = bounds(self.window);
        let dpi = unsafe { GetDpiForWindow(self.window) }.max(96) as i32;
        let px = |value: i32| value * dpi / 96;
        let margin = px(10);
        let top = px(48);
        let footer = (area.height() - px(30)).max(top);
        let timeline_top = (footer - px(156)).max(top);
        let side = (area.width() * 2 / 5).min(px(380));
        let preview_width = (area.width() - side - margin * 3).max(0);
        let inspector_x = margin * 2 + preview_width;
        place(
            self.controls.preview,
            margin,
            top,
            preview_width,
            timeline_top - top - margin,
        );
        place(
            self.controls.timeline,
            margin,
            timeline_top,
            area.width() - margin * 2,
            footer - timeline_top,
        );
        place(
            self.controls.status,
            margin,
            footer,
            area.width() - margin * 2,
            px(27),
        );
        place(
            self.controls.summary,
            inspector_x,
            top + px(26),
            side,
            px(25),
        );
        place(self.controls.clips, inspector_x, top, side, px(205));
        for handle in [
            self.controls.preview,
            self.controls.timeline,
            self.controls.status,
            self.controls.summary,
            self.controls.clips,
        ] {
            show(handle, true);
        }
        let mut x = margin;
        for &id in &[
            IMAGE, DRAW, TEXT, AUDIO, SECTION, SAVE, PLAY, EXPORT, CANCEL,
        ] {
            let width = ((area.width() - margin * 2) / 9 - px(4)).max(1);
            place(self.controls.button(id), x, margin, width, px(29));
            show(self.controls.button(id), true);
            x += width + px(4);
        }
        let row = px(29).min(((timeline_top - top - px(143)) / 8).max(px(19)));
        let field_width = (side - px(8)) / 2;
        for (index, &(label, edit)) in self.controls.fields.iter().enumerate() {
            let left = inspector_x + index as i32 % 2 * (field_width + px(8));
            let y = top + px(52) + index as i32 / 2 * row;
            let label_width = px(72).min(field_width / 2);
            place(label, left, y, label_width, row - px(3));
            place(
                edit,
                left + label_width,
                y,
                field_width - label_width,
                row - px(3),
            );
            if index == 3 {
                place(
                    self.controls.effect,
                    left + label_width,
                    y,
                    field_width - label_width,
                    px(180),
                );
            }
        }
        for (index, &id) in [
            KEY_PREV, KEY_NEXT, KEY_ADD, KEY_REMOVE, APPLY, REMOVE, EDIT_ASSET, RAISE, LOWER,
        ]
        .iter()
        .enumerate()
        {
            let width = (side - px(8)) / 3;
            place(
                self.controls.button(id),
                inspector_x + index as i32 % 3 * (width + px(4)),
                (timeline_top - px(87)).max(top) + index as i32 / 3 * px(28),
                width,
                px(25),
            );
        }
        if let Some(palette) = PAINT.get() {
            for handle in [
                self.controls.status,
                self.controls.summary,
                self.controls.clips,
                self.controls.effect,
            ]
            .into_iter()
            .chain(self.controls.buttons.iter().map(|&(_, handle)| handle))
            .chain(self.controls.fields.into_iter().flat_map(|(a, b)| [a, b]))
            {
                set_font(handle, palette.font);
            }
        }
    }

    pub(super) fn inspector(&self) {
        let mut fields: Vec<(&str, String)> = Vec::new();
        let number = inspector_number;
        let clip = self
            .selected
            .and_then(|index| self.project.clips.get(index));
        let effect = clip.and_then(|clip| match clip.kind {
            Kind::Section { effect, .. } => Some(effect),
            _ => None,
        });
        send(self.controls.clips, 0x014b, 0, 0); // CB_RESETCONTENT
        combo_item(self.controls.clips, tr("project"));
        for clip in &self.project.clips {
            combo_item(self.controls.clips, &clip.name);
        }
        send(
            self.controls.clips,
            0x014e,
            self.selected.map_or(0, |i| i + 1),
            0,
        ); // CB_SETCURSEL
        if let Some(current) = effect {
            send(self.controls.effect, 0x014b, 0, 0);
            for effect in Effect::ALL {
                combo_item(self.controls.effect, effect.label());
            }
            send(
                self.controls.effect,
                0x014e,
                Effect::ALL
                    .iter()
                    .position(|&effect| effect == current)
                    .unwrap_or(0),
                0,
            );
        }
        show(self.controls.effect, effect.is_some());
        if let Some(clip) = clip {
            fields.extend([("start", number(clip.start)), ("end", number(clip.end))]);
            if clip.visual() {
                let key = clip.keys[self.key.min(last_visible_key(clip))];
                fields.extend([
                    ("key_time", number(key.time)),
                    ("rotation", number(key.pose.angle)),
                    ("x", number(key.pose.x * 100.0)),
                    ("y", number(key.pose.y * 100.0)),
                    ("width", number(key.pose.width * 100.0)),
                    ("out_x", number(key.outgoing[0] * 100.0)),
                    ("out_y", number(key.outgoing[1] * 100.0)),
                    ("in_x", number(key.incoming[0] * 100.0)),
                    ("in_y", number(key.incoming[1] * 100.0)),
                ]);
            }
            match &clip.kind {
                Kind::Text {
                    value,
                    family,
                    size,
                    weight,
                    color: [r, g, b],
                } => fields.extend([
                    ("text_value", inspector_text(value)),
                    ("font", family.clone()),
                    ("font_size", size.to_string()),
                    ("font_weight", weight.to_string()),
                    ("color", format!("#{r:02X}{g:02X}{b:02X}")),
                ]),
                Kind::Audio {
                    offset,
                    volume,
                    fade,
                    ..
                } => fields.extend([
                    ("offset", number(*offset)),
                    ("volume", number(*volume * 100.0)),
                    ("fade", number(*fade)),
                ]),
                Kind::Section { rate, .. } => {
                    fields.extend([("rate", number(*rate)), ("effect", String::new())])
                }
                _ => {}
            }
        } else {
            fields.push((
                "length",
                number(if self.facts.length > 0.0 {
                    self.length()
                } else {
                    self.project.length
                }),
            ));
        }
        let summary = clip.map_or_else(
            || tr("project").to_owned(),
            |clip| {
                if clip.visual() {
                    format!(
                        "{}  ·  {} {}/{}",
                        clip.name,
                        tr("key"),
                        self.key + 1,
                        last_visible_key(clip) + 1
                    )
                } else {
                    clip.name.clone()
                }
            },
        );
        title(self.controls.summary, &summary);
        for (index, &(label, entry)) in self.controls.fields.iter().enumerate() {
            if let Some((name, value)) = fields.get(index) {
                title(label, tr(name));
                title(entry, value);
            }
            show(label, index < fields.len());
            show(
                entry,
                index < fields.len() && !(index == 3 && effect.is_some()),
            );
        }
        self.enable_fields(self.job.is_none());
        let visual = clip.is_some_and(Clip::visual);
        for id in [KEY_PREV, KEY_NEXT, KEY_ADD, KEY_REMOVE] {
            show(self.controls.button(id), visual);
        }
        for id in [REMOVE, RAISE, LOWER] {
            show(self.controls.button(id), clip.is_some());
        }
        show(
            self.controls.button(EDIT_ASSET),
            clip.is_some_and(|clip| {
                matches!(
                    clip.kind,
                    Kind::Image { .. } | Kind::Audio { .. } | Kind::Text { .. }
                )
            }),
        );
        show(self.controls.button(APPLY), true);
    }

    fn apply_fields(&mut self) -> io::Result<()> {
        let value = |index: usize| caption(self.controls.fields[index].1);
        let invalid = || io::Error::other(tr("invalid_fields"));
        let number = |index: usize, current: f64, min: f64, max: f64| -> io::Result<f64> {
            let field = value(index);
            let field = field.trim();
            if field == inspector_number(current) {
                return Ok(current);
            }
            field
                .replace(',', ".")
                .parse::<f64>()
                .ok()
                .filter(|v| (min..=max).contains(v))
                .ok_or_else(invalid)
        };
        let mut next = self.project.clone();
        let mut selected_key = self.key;
        let mut preview_time = self.time;
        if let Some(index) = self.selected {
            let clip = &mut next.clips[index];
            clip.start = number(0, clip.start, 0.0, 86_400.0)?;
            clip.end = number(1, clip.end, 0.0, 86_400.0)?;
            if clip.start >= clip.end {
                return Err(invalid());
            }
            if clip.visual() {
                let key = clip.keys[self.key];
                let pose = Pose {
                    x: number(4, key.pose.x * 100.0, -400.0, 500.0)? / 100.0,
                    y: number(5, key.pose.y * 100.0, -400.0, 500.0)? / 100.0,
                    width: number(6, key.pose.width * 100.0, 0.1, 400.0)? / 100.0,
                    angle: number(3, key.pose.angle, -36000.0, 36000.0)?,
                };
                let new_time = if self.key == 0 {
                    key.time
                } else {
                    number(2, key.time, KEY_TIME_TOLERANCE, clip.end - clip.start)?
                };
                if new_time != key.time
                    && clip.keys.iter().enumerate().any(|(i, k)| {
                        i != self.key && (k.time - new_time).abs() <= KEY_TIME_TOLERANCE
                    })
                {
                    return Err(invalid());
                }
                clip.keys[self.key] = Key {
                    time: new_time,
                    pose,
                    outgoing: [
                        number(7, key.outgoing[0] * 100.0, -400.0, 400.0)? / 100.0,
                        number(8, key.outgoing[1] * 100.0, -400.0, 400.0)? / 100.0,
                    ],
                    incoming: [
                        number(9, key.incoming[0] * 100.0, -400.0, 400.0)? / 100.0,
                        number(10, key.incoming[1] * 100.0, -400.0, 400.0)? / 100.0,
                    ],
                };
                clip.keys.sort_by(|a, b| a.time.total_cmp(&b.time));
                selected_key = clip
                    .keys
                    .iter()
                    .position(|key| key.time == new_time)
                    .unwrap();
                let last_key = last_visible_key(clip);
                if selected_key > last_key {
                    selected_key = last_key;
                    preview_time = key_preview_time(clip, selected_key);
                }
            }
            match &mut clip.kind {
                Kind::Text {
                    value: content,
                    family,
                    size,
                    weight,
                    color,
                } => {
                    let entry = value(11);
                    if entry != inspector_text(content) {
                        *content = read_inspector_text(&entry);
                    }
                    *family = value(12);
                    *size = number(13, f64::from(*size), 1.0, 720.0)? as u32;
                    *weight = number(14, f64::from(*weight), 100.0, 900.0)? as u32;
                    let hex = value(15);
                    let hex = hex.trim().trim_start_matches('#');
                    let rgb = u32::from_str_radix(hex, 16)
                        .ok()
                        .filter(|_| hex.len() == 6)
                        .ok_or_else(invalid)?;
                    *color = [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8];
                    clip.name = content.lines().next().unwrap_or_default().to_owned();
                }
                Kind::Audio {
                    offset,
                    volume,
                    fade,
                    ..
                } => {
                    *offset = number(2, *offset, 0.0, 86_399.0)?;
                    *volume = number(3, *volume * 100.0, 0.0, 400.0)? / 100.0;
                    *fade = number(4, *fade, 0.0, clip.end - clip.start)?;
                }
                Kind::Section { rate, effect } => {
                    *rate = number(2, *rate, 0.25, 4.0)?;
                    *effect = *Effect::ALL
                        .get(send(self.controls.effect, 0x0147, 0, 0) as usize)
                        .ok_or_else(invalid)?;
                }
                _ => {}
            }
        } else if self.facts.length == 0.0 {
            next.length = number(0, next.length, 0.1, 86_400.0)?;
        }
        self.store.save(&next)?;
        self.project = next;
        self.key = selected_key;
        self.time = preview_time.clamp(0.0, self.length());
        self.reload_assets();
        self.request_frame();
        self.inspector();
        self.status(tr("saved"));
        Ok(())
    }

    pub(super) fn set_busy(&self, busy: bool) {
        for &(id, window) in &self.controls.buttons {
            enable_control(window, if id == CANCEL { busy } else { !busy });
        }
        self.enable_fields(!busy);
    }

    fn enable_fields(&self, enabled: bool) {
        let visual = self
            .selected
            .is_some_and(|index| self.project.clips[index].visual());
        for (index, &(_, field)) in self.controls.fields.iter().enumerate() {
            enable_control(
                field,
                enabled
                    && !(index == 0 && self.selected.is_none() && self.facts.length > 0.0)
                    && !(index == 2 && visual && self.key == 0),
            );
        }
        enable_control(self.controls.clips, enabled);
        enable_control(self.controls.effect, enabled);
    }

    fn select_clip(&mut self, selected: Option<usize>) {
        if self.selected != selected {
            self.selected = selected;
            self.key = 0;
            self.inspector();
        }
    }

    fn edit_key(&mut self, action: usize) -> io::Result<()> {
        let Some(index) = self.selected else {
            return Ok(());
        };
        let clip = &self.project.clips[index];
        if !clip.visual() {
            return Ok(());
        }
        let mut key = self.key;
        if action == KEY_PREV {
            key = key.saturating_sub(1);
        } else if action == KEY_NEXT {
            key = (key + 1).min(last_visible_key(clip));
        } else if action == KEY_ADD || (action == KEY_REMOVE && key > 0) {
            let mut next = self.project.clone();
            let draft = &mut next.clips[index];
            let changed = if action == KEY_REMOVE {
                draft.keys.remove(key);
                key -= 1;
                true
            } else {
                let time = (self.time - clip.start).clamp(0.0, clip.end - clip.start);
                // Check both neighbors so inserting just after a key also selects it.
                let near = clip
                    .keys
                    .partition_point(|key| key.time < time - KEY_TIME_TOLERANCE);
                if near <= last_visible_key(clip)
                    && (clip.keys[near].time - time).abs() <= KEY_TIME_TOLERANCE
                {
                    key = near;
                    false
                } else {
                    key = clip.keys.partition_point(|key| key.time < time);
                    draft
                        .keys
                        .insert(key, Key::new(time, clip.pose(clip.start + time)));
                    true
                }
            };
            if changed {
                self.store.save(&next)?;
                self.project = next;
                self.status(tr("saved"));
            }
        }
        self.key = key;
        self.inspector();
        self.seek(key_preview_time(&self.project.clips[index], key));
        Ok(())
    }

    fn jump_or_drag(&mut self, window: Handle, point: Point) {
        if self.job.is_some() {
            return;
        }
        if window == self.controls.timeline {
            let timeline = Timeline::new(bounds(window), self.length());
            let time = timeline.time(point.x);
            let clicked = self
                .project
                .clips
                .iter()
                .enumerate()
                .rev()
                .find(|(_, clip)| inside(timeline.clip(clip), point));
            if let Some((index, clip)) = clicked {
                self.gesture = Some(Gesture::Clip {
                    index,
                    from: time,
                    start: clip.start,
                    end: clip.end,
                    span: self.length(),
                });
                self.select_clip(Some(index));
            } else {
                self.gesture = Some(Gesture::Scrub);
                if point.y >= RULER_HEIGHT {
                    self.select_clip(None);
                }
            }
            self.seek(time);
        } else {
            let rect = self.preview_area(bounds(window));
            if !inside(rect, point) {
                return;
            }
            let time = self.preview_time();
            let hit = self
                .project
                .clips
                .iter()
                .zip(&self.assets)
                .enumerate()
                .rev()
                .find_map(|(index, (clip, asset))| {
                    let asset = asset.as_ref()?;
                    if time < clip.start || time >= clip.end {
                        return None;
                    }
                    let pose = clip.pose(time);
                    let cx = f64::from(rect.left) + pose.x * f64::from(rect.width());
                    let cy = f64::from(rect.top) + pose.y * f64::from(rect.height());
                    let (dx, dy) = (f64::from(point.x) - cx, f64::from(point.y) - cy);
                    let (s, c) = pose.angle.to_radians().sin_cos();
                    let width = pose.width * f64::from(rect.width());
                    let height = width * f64::from(asset.height()) / f64::from(asset.width());
                    (dx.mul_add(c, dy * s).abs() <= width / 2.0
                        && dy.mul_add(c, -dx * s).abs() <= height / 2.0)
                        .then_some(index)
                });
            let Some(index) = hit else {
                return;
            };
            self.select_clip(Some(index));
            let clip = &self.project.clips[index];
            let key = self.key.min(clip.keys.len() - 1);
            let mode = unsafe {
                if GetKeyState(0x12) < 0 {
                    2
                } else if GetKeyState(0x10) < 0 {
                    1
                } else {
                    0
                }
            };
            self.gesture = Some(Gesture::Pose {
                index,
                key,
                from: point,
                before: clip.keys[key].pose,
                mode,
            });
            repaint(self.controls.preview);
            repaint(self.controls.timeline);
        }
        if self.gesture.is_some() {
            unsafe { SetCapture(window) };
        }
    }

    fn drag(&mut self, window: Handle, point: Point) {
        match self.gesture {
            Some(Gesture::Scrub) => {
                let time = Timeline::new(bounds(window), self.length()).time(point.x);
                if self.time != time {
                    self.seek(time);
                }
            }
            Some(Gesture::Clip {
                index,
                from,
                start,
                end,
                span,
            }) => {
                let at = Timeline::new(bounds(window), span).time(point.x);
                let delta = (at - from).clamp(-start, 86_400.0 - end);
                let clip = &mut self.project.clips[index];
                if clip.start == start + delta {
                    return;
                }
                clip.start = start + delta;
                clip.end = end + delta;
                self.repaint_preview();
            }
            Some(Gesture::Pose {
                index,
                key,
                from,
                before,
                mode,
            }) => {
                let rect = self.preview_area(bounds(window));
                let dx = f64::from(point.x - from.x) / f64::from(rect.width().max(1));
                let dy = f64::from(point.y - from.y) / f64::from(rect.height().max(1));
                let mut pose = before;
                if dx != 0.0 || dy != 0.0 {
                    match mode {
                        1 => pose.width = (before.width + dx * 2.0).clamp(0.001, 4.0),
                        2 => pose.angle = (before.angle + dx * 360.0).clamp(-36000.0, 36000.0),
                        _ => {
                            pose.x = (before.x + dx).clamp(-4.0, 5.0);
                            pose.y = (before.y + dy).clamp(-4.0, 5.0);
                        }
                    }
                }
                let clip = &mut self.project.clips[index];
                if !same_pose(pose, clip.keys[key].pose) {
                    clip.keys[key].pose = pose;
                    let time = key_preview_time(clip, key);
                    self.seek(time);
                }
            }
            None => {}
        }
    }

    fn finish_drag(&mut self) {
        let Some(gesture) = self.gesture.take() else {
            return;
        };
        let changed = match gesture {
            Gesture::Clip { index, start, .. } => self.project.clips[index].start != start,
            Gesture::Pose {
                index, key, before, ..
            } => !same_pose(self.project.clips[index].keys[key].pose, before),
            Gesture::Scrub => false,
        };
        if !changed {
            return;
        }
        if let Err(error) = self.save() {
            match gesture {
                Gesture::Clip {
                    index, start, end, ..
                } => {
                    self.project.clips[index].start = start;
                    self.project.clips[index].end = end;
                }
                Gesture::Pose {
                    index, key, before, ..
                } => {
                    self.project.clips[index].keys[key].pose = before;
                }
                Gesture::Scrub => {}
            }
            self.status(&error.to_string());
        } else {
            self.inspector();
        }
        self.seek(self.time);
    }

    fn preview_area(&self, area: Rect) -> Rect {
        let size = self.facts.size(640);
        let factor = (f64::from(area.width()) / f64::from(size.0))
            .min(f64::from(area.height()) / f64::from(size.1));
        let (w, h) = (
            (f64::from(size.0) * factor) as i32,
            (f64::from(size.1) * factor) as i32,
        );
        Rect::from_size((area.width() - w) / 2, (area.height() - h) / 2, w, h)
    }

    fn paint_preview(&self, dc: Handle, area: Rect, palette: Paint) {
        fill(dc, area, palette.background);
        let rect = self.preview_area(area);
        if let Some(frame) = &self.composed {
            frame.draw_smooth(dc, rect);
        }
        if let Some(clip) = self
            .selected
            .map(|index| &self.project.clips[index])
            .filter(|clip| clip.visual())
        {
            let point = |pose: Pose| Point {
                x: rect.left + (pose.x * f64::from(rect.width())) as i32,
                y: rect.top + (pose.y * f64::from(rect.height())) as i32,
            };
            with_clip(dc, rect, || {
                let duration = clip.end - clip.start;
                for keys in clip
                    .keys
                    .windows(2)
                    .take_while(|keys| keys[0].time < duration)
                {
                    let samples = (1..=18).map(|step| {
                        let end = keys[1].time.min(duration);
                        let time = keys[0].time + (end - keys[0].time) * f64::from(step) / 18.0;
                        point(clip.pose(clip.start + time))
                    });
                    let points = std::iter::once(point(keys[0].pose)).chain(samples);
                    stroke_polyline(dc, points, palette.accent);
                }
                for (index, key) in clip.keys[..=last_visible_key(clip)].iter().enumerate() {
                    let pos = point(key.pose);
                    fill_color(
                        dc,
                        Rect::from_size(pos.x - 4, pos.y - 4, 8, 8),
                        if index == self.key {
                            palette.accent
                        } else {
                            palette.foreground
                        },
                    );
                }
            });
        }
    }

    fn paint_timeline(&self, dc: Handle, area: Rect, palette: Paint) {
        fill(dc, area, palette.panel);
        let length = match self.gesture {
            Some(Gesture::Clip { span, .. }) => span,
            _ => self.length(),
        };
        let timeline = Timeline::new(area, length);
        for tick in 0..=8 {
            let time = length * f64::from(tick) / 8.0;
            let position = timeline.x(time);
            let label = (position + 3).min((area.right - 60).max(timeline.left));
            draw_label(
                dc,
                Rect::from_size(label, 0, 60, 24),
                &format!("{time:.1}"),
                palette.font,
                palette.muted,
                false,
            );
            stroke_line(
                dc,
                Point { x: position, y: 24 },
                Point {
                    x: position,
                    y: area.bottom,
                },
                palette.border_rgb,
            );
        }
        for (row, name) in ["lane.image", "lane.text", "lane.sound", "lane.effect"]
            .into_iter()
            .enumerate()
        {
            let y = RULER_HEIGHT + row as i32 * LANE_HEIGHT;
            draw_label(
                dc,
                Rect::from_size(8, y, 85, LANE_HEIGHT - 1),
                tr(name),
                palette.font,
                palette.foreground,
                false,
            );
            stroke_line(
                dc,
                Point { x: 0, y },
                Point { x: area.right, y },
                palette.border_rgb,
            );
        }
        let colors = [
            palette.accent,
            palette.icons[3],
            palette.icons[4],
            palette.icons[5],
        ];
        for (index, clip) in self.project.clips.iter().enumerate() {
            let row = lane(clip);
            let rect = timeline.clip(clip);
            fill_rounded(
                dc,
                rect,
                4,
                motion::mix(
                    palette.panel_rgb,
                    colors[row as usize],
                    if self.selected == Some(index) {
                        0.85
                    } else {
                        0.38
                    },
                ),
            );
            with_clip(dc, rect, || {
                draw_label(
                    dc,
                    Rect {
                        left: rect.left + 5,
                        ..rect
                    },
                    &clip.name,
                    palette.font,
                    palette.foreground,
                    false,
                );
                if clip.visual() {
                    for key in &clip.keys[..=last_visible_key(clip)] {
                        let x = timeline.x(clip.start + key.time);
                        fill_color(
                            dc,
                            Rect::from_size(x - 2, rect.bottom - 4, 5, 4),
                            palette.foreground,
                        );
                    }
                }
            });
        }
        let left = timeline.x(self.time);
        stroke_line(
            dc,
            Point { x: left, y: 21 },
            Point {
                x: left,
                y: area.bottom,
            },
            palette.foreground,
        );
        fill_color(dc, Rect::from_size(left - 3, 21, 7, 6), palette.foreground);
    }
}

fn lane(clip: &Clip) -> i32 {
    match clip.kind {
        Kind::Image { .. } => 0,
        Kind::Text { .. } => 1,
        Kind::Audio { .. } => 2,
        Kind::Section { .. } => 3,
    }
}

fn combo_item(window: Handle, text: &str) {
    let text = text.encode_utf16().chain([0]).collect::<Vec<_>>();
    send(window, 0x0143, 0, text.as_ptr() as isize); // CB_ADDSTRING
}

pub(in crate::app) fn keyboard(window: Handle, key: i32, modifiers: KeyModifiers) -> Option<bool> {
    let handled = with_editor(|editor| {
        if !is_child(editor.window, window) {
            return None;
        }
        let canvas = [editor.controls.preview, editor.controls.timeline].contains(&window);
        let command = match key {
            0x53 if modifiers.ctrl => Some(SAVE),
            0x20 if canvas => Some(PLAY),
            0x2e if canvas => Some(REMOVE),
            13 if editor
                .controls
                .fields
                .iter()
                .any(|&(_, edit)| edit == window) =>
            {
                Some(APPLY)
            }
            9 => {
                let controls: Vec<_> = editor
                    .controls
                    .buttons
                    .iter()
                    .map(|&(_, handle)| handle)
                    .chain([
                        editor.controls.preview,
                        editor.controls.timeline,
                        editor.controls.clips,
                        editor.controls.effect,
                    ])
                    .chain(editor.controls.fields.iter().map(|&(_, edit)| edit))
                    .filter(|&handle| unsafe {
                        IsWindowVisible(handle) != 0 && IsWindowEnabled(handle) != 0
                    })
                    .collect();
                if !controls.is_empty() {
                    let index = controls
                        .iter()
                        .position(|&handle| handle == window)
                        .unwrap_or(0);
                    let step = if modifiers.shift {
                        controls.len() - 1
                    } else {
                        1
                    };
                    unsafe { SetFocus(controls[(index + step) % controls.len()]) };
                }
                Some(0)
            }
            _ => None,
        };
        Some(command)
    })
    .flatten()?;
    if let Some(command) = handled {
        if command != 0
            && let Err(error) = action(command)
        {
            with_editor(|editor| editor.status(&error.to_string()));
        }
        Some(true)
    } else {
        Some(false)
    }
}

fn action(id: usize) -> io::Result<()> {
    if id != CANCEL
        && with_editor(|editor| editor.job.is_some() || editor.gesture.is_some()).unwrap_or(false)
    {
        return Ok(());
    }
    if matches!(id, IMAGE | AUDIO) {
        let document = with_editor(|editor| editor.document)
            .ok_or_else(|| io::Error::other(tr("source_error")))?;
        return with_app(|app| {
            app.open_media_picker(media_picker::Target::Video {
                editor: document,
                audio: id == AUDIO,
            })
        })
        .unwrap_or(Ok(()));
    }
    if id == DRAW {
        return draw_new();
    }
    if id == EDIT_ASSET {
        return edit_asset();
    }
    if matches!(id, PLAY | EXPORT) {
        return start_render(id == PLAY);
    }
    with_editor(|editor| -> io::Result<()> {
        if id == CANCEL {
            if let Some(job) = &editor.job {
                job.cancelled.store(true, Ordering::Relaxed);
            }
            return Ok(());
        }
        if editor.job.is_some() {
            return Ok(());
        }
        match id {
            SAVE => editor.apply_fields()?,
            APPLY => editor.apply_fields()?,
            TEXT => {
                let fonts = image_view::text_insert::families();
                if let Some(input) = ui::image_text_dialog(editor.window, &fonts)? {
                    let name = input.value.lines().next().unwrap_or_default().to_owned();
                    editor.add(Clip::new(
                        editor.time,
                        name,
                        Kind::Text {
                            value: input.value,
                            family: input.family,
                            size: input.size,
                            weight: input.weight,
                            color: [255; 3],
                        },
                    ))?;
                }
            }
            SECTION => editor.add(Clip::new(
                editor.time,
                tr("section").to_owned(),
                Kind::Section {
                    rate: 1.0,
                    effect: Effect::None,
                },
            ))?,
            KEY_PREV | KEY_NEXT | KEY_ADD | KEY_REMOVE => editor.edit_key(id)?,
            REMOVE | RAISE | LOWER => {
                if let Some(index) = editor.selected {
                    let mut next = editor.project.clone();
                    let selected = if id == REMOVE {
                        next.clips.remove(index);
                        None
                    } else {
                        let target = if id == RAISE {
                            (index + 1).min(next.clips.len() - 1)
                        } else {
                            index.saturating_sub(1)
                        };
                        if target == index {
                            return Ok(());
                        }
                        next.clips.swap(index, target);
                        Some(target)
                    };
                    editor.store.save(&next)?;
                    editor.project = next;
                    editor.selected = selected;
                    if selected.is_none() {
                        editor.key = 0;
                    }
                    editor.time = editor.time.min(editor.length());
                    editor.reload_assets();
                    editor.request_frame();
                    editor.inspector();
                    editor.status(tr("saved"));
                }
            }
            _ => {}
        }
        Ok(())
    })
    .unwrap_or(Ok(()))
}

pub(in crate::app) fn draw_new() -> io::Result<()> {
    let path = with_editor(|editor| -> io::Result<PathBuf> {
        let bytes = image_view::blank_file(Path::new("drawing.png"))?;
        let asset = editor
            .store
            .add_asset("png", |file| std::io::Write::write_all(file, &bytes))?;
        let path = editor.store.asset(&asset);
        if let Err(error) = editor.add(Clip::new(
            editor.time,
            tr("drawing").to_owned(),
            Kind::Image { asset },
        )) {
            let _ = fs::remove_file(&path);
            return Err(error);
        }
        Ok(path)
    })
    .ok_or_else(|| io::Error::other(tr("source_error")))??;
    open_asset(&path)
}

fn open_asset(path: &Path) -> io::Result<()> {
    with_app(|app| {
        app.open_path(path)?;
        if let Some(view) = app
            .active
            .and_then(|index| app.documents[index].image.as_mut())
        {
            view.open_tools();
            app.layout();
        }
        Ok::<_, io::Error>(())
    })
    .ok_or_else(|| io::Error::other(tr("source_error")))??;
    with_editor(|editor| show(editor.window, false));
    Ok(())
}

fn edit_asset() -> io::Result<()> {
    let path = with_editor(|editor| -> io::Result<Option<PathBuf>> {
        let Some(index) = editor.selected else {
            return Ok(None);
        };
        let clip = &editor.project.clips[index];
        match &clip.kind {
            Kind::Image { asset } | Kind::Audio { asset, .. } => {
                Ok(Some(editor.store.asset(asset)))
            }
            Kind::Text { value, .. } => {
                if let Some(text) = ui::edit_image_text_dialog(editor.window, value.clone(), true)?
                {
                    let mut next = editor.project.clone();
                    let clip = &mut next.clips[index];
                    if let Kind::Text { value, .. } = &mut clip.kind {
                        *value = text;
                        clip.name = value.lines().next().unwrap_or_default().to_owned();
                    }
                    editor.store.save(&next)?;
                    editor.project = next;
                    editor.reload_assets();
                    editor.inspector();
                    editor.status(tr("saved"));
                }
                Ok(None)
            }
            _ => Ok(None),
        }
    })
    .transpose()?
    .flatten();
    if let Some(path) = path {
        open_asset(&path)?;
    }
    Ok(())
}

fn start_render(preview: bool) -> io::Result<()> {
    let Some((window, source, store)) = with_editor(|editor| {
        editor.check_render_ready()?;
        Ok::<_, io::Error>((editor.window, editor.source.clone(), editor.store.clone()))
    })
    .transpose()?
    else {
        return Ok(());
    };
    let path = if preview {
        store.0.join("preview.mp4")
    } else {
        let name = format!(
            "{}-edit.mp4",
            source.file_stem().unwrap_or_default().to_string_lossy()
        );
        let Some(path) =
            save_file_dialog(window, OsStr::new(&name), tr("export_filter"), 1, "mp4")?
        else {
            return Ok(());
        };
        let existing = path.canonicalize().unwrap_or_else(|_| path.clone());
        if same_path(
            &existing,
            &source.canonicalize().unwrap_or_else(|_| source.clone()),
        ) || with_app(|app| app.find_open_path(&path).is_some()).unwrap_or(false)
        {
            return Err(io::Error::other(tr("export_source")));
        }
        path
    };
    let Some(applied) = with_editor(|editor| {
        if editor.window != window || editor.source != source {
            return Err(io::Error::other(tr("source_error")));
        }
        editor.check_render_ready()?;
        editor.apply_fields()
    }) else {
        return Ok(());
    };
    applied?;
    if preview {
        with_app(|app| {
            if let Some(index) = app.find_open_path(&path) {
                app.remove_document(index, false);
            }
        });
    }
    with_editor(|editor| editor.render(path, preview)).unwrap_or(Ok(()))
}

fn procedure_impl(window: Handle, message: u32, wp: usize, lp: isize) -> Option<isize> {
    match message {
        WM_SIZE => {
            with_editor(|editor| editor.layout());
        }
        0x0024 if lp != 0 => {
            // WM_GETMINMAXINFO
            let limits = unsafe { &mut *(lp as *mut [Point; 5]) };
            let dpi = unsafe { GetDpiForWindow(window) }.max(96) as i32;
            limits[3] = Point {
                x: 860 * dpi / 96,
                y: 660 * dpi / 96,
            };
        }
        WM_PAINT => buffered_paint(window, |dc, area| {
            if let Some(palette) = PAINT.get() {
                fill(dc, area, palette.chrome);
            }
        }),
        WM_ERASEBKGND => return Some(1),
        WM_CLOSE => {
            if with_editor(|editor| editor.job.is_some()).unwrap_or(false) {
                show(window, false);
            } else {
                unsafe { DestroyWindow(window) };
            }
        }
        WM_DESTROY => {
            unsafe { KillTimer(window, TIMER) };
            EDITOR.with(|slot| {
                if let Ok(mut editor) = slot.try_borrow_mut() {
                    if editor
                        .as_ref()
                        .is_some_and(|editor| editor.window == window)
                    {
                        editor.take();
                    }
                }
            });
        }
        WM_TIMER => {
            if let Some((_, path)) = with_editor(Editor::tick).flatten() {
                with_app(|app| {
                    if let Err(error) = app.open_rendered_preview(&path) {
                        app.show_error(error);
                    }
                });
            }
        }
        WM_COMMAND if wp & 0xffff == CLIPS && wp >> 16 == 1 => {
            with_editor(|editor| {
                let chosen = send(editor.controls.clips, 0x0147, 0, 0);
                editor.select_clip(usize::try_from(chosen - 1).ok());
                if let Some(index) = editor.selected {
                    editor.seek(editor.project.clips[index].start);
                }
            });
        }
        WM_COMMAND if wp >> 16 == 0 => {
            if let Err(error) = action(wp & 0xffff) {
                with_editor(|editor| editor.status(&error.to_string()));
            }
        }
        WM_DRAWITEM if lp != 0 => {
            if let Some(palette) = PAINT.get() {
                let item = unsafe { &*(lp as *const DrawItem) };
                ui::dialog_button(item, palette, item.id as usize == EXPORT, palette.chrome);
                return Some(1);
            }
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
            if let Some(palette) = PAINT.get() {
                let (background, brush) = if message == WM_CTLCOLOREDIT {
                    (palette.control_rgb, palette.control)
                } else {
                    (palette.chrome_rgb, palette.chrome)
                };
                unsafe {
                    SetTextColor(wp as Handle, palette.foreground);
                    SetBkColor(wp as Handle, background);
                };
                return Some(brush);
            }
        }
        _ => return None,
    }
    Some(0)
}

extern "system" fn procedure(window: Handle, message: u32, wp: usize, lp: isize) -> isize {
    procedure_impl(window, message, wp, lp)
        .unwrap_or_else(|| unsafe { DefWindowProcW(window, message, wp, lp) })
}

extern "system" fn canvas_proc(window: Handle, message: u32, wp: usize, lp: isize) -> isize {
    match message {
        WM_PAINT => buffered_paint(window, |dc, area| {
            if let Some(palette) = PAINT.get() {
                with_editor(|editor| {
                    if window == editor.controls.timeline {
                        editor.paint_timeline(dc, area, palette)
                    } else {
                        editor.paint_preview(dc, area, palette)
                    }
                });
            }
        }),
        WM_ERASEBKGND => return 1,
        WM_LBUTTONDOWN => {
            unsafe { SetFocus(window) };
            with_editor(|editor| editor.jump_or_drag(window, Point::packed(lp)));
        }
        WM_MOUSEMOVE => {
            with_editor(|editor| editor.drag(window, Point::packed(lp)));
        }
        WM_LBUTTONUP => {
            with_editor(|editor| {
                editor.drag(window, Point::packed(lp));
                editor.finish_drag();
            });
            unsafe { ReleaseCapture() };
        }
        WM_CAPTURECHANGED => {
            with_editor(Editor::finish_drag);
        }
        _ => return unsafe { DefWindowProcW(window, message, wp, lp) },
    }
    0
}

#[cfg(test)]
#[test]
fn timeline_trim_and_drag_preserve_clip_data() -> io::Result<()> {
    let _ole = Ole::init()?;
    let class = "MakerVideoTimelineTestOwner";
    setup(class, window_proc)?;
    chrome::register()?;
    terminal::register()?;
    let window = main_window(class)?;
    let mut app = App::new(window)?;
    app.detached = true;
    let root = std::env::temp_dir().join(format!("maker-video-timeline-{}", std::process::id()));
    fs::create_dir(&root)?;
    let source = root.join("blank.mp4");
    fs::write(&source, [])?;
    app.root = Some(root.clone());
    app.open_path(&source)?;
    let index = app.active.unwrap();
    let document = app.documents[index].editor;
    app.open_video_editor(index)?;
    let result = with_editor(|editor| -> io::Result<()> {
        let mut clip = Clip::new(0.0, "Title".into(), Kind::Text {
            value: "Title\nC:\\notes".into(),
            family: "Segoe UI".into(),
            size: 18,
            weight: 400,
            color: [255; 3],
        });
        clip.keys.extend([Key::new(1.0, Pose::default()), Key::new(2.0, Pose::default())]);
        editor.add(clip)?;
        editor.edit_key(KEY_NEXT)?;
        editor.edit_key(KEY_NEXT)?;
        title(editor.controls.fields[1].1, "1.5");
        editor.apply_fields()?;
        let project = editor.store.load()?;
        assert_eq!(project.clips[0].end, 1.5);
        assert_eq!(project.clips[0].keys.len(), 3);
        assert!(matches!(&project.clips[0].kind, Kind::Text { value, .. } if value == "Title\nC:\\notes"));
        assert_eq!(editor.key, 1);
        assert_eq!(editor.time, 1.0);

        editor.seek(1.0 + KEY_TIME_TOLERANCE / 2.0);
        editor.edit_key(KEY_ADD)?;
        assert_eq!(editor.project.clips[0].keys.len(), 3);

        let preview = editor.controls.preview;
        let frame = editor.preview_area(bounds(preview));
        editor.jump_or_drag(preview, Point { x: frame.left + 1, y: frame.top + 1 });
        assert!(editor.gesture.is_none());

        // Opening the source file as a project directory will fail if navigation tries to save.
        let store = std::mem::replace(&mut editor.store, Store(source.clone()));
        editor.edit_key(KEY_NEXT)?;
        assert_eq!(editor.key, 1);
        let timeline = editor.controls.timeline;
        let track = Timeline::new(bounds(timeline), editor.length());
        let point = Point { x: track.x(0.5), y: RULER_HEIGHT + LANE_HEIGHT + 4 };
        editor.jump_or_drag(timeline, point);
        editor.drag(timeline, Point { x: point.x + 30, ..point });
        assert!(editor.project.clips[0].start > 0.0);
        editor.finish_drag();
        unsafe { ReleaseCapture() };
        assert_eq!(editor.project.clips[0].start, 0.0);
        assert_eq!(editor.project.clips[0].end, 1.5);
        editor.store = store;

        title(editor.controls.fields[1].1, "3.0");
        editor.apply_fields()?;
        editor.edit_key(KEY_NEXT)?;
        assert_eq!(editor.key, 2);
        assert_eq!(editor.time, 2.0);
        Ok(())
    })
    .unwrap();
    close_for(document);
    drop(app);
    unsafe { DestroyWindow(window) };
    fs::remove_dir_all(root)?;
    result
}
