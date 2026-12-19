pub(super) mod markdown;
mod markup;
mod model;

use super::*;
use model::{Entry, Model};

pub(super) const FIRST_MODE: usize = 3200;
pub(super) const LAST_MODE: usize = FIRST_MODE + MAX_EDITOR_PANES * MODES.len() - 1;
pub(super) const TREE: usize = 402;
pub(super) const PRETTY_EDITOR: usize = 403;
pub(super) const EXPAND_ALL: usize = 404;
pub(super) const COLLAPSE_ALL: usize = 405;
const NOTICE: usize = 406;
pub(super) const EDIT_VALUE: usize = 407;
pub(super) const TREE_INPUT: usize = 408;
pub(super) const OPEN_WEB_FIRST: usize = 2600;
pub(super) const OPEN_WEB_LAST: usize = OPEN_WEB_FIRST + MAX_EDITOR_PANES - 1;
pub(super) const READY: u32 = 0x8027;
pub(super) const TOGGLE: u32 = 0x8028;

const LB_SETCOUNT: u32 = 0x01a7;
const LB_GETCURSEL: u32 = 0x0188;
const LB_SETCURSEL: u32 = 0x0186;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ViewMode {
    #[default]
    Raw,
    Pretty,
    Tree,
    Image,
    Markdown,
}

const MODES: [ViewMode; 5] = [
    ViewMode::Raw,
    ViewMode::Pretty,
    ViewMode::Tree,
    ViewMode::Image,
    ViewMode::Markdown,
];

pub(super) const BUTTON_LABELS: [&str; 6] = [
    "ui.source",
    "data.pretty",
    "ui.tree",
    "image.preview",
    "image.preview",
    "ui.open.in.browser",
];

pub(super) fn supports(language: Language, path: Option<&Path>) -> bool {
    matches!(
        language,
        Language::Yaml | Language::Html | Language::Xml | Language::Markdown
    ) || language == Language::Json
        && !path
            .and_then(Path::extension)
            .is_some_and(|ext| ext.eq_ignore_ascii_case("jsonc"))
}

fn supports_svg(doc: &Document) -> bool {
    doc.git_diff.is_none() && doc.path.as_deref().is_some_and(image_view::is_svg)
}

pub(super) fn pane_buttons(
    parent: Handle,
    group: usize,
) -> io::Result<[Handle; BUTTON_LABELS.len()]> {
    let mut buttons = [0; BUTTON_LABELS.len()];
    for (index, key) in BUTTON_LABELS.into_iter().enumerate() {
        let id = if index < MODES.len() {
            FIRST_MODE + group * MODES.len() + index
        } else {
            OPEN_WEB_FIRST + group
        };
        let handle = child(
            parent,
            id,
            "BUTTON",
            i18n::text(key),
            BS_OWNERDRAW | WS_TABSTOP,
        )?;
        chrome::watch_control(handle, true);
        buttons[index] = handle;
    }
    Ok(buttons)
}

fn preview_base(doc: &Document, root: Option<&Path>) -> Option<PathBuf> {
    if doc.language != Language::Markdown || doc.is_preview() {
        return None;
    }
    doc.path
        .as_deref()
        .and_then(Path::parent)
        .or(root)
        .map(Path::to_owned)
}

enum Parsed {
    Structured(Model),
    Markdown(markdown::Preview, bool),
    Pictures(
        std::collections::HashMap<String, markdown::pictures::Picture>,
        bool,
    ),
}

pub(super) struct View {
    mode: ViewMode,
    list: Handle,
    pretty: Handle,
    notice: Handle,
    all: [Handle; 3],
    input: Handle,
    editing: Option<usize>,
    editable: bool,
    pending: Option<mpsc::Receiver<io::Result<Parsed>>>,
    data: Option<Model>,
    markdown: Option<markdown::Preview>,
    preview_ready: bool,
    pretty_edited: bool,
    open: Vec<bool>,
    rows: Vec<usize>,
}

impl View {
    pub(super) fn editing_tree(&self) -> bool {
        self.editing.is_some()
    }

