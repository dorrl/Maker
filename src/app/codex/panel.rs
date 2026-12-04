use super::*;
use usage::Period;
use usage_popup::Popup;

const CLASS: &str = "MakerCodexPanel";
pub(super) const CHAT: usize = 3900;
pub(super) const NEW: usize = 3901;
pub(super) const ACCESS: usize = 3902;
pub(super) const CHANGES: usize = 3903;
pub(super) const USAGE: usize = 3904;
pub(super) const WRITE: usize = 3905;
pub(super) const SEND: usize = 3906;
pub(super) const INPUT: usize = 3908;
pub(super) const TRANSCRIPT: usize = 3909;
pub(super) const ATTACH: usize = 3910;
pub(super) const ATTACHMENTS: usize = 3911;
pub(super) const USAGE_WEEK: usize = 3912;
pub(super) const MODEL: usize = 3913;
pub(super) const EFFORT: usize = 3914;
pub(super) const FILES: usize = 3915;
pub(super) const IMAGE_PREVIEW: usize = 3916;
pub(in crate::app) const FIRST: usize = CHAT;
pub(in crate::app) const LAST: usize = IMAGE_PREVIEW;

#[link(name = "user32")]
unsafe extern "system" {
    fn SetWindowLongW(window: Handle, index: i32, value: i32) -> i32;
    fn GetWindowLongW(window: Handle, index: i32) -> i32;
}

thread_local! {
    static PREVIEWS: RefCell<HashMap<Handle, attachment::Thumbnail>> = RefCell::new(HashMap::new());
}

const USAGE_VALUE: i32 = -21; // GWL_USERDATA

pub(super) struct Controls {
    pub body: Handle,
    pub input: Handle,
    pub chats: Handle,
    pub changes: Handle,
    pub usage: Handle,
    pub usage_week: Handle,
    pub write: Handle,
    pub transcript: Handle,
    pub attachments: Handle,
    pub model: Handle,
    pub effort: Handle,
    pub files: Handle,
    pub image_preview: Handle,
    image_path: RefCell<Option<PathBuf>>,
    attachment_preview: Handle,
    attach: Handle,
    attached: Cell<bool>,
    status: Handle,
    access: Handle,
    new_chat: Handle,
    send: Handle,
    tips: Tooltips,
    pub(super) usage_popup: Popup,
    transcript_width: Cell<i32>,
    transcript_resize: Cell<bool>,
}

impl Controls {
    pub fn new(window: Handle) -> io::Result<Self> {
        if let Err(error) = register_class(CLASS, procedure)
            && error.raw_os_error() != Some(1410)
        {
            return Err(error);
        }
        let body = child(window, 0, CLASS, "", 0x02000000)?; // WS_CLIPCHILDREN
        let result = Self::build(body);
        if result.is_err() {
            unsafe { DestroyWindow(body) };
        }
        result
    }

    fn build(body: Handle) -> io::Result<Self> {
        let button = |id, label| {
            let control = child(body, id, "BUTTON", label, WS_TABSTOP | BS_OWNERDRAW)?;
            chrome::watch_control(control, true);
            Ok::<_, io::Error>(control)
        };
        let edit = |id| {
            child(
                body,
                id,
                "RICHEDIT50W",
                "",
                WS_TABSTOP | WS_VSCROLL | ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN,
            )
        };
        let controls = Self {
            body,
            chats: button(CHAT, i18n::text("codex.new_chat"))?,
            new_chat: button(NEW, i18n::text("codex.new_chat"))?,
            changes: button(CHANGES, "")?,
            access: button(ACCESS, "")?,
            transcript: edit(TRANSCRIPT)?,
            input: edit(INPUT)?,
            write: button(WRITE, i18n::text("codex.ask_mode"))?,
            attach: button(ATTACH, i18n::text("codex.attach"))?,
            attachments: button(ATTACHMENTS, "")?,
            model: button(MODEL, "")?,
            effort: button(EFFORT, "")?,
            files: button(FILES, "")?,
            image_preview: button(IMAGE_PREVIEW, "")?,
            image_path: RefCell::new(None),
            attachment_preview: child(body, 0, "RICHEDIT50W", "", ES_MULTILINE)?,
            attached: Cell::new(false),
            send: button(SEND, i18n::text("codex.send"))?,
            status: child(body, 0, "STATIC", "", SS_CENTERIMAGE | SS_NOPREFIX | 0x4000)?, // SS_ENDELLIPSIS
            usage: button(USAGE, "")?,
            usage_week: button(USAGE_WEEK, "")?,
            tips: Tooltips::new(body),
            usage_popup: Popup::new(unsafe { GetParent(body) })?,
            transcript_width: Cell::new(0),
            transcript_resize: Cell::new(false),
        };
        subclass(controls.input, input_proc, 0);
        subclass(
            controls.transcript,
            transcript_proc,
            unsafe { GetParent(body) } as usize,
        );
        send(controls.transcript, EM_SETREADONLY, 1, 0);
        send(controls.transcript, EM_SETUNDOLIMIT, 0, 0);
        send(controls.attachment_preview, EM_SETREADONLY, 1, 0);
        send(controls.attachment_preview, EM_SETTARGETDEVICE, 0, 1);
        send(controls.input, EM_EXLIMITTEXT, 0, 32 * 1024);
        send(controls.input, EM_SETEVENTMASK, 0, ENM_CHANGE);
        for control in controls.children() {
            show(
                control,
                ![
                    controls.access,
                    controls.attachments,
                    controls.attachment_preview,
                    controls.image_preview,
                ]
                .contains(&control),
            );
        }
        controls.relabel();
        Ok(controls)
    }

