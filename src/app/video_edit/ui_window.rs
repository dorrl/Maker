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
        let number = |value: f64| format!("{value:.3}");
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
                let key = clip.keys[self.key.min(clip.keys.len() - 1)];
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
                    ("text_value", value.replace('\n', "\\n")),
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
            fields.push(("length", number(self.project.length)));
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
                        clip.keys.len()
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
        let number = |index: usize, min: f64, max: f64| -> io::Result<f64> {
            value(index)
                .trim()
                .replace(',', ".")
                .parse::<f64>()
                .ok()
                .filter(|v| (min..=max).contains(v))
                .ok_or_else(invalid)
        };
        let mut next = self.project.clone();
        let mut selected_key = self.key;
        if let Some(index) = self.selected {
            let clip = &mut next.clips[index];
            clip.start = number(0, 0.0, 86_399.0)?;
            clip.end = number(1, clip.start + 0.01, 86_400.0)?;
            if clip.visual() {
                let pose = Pose {
                    x: number(4, -400.0, 500.0)? / 100.0,
                    y: number(5, -400.0, 500.0)? / 100.0,
                    width: number(6, 0.1, 400.0)? / 100.0,
                    angle: number(3, -36000.0, 36000.0)?,
                };
                let new_time = if self.key == 0 {
                    0.0
                } else {
                    number(2, 0.001, clip.end - clip.start)?
                };
                if clip
                    .keys
                    .iter()
                    .enumerate()
                    .any(|(i, k)| i != self.key && (k.time - new_time).abs() < 0.0001)
                {
                    return Err(invalid());
                }
                clip.keys[self.key] = Key {
                    time: new_time,
                    pose,
                    outgoing: [
                        number(7, -400.0, 400.0)? / 100.0,
                        number(8, -400.0, 400.0)? / 100.0,
                    ],
                    incoming: [
                        number(9, -400.0, 400.0)? / 100.0,
                        number(10, -400.0, 400.0)? / 100.0,
                    ],
                };
                clip.keys.sort_by(|a, b| a.time.total_cmp(&b.time));
                selected_key = clip
                    .keys
                    .iter()
                    .position(|key| key.time == new_time)
                    .unwrap();
            }
            match &mut clip.kind {
                Kind::Text {
                    value: content,
                    family,
                    size,
                    weight,
                    color,
                } => {
                    *content = value(11).replace("\\n", "\n");
                    *family = value(12);
                    *size = number(13, 1.0, 720.0)? as u32;
                    *weight = number(14, 100.0, 900.0)? as u32;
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
                    *offset = number(2, 0.0, 86_399.0)?;
                    *volume = number(3, 0.0, 400.0)? / 100.0;
                    *fade = number(4, 0.0, clip.end - clip.start)?;
                }
                Kind::Section { rate, effect } => {
                    *rate = number(2, 0.25, 4.0)?;
                    *effect = *Effect::ALL
                        .get(send(self.controls.effect, 0x0147, 0, 0) as usize)
                        .ok_or_else(invalid)?;
                }
                _ => {}
            }
        } else {
            next.length = number(0, 0.1, 86_400.0)?;
        }
        self.store.save(&next)?;
        self.project = next;
        self.key = selected_key;
        self.reload_assets();
        self.inspector();
        self.status(tr("saved"));
        Ok(())
    }

    pub(super) fn set_busy(&self, busy: bool) {
        for &(id, window) in &self.controls.buttons {
            enable_control(window, if id == CANCEL { busy } else { !busy });
        }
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
        let clip = &mut self.project.clips[index];
        if !clip.visual() {
            return Ok(());
        }
        match action {
            KEY_PREV => self.key = self.key.saturating_sub(1),
            KEY_NEXT => self.key = (self.key + 1).min(clip.keys.len() - 1),
            KEY_ADD => {
                let time = (self.time - clip.start).clamp(0.0, clip.end - clip.start);
                let index = clip.keys.partition_point(|key| key.time < time);
                if clip
                    .keys
                    .get(index)
                    .is_some_and(|key| (key.time - time).abs() <= 0.0001)
                {
                    self.key = index;
                } else {
                    let pose = clip.pose(self.time);
                    clip.keys.insert(index, Key::new(time, pose));
                    self.key = index;
                }
            }
            KEY_REMOVE if self.key > 0 => {
                clip.keys.remove(self.key);
                self.key -= 1;
            }
            _ => {}
        }
        let time = clip.start + clip.keys[self.key].time;
        self.save()?;
        self.inspector();
        self.seek(time);
        Ok(())
    }

    fn jump_or_drag(&mut self, window: Handle, point: Point) {
        if self.job.is_some() {
            return;
        }
        if window == self.controls.timeline {
            let area = bounds(window);
            let time = self.timeline_time(area, point.x);
            let row = (point.y - 28) / 27;
            let clicked = self
                .project
                .clips
                .iter()
                .enumerate()
                .rev()
                .find(|(_, clip)| {
                    point.y >= 28 && lane(clip) == row && clip.start <= time && clip.end >= time
                });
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
                if point.y >= 28 {
                    self.select_clip(None);
                }
            }
            self.seek(time);
        } else {
            let rect = self.preview_area(bounds(window));
            let hit = self
                .project
                .clips
                .iter()
                .zip(&self.assets)
                .enumerate()
                .rev()
                .find_map(|(index, (clip, asset))| {
                    let asset = asset.as_ref()?;
                    if self.time < clip.start || self.time >= clip.end {
                        return None;
                    }
                    let pose = clip.pose(self.time);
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
            if hit.is_some() {
                self.select_clip(hit);
            }
            let Some(index) = self
                .selected
                .filter(|&index| self.project.clips[index].visual())
            else {
                return;
            };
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
            self.seek((clip.start + clip.keys[key].time).min(clip.end - 0.0001));
        }
        if self.gesture.is_some() {
            unsafe { SetCapture(window) };
        }
    }

    fn drag(&mut self, window: Handle, point: Point) {
        match self.gesture {
            Some(Gesture::Scrub) => self.seek(self.timeline_time(bounds(window), point.x)),
            Some(Gesture::Clip {
                index,
                from,
                start,
                end,
                span,
            }) => {
                let ratio = f64::from((point.x - 96).max(0))
                    / f64::from((bounds(window).width() - 106).max(1));
                let delta = (ratio * span - from).clamp(-start, 86_400.0 - end);
                self.project.clips[index].start = start + delta;
                self.project.clips[index].end = end + delta;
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
                let pose = &mut self.project.clips[index].keys[key].pose;
                *pose = before;
                match mode {
                    1 => pose.width = (before.width + dx * 2.0).clamp(0.001, 4.0),
                    2 => pose.angle = (before.angle + dx * 360.0).clamp(-36000.0, 36000.0),
                    _ => {
                        pose.x = (before.x + dx).clamp(-4.0, 5.0);
                        pose.y = (before.y + dy).clamp(-4.0, 5.0);
                    }
                }
                self.repaint_preview();
            }
            None => {}
        }
    }

    fn finish_drag(&mut self) {
        if matches!(
            self.gesture.take(),
            Some(Gesture::Clip { .. } | Gesture::Pose { .. })
        ) {
            if let Err(error) = self.save() {
                self.status(&error.to_string());
            }
            self.inspector();
        }
    }

    fn timeline_time(&self, area: Rect, x: i32) -> f64 {
        f64::from((x - 96).max(0)) / f64::from((area.width() - 106).max(1)) * self.length()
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
            frame.draw(dc, rect);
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
                for keys in clip.keys.windows(2) {
                    let mut previous = point(keys[0].pose);
                    for step in 1..=18 {
                        let time =
                            keys[0].time + (keys[1].time - keys[0].time) * f64::from(step) / 18.0;
                        let current = point(clip.pose(clip.start + time));
                        stroke_line(dc, previous, current, palette.accent);
                        previous = current;
                    }
                }
                for (index, key) in clip.keys.iter().enumerate() {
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
        let length = self.length();
        let x = |time: f64| {
            96 + (time / length * f64::from((area.width() - 106).max(1))).round() as i32
        };
        for tick in 0..=8 {
            let time = length * f64::from(tick) / 8.0;
            let position = x(time);
            draw_label(
                dc,
                Rect::from_size(position + 3, 0, 60, 24),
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
            let y = 28 + row as i32 * 27;
            draw_label(
                dc,
                Rect::from_size(8, y, 85, 26),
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
            let left = x(clip.start);
            let rect = Rect::from_size(left, 30 + row * 27, (x(clip.end) - left).max(3), 23);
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
                )
            });
            if clip.visual() {
                for key in &clip.keys {
                    let x = x(clip.start + key.time);
                    fill_color(
                        dc,
                        Rect::from_size(x - 2, rect.bottom - 4, 5, 4),
                        palette.foreground,
                    );
                }
            }
        }
        let left = x(self.time);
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
                    if id == REMOVE {
                        next.clips.remove(index);
                        editor.selected = None;
                    } else {
                        let target = if id == RAISE {
                            (index + 1).min(next.clips.len() - 1)
                        } else {
                            index.saturating_sub(1)
                        };
                        next.clips.swap(index, target);
                        editor.selected = Some(target);
                    }
                    editor.store.save(&next)?;
                    editor.project = next;
                    editor.reload_assets();
                    editor.inspector();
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
        editor.add(Clip::new(
            editor.time,
            tr("drawing").to_owned(),
            Kind::Image { asset },
        ))?;
        show(editor.window, false);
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
        Ok(())
    })
    .unwrap_or(Ok(()))
}