    fn new(parent: Handle, settings: &Settings, editable: bool) -> io::Result<Self> {
        let mut controls = Vec::new();
        let mut create = |id, class: &str, text: &str, style| {
            let control = child(parent, id, class, text, style)?;
            controls.push(control);
            Ok::<_, io::Error>(control)
        };
        let result = (|| {
            let list = create(
                TREE,
                "LISTBOX",
                "",
                LBS_NOTIFY
                    | LBS_OWNERDRAWFIXED
                    | LBS_NOINTEGRALHEIGHT
                    | LBS_DISABLENOSCROLL
                    | 0x2000
                    | WS_TABSTOP
                    | WS_VSCROLL,
            )?;
            chrome::watch_control(list, false);
            let pretty = create(
                PRETTY_EDITOR,
                "RICHEDIT50W",
                "",
                WS_TABSTOP
                    | WS_HSCROLL
                    | WS_VSCROLL
                    | ES_MULTILINE
                    | ES_NOHIDESEL
                    | ES_AUTOHSCROLL
                    | ES_AUTOVSCROLL
                    | ES_DISABLENOSCROLL,
            )?;
            chrome::watch_control(pretty, false);
            send(pretty, EM_EXLIMITTEXT, 0, 32 * 1024 * 1024);
            send(pretty, EM_SETREADONLY, 1, 0);
            send(
                pretty,
                EM_SETEVENTMASK,
                0,
                ENM_SCROLL | ENM_CHANGE | markdown::ENM_LINK,
            );
            markdown::enable_links(pretty);
            let notice = create(NOTICE, "STATIC", "", SS_NOPREFIX | SS_CENTERIMAGE)?;
            let expand = create(
                EXPAND_ALL,
                "BUTTON",
                crate::i18n::text("ui.expand.all"),
                BS_OWNERDRAW | WS_TABSTOP,
            )?;
            let collapse = create(
                COLLAPSE_ALL,
                "BUTTON",
                crate::i18n::text("ui.collapse.all"),
                BS_OWNERDRAW | WS_TABSTOP,
            )?;
            let edit = create(
                EDIT_VALUE,
                "BUTTON",
                i18n::text("data.edit.value"),
                BS_OWNERDRAW | WS_TABSTOP,
            )?;
            let input = create(
                TREE_INPUT,
                "EDIT",
                "",
                WS_TABSTOP | WS_BORDER | ES_MULTILINE | ES_AUTOVSCROLL | ES_AUTOHSCROLL,
            )?;
            send(input, 0x00c5, model::MAX_INPUT, 0); // EM_SETLIMITTEXT
            for button in [expand, collapse, edit] {
                chrome::watch_control(button, true);
            }
            Ok::<Self, io::Error>(Self {
                mode: ViewMode::Raw,
                list,
                pretty,
                notice,
                all: [expand, collapse, edit],
                input,
                editing: None,
                editable,
                pending: None,
                data: None,
                markdown: None,
                preview_ready: false,
                pretty_edited: false,
                open: Vec::new(),
                rows: Vec::new(),
            })
        })();
        match result {
            Ok(view) => {
                view.apply_style(settings);
                Ok(view)
            }
            Err(error) => {
                for control in controls {
                    unsafe {
                        DestroyWindow(control);
                    }
                }
                Err(error)
            }
        }
    }

    pub fn mode(&self) -> ViewMode {
        self.mode
    }

    pub fn edited_pretty(&self) -> Option<Handle> {
        self.pretty_edited.then_some(self.pretty)
    }

    pub fn apply_style(&self, settings: &Settings) {
        let Some(palette) = PAINT.get() else {
            return;
        };
        send(
            self.list,
            LB_SETITEMHEIGHT,
            0,
            (24 * palette.dpi / 96) as isize,
        );
        for handle in [self.list, self.notice, self.input]
            .into_iter()
            .chain(self.all)
        {
            set_font(handle, palette.font);
            repaint(handle);
        }
        for (button, key) in
            self.all
                .into_iter()
                .zip(["ui.expand.all", "ui.collapse.all", "data.edit.value"])
        {
            title(button, i18n::text(key));
        }
        send(
            self.pretty,
            EM_SETBKGNDCOLOR,
            0,
            palette.editor_rgb as isize,
        );
        if let Some(markdown) = &self.markdown {
            let _ = markdown.show(self.pretty, palette);
            repaint(self.pretty);
            return;
        }
        send(
            self.pretty,
            EM_SETTARGETDEVICE,
            0,
            isize::from(!settings.wrap),
        );
        swatches::invalidate(self.pretty);
        let font = Some((settings.font.as_str(), settings.points));
        char_format(self.pretty, 4, palette.foreground, None, font);
        char_format(self.pretty, 0, palette.foreground, None, font);
        repaint(self.pretty);
    }

    pub fn layout(&self, area: Option<Rect>, dpi: i32) {
        let active = area.is_some() && self.mode != ViewMode::Raw;
        let tree = active && self.mode == ViewMode::Tree && self.data.is_some();
        let pretty = active && self.pretty_editor().is_some();
        let message = active && !tree && !pretty;
        if let Some(area) = area.filter(|_| active) {
            let px = |n: i32| n * dpi / 96;
            if tree {
                let toolbar = px(34).min(area.height());
                let count = if self.editable { 3 } else { 2 };
                let width = px(105).min((area.width() - px(6) * (count + 1)).max(0) / count);
                for (index, button) in self.all.into_iter().enumerate() {
                    place(
                        button,
                        area.left + px(6) + index as i32 * (width + px(6)),
                        area.top + px(4),
                        width,
                        toolbar - px(8),
                    );
                }
                place(
                    self.list,
                    area.left,
                    area.top + toolbar,
                    area.width(),
                    area.height() - toolbar,
                );
            } else if pretty {
                place(
                    self.pretty,
                    area.left + px(8),
                    area.top + px(5),
                    area.width() - px(8),
                    area.height() - px(5),
                );
            } else {
                place(
                    self.notice,
                    area.left + px(12),
                    area.top + px(3),
                    area.width() - px(18),
                    px(34).min(area.height()),
                );
            }
        }
        show(self.list, tree);
        show(self.pretty, pretty);
        show(self.notice, message);
        if !tree {
            show(self.input, false);
        }
        for (index, button) in self.all.into_iter().enumerate() {
            show(button, tree && (index != 2 || self.editable));
        }
    }

    pub fn focus(&self) -> Option<Handle> {
        match self.mode {
            ViewMode::Raw => None,
            ViewMode::Pretty | ViewMode::Markdown => self.pretty_editor(),
            ViewMode::Tree if self.data.is_some() => Some(if is_shown(self.input) {
                self.input
            } else {
                self.list
            }),
            _ => None,
        }
    }