    fn children(&self) -> [Handle; 18] {
        [
            self.chats,
            self.new_chat,
            self.changes,
            self.access,
            self.transcript,
            self.input,
            self.attach,
            self.attachments,
            self.model,
            self.effort,
            self.files,
            self.image_preview,
            self.attachment_preview,
            self.write,
            self.send,
            self.status,
            self.usage,
            self.usage_week,
        ]
    }

    pub fn apply_style(&self, paint: Paint) {
        for control in self.children() {
            set_font(control, paint.font);
            repaint(control);
        }
        self.tips.colors(paint.menu_rgb, paint.foreground);
        send(
            self.transcript,
            EM_SETBKGNDCOLOR,
            0,
            paint.editor_rgb as isize,
        );
        send(
            self.input,
            EM_SETBKGNDCOLOR,
            0,
            composer_color(paint) as isize,
        );
        send(
            self.attachment_preview,
            EM_SETBKGNDCOLOR,
            0,
            composer_color(paint) as isize,
        );
        char_format(
            self.input,
            4,
            paint.foreground,
            None,
            Some(("Segoe UI", 10)),
        );
        char_format(
            self.input,
            0,
            paint.foreground,
            None,
            Some(("Segoe UI", 10)),
        );
        repaint(self.body);
    }

    pub fn relabel(&self) {
        title(self.new_chat, i18n::text("codex.new_chat"));
        self.tips
            .control(self.chats, i18n::text("codex.project_chats"));
        self.tips
            .control(self.new_chat, i18n::text("codex.new_chat"));
        self.tips.control(self.changes, i18n::text("codex.changes"));
        self.tips
            .control(self.write, i18n::text("codex.allow_edit"));
        self.tips.control(self.attach, i18n::text("codex.attach"));
    }

    pub fn layout(&self, pane: Rect, dpi: i32) {
        if relative_rect(self.body, unsafe { GetParent(self.body) }) != pane {
            self.dismiss_usage(0);
        }
        place(self.body, pane.left, pane.top, pane.width(), pane.height());
        let g = Geometry::new(
            pane.width(),
            pane.height(),
            dpi,
            self.attached.get(),
            is_shown(self.image_preview),
        );
        if self.transcript_width.replace(g.transcript.width()) != g.transcript.width() {
            self.transcript_resize.set(true);
        }
        for (control, rect) in [
            (self.chats, g.chat),
            (self.new_chat, g.new_chat),
            (self.changes, g.changes),
            (self.transcript, g.transcript),
            (self.access, g.access),
            (self.input, g.input),
            (self.attach, g.attach),
            (self.attachments, g.attachment_name),
            (self.model, g.model),
            (self.effort, g.effort),
            (self.files, g.files),
            (self.image_preview, g.image_preview),
            (self.attachment_preview, g.attachment_body),
            (self.write, g.write),
            (self.send, g.send),
            (self.status, g.status),
            (self.usage, g.usage),
            (self.usage_week, g.usage_week),
        ] {
            place(control, rect.left, rect.top, rect.width(), rect.height());
        }
        repaint(self.body);
    }

