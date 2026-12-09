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
const ATTACHMENT_TEXT: usize = 3917;
pub(super) const REMOVE_IMAGE: usize = 3918;
pub(in crate::app) const FIRST: usize = CHAT;
pub(in crate::app) const LAST: usize = REMOVE_IMAGE;

#[link(name = "user32")]
unsafe extern "system" {
    fn SetWindowLongW(window: Handle, index: i32, value: i32) -> i32;
    fn GetWindowLongW(window: Handle, index: i32) -> i32;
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
    pub draft_preview: Handle,
    draft: Box<RefCell<preview::Draft>>,
    pub inline: Box<preview::Inline>,
    composing: Box<Cell<bool>>,
    attachment_preview: Handle,
    attach: Handle,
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
        let owner = unsafe { GetParent(body) };
        let button = |id, label| {
            let control = child(body, id, "BUTTON", label, WS_TABSTOP | BS_OWNERDRAW)?;
            chrome::watch_child_button(control, owner);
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
            draft_preview: child(body, IMAGE_PREVIEW, "STATIC", "", 0)?,
            draft: Box::default(),
            inline: Box::default(),
            composing: Box::default(),
            attachment_preview: child(body, ATTACHMENT_TEXT, "RICHEDIT50W", "", ES_MULTILINE)?,
            send: button(SEND, i18n::text("codex.send"))?,
            status: child(body, 0, "STATIC", "", SS_CENTERIMAGE | SS_NOPREFIX | 0x4000)?, // SS_ENDELLIPSIS
            usage: button(USAGE, "")?,
            usage_week: button(USAGE_WEEK, "")?,
            tips: Tooltips::new(body),
            usage_popup: Popup::new(unsafe { GetParent(body) })?,
            transcript_width: Cell::new(0),
            transcript_resize: Cell::new(false),
        };
        subclass(
            controls.input,
            input_proc,
            (&*controls.composing as *const Cell<bool>) as usize,
        );
        subclass(
            controls.transcript,
            transcript_proc,
            (&*controls.inline as *const preview::Inline) as usize,
        );
        subclass(
            controls.draft_preview,
            preview::draft_proc,
            (&*controls.draft as *const RefCell<preview::Draft>) as usize,
        );
        send(controls.transcript, EM_SETREADONLY, 1, 0);
        send(controls.transcript, EM_SETUNDOLIMIT, 0, 0);
        send(
            controls.transcript,
            EM_SETEVENTMASK,
            0,
            data_view::markdown::ENM_LINK,
        );
        data_view::markdown::enable_links(controls.transcript);
        send(controls.attachment_preview, EM_SETREADONLY, 1, 0);
        send(controls.attachment_preview, EM_SETTARGETDEVICE, 0, 1);
        send(controls.input, 0x0400 + 89, 1 | 8, 0); // EM_SETTEXTMODE, plain text with multilevel undo
        send(controls.input, EM_EXLIMITTEXT, 0, 32 * 1024);
        send(controls.input, EM_SETEVENTMASK, 0, ENM_CHANGE);
        for control in controls.children() {
            show(
                control,
                ![
                    controls.access,
                    controls.attachments,
                    controls.attachment_preview,
                    controls.draft_preview,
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
            self.draft_preview,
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
            is_shown(self.attachment_preview),
            is_shown(self.draft_preview),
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
            (self.draft_preview, g.draft_preview),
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

    pub fn attachment(&self, attachments: &[Attachment], selected: usize) {
        let file = attachments.get(selected);
        let text = file.filter(|file| !attachment::is_image(&file.path));
        let mut draft = self.draft.borrow_mut();
        draft.update(attachments);
        let images = !draft.is_empty();
        drop(draft);
        show(self.attachments, file.is_some());
        show(self.attachment_preview, text.is_some());
        show(self.draft_preview, images);
        repaint(self.draft_preview);
        if let Some(file) = file {
            let label = if text.is_none() {
                format!("{} ▾", attachments.len())
            } else if attachments.len() > 1 {
                format!("{}  ({})", file.name, attachments.len())
            } else {
                file.name.clone()
            };
            set_caption(self.attachments, &label);
            self.tips.control(self.attachments, &file.name);
        }
        if let Some(file) = text
            && let Some(paint) = PAINT.get()
        {
            let preview = transcript::excerpt(file.preview());
            let code = preview.lines().take(2).collect::<Vec<_>>().join("\n");
            let mut rtf = data_view::markdown::document(paint);
            rtf.push_str(r"\pard\f1\fs18\cf5 ");
            data_view::markdown::highlight_code(&mut rtf, &code, file.language());
            rtf.push('}');
            let _ = set_editor_rtf(self.attachment_preview, &rtf);
        }
        if let Some(paint) = PAINT.get() {
            let owner = unsafe { GetParent(self.body) };
            self.layout(relative_rect(self.body, owner), paint.dpi);
        }
    }

    pub fn preview_path(&self, sender: Handle, index: usize) -> Option<PathBuf> {
        if sender == self.transcript {
            self.inline.path(index)
        } else if sender == self.draft_preview {
            self.draft.borrow().path(index)
        } else {
            None
        }
    }

    pub fn composing(&self) -> bool {
        self.composing.get()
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
                    .is_none_or(|bar| bar.position >= transcript_scroll_end(bar) - 2);
        let mut scroll = Point::default();
        send(edit, EM_GETSCROLLPOS, 0, &mut scroll as *mut _ as isize);
        let visible = unsafe { IsWindowVisible(edit) } != 0;
        if visible {
            painting(edit, false);
        }
        let (rtf, pictures) = messages.rtf(palette, self.transcript_width.get(), work_details);
        let _ = set_editor_rtf(edit, &rtf);
        self.inline.update(edit, pictures);
        let end = editor_size(edit) as i32;
        // Querying the last character makes Rich Edit lay out the entire scroll range.
        let mut last = Point::default();
        send(
            edit,
            EM_POSFROMCHAR,
            &mut last as *mut _ as usize,
            end as isize,
        );
        if follow {
            select(edit, end, end);
            scroll.y = scrollbar(edit, false).map_or(0, transcript_scroll_end);
        } else {
            select(edit, range.start.min(end), range.end.min(end));
        }
        set_transcript_scroll(edit, scroll);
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
        if self.draft.borrow_mut().set_removable(submit.can_send) {
            repaint(self.draft_preview);
        }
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

fn transcript_scroll_end(bar: ScrollInfo) -> i32 {
    (bar.max - bar.page.saturating_sub(1) as i32).max(bar.min)
}

fn set_transcript_scroll(window: Handle, mut scroll: Point) {
    scroll.y = scrollbar(window, false)
        .map_or(0, |bar| scroll.y.clamp(bar.min, transcript_scroll_end(bar)));
    send(window, EM_SETSCROLLPOS, 0, &scroll as *const _ as isize);
}

fn clamp_transcript_scroll(window: Handle) {
    let Some(bar) = scrollbar(window, false) else {
        return;
    };
    let end = transcript_scroll_end(bar);
    if bar.position == end {
        // Rich Edit clamps the scrollbar thumb before it clamps the actual viewport.
        let mut scroll = transcript_scroll_position(window);
        if scroll.y != end {
            scroll.y = end;
            unsafe { DefSubclassProc(window, EM_SETSCROLLPOS, 0, &scroll as *const _ as isize) };
        }
    }
}

fn transcript_scroll_position(window: Handle) -> Point {
    let mut scroll = Point::default();
    send(window, EM_GETSCROLLPOS, 0, &mut scroll as *mut _ as isize);
    scroll
}

extern "system" fn transcript_proc(
    window: Handle,
    message: u32,
    wp: usize,
    lp: isize,
    _: usize,
    data: usize,
) -> isize {
    let inline = unsafe { &*(data as *const preview::Inline) };
    if message == WM_ERASEBKGND {
        return 1;
    }
    if message == WM_PAINT && wp == 0 {
        buffered_paint(window, |dc, area| {
            if let Some(palette) = PAINT.get() {
                fill_color(dc, area, palette.editor_rgb);
            }
            unsafe { DefSubclassProc(window, WM_PRINTCLIENT, dc as usize, 4) }; // PRF_CLIENT
            inline.paint(window, dc);
        });
        return 0;
    }
    if matches!(message, WM_PAINT | WM_PRINTCLIENT) {
        let result = unsafe { DefSubclassProc(window, message, wp, lp) };
        inline.paint(window, wp as Handle);
        return result;
    }
    if inline.mouse(window, message, lp) {
        return 0;
    }
    let owner = unsafe { GetParent(GetParent(window)) };
    let scrolling = matches!(
        message,
        WM_MOUSEWHEEL | WM_VSCROLL | EM_SETSCROLLPOS | EM_SCROLLCARET
    );
    let buffered = scrolling && unsafe { IsWindowVisible(window) } != 0;
    let before = buffered.then(|| transcript_scroll_position(window));
    if buffered {
        // Keep Rich Edit from copying old viewport pixels before the buffered paint.
        painting(window, false);
    }
    let result = if message == WM_MOUSEWHEEL && wp & 0x0c == 0 {
        chrome::scroll_editor_wheel(window, wp);
        0
    } else {
        unsafe { DefSubclassProc(window, message, wp, lp) }
    };
    if matches!(
        message,
        WM_MOUSEWHEEL | WM_VSCROLL | WM_KEYDOWN | EM_SCROLLCARET | WM_SIZE
    ) {
        clamp_transcript_scroll(window);
    }
    if let Some(before) = before {
        painting(window, true);
        let after = transcript_scroll_position(window);
        if (before.x, before.y) != (after.x, after.y) || message == EM_SCROLLCARET {
            repaint(window);
        }
    }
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
        chrome::queue_scroll_sync(owner, window);
        if !scrolling && !inline.is_empty() {
            repaint(window);
        }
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
    draft_preview: Rect,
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
    fn new(width: i32, height: i32, dpi: i32, text_attachment: bool, images: bool) -> Self {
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
        let footer = px(18).min(height / 4);
        let bottom = (height - footer - px(3)).max(header_bottom);
        let target_height = 99 + if text_attachment { 52 } else { 0 } + if images { 86 } else { 0 };
        let compose_height = (bottom - header_bottom)
            .saturating_sub(px(12))
            .clamp(0, px(target_height));
        let compose_top = bottom - compose_height;
        let pad = px(8).min(compose_height / 6).min(inner / 10);
        let actions = px(30).min(compose_height / 2);
        let action_top = bottom - pad - actions;
        let name_height = if text_attachment {
            px(22).min(compose_height / 5)
        } else {
            0
        };
        let body_height = if text_attachment {
            px(30).min(compose_height / 4)
        } else {
            0
        };
        let draft_height = if images {
            px(82).min(
                (compose_height - actions - 3 * pad - px(24) - name_height - body_height).max(0),
            )
        } else {
            0
        };
        let attachments_top = compose_top + pad + draft_height;
        let input_top = attachments_top + name_height + body_height;
        let text_width = (inner - 2 * pad).max(0);
        let reading_height = (compose_top - header_bottom - px(9)).max(0);
        let mode_width = px(91).min(inner / 4);
        let usage_width = px(34).min(text_width / 6);
        let attach_width =
            actions.min((text_width - mode_width - usage_width - actions - 5 * gap).max(0));
        let settings_width =
            (text_width - mode_width - attach_width - usage_width - actions - 5 * gap).max(0);
        let model_width = settings_width * 3 / 5;
        let model_left = left + pad + mode_width + attach_width + 2 * gap;
        let usage_left = right - pad - actions - gap - usage_width;
        let image_menu = if images && !text_attachment {
            px(37).min(text_width / 4)
        } else {
            0
        };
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
                reading_height,
            ),
            draft_preview: Rect::from_size(
                left + pad,
                compose_top + pad,
                (text_width - image_menu - if image_menu > 0 { gap } else { 0 }).max(0),
                draft_height,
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
            attachment_name: if image_menu > 0 {
                Rect::from_size(
                    right - pad - image_menu,
                    compose_top + pad,
                    image_menu,
                    px(23).min(draft_height),
                )
            } else {
                Rect::from_size(left + pad, attachments_top, text_width, name_height)
            },
            attachment_body: Rect::from_size(
                left + pad + px(4),
                attachments_top + name_height,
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
                (inner - 2 * gap).max(0),
                footer,
            ),
            usage: Rect::from_size(usage_left, action_top, usage_width, actions / 2),
            usage_week: Rect::from_size(
                usage_left,
                action_top + actions / 2,
                usage_width,
                actions - actions / 2,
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

pub(in crate::app) fn composer_color(paint: Paint) -> u32 {
    motion::mix(paint.editor_rgb, paint.control_rgb, 0.66)
}

pub(in crate::app) fn paint_button(item: &DrawItem, palette: Paint) {
    let id = item.id as usize;
    let rect = item.rect;
    let dc = item.dc;
    let label = caption(item.window);
    let enabled = item.state & 4 == 0;
    let px = |n| n * palette.dpi / 96;
    let composer = matches!(
        id,
        WRITE | SEND | ATTACH | ATTACHMENTS | MODEL | EFFORT | USAGE | USAGE_WEEK
    );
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
            let percent = unsafe { GetWindowLongW(item.window, USAGE_VALUE) } - 1;
            paint_usage_arc(dc, rect, palette, id == USAGE, percent);
        }
        _ => draw_label(dc, text_rect(3, 3), &label, palette.font, foreground, true),
    }
}

fn paint_usage_arc(dc: Handle, area: Rect, palette: Paint, upper: bool, percent: i32) {
    let (width, height) = (area.width(), area.height());
    let scale = palette.dpi as f32 / 96.0;
    let radius = (10.7 * scale)
        .min(height as f32 - 2.0)
        .min(width as f32 / 2.0 - 2.0);
    if radius <= 0.0 {
        return;
    }
    let start = 0.21;
    let end = std::f32::consts::PI - start;
    let used = start + (end - start) * percent.clamp(0, 100) as f32 / 100.0;
    let accent = if upper {
        palette.foreground
    } else {
        palette.accent
    };
    let half_stroke = 0.9 * scale;
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        let y = if upper { height - 1 - y } else { y } as f32 + 0.5;
        for x in 0..width {
            let x = x as f32 + 0.5 - width as f32 / 2.0;
            let angle = y.atan2(-x);
            let coverage = |tip: f32| {
                let (sin, cos) = angle.clamp(start, tip).sin_cos();
                (half_stroke + 0.5 - (x + radius * cos).hypot(y - radius * sin)).clamp(0.0, 1.0)
            };
            let track = coverage(end);
            let progress = if percent > 0 && track > 0.0 {
                coverage(used) / track
            } else {
                0.0
            };
            let color = motion::mix(palette.thumb_rgb, accent, progress.clamp(0.0, 1.0));
            pixels.extend(
                [16, 8, 0].map(|shift| (((color >> shift) & 255) as f32 * track).round() as u8),
            );
            pixels.push((255.0 * track).round() as u8);
        }
    }
    if let Ok(bitmap) = AlphaBitmap::new(width, height, &pixels) {
        bitmap.draw(dc, area);
    }
}

extern "system" fn input_proc(
    window: Handle,
    msg: u32,
    wp: usize,
    lp: isize,
    _: usize,
    data: usize,
) -> isize {
    let composing = unsafe { &*(data as *const Cell<bool>) };
    match msg {
        0x010d => composing.set(true), // WM_IME_STARTCOMPOSITION
        0x010e | WM_KILLFOCUS => composing.set(false), // WM_IME_ENDCOMPOSITION
        _ => {}
    }
    if msg == 0x0302 // WM_PASTE
        && with_app(|app| app.paste_codex_attachment(window)).unwrap_or(false)
    {
        return 0;
    }
    let owner = unsafe { GetParent(GetParent(window)) };
    if msg == WM_MOUSEWHEEL && wp & 0x0c == 0 {
        chrome::scroll_editor_wheel(window, wp);
        chrome::queue_scroll_sync(owner, window);
        return 0;
    }
    let result = unsafe { DefSubclassProc(window, msg, wp, lp) };
    if matches!(
        msg,
        WM_SIZE | WM_VSCROLL | WM_KEYDOWN | EM_SETSCROLLPOS | EM_SCROLLCARET
    ) {
        chrome::queue_scroll_sync(owner, window);
    }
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
        WM_NOTIFY | WM_DRAWITEM | WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC | WM_CTLCOLORLISTBOX
        | WM_CTLCOLORBTN => send(unsafe { GetParent(window) }, msg, wp, lp),
        _ => unsafe { DefWindowProcW(window, msg, wp, lp) },
    }
}

fn paint_panel(window: Handle, dc: Handle, area: Rect) {
    let Some(palette) = PAINT.get() else {
        return;
    };
    let preview = is_shown(unsafe { GetDlgItem(window, IMAGE_PREVIEW as i32) });
    let g = Geometry::new(
        area.width(),
        area.height(),
        palette.dpi,
        is_shown(unsafe { GetDlgItem(window, ATTACHMENT_TEXT as i32) }),
        preview,
    );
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