    pub fn pretty_editor(&self) -> Option<Handle> {
        (matches!(self.mode, ViewMode::Pretty | ViewMode::Markdown) && self.preview_ready)
            .then_some(self.pretty)
    }

    pub(super) fn tree_list(&self) -> Option<Handle> {
        (self.mode == ViewMode::Tree && self.data.is_some()).then_some(self.list)
    }

    fn owns(&self, handle: Handle) -> bool {
        self.list == handle
            || self.pretty == handle
            || self.input == handle
            || self.all.contains(&handle)
    }

    pub fn keyboard_controls(&self) -> impl Iterator<Item = Handle> {
        self.all
            .into_iter()
            .chain(self.focus())
            .chain((self.editing.is_some()).then_some(self.list))
    }

    fn start(
        &mut self,
        window: Handle,
        editor: Handle,
        language: Language,
        base: Option<PathBuf>,
    ) -> io::Result<()> {
        if self.pending.is_some() || self.data.is_some() || self.markdown.is_some() {
            return Ok(());
        }
        let markdown = language == Language::Markdown;
        if editor_size(editor) > model::MAX_INPUT {
            title(
                self.notice,
                i18n::text(if markdown {
                    "markdown.too_large"
                } else {
                    "ui.structured.views.are.available.for.documents.up"
                }),
            );
            return Ok(());
        }
        let text = editor_text(editor);
        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("maker-structured-view".into())
            .spawn(move || {
                let deliver = |result| {
                    tx.send(result).is_ok()
                        && unsafe { PostMessageW(window, READY, editor as usize, 0) != 0 }
                };
                if !markdown {
                    deliver(model::parse(&text, language).map(Parsed::Structured));
                    return;
                }
                match markdown::Preview::parse(&text) {
                    Ok(preview) => {
                        let sources = preview.sources();
                        let load = base.is_some() && !sources.is_empty();
                        if deliver(Ok(Parsed::Markdown(preview, load)))
                            && load
                            && let Some(base) = base
                        {
                            markdown::pictures::load(sources, &base, |pictures, done| {
                                deliver(Ok(Parsed::Pictures(pictures, done)))
                            });
                        }
                    }
                    Err(error) => {
                        deliver(Err(error));
                    }
                }
            })?;
        self.pending = Some(rx);
        title(
            self.notice,
            i18n::text(if markdown {
                "markdown.loading"
            } else {
                "ui.reading.document.structure"
            }),
        );
        Ok(())
    }

    fn receive(&mut self, settings: &Settings) -> Option<io::Result<()>> {
        let parsed = self.pending.as_ref()?.try_recv().ok()?;
        if !matches!(
            parsed,
            Ok(Parsed::Markdown(_, true) | Parsed::Pictures(_, false))
        ) {
            self.pending = None;
        }
        Some(parsed.and_then(|parsed| {
            match parsed {
                Parsed::Structured(model) => {
                    self.open = vec![false; model.entries.len()];
                    for &root in &model.roots {
                        self.open[root] = true;
                    }
                    self.data = Some(model);
                    self.rebuild(None, 0);
                }
                Parsed::Markdown(markdown, _) => self.markdown = Some(markdown),
                Parsed::Pictures(pictures, _) => {
                    if !pictures.is_empty()
                        && let Some(preview) = &mut self.markdown
                    {
                        preview.pictures.extend(pictures);
                        self.preview_ready = false;
                    }
                }
            }
            self.prepare(settings)
        }))
    }

    fn prepare(&mut self, settings: &Settings) -> io::Result<()> {
        if self.preview_ready {
            return Ok(());
        }
        if self.mode == ViewMode::Markdown {
            if let (Some(markdown), Some(palette)) = (&self.markdown, PAINT.get()) {
                markdown.show(self.pretty, palette)?;
                self.preview_ready = true;
            }
            return Ok(());
        }
        if self.mode != ViewMode::Pretty {
            return Ok(());
        }
        if let Some(model) = &self.data {
            if let Some(text) = &model.pretty {
                swatches::enable(self.pretty);
                set_editor_text(self.pretty, text);
                select(self.pretty, 0, 0);
                self.preview_ready = true;
                self.apply_style(settings);
                send(self.pretty, EM_SETREADONLY, usize::from(!self.editable), 0);
                send(self.pretty, EM_EMPTYUNDOBUFFER, 0, 0);
                send(self.pretty, EM_SETMODIFY, 0, 0);
            } else {
                title(
                    self.notice,
                    crate::i18n::text("ui.the.formatted.text.is.too.large.use"),
                );
            }
        }
        Ok(())
    }

    fn rebuild(&mut self, selected_node: Option<usize>, top: usize) {
        let Some(model) = &self.data else {
            return;
        };
        self.rows.clear();
        let mut index = 0;
        while index < model.entries.len() {
            self.rows.push(index);
            index = if self.open[index] {
                index + 1
            } else {
                model.entries[index].end
            };
        }
        chrome::reset_file_motion(self.list);
        send(self.list, LB_SETCOUNT, self.rows.len(), 0);
        let index = selected_node
            .and_then(|node| self.rows.binary_search(&node).ok())
            .unwrap_or(0);
        send(self.list, LB_SETCURSEL, index, 0);
        send(
            self.list,
            LB_SETTOPINDEX,
            top.min(self.rows.len().saturating_sub(1)),
            0,
        );
        repaint(self.list);
    }