    pub fn chat(&self, title_text: &str) {
        set_caption(self.chats, title_text);
        self.tips.control(self.chats, title_text);
    }

    pub fn attachment(&self, file: Option<&Attachment>, count: usize) {
        let attached = file.is_some();
        let changed = self.attached.replace(attached) != attached;
        show(self.attachments, attached);
        show(self.attachment_preview, attached);
        if let Some(file) = file
            && let Some(paint) = PAINT.get()
        {
            let label = if count > 1 {
                format!("{}  ({count})", file.name)
            } else {
                file.name.clone()
            };
            set_caption(self.attachments, &label);
            self.tips
                .control(self.attachments, &file.path.to_string_lossy());
            let preview = transcript::excerpt(file.preview());
            let code = preview.lines().take(2).collect::<Vec<_>>().join("\n");
            let mut rtf = data_view::markdown::document(paint);
            rtf.push_str(r"\pard\f1\fs18\cf5 ");
            data_view::markdown::highlight_code(&mut rtf, &code, file.language());
            rtf.push('}');
            let _ = set_editor_rtf(self.attachment_preview, &rtf);
        }
        if changed && let Some(paint) = PAINT.get() {
            let owner = unsafe { GetParent(self.body) };
            self.layout(relative_rect(self.body, owner), paint.dpi);
        }
    }

    pub fn preview_path(&self) -> Option<PathBuf> {
        is_shown(self.image_preview)
            .then(|| self.image_path.borrow().clone())
            .flatten()
    }

    pub fn preview_image(&self, path: Option<&Path>) {
        if self.image_path.borrow().as_deref() == path {
            return;
        }
        self.image_path.replace(path.map(Path::to_path_buf));
        let bitmap = path.and_then(attachment::Thumbnail::read);
        let shown = bitmap.is_some();
        PREVIEWS.with_borrow_mut(|previews| {
            previews.remove(&self.image_preview);
            if let Some(bitmap) = bitmap {
                previews.insert(self.image_preview, bitmap);
            }
        });
        if let Some(path) = path.filter(|_| shown) {
            let name = file_name(path);
            set_caption(self.image_preview, &name);
            self.tips.control(self.image_preview, &name);
        }
        show(self.image_preview, shown);
        if let Some(paint) = PAINT.get() {
            self.layout(
                relative_rect(self.body, unsafe { GetParent(self.body) }),
                paint.dpi,
            );
        }
    }

    pub fn model_selection(
        &self,
        model: &str,
        effort: &str,
        models: bool,
        efforts: bool,
        files: bool,
    ) {
        for (control, label, enabled) in [
            (self.model, model, models),
            (self.effort, effort, efforts),
            (self.files, i18n::text("codex.previews"), files),
        ] {
            set_caption(control, label);
            self.tips.control(control, label);
            enable_control(control, enabled);
        }
    }

    pub fn changes(&self, count: usize, has_diff: bool, has_work: bool) {
        set_caption(self.changes, &count.to_string());
        enable_control(self.changes, has_diff || count > 0 || has_work);
    }

    pub fn transcript(
        &self,
        messages: &Transcript,
        reset: bool,
        work_details: bool,
        palette: Paint,
    ) {
        self.transcript_resize.set(false);
        let edit = self.transcript;
        let range = selection(edit);
        let follow = reset
            || range.start == range.end
                && scrollbar(edit, false)
                    .is_none_or(|bar| bar.position >= bar.max - bar.page as i32 - 2);
        let mut scroll = Point::default();
        send(edit, EM_GETSCROLLPOS, 0, &mut scroll as *mut _ as isize);
        let visible = unsafe { IsWindowVisible(edit) } != 0;
        if visible {
            painting(edit, false);
        }
        let _ = set_editor_rtf(
            edit,
            &messages.rtf(palette, self.transcript_width.get(), work_details),
        );
        let end = editor_size(edit) as i32;
        if follow {
            select(edit, end, end);
            send(edit, WM_VSCROLL, 7, 0); // SB_BOTTOM
        } else {
            select(edit, range.start.min(end), range.end.min(end));
            send(edit, EM_SETSCROLLPOS, 0, &scroll as *const _ as isize);
        }
        if visible {
            painting(edit, true);
            repaint(edit);
        }
    }