fn edit_asset() -> io::Result<()> {
    let path = with_editor(|editor| -> io::Result<Option<PathBuf>> {
        let Some(index) = editor.selected else {
            return Ok(None);
        };
        let clip = &editor.project.clips[index];
        match &clip.kind {
            Kind::Image { asset } | Kind::Audio { asset, .. } => {
                show(editor.window, false);
                Ok(Some(editor.store.asset(asset)))
            }
            Kind::Text { value, .. } => {
                if let Some(text) = ui::edit_image_text_dialog(editor.window, value.clone(), true)?
                {
                    let mut next = editor.project.clone();
                    if let Kind::Text { value, .. } = &mut next.clips[index].kind {
                        *value = text;
                    }
                    editor.store.save(&next)?;
                    editor.project = next;
                    editor.reload_assets();
                    editor.inspector();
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
    let Some((window, source, store)) =
        with_editor(|editor| (editor.window, editor.source.clone(), editor.store.clone()))
    else {
        return Ok(());
    };
    let path = if preview {
        let path = store.0.join("preview.mp4");
        with_app(|app| {
            if let Some(index) = app.find_open_path(&path) {
                app.remove_document(index, false);
            }
        });
        path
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
    with_editor(|editor| {
        editor.apply_fields()?;
        editor.render(path, preview)
    })
    .unwrap_or(Ok(()))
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