    fn selected(&self) -> Option<(usize, usize)> {
        let row = usize::try_from(send(self.list, LB_GETCURSEL, 0, 0)).ok()?;
        Some((row, *self.rows.get(row)?))
    }

    fn edited_row(&self) -> Option<usize> {
        self.rows.binary_search(&self.editing?).ok()
    }

    fn reveal_edited_row(&mut self) {
        if self.edited_row().is_none()
            && let Some((id, data)) = self.editing.zip(self.data.as_ref())
        {
            let mut parent = data.entries[id].parent;
            while let Some(index) = parent {
                self.open[index] = true;
                parent = data.entries[index].parent;
            }
            let top = send(self.list, LB_GETTOPINDEX, 0, 0).max(0) as usize;
            self.rebuild(Some(id), top);
        }
        if let Some(row) = self.edited_row() {
            send(self.list, LB_SETCURSEL, row, 0);
            reveal_list_row(self.list, row);
        }
    }

    fn row_edit_rect(&self, parent: Handle, dpi: i32) -> Option<Rect> {
        let item = list_item_rect(self.list, self.edited_row()?)?;
        let viewport = bounds(self.list);
        if item.top < viewport.top || item.bottom > viewport.bottom {
            return None;
        }
        let entry = self.data.as_ref()?.entries.get(self.editing?)?;
        let (_, _, value) = row_columns(item, entry, dpi);
        let left = (value.left - 3 * dpi / 96).max(viewport.left);
        let right = value.right.min(viewport.right);
        if right - left < 20 * dpi / 96 {
            return None;
        }
        let lines = send(self.input, EM_GETLINECOUNT, 0, 0).clamp(1, 4) as i32;
        let height = (item.height() * lines).min(viewport.bottom - item.top) - 2;
        let origin = map_point(
            self.list,
            parent,
            Point {
                x: left,
                y: item.top + 1,
            },
        );
        Some(Rect::from_size(origin.x, origin.y, right - left, height))
    }

    fn layout_row_edit(&self, parent: Handle, dpi: i32) {
        if let Some(area) = is_shown(self.list)
            .then(|| self.row_edit_rect(parent, dpi))
            .flatten()
        {
            if !is_shown(self.input) || relative_rect(self.input, parent) != area {
                show_overlay(self.input, area);
            }
        } else {
            if unsafe { GetFocus() } == self.input && is_shown(self.list) {
                unsafe { SetFocus(self.list) };
            }
            show(self.input, false);
        }
    }

    fn toggle(&mut self, row: usize, key: i32) {
        let Some(model) = &self.data else {
            return;
        };
        let Some(&id) = self.rows.get(row) else {
            return;
        };
        let node = &model.entries[id];
        let current = self.open[id];
        if node.expandable(id)
            && (key == 13 || (key == 0x25 && current) || (key == 0x27 && !current))
        {
            self.open[id] = !current;
            let top = send(self.list, LB_GETTOPINDEX, 0, 0).max(0) as usize;
            self.rebuild(Some(id), top);
        } else if key == 0x27 && current && node.expandable(id) {
            send(self.list, LB_SETCURSEL, row + 1, 0);
        } else if key == 0x25
            && let Some(parent) = node.parent
            && let Ok(row) = self.rows.binary_search(&parent)
        {
            send(self.list, LB_SETCURSEL, row, 0);
        }
    }

    fn paint_row(&self, item: &DrawItem, palette: Paint) {
        let px = |n| n * palette.dpi / 96;
        let active = item.state & 1 != 0;
        let color = if active {
            palette.selected_rgb
        } else {
            palette.editor_rgb
        };
        let hover = motion::value(
            motion::Key::item(item.window, item.item as usize, motion::Effect::Hover),
            chrome::row_is_hovered(item.window, item.item as usize),
        );
        let color = motion::mix(color, palette.control_rgb, hover);
        fill_color(item.dc, item.rect, color);
        let Some((&index, model)) = self.rows.get(item.item as usize).zip(self.data.as_ref())
        else {
            return;
        };
        let node = &model.entries[index];
        let (start, key, value) = row_columns(item.rect, node, palette.dpi);
        if node.expandable(index) {
            chrome::chevron(
                item.dc,
                Point {
                    x: start + px(7),
                    y: (item.rect.top + item.rect.bottom) / 2,
                },
                px(4),
                f32::from(self.open[index]),
                palette.accent,
            );
        }
        if !node.key.is_empty() {
            draw_label(
                item.dc,
                key,
                &node.key,
                palette.font,
                palette.foreground,
                false,
            );
        }
        draw_label(
            item.dc,
            value,
            &node.value,
            palette.font,
            palette.highlight(node.color),
            false,
        );
    }
}

fn row_columns(row: Rect, entry: &Entry, dpi: i32) -> (i32, Rect, Rect) {
    let px = |n| n * dpi / 96;
    let indent = (px(14) * entry.depth as i32).min(row.width() / 2);
    let start = row.left + px(10) + indent;
    let key_left = start + px(21);
    let available = (row.right - key_left).max(0);
    let value_left = if entry.key.is_empty() {
        key_left
    } else {
        let key_width = px(12)
            + entry
                .key
                .chars()
                .map(|ch| px(if ch.is_ascii() { 7 } else { 13 }))
                .sum::<i32>();
        key_left + key_width.min(available * 2 / 3)
    };
    (
        start,
        Rect {
            left: key_left,
            right: value_left - px(6),
            ..row
        },
        Rect {
            left: value_left,
            right: row.right - px(6),
            ..row
        },
    )
}