    pub fn transcript_needs_layout(&self) -> bool {
        self.transcript_resize.get()
    }

    pub fn update(
        &self,
        status: &str,
        submit: Submit,
        idle: bool,
        connected: bool,
        access: Option<&str>,
    ) {
        set_caption(self.status, status);
        set_caption(
            self.send,
            i18n::text(if submit.running {
                "codex.stop"
            } else {
                "codex.send"
            }),
        );
        self.tips.control(
            self.send,
            i18n::text(if submit.running {
                "codex.stop"
            } else {
                "codex.send_hint"
            }),
        );
        set_caption(
            self.write,
            i18n::text(if submit.write {
                "codex.edit_mode"
            } else {
                "codex.ask_mode"
            }),
        );
        enable_control(
            self.send,
            if submit.running {
                submit.can_stop
            } else {
                submit.can_send && (editor_size(self.input) > 0 || submit.attached)
            },
        );
        enable_control(self.write, submit.can_send);
        enable_control(self.attach, submit.can_send);
        enable_control(self.attachments, submit.can_send);
        enable_control(self.chats, connected && idle);
        enable_control(self.new_chat, connected && idle);
        if let Some(label) = access {
            set_caption(self.access, label);
            show_overlay(self.access, relative_rect(self.access, self.body));
        } else {
            show(self.access, false);
        }
        enable_control(self.access, idle);
    }

    pub fn usage(&self, usage: &Usage) {
        for (control, period) in [
            (self.usage, Period::FiveHours),
            (self.usage_week, Period::SevenDays),
        ] {
            let caption = usage.caption(period);
            set_caption(control, &caption);
            let value = usage
                .remaining(period)
                .map_or(0, |percent| i32::from(percent) + 1);
            if unsafe { SetWindowLongW(control, USAGE_VALUE, value) } != value {
                repaint(control);
            }
            self.tips.control(control, &caption);
        }
        self.usage_popup.update(self.usage, usage, false);
    }

    pub fn open_usage(&self, usage: &Usage) {
        self.usage_popup.update(self.usage, usage, true);
    }

    pub fn dismiss_usage(&self, target: Handle) -> bool {
        target != self.usage_week && self.usage_popup.dismiss(self.usage, target)
    }
}

impl Drop for Controls {
    fn drop(&mut self) {
        PREVIEWS.with_borrow_mut(|previews| previews.remove(&self.image_preview));
    }
}

extern "system" fn transcript_proc(
    window: Handle,
    message: u32,
    wp: usize,
    lp: isize,
    _: usize,
    owner: usize,
) -> isize {
    if message == WM_MOUSEWHEEL && wp & 0x0c == 0 {
        chrome::scroll_editor_wheel(window, wp);
        chrome::queue_scroll_sync(owner as Handle, window);
        return 0;
    }
    let result = unsafe { DefSubclassProc(window, message, wp, lp) };
    if matches!(
        message,
        WM_MOUSEWHEEL
            | WM_VSCROLL
            | WM_KEYDOWN
            | WM_LBUTTONUP
            | EM_SETSCROLLPOS
            | EM_SCROLLCARET
            | WM_SIZE
    ) {
        chrome::queue_scroll_sync(owner as Handle, window);
    }
    result
}

pub(super) struct Submit {
    pub can_send: bool,
    pub can_stop: bool,
    pub running: bool,
    pub write: bool,
    pub attached: bool,
}

struct Geometry {
    chat: Rect,
    new_chat: Rect,
    changes: Rect,
    transcript: Rect,
    access: Rect,
    composer: Rect,
    input: Rect,
    attachment_name: Rect,
    image_preview: Rect,
    model: Rect,
    effort: Rect,
    files: Rect,
    attachment_body: Rect,
    attach: Rect,
    write: Rect,
    send: Rect,
    status: Rect,
    usage: Rect,
    usage_week: Rect,
}