impl Drop for View {
    fn drop(&mut self) {
        for control in [self.list, self.pretty, self.notice, self.input]
            .into_iter()
            .chain(self.all)
        {
            unsafe {
                DestroyWindow(control);
            }
        }
    }
}

impl App {
    pub(super) fn refresh_external_data_view(&mut self, index: usize) {
        let doc = &mut self.documents[index];
        let base = preview_base(doc, self.root.as_deref());
        if let Some(view) = &mut doc.data_view {
            view.data = None;
            view.markdown = None;
            view.pending = None;
            view.preview_ready = false;
            if view.mode != ViewMode::Raw
                && let Err(error) = view
                    .start(self.window, doc.editor, doc.language, base)
                    .and_then(|()| view.prepare(&self.settings))
            {
                title(view.notice, &error.to_string());
            }
        }
        if let Some(view) = &mut doc.image {
            view.reload_external_svg();
        }
    }

    fn replace_structured_source(&mut self, index: usize, text: &str) {
        let editor = self.documents[index].editor;
        let previous = selection(editor);
        let mut scroll = Point::default();
        send(editor, EM_GETSCROLLPOS, 0, &mut scroll as *mut _ as isize);
        self.invalidate_editor_styles(editor);
        send(editor, EM_STOPGROUPTYPING, 0, 0);
        select(editor, 0, -1);
        replace_selection(editor, text);
        send(editor, EM_STOPGROUPTYPING, 0, 0);
        select(editor, previous.start, previous.end);
        send(editor, EM_SETSCROLLPOS, 0, &scroll as *const _ as isize);
        self.record_text_edit(index);
    }

    pub(super) fn pretty_changed(&mut self, sender: Handle) {
        let Some(index) = self.documents.iter().position(|doc| {
            doc.data_view.as_ref().is_some_and(|view| {
                view.pretty == sender
                    && view.editable
                    && view.mode == ViewMode::Pretty
                    && view.preview_ready
            })
        }) else {
            return;
        };
        let doc = &mut self.documents[index];
        let view = doc.data_view.as_mut().unwrap();
        let current = editor_text(sender);
        let baseline = view.data.as_ref().and_then(|data| data.pretty.as_deref());
        view.pretty_edited = baseline != Some(current.as_str())
            && (editor_size(sender) != editor_size(doc.editor)
                || current != editor_text(doc.editor));
        doc.revision = doc.revision.wrapping_add(1);
        self.update_document_dirty(index);
        self.queue_session_save();
    }

    pub(super) fn sync_pretty_to_source(&mut self, index: usize) {
        let doc = &self.documents[index];
        let Some(view) = doc.data_view.as_ref().filter(|view| view.pretty_edited) else {
            return;
        };
        let text = editor_text(view.pretty);
        let baseline = view.data.as_ref().and_then(|data| data.pretty.as_deref());
        let changed = baseline != Some(text.as_str()) && text != editor_text(doc.editor);
        let view = self.documents[index].data_view.as_mut().unwrap();
        view.pretty_edited = false;
        if changed {
            view.data = None;
            view.pending = None;
            self.replace_structured_source(index, &text);
        } else {
            self.update_document_dirty(index);
        }
    }

    pub(super) fn start_tree_edit(
        &mut self,
        list: Handle,
        row: usize,
        allow_container: bool,
    ) -> bool {
        let Some(index) = self.documents.iter().position(|doc| {
            doc.data_view
                .as_ref()
                .is_some_and(|view| view.list == list && view.editable)
        }) else {
            return false;
        };
        self.data_view_focus(list);
        let doc = &mut self.documents[index];
        let view = doc.data_view.as_mut().unwrap();
        let starting = view.editing.is_none();
        if starting {
            let Some((&id, model)) = view.rows.get(row).zip(view.data.as_ref()) else {
                return false;
            };
            if model.entries[id].expandable(id) && !allow_container {
                return false;
            }
            let Some(edit) = model.entries[id].edit.as_ref() else {
                return false;
            };
            let source = editor_text(doc.editor);
            title(view.input, &edit.input(&source).replace('\n', "\r\n"));
            view.editing = Some(id);
        }
        view.reveal_edited_row();
        view.layout_row_edit(self.window, self.dpi);
        let input = view.input;
        if !is_shown(input) {
            if starting {
                view.editing = None;
            }
            self.report(i18n::text("data.edit.no_space"));
            return true;
        }
        self.report(i18n::text("data.edit.hint"));
        unsafe { SetFocus(input) };
        if starting {
            send(input, 0x00b1, 0, -1); // EM_SETSEL
        }
        true
    }

    pub(super) fn edit_selected_tree_value(&mut self, button: Handle) {
        self.data_view_focus(button);
        if let Some((list, row)) = self
            .active
            .and_then(|index| self.documents[index].data_view.as_ref())
            .and_then(|view| view.selected().map(|(row, _)| (view.list, row)))
            && !self.start_tree_edit(list, row, true)
        {
            self.report(i18n::text("data.edit.select_value"));
        }
    }

    pub(super) fn commit_tree_edit(&mut self, index: usize) -> io::Result<()> {
        let doc = &self.documents[index];
        let Some((view, id)) = doc
            .data_view
            .as_ref()
            .and_then(|view| view.editing.map(|id| (view, id)))
        else {
            return Ok(());
        };
        let source = editor_text(doc.editor);
        let input = caption(view.input).replace("\r\n", "\n");
        let edit = view
            .data
            .as_ref()
            .and_then(|data| data.entries.get(id))
            .and_then(|entry| entry.edit.as_ref())
            .ok_or_else(|| io::Error::other(i18n::text("data.edit.missing")))?;
        if input != edit.input(&source) {
            let text = edit.apply(&source, &input)?;
            let data = model::parse(&text, doc.language)?;
            let previous_end = (doc.language == Language::Json)
                .then(|| view.data.as_ref().unwrap().entries[id].end);
            let list = view.list;
            let top = send(list, LB_GETTOPINDEX, 0, 0).max(0) as usize;
            let view = self.documents[index].data_view.as_mut().unwrap();
            view.preview_ready = false;
            if let Some(end) = previous_end {
                let count = data.entries[id].end - (id + 1);
                view.open
                    .splice(id + 1..end, std::iter::repeat_n(false, count));
            }
            view.open.resize(data.entries.len(), false);
            view.data = Some(data);
            view.rebuild(Some(id), top);
            self.replace_structured_source(index, &text);
        }
        self.finish_tree_edit(index);
        Ok(())
    }

    fn finish_tree_edit(&mut self, index: usize) {
        let view = self.documents[index].data_view.as_mut().unwrap();
        view.editing = None;
        view.layout_row_edit(self.window, self.dpi);
        if self.active == Some(index) {
            self.report("");
        }
    }

    pub(super) fn layout_data_buttons(&self, group: usize, area: Rect, visible: bool) -> i32 {
        let doc = self
            .group_document(group)
            .map(|index| &self.documents[index])
            .filter(|doc| {
                doc.browser.is_none()
                    && !doc.is_raster()
                    && doc.pdf().is_none()
                    && supports(doc.language, doc.path.as_deref())
            });
        let markdown = doc.is_some_and(|doc| doc.language == Language::Markdown);
        let structured = doc.is_some() && !markdown;
        let svg = doc.is_some_and(supports_svg);
        let web = doc.is_some_and(|doc| {
            doc.language == Language::Html && (doc.path.is_some() || doc.response_url.is_some())
        });
        let buttons = [
            (48, doc.is_some()),
            (88, structured),
            (45, structured),
            (80, svg),
            (80, markdown),
            (130, web),
        ];
        let count = buttons
            .iter()
            .filter(|(_, enabled)| *enabled)
            .count()
            .max(1) as i32;
        let margin = self.px(5).min(area.width());
        let max_width = (area.width() - margin) / count;
        let mut x = area.right - margin;
        for (index, (width, enabled)) in buttons.into_iter().enumerate().rev() {
            let button = self.editor_panes[group].data_buttons[index];
            let show_button = visible && doc.is_some() && max_width > 0 && enabled;
            if show_button {
                let width = self.px(width).min(max_width);
                x -= width;
                place(button, x, area.top + 1, width, area.height() - 2);
            }
            show(button, show_button);
        }
        if doc.is_some() {
            x - area.left
        } else {
            area.width()
        }
    }

    pub(super) fn open_markup_in_browser(&self, group: usize) -> io::Result<()> {
        let Some(doc) = self
            .group_document(group)
            .map(|index| &self.documents[index])
        else {
            return Ok(());
        };
        if doc.language == Language::Html {
            if let Some(url) = doc
                .response_url
                .as_deref()
                .filter(|url| browser::is_url(url))
            {
                shell_open(self.window, OsStr::new(url))?;
            } else if let Some(path) = doc.path.as_deref().filter(|path| path.is_file()) {
                open_html_file(self.window, path)?;
            }
        }
        Ok(())
    }

    pub(super) fn data_mode_selected(&self, id: usize) -> bool {
        let slot = id - FIRST_MODE;
        self.group_document(slot / MODES.len())
            .is_some_and(|index| self.documents[index].data_mode() == MODES[slot % MODES.len()])
    }

    pub(super) fn change_data_mode(&mut self, id: usize) -> io::Result<()> {
        let slot = id - FIRST_MODE;
        let Some(index) = self.group_document(slot / MODES.len()) else {
            return Ok(());
        };
        self.change_document_data_mode(index, MODES[slot % MODES.len()])
    }

    pub(super) fn change_document_data_mode(
        &mut self,
        index: usize,
        mode: ViewMode,
    ) -> io::Result<()> {
        let doc = &self.documents[index];
        if doc.browser.is_some()
            || doc.is_raster()
            || doc.pdf().is_some()
            || !supports(doc.language, doc.path.as_deref())
        {
            return Ok(());
        }
        if mode == ViewMode::Image && !supports_svg(doc) {
            return Ok(());
        }
        if mode != ViewMode::Raw
            && (mode == ViewMode::Markdown) != (doc.language == Language::Markdown)
        {
            return Ok(());
        }
        if doc.data_mode() != mode {
            self.commit_tree_edit(index)?;
            self.sync_pretty_to_source(index);
        } else if mode == ViewMode::Pretty
            && doc
                .data_view
                .as_ref()
                .is_some_and(|view| view.preview_ready)
        {
            self.activate(index, true);
            return Ok(());
        }
        self.dismiss_completion();
        let doc = &mut self.documents[index];
        if mode == ViewMode::Image {
            if doc.image.is_none() {
                doc.image = Some(image_view::View::svg(self.window)?);
            }
            if let Some(view) = &mut doc.data_view {
                view.mode = ViewMode::Raw;
            }
        } else {
            if mode != ViewMode::Raw && doc.data_view.is_none() {
                doc.data_view = Some(View::new(
                    self.window,
                    &self.settings,
                    !doc.is_preview() && doc.language != Language::Markdown,
                )?);
            }
            let base = preview_base(doc, self.root.as_deref());
            if let Some(view) = doc.data_view.as_mut() {
                if mode != ViewMode::Raw {
                    view.start(self.window, doc.editor, doc.language, base)?;
                }
                let previous = std::mem::replace(&mut view.mode, mode);
                if mode != ViewMode::Raw
                    && let Err(error) = view.prepare(&self.settings)
                {
                    view.mode = previous;
                    return Err(error);
                }
            }
            doc.image = None;
        }
        self.activate(index, true);
        self.redraw_terminal();
        for pane in &self.editor_panes {
            for button in pane.data_buttons {
                repaint(button);
            }
        }
        Ok(())
    }