impl Geometry {
    fn new(width: i32, height: i32, dpi: i32, attached: bool, preview: bool) -> Self {
        let px = |n| n * dpi / 96;
        let margin = px(12).min(width / 12);
        let left = margin;
        let right = width - margin;
        let inner = right - left;
        let gap = px(4).min(inner / 12);
        let icon = px(28).min(inner / 5);
        let change_width = px(50).min(inner / 4);
        let header_bottom = px(39).min(height / 3);
        let header_top = (header_bottom - icon) / 2;
        let files_width = px(68).min(inner / 5);
        let chat_width = (inner - icon - change_width - files_width - 3 * gap).max(0);
        let footer = px(25).min(height / 4);
        let bottom = (height - footer - px(3)).max(header_bottom);
        let compose_height = (bottom - header_bottom)
            .saturating_sub(px(12))
            .clamp(0, px(if attached { 151 } else { 99 }));
        let compose_top = bottom - compose_height;
        let pad = px(8).min(compose_height / 6).min(inner / 10);
        let actions = px(27).min(compose_height / 2);
        let action_top = bottom - pad - actions;
        let name_height = if attached {
            px(22).min(compose_height / 5)
        } else {
            0
        };
        let body_height = if attached {
            px(30).min(compose_height / 4)
        } else {
            0
        };
        let input_top = compose_top + pad + name_height + body_height;
        let text_width = (inner - 2 * pad).max(0);
        let reading_height = (compose_top - header_bottom - px(9)).max(0);
        let preview_height = if preview {
            px(132).min(reading_height / 2)
        } else {
            0
        };
        let mode_width = px(91).min(inner / 4);
        let attach_width = actions.min((text_width - mode_width - actions - 4 * gap).max(0));
        let settings_width = (text_width - mode_width - attach_width - actions - 4 * gap).max(0);
        let model_width = settings_width * 3 / 5;
        let model_left = left + pad + mode_width + attach_width + 2 * gap;
        let usage_width = px(29).min(inner / 3);
        Self {
            chat: Rect::from_size(left, header_top, chat_width, icon),
            files: Rect::from_size(left + chat_width + gap, header_top, files_width, icon),
            model: Rect::from_size(model_left, action_top, model_width, actions),
            effort: Rect::from_size(
                model_left + model_width + gap,
                action_top,
                settings_width - model_width,
                actions,
            ),
            changes: Rect::from_size(
                right - icon - gap - change_width,
                header_top,
                change_width,
                icon,
            ),
            new_chat: Rect::from_size(right - icon, header_top, icon, icon),
            transcript: Rect::from_size(
                left + px(4),
                header_bottom + px(4),
                (inner - px(4)).max(0),
                reading_height - preview_height,
            ),
            image_preview: Rect::from_size(
                left + px(4),
                compose_top - preview_height - px(5),
                (inner - px(4)).max(0),
                preview_height,
            ),
            access: Rect::from_size(
                left + (inner - inner.min(px(140))) / 2,
                header_bottom + px(18),
                inner.min(px(140)),
                px(27),
            ),
            composer: Rect::from_size(left, compose_top, inner, compose_height),
            input: Rect::from_size(
                left + pad,
                input_top,
                text_width,
                (action_top - input_top - gap).max(0),
            ),
            attachment_name: Rect::from_size(
                left + pad,
                compose_top + pad,
                text_width,
                name_height,
            ),
            attachment_body: Rect::from_size(
                left + pad + px(4),
                compose_top + pad + name_height,
                (text_width - px(4)).max(0),
                body_height,
            ),
            write: Rect::from_size(left + pad, action_top, mode_width, actions),
            attach: Rect::from_size(
                left + pad + mode_width + gap,
                action_top,
                attach_width,
                actions,
            ),
            send: Rect::from_size(right - pad - actions, action_top, actions, actions),
            status: Rect::from_size(
                left + gap,
                height - footer,
                (inner - usage_width - 2 * gap).max(0),
                footer,
            ),
            usage: Rect::from_size(
                right - usage_width,
                height - footer,
                usage_width,
                footer / 2,
            ),
            usage_week: Rect::from_size(
                right - usage_width,
                height - footer + footer / 2,
                usage_width,
                footer - footer / 2,
            ),
        }
    }
}

fn set_caption(control: Handle, value: &str) {
    if caption(control) != value {
        title(control, value);
        repaint(control);
    }
}

fn composer_color(paint: Paint) -> u32 {
    motion::mix(paint.editor_rgb, paint.control_rgb, 0.66)
}

pub(in crate::app) fn paint_button(item: &DrawItem, palette: Paint) {
    let id = item.id as usize;
    let rect = item.rect;
    let dc = item.dc;
    if id == IMAGE_PREVIEW {
        fill_color(dc, rect, palette.editor_rgb);
        PREVIEWS.with_borrow(|previews| {
            if let Some(bitmap) = previews.get(&item.window) {
                bitmap.paint(
                    dc,
                    Rect::from_size(
                        rect.left + 4,
                        rect.top + 4,
                        (rect.width() - 8).max(0),
                        (rect.height() - 8).max(0),
                    ),
                );
            }
        });
        return;
    }
    let label = caption(item.window);
    let enabled = item.state & 4 == 0;
    let px = |n| n * palette.dpi / 96;
    let composer = matches!(id, WRITE | SEND | ATTACH | ATTACHMENTS | MODEL | EFFORT);
    let background = if composer {
        composer_color(palette)
    } else {
        palette.editor_rgb
    };
    let accent = id == SEND && enabled;
    let base = if accent {
        palette.accent
    } else if id == WRITE && label == i18n::text("codex.edit_mode") {
        motion::mix(palette.control_rgb, palette.accent, 0.22)
    } else if id == WRITE || id == ACCESS {
        palette.control_rgb
    } else {
        background
    };
    let foreground = if accent {
        palette.editor_rgb
    } else if enabled && !matches!(id, USAGE | CHANGES) {
        palette.foreground
    } else {
        palette.muted
    };
    fill_color(dc, rect, background);
    fill_rounded(
        dc,
        Rect::from_size(
            rect.left + 1,
            rect.top + 1,
            (rect.width() - 2).max(0),
            (rect.height() - 2).max(0),
        ),
        px(7),
        chrome::button_tint(item, palette, base, false),
    );

    let center = Point {
        x: (rect.left + rect.right) / 2,
        y: (rect.top + rect.bottom) / 2,
    };
    let line = |x1, y1, x2, y2| {
        stroke_line(
            dc,
            Point {
                x: center.x + px(x1),
                y: center.y + px(y1),
            },
            Point {
                x: center.x + px(x2),
                y: center.y + px(y2),
            },
            foreground,
        )
    };
    let text_rect = |l, r| Rect {
        left: rect.left + px(l),
        right: (rect.right - px(r)).max(rect.left + px(l)),
        ..rect
    };
    match id {
        NEW | ATTACH => {
            line(-5, 0, 6, 0);
            line(0, -5, 0, 6);
        }
        ATTACHMENTS | MODEL | EFFORT | FILES => {
            draw_label(dc, text_rect(4, 9), &label, palette.font, foreground, false)
        }
        SEND if label == i18n::text("codex.stop") => fill_rounded(
            dc,
            Rect::from_size(center.x - px(4), center.y - px(4), px(9), px(9)),
            px(2),
            foreground,
        ),
        SEND => {
            line(0, 5, 0, -5);
            line(-4, -1, 0, -5);
            line(0, -5, 4, -1);
        }
        CHAT => {
            draw_label(
                dc,
                text_rect(5, 20),
                &label,
                palette.font,
                foreground,
                false,
            );
            let x = (rect.right - px(10)).max(rect.left);
            stroke_line(
                dc,
                Point {
                    x: x - px(3),
                    y: center.y - px(1),
                },
                Point {
                    x,
                    y: center.y + px(2),
                },
                foreground,
            );
            stroke_line(
                dc,
                Point {
                    x,
                    y: center.y + px(2),
                },
                Point {
                    x: x + px(4),
                    y: center.y - px(2),
                },
                foreground,
            );
        }
        CHANGES => {
            let x = rect.left + px(8);
            for (offset, width) in [(-4, 11), (0, 7), (4, 9)] {
                stroke_line(
                    dc,
                    Point {
                        x,
                        y: center.y + px(offset),
                    },
                    Point {
                        x: x + px(width),
                        y: center.y + px(offset),
                    },
                    foreground,
                );
            }
            if label != "0" {
                draw_label(dc, text_rect(21, 3), &label, palette.font, foreground, true);
            }
        }
        USAGE | USAGE_WEEK => {
            let seam = if id == USAGE { rect.bottom } else { rect.top };
            let center_y = seam + if id == USAGE { 1 } else { -1 };
            let radius = px(8).min((rect.height() - 1).max(0));
            let percent = unsafe { GetWindowLongW(item.window, USAGE_VALUE) } - 1;
            let sign = if id == USAGE { -1.0 } else { 1.0 };
            let point = |fraction: f32| {
                let (sin, cos) = (0.19 + fraction * (std::f32::consts::PI - 0.38)).sin_cos();
                Point {
                    x: center.x - (cos * radius as f32).round() as i32,
                    y: center_y + (sign * sin * radius as f32).round() as i32,
                }
            };
            let draw_arc = |fraction: f32, color| {
                for step in 0..16 {
                    stroke_line(
                        dc,
                        point(fraction * step as f32 / 16.0),
                        point(fraction * (step + 1) as f32 / 16.0),
                        color,
                    );
                }
            };
            draw_arc(1.0, palette.thumb_rgb);
            if percent > 0 {
                draw_arc(
                    percent as f32 / 100.0,
                    if id == USAGE {
                        palette.foreground
                    } else {
                        palette.accent
                    },
                );
            }
        }
        _ => draw_label(dc, text_rect(3, 3), &label, palette.font, foreground, true),
    }
}