    pub(super) fn complete_data_view(&mut self, editor: Handle) {
        let Some(index) = self.documents.iter().position(|doc| doc.editor == editor) else {
            return;
        };
        let Some(view) = &mut self.documents[index].data_view else {
            return;
        };
        let Some(result) = view.receive(&self.settings) else {
            return;
        };
        if let Err(error) = result {
            let message = crate::i18n::message(
                "ui.could.not.read.the.structure",
                &[(error.to_string().replace('\n', " ")).to_string()],
            );
            title(view.notice, &message);
            self.report(&message);
        }
        let group = self.documents[index].group;
        if self.group_document(group) != Some(index) {
            return;
        }
        self.layout();
        if self.active == Some(index)
            && self.documents[index].data_mode() != ViewMode::Raw
            && self
                .editor_panes
                .iter()
                .flat_map(|pane| pane.data_buttons)
                .any(|button| button == unsafe { GetFocus() })
        {
            self.focus_editor();
        }
        self.redraw_terminal();
    }

    pub(super) fn layout_data_panels(&self) {
        for (index, doc) in self.documents.iter().enumerate() {
            if let Some(view) = &doc.data_view {
                let visible = self.group_document(doc.group) == Some(index);
                let area = visible.then(|| self.pane_content(doc.group));
                view.layout(area, self.dpi);
                if !self.layout_resizing
                    && view.mode == ViewMode::Markdown
                    && let (Some(area), Some(preview), Some(palette)) =
                        (area, &view.markdown, PAINT.get())
                {
                    preview.fit(view.pretty, area.width() - self.px(8), palette);
                }
            }
        }
    }

    pub(super) fn layout_tree_edits(&self, control: Option<Handle>) {
        for view in self
            .documents
            .iter()
            .filter_map(|doc| doc.data_view.as_ref())
        {
            if view.editing.is_some()
                && control.is_none_or(|handle| handle == view.list || handle == view.input)
            {
                view.layout_row_edit(self.window, self.dpi);
            }
        }
    }

    pub(super) fn data_view_focus(&mut self, handle: Handle) {
        if let Some(index) = self
            .documents
            .iter()
            .position(|doc| doc.data_view.as_ref().is_some_and(|view| view.owns(handle)))
            && self.active != Some(index)
        {
            self.activate(index, false);
        }
    }

    pub(super) fn toggle_data_row(&mut self, handle: Handle, row: usize) {
        if let Some(view) = self
            .documents
            .iter_mut()
            .filter_map(|doc| doc.data_view.as_mut())
            .find(|view| view.list == handle)
        {
            view.toggle(row, 13);
            view.layout_row_edit(self.window, self.dpi);
        }
    }

    pub(super) fn keyboard_data_view(
        &mut self,
        handle: Handle,
        key: i32,
        modifiers: KeyModifiers,
    ) -> bool {
        let KeyModifiers { ctrl, shift, alt } = modifiers;
        if ctrl
            && !alt
            && matches!(key, 0x59 | 0x5a)
            && self.documents.iter().any(|doc| {
                doc.data_view.as_ref().is_some_and(|view| {
                    view.pretty == handle
                        && view.editable
                        && view.mode == ViewMode::Pretty
                        && view.preview_ready
                })
            })
        {
            let undo = key == 0x5a && !shift;
            send(handle, if undo { EM_UNDO } else { EM_REDO }, 0, 0);
            self.pretty_changed(handle);
            return true;
        }
        if let Some(index) = self.documents.iter().position(|doc| {
            doc.data_view.as_ref().is_some_and(|view| {
                view.input == handle || key == 0x1b && view.list == handle && view.editing.is_some()
            })
        }) {
            match key {
                13 if !shift => {
                    if let Err(error) = self.commit_tree_edit(index) {
                        self.report(&error.to_string());
                        return true;
                    }
                }
                0x1b => {
                    self.finish_tree_edit(index);
                }
                _ => return false,
            }
            self.focus_editor();
            return true;
        }
        if !matches!(key, 13 | 0x25 | 0x27 | 0x71) {
            return false;
        }
        if key == 0x71
            && let Some(row) = self
                .documents
                .iter()
                .filter_map(|doc| doc.data_view.as_ref())
                .find(|view| view.list == handle)
                .and_then(|view| view.selected().map(|(row, _)| row))
        {
            return self.start_tree_edit(handle, row, true);
        }
        let Some(view) = self
            .documents
            .iter_mut()
            .filter_map(|doc| doc.data_view.as_mut())
            .find(|view| view.list == handle)
        else {
            return false;
        };
        if let Some((row, _)) = view.selected() {
            view.toggle(row, key);
            view.layout_row_edit(self.window, self.dpi);
        }
        true
    }

    pub(super) fn expand_data_view(&mut self, sender: Handle, open: bool) {
        self.data_view_focus(sender);
        if let Some(view) = self
            .active
            .and_then(|index| self.documents[index].data_view.as_mut())
        {
            view.open.fill(open);
            view.rebuild(None, 0);
            view.layout_row_edit(self.window, self.dpi);
            unsafe {
                SetFocus(view.list);
            }
        }
    }

    pub(super) fn paint_data_row(&self, item: &DrawItem, palette: Paint) {
        if let Some(view) = self
            .documents
            .iter()
            .filter_map(|doc| doc.data_view.as_ref())
            .find(|view| view.list == item.window)
        {
            view.paint_row(item, palette);
        } else {
            fill(item.dc, item.rect, palette.background);
        }
    }

    #[cfg(test)]
    pub(super) fn verify_editable_data_views(&mut self) -> io::Result<()> {
        let path =
            std::env::temp_dir().join(format!("maker-structured-edit-{}.json", std::process::id()));
        let rows = (0..75)
            .map(|i| format!(r#""row{i}":0"#))
            .collect::<Vec<_>>()
            .join(",");
        let source = format!(r#"{{"count":1,"keep":"한글",{rows}}}"#);
        fs::write(&path, &source)?;
        self.open_path(&path)?;
        let index = self.active.unwrap();
        let editor = self.documents[index].editor;
        let wait_for = |app: &mut App, mode: ViewMode| -> io::Result<Handle> {
            app.change_document_data_mode(index, mode)?;
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                app.complete_data_view(editor);
                if let Some(handle) = app.documents[index]
                    .data_view
                    .as_ref()
                    .and_then(View::focus)
                {
                    return Ok(handle);
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "data view was not ready"
                );
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        let pretty = wait_for(self, ViewMode::Pretty)?;
        self.change_document_data_mode(index, ViewMode::Raw)?;
        assert_eq!(editor_text(editor), source);
        assert!(!self.documents[index].modified());
        wait_for(self, ViewMode::Pretty)?;

        let change_pretty = |app: &mut App, control, old: char, new: &str| {
            let text = editor_text(control);
            let off = crate::text::wide_offset(&text, text.find(old).unwrap());
            select(control, off, off + 1);
            replace_selection(control, new);
            app.pretty_changed(control);
        };
        change_pretty(self, pretty, '1', "2");
        assert_eq!(self.documents[index].content_editor(), pretty);
        assert!(self.documents[index].modified());
        assert!(editor_text(pretty).contains("\"count\": 2"));

        let list = wait_for(self, ViewMode::Tree)?;
        assert!(editor_text(editor).contains("\"count\": 2"));
        let list_rect = relative_rect(list, self.window);
        let track = self.search_scrollbar(self.documents[index].group);
        assert!(is_shown(track));
        assert_eq!(relative_rect(track, self.window).right, list_rect.right);
        assert!(self.start_tree_edit(list, 1, false));
        let input = self.documents[index].data_view.as_ref().unwrap().input;
        assert_eq!(caption(input), "2");
        let row = list_item_rect(list, 1).unwrap();
        let value = relative_rect(input, self.window);
        assert!(relative_rect(list, self.window) == list_rect);
        assert_eq!(value.top, list_rect.top + row.top + 1);
        assert!(value.left > list_rect.left + self.px(50));
        assert_eq!(value.height(), row.height() - 2);
        title(input, "[\r\n42\r\n]");
        self.layout_tree_edits(Some(input));
        let multiline = relative_rect(input, self.window);
        assert_eq!(multiline.top, value.top);
        assert!(multiline.height() > value.height());
        title(input, "]");
        send(list, LB_SETTOPINDEX, 30, 0);
        self.redraw_scroll_position(list);
        assert!(is_shown(track));
        assert!(!is_shown(input));
        assert!(self.start_tree_edit(list, 1, false));
        assert!(is_shown(input));
        assert_eq!(caption(input), "]");
        assert!(self.commit_tree_edit(index).is_err());
        assert!(editor_text(editor).contains("\"count\": 2"));
        title(input, "42");
        self.commit_tree_edit(index)?;
        assert!(editor_text(editor).contains("\"count\": 42"));
        assert!(!is_shown(input));

        let pretty = wait_for(self, ViewMode::Pretty)?;
        change_pretty(self, pretty, '4', "7");
        assert!(self.save_document(index, false)?);
        assert!(!self.documents[index].modified());
        assert!(fs::read_to_string(&path)?.contains("\"count\": 72"));
        assert_ne!(send(pretty, EM_UNDO, 0, 0), 0);
        self.pretty_changed(pretty);
        assert!(self.documents[index].modified());
        assert_ne!(send(pretty, EM_REDO, 0, 0), 0);
        self.pretty_changed(pretty);
        assert!(!self.documents[index].modified());
        self.change_document_data_mode(index, ViewMode::Raw)?;
        assert!(editor_text(editor).contains("\"keep\": \"한글\""));
        self.remove_document(index, false);
        fs::remove_file(path)
    }
}