extern "system" fn input_proc(
    window: Handle,
    msg: u32,
    wp: usize,
    lp: isize,
    _: usize,
    _: usize,
) -> isize {
    let result = unsafe { DefSubclassProc(window, msg, wp, lp) };
    if matches!(msg, WM_PAINT | WM_PRINTCLIENT)
        && editor_size(window) == 0
        && let Some(palette) = PAINT.get()
    {
        let draw = |dc| {
            let mut rect = bounds(window);
            rect.left += 3;
            rect.bottom = (22 * palette.dpi / 96).min(rect.bottom);
            draw_label(
                dc,
                rect,
                i18n::text("codex.placeholder"),
                palette.font,
                palette.muted,
                false,
            );
        };
        if msg == WM_PRINTCLIENT {
            draw(wp as Handle);
        } else {
            with_client_dc(window, draw);
        }
    }
    result
}

extern "system" fn procedure(window: Handle, msg: u32, wp: usize, lp: isize) -> isize {
    match msg {
        WM_PAINT => {
            paint_client(window, |dc, area| paint_panel(window, dc, area));
            0
        }
        WM_PRINTCLIENT => {
            paint_panel(window, wp as Handle, bounds(window));
            0
        }
        WM_ERASEBKGND => 1,
        WM_COMMAND => {
            if wp & 0xffff == INPUT && matches!((wp >> 16) as u16, EN_SETFOCUS | 0x0200) {
                repaint(window);
            }
            send(unsafe { GetParent(window) }, msg, wp, lp)
        }
        WM_DRAWITEM | WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC | WM_CTLCOLORLISTBOX | WM_CTLCOLORBTN => {
            send(unsafe { GetParent(window) }, msg, wp, lp)
        }
        _ => unsafe { DefWindowProcW(window, msg, wp, lp) },
    }
}

fn paint_panel(window: Handle, dc: Handle, area: Rect) {
    let Some(palette) = PAINT.get() else {
        return;
    };
    let attached = is_shown(unsafe { GetDlgItem(window, ATTACHMENTS as i32) });
    let preview = is_shown(unsafe { GetDlgItem(window, IMAGE_PREVIEW as i32) });
    let g = Geometry::new(area.width(), area.height(), palette.dpi, attached, preview);
    fill(dc, area, palette.background);
    let divider = g.transcript.top - 4 * palette.dpi / 96;
    fill_color(
        dc,
        Rect::from_size(g.chat.left, divider, g.new_chat.right - g.chat.left, 1),
        palette.border_rgb,
    );
    let input = unsafe { GetDlgItem(window, INPUT as i32) };
    let focus = unsafe { GetFocus() } == input;
    fill_rounded(
        dc,
        g.composer,
        10 * palette.dpi / 96,
        if focus {
            palette.accent
        } else {
            palette.border_rgb
        },
    );
    let rect = Rect::from_size(
        g.composer.left + 1,
        g.composer.top + 1,
        g.composer.width().saturating_sub(2),
        g.composer.height().saturating_sub(2),
    );
    fill_rounded(dc, rect, 9 * palette.dpi / 96, composer_color(palette));
}
