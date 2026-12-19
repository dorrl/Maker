use super::*;

mod media;

pub(super) const NEW_FILE: usize = 350;
pub(super) const NEW_FOLDER: usize = 351;
pub(super) const NAME: usize = 352;
pub(super) const CANCEL_EDIT: u32 = 0x8051;

const CONTEXT_OPEN: usize = 520;
pub(super) const CONTEXT_OPEN_SIDE: usize = 521;
const CONTEXT_REVEAL: usize = 522;
const CONTEXT_TERMINAL: usize = 523;
const CONTEXT_COPY: usize = 524;
const CONTEXT_PASTE: usize = 525;
const CONTEXT_COPY_PATH: usize = 526;
const CONTEXT_COPY_RELATIVE_PATH: usize = 527;
const CONTEXT_RENAME: usize = 528;
const CONTEXT_DELETE: usize = 529;
const CONTEXT_SAVE_FORMAT: usize = 530;
pub(super) const CONTEXT_FIRST: usize = CONTEXT_OPEN;
pub(super) const CONTEXT_LAST: usize = CONTEXT_SAVE_FORMAT;

enum Edit {
    Create { parent: PathBuf, folder: bool },
    Rename { path: PathBuf },
}

pub(super) struct Explorer {
    pub file: Handle,
    pub folder: Handle,
    pub input: Handle,
    edit: Option<(usize, Edit)>,
    pub selected: Vec<PathBuf>,
    pub archive: archive::Panel,
}

impl Explorer {
    pub fn new(window: Handle) -> io::Result<Self> {
        let button = |id, label| child(window, id, "BUTTON", label, BS_OWNERDRAW | WS_TABSTOP);
        let file = button(NEW_FILE, crate::i18n::text("ui.new.file"))?;
        let folder = button(NEW_FOLDER, crate::i18n::text("ui.new.folder"))?;
        chrome::watch_control(file, true);
        chrome::watch_control(folder, true);
        Ok(Self {
            file,
            folder,
            input: ui::input(window, NAME, "", WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL)?,
            edit: None,
            selected: Vec::new(),
            archive: archive::Panel::default(),
        })
    }
}

pub(super) fn paint_button(item: &DrawItem, palette: Paint) {
    fill_color(
        item.dc,
        item.rect,
        chrome::button_tint(item, palette, palette.panel_rgb, false),
    );
    let px = |n| n * palette.dpi / 96;
    let left = (item.rect.left + item.rect.right - px(16)) / 2;
    let top = (item.rect.top + item.rect.bottom - px(16)) / 2;
    let folder = item.id as usize == NEW_FOLDER;
    let top_edge = top + px(if folder { 5 } else { 1 });
    let right = left + px(if folder { 14 } else { 11 });
    let bottom = top + px(if folder { 13 } else { 15 });
    let line = |x, y, w, h| fill_color(item.dc, Rect::from_size(x, y, w, h), palette.foreground);
    let stroke = px(1).max(1);
    line(left, top_edge, stroke, bottom - top_edge);
    line(left, top_edge, right - left, stroke);
    line(right - stroke, top_edge, stroke, px(5));
    line(left, bottom, right - left - px(4), stroke);
    if folder {
        line(left + stroke, top_edge - px(2), px(5), px(2));
    }
    let plus_x = right - px(1);
    let plus_y = bottom - px(3);
    fill(
        item.dc,
        Rect::from_size(plus_x - px(3), plus_y, px(7), stroke),
        palette.accent_brush,
    );
    fill(
        item.dc,
        Rect::from_size(plus_x, plus_y - px(3), stroke, px(7)),
        palette.accent_brush,
    );
}

impl App {
    pub(super) fn explorer_context_available(&self) -> bool {
        self.sidebar && self.is_tree() && self.root.is_some()
    }

    pub(super) fn open_explorer_context(&mut self, click: Option<Point>) {
        self.cancel_explorer_edit(false);
        let list = self.list;
        let viewport = bounds(list);
        let (row, anchor) = if let Some(point) = click {
            if !viewport.has(point) {
                return;
            }
            let packed = (point.x as u16 as isize) | ((point.y as u16 as isize) << 16);
            (list_at(list, packed), point)
        } else {
            let selected = list_selection(list);
            let row = if self.explorer_root_selected() && selected.is_empty() {
                None
            } else {
                list_caret(list)
                    .filter(|&row| {
                        row < self.list_items.len()
                            && (selected.is_empty() || selected.contains(&row))
                    })
                    .or_else(|| selected.first().copied())
            };
            let y = row
                .and_then(|row| {
                    reveal_list_row(list, row);
                    list_item_rect(list, row)
                })
                .map_or(self.px(8), |rect| rect.bottom.min(viewport.bottom));
            (row, Point { x: self.px(16), y })
        };
        if let Some(row) = row {
            if self.list_items.get(row).and_then(row_path).is_none() {
                return;
            }
            if list_selection(list).contains(&row) {
                list_set_caret(list, row);
            } else {
                chrome::select_file_row(list, row);
            }
            self.track_explorer_selection();
        } else {
            self.select_explorer_root();
        }
        self.sync_scrollbars();
        self.dismiss_completion();
        self.close_menu(false);
        unsafe {
            SetFocus(list);
        }

        let tr = i18n::text;
        let empty = row.is_none();
        let single = list_selection(list).len() == 1;
        let item = row.and_then(|row| self.list_items.get(row));
        let folder = single && matches!(item, Some(ListItem::Folder { .. }));
        let executable = item
            .and_then(row_path)
            .is_some_and(file_actions::executable);
        let mut rows = Vec::new();
        if single {
            rows.push((
                CONTEXT_OPEN,
                tr(if executable { "ui.run" } else { "ui.open" }),
            ));
            if !executable && !matches!(item, Some(ListItem::Archive { .. })) {
                rows.push((CONTEXT_OPEN_SIDE, tr("explorer.context.open_side")));
            }
            if let Some(ListItem::File(path, Some(_))) = item
                && media::Kind::of(path).is_some()
            {
                let label = if path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("gif"))
                    && video_view::opens_as_video(path)
                {
                    "explorer.media.save_first_frame"
                } else {
                    "explorer.context.save_format"
                };
                rows.push((CONTEXT_SAVE_FORMAT, tr(label)));
            }
            rows.push((CONTEXT_REVEAL, tr("explorer.context.reveal")));
        }
        if single || empty {
            rows.push((CONTEXT_TERMINAL, tr("explorer.context.terminal")));
        }
        if folder || empty {
            rows.extend([
                (0, ""),
                (NEW_FILE, tr("ui.new.file")),
                (NEW_FOLDER, tr("ui.new.folder")),
            ]);
        }
        if !rows.is_empty() {
            rows.push((0, ""));
        }
        if !empty {
            rows.push((CONTEXT_COPY, tr("explorer.context.copy")));
        }
        if folder || empty {
            rows.push((CONTEXT_PASTE, tr("explorer.context.paste")));
        }
        if !empty {
            rows.extend([
                (0, ""),
                (CONTEXT_COPY_PATH, tr("explorer.context.copy_path")),
                (
                    CONTEXT_COPY_RELATIVE_PATH,
                    tr("explorer.context.copy_relative_path"),
                ),
                (0, ""),
            ]);
            if single {
                rows.push((CONTEXT_RENAME, tr("explorer.context.rename")));
            }
            rows.push((CONTEXT_DELETE, tr("explorer.context.delete")));
        }
        self.open_context_menu(&rows, map_point(list, self.window, anchor), click.is_none());
    }

    pub(super) fn explorer_context_command(&mut self, id: usize) -> io::Result<()> {
        if !self.explorer_context_available() {
            return Ok(());
        }
        self.track_explorer_selection();
        let path = self
            .explorer_selection
            .clone()
            .filter(|_| list_selection(self.list).len() == 1);
        match (id, path) {
            (CONTEXT_OPEN, Some(path)) if file_actions::executable(&path) => {
                self.run_executable(&path)?;
            }
            (CONTEXT_OPEN, Some(path)) => {
                self.browse_path(&path)?;
                if let Some(index) = self.find_open_path(&path) {
                    self.pin_tab(index);
                }
            }
            (CONTEXT_OPEN_SIDE, Some(path))
                if path.is_dir()
                    || !archive::supported(&path) && !file_actions::executable(&path) =>
            {
                if let Some(index) = self.find_open_path(&path) {
                    self.pin_tab(index);
                }
                self.drop_path(path, dock::Destination::Right, Some(self.active_group()))?;
            }
            (CONTEXT_REVEAL, Some(path)) => reveal_in_explorer(&path)?,
            (CONTEXT_SAVE_FORMAT, Some(path)) => self.export_explorer_media(&path)?,
            (CONTEXT_TERMINAL, path) => {
                let directory = path
                    .as_deref()
                    .and_then(|path| {
                        if path.is_dir() {
                            Some(path)
                        } else {
                            path.parent()
                        }
                    })
                    .or(self.root.as_deref());
                if let Some(directory) = directory {
                    self.open_terminal_at(directory.to_owned())?;
                }
            }
            (CONTEXT_COPY, _) => self.file_clipboard(file_actions::COPY, self.list)?,
            (CONTEXT_PASTE, _) => self.file_clipboard(file_actions::PASTE, self.list)?,
            (CONTEXT_COPY_PATH | CONTEXT_COPY_RELATIVE_PATH, _) => {
                let root = self
                    .root
                    .as_deref()
                    .filter(|_| id == CONTEXT_COPY_RELATIVE_PATH);
                let paths: Vec<_> = self
                    .explorer
                    .selected
                    .iter()
                    .map(|path| relative(path, root))
                    .collect();
                if !paths.is_empty() {
                    copy_text(self.window, &paths.join("\r\n"));
                }
            }
            (CONTEXT_RENAME, _) => self.rename_explorer_item(),
            (CONTEXT_DELETE, _) => self.delete_explorer_items()?,
            _ => {}
        }
        Ok(())
    }

    pub(super) fn explorer_editing(&self) -> bool {
        self.explorer.edit.is_some()
    }

    pub(super) fn layout_explorer_buttons(&self, title_area: Rect) {
        let visible = self.sidebar
            && self.root.is_some()
            && self.is_tree()
            && title_area.width() >= self.px(100);
        let size = self.px(25);
        place(
            self.explorer.file,
            title_area.right - self.px(6) - 2 * size,
            title_area.top + self.px(4),
            size,
            size,
        );
        place(
            self.explorer.folder,
            title_area.right - self.px(6) - size,
            title_area.top + self.px(4),
            size,
            size,
        );
        for button in [self.explorer.file, self.explorer.folder] {
            show(button, visible);
        }
    }

    pub(super) fn layout_explorer_edit(&self) {
        let Some(area) = self.explorer_edit_rect() else {
            show(self.explorer.input, false);
            return;
        };
        let input = self.explorer.input;
        if !is_shown(input) || relative_rect(input, self.window) != area {
            show_overlay(input, area);
        }
    }

    fn explorer_edit_rect(&self) -> Option<Rect> {
        let (row, _) = self.explorer.edit.as_ref()?;
        if !self.sidebar || !self.is_tree() {
            return None;
        }
        let item = list_item_rect(self.list, *row)?;
        let viewport = bounds(self.list);
        if item.top < viewport.top || item.bottom > viewport.bottom {
            return None;
        }
        let data = send(self.list, LB_GETITEMDATA, *row, 0) as usize;
        let left = item.left
            + chrome::file_row_label_left((data >> 8) & 255, item.width(), self.dpi)
            - self.px(4);
        let right = viewport.right - self.px(4);
        if right - left < self.px(40) {
            return None;
        }
        let origin = map_point(self.list, self.window, Point::default());
        Some(Rect::from_size(
            origin.x + left,
            origin.y + item.top + 1,
            right - left,
            item.height() - 2,
        ))
    }

    fn start_explorer_edit(&mut self, row: usize, edit: Edit, name: &str, select_length: isize) {
        self.dismiss_completion();
        let hint = match &edit {
            Edit::Create { folder: true, .. } => crate::i18n::text("ui.folder.name"),
            Edit::Create { folder: false, .. } => crate::i18n::text("ui.file.name"),
            Edit::Rename { .. } => "",
        };
        self.explorer.edit = Some((row, edit));
        let cue: Vec<u16> = hint.encode_utf16().chain([0]).collect();
        send(self.explorer.input, 0x1501, 1, cue.as_ptr() as isize);
        title(self.explorer.input, name);
        reveal_list_row(self.list, row);
        self.sync_scrollbars();
        self.layout_explorer_edit();
        if self.explorer_edit_rect().is_none() {
            self.cancel_explorer_edit(true);
            self.report(crate::i18n::text("ui.explorer.name_space"));
            return;
        }
        unsafe {
            SetFocus(self.explorer.input);
        }
        send(self.explorer.input, 0x00b1, 0, select_length);
    }

    pub(super) fn cancel_explorer_edit(&mut self, focus: bool) {
        let Some((row, edit)) = self.explorer.edit.take() else {
            return;
        };
        show(self.explorer.input, false);
        if matches!(edit, Edit::Create { .. }) {
            chrome::reset_file_motion(self.list);
            self.list_items.remove(row);
            send(self.list, LB_DELETESTRING, row, 0);
            self.redraw_scroll_position(self.list);
        }
        if focus && self.sidebar {
            self.report("");
            unsafe {
                SetFocus(self.list);
            }
        }
    }

    pub(super) fn new_explorer_item(&mut self, folder: bool) -> io::Result<()> {
        self.cancel_explorer_edit(false);
        if !self.sidebar || !self.is_tree() {
            return Ok(());
        }
        let Some(root) = self.root.as_ref() else {
            return Err(io::Error::other(crate::i18n::text(
                "ui.open.a.workspace.folder.first",
            )));
        };
        let parent = self
            .explorer_selection
            .as_deref()
            .filter(|path| path.starts_with(root))
            .and_then(|path| {
                if path.is_dir() {
                    Some(path)
                } else {
                    path.parent()
                }
            })
            .unwrap_or(root)
            .to_owned();
        let depth = parent
            .strip_prefix(root)
            .map_or(0, |path| path.components().count());
        if depth > 0 && !self.expanded.contains(&parent) {
            self.expanded.insert(parent.clone());
            self.show_files("");
        }
        let mut row = if depth == 0 {
            0
        } else {
            let Some(row) = self.list_items.iter().position(
                |item| matches!(item, ListItem::Folder { path, open: true, .. } if path == &parent),
            ) else {
                return Ok(());
            };
            row + 1
        };
        if !folder {
            while self.list_items.get(row).is_some_and(|item| match item {
                ListItem::Folder { depth: level, .. } => *level >= depth,
                ListItem::Archive { depth: level, .. }
                | ListItem::ArchiveMember { depth: level, .. }
                | ListItem::File(_, Some(level)) => *level > depth,
                _ => false,
            }) {
                row += 1;
            }
        }
        let icon = if folder {
            chrome::folder_icon(Path::new(""), false)
        } else {
            chrome::file_icon(None)
        };
        chrome::reset_file_motion(self.list);
        insert_list_entry(self.list, row, (depth << 8) | icon)?;
        self.list_items.insert(row, ListItem::Draft);
        self.report(if folder {
            crate::i18n::text("ui.enter.a.new.folder.name.and.press")
        } else {
            crate::i18n::text("ui.enter.a.new.file.name.and.press")
        });
        self.start_explorer_edit(row, Edit::Create { parent, folder }, "", -1);
        Ok(())
    }

    pub(super) fn rename_explorer_item(&mut self) {
        self.cancel_explorer_edit(false);
        if !self.sidebar || !self.is_tree() {
            return;
        }
        let selected = list_selection(self.list);
        if selected.len() != 1 {
            self.report(crate::i18n::text("ui.select.one.file.or.folder.to.rename"));
            return;
        }
        let row = selected[0];
        let Some(path) = self.list_items.get(row).and_then(row_path) else {
            return;
        };
        let path = path.to_owned();
        let label = file_name(&path).into_owned();
        let basename = if !matches!(self.list_items[row], ListItem::Folder { .. }) {
            path.file_stem().and_then(OsStr::to_str).unwrap_or(&label)
        } else {
            &label
        };
        let select_length = basename.encode_utf16().count() as isize;
        self.start_explorer_edit(row, Edit::Rename { path }, &label, select_length);
    }

    pub(super) fn commit_explorer_edit(&mut self) -> io::Result<()> {
        let Some((_, edit)) = self.explorer.edit.as_ref() else {
            return Ok(());
        };
        let name = caption(self.explorer.input);
        validate_component(&name)?;
        let (target, new_file) = match edit {
            Edit::Create { parent, folder } => {
                let target = parent.join(&name);
                if *folder {
                    fs::create_dir(&target)?;
                } else {
                    let data = if video_view::supported(&target) {
                        Vec::new()
                    } else if audio_view::supported(&target) {
                        audio_view::blank_file(&target)?
                    } else {
                        image_view::blank_file(&target)?
                    };
                    self.create_new_file(&target, &data)?;
                }
                (target, !folder)
            }
            Edit::Rename { path } => {
                let before = path.clone();
                let target = path.with_file_name(&name);
                if before.as_os_str() != target.as_os_str() {
                    video_edit::check_move(std::slice::from_ref(&before))?;
                    let project = video_edit::project_path(self.root.as_deref(), &before);
                    let released = self.release_video_files(&[before.clone(), project]);
                    let moved = video_edit::rename(self.root.as_deref(), &before, &target, || {
                        media::rename(&before, &target)
                    });
                    if let Ok(project) = &moved {
                        self.rebase_explorer_paths(&before, &target);
                        if let Some((old, new)) = project {
                            self.rebase_explorer_paths(old, new);
                        }
                    }
                    if released {
                        self.layout_videos();
                    }
                    moved?;
                }
                (target, false)
            }
        };
        self.cancel_explorer_edit(false);
        self.search = None;
        self.showing_issues = false;
        if let Some(root) = self.root.as_ref() {
            for parent in target
                .ancestors()
                .skip(1)
                .take_while(|parent| *parent != root)
            {
                self.expanded.insert(parent.to_owned());
            }
        }
        self.files_stale = true;
        self.explorer_selection = Some(target.clone());
        self.explorer.selected.clear();
        self.explorer_top = send(self.list, LB_GETTOPINDEX, 0, 0).max(0) as usize;
        self.show_files("");
        if let Some(row) = self
            .list_items
            .iter()
            .position(|item| row_path(item) == Some(target.as_path()))
        {
            reveal_list_row(self.list, row);
            self.redraw_scroll_position(self.list);
            self.remember_tree_focus(target.clone());
        }
        if new_file {
            self.open_path(&target)?;
            if let Some(view) = self
                .active
                .and_then(|index| self.documents[index].image.as_mut())
            {
                view.open_tools();
                self.layout();
            }
        } else {
            unsafe {
                SetFocus(self.list);
            }
        }
        self.update_status();
        self.report(crate::i18n::text("ui.updated.in.explorer"));
        self.request_git_refresh();
        self.queue_session_save();
        Ok(())
    }

    pub(super) fn track_explorer_selection(&mut self) {
        if !self.is_tree() {
            return;
        }
        let rows = list_selection(self.list);
        self.explorer.selected = rows
            .iter()
            .filter_map(|row| {
                self.list_items
                    .get(*row)
                    .and_then(row_path)
                    .map(Path::to_owned)
            })
            .collect();
        let row = list_caret(self.list)
            .filter(|row| rows.contains(row))
            .or_else(|| rows.last().copied())
            .unwrap_or(usize::MAX);
        if let Some(path) = self.list_items.get(row).and_then(row_path) {
            self.remember_tree_focus(path.to_owned());
        } else if let Some(root) = self.root.clone() {
            self.remember_tree_focus(root);
        }
    }

    pub(super) fn select_explorer_root(&mut self) {
        for row in list_selection(self.list) {
            send(self.list, LB_SETSEL, 0, row as isize);
        }
        self.track_explorer_selection();
    }

    pub(super) fn explorer_root_selected(&self) -> bool {
        self.is_tree() && self.root.is_some() && self.explorer_selection == self.root
    }

    fn create_new_file(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?;
        let written = std::io::Write::write_all(&mut file, bytes);
        drop(file);
        let result = written.and_then(|()| {
            if video_view::supported(path) {
                video_edit::initialize_project(self.root.as_deref(), path)
            } else if image_view::is_raster(path) {
                image_view::project::initialize(path)
            } else {
                Ok(())
            }
        });
        if result.is_err() {
            let _ = fs::remove_file(path);
        }
        result
    }

    pub(super) fn save_blank_media_file(&mut self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        if path.try_exists()? {
            text::write_atomically(path, |file| std::io::Write::write_all(file, bytes))?;
        } else {
            self.create_new_file(path, bytes)?;
        }
        self.files_stale = true;
        if self.is_tree()
            && self
                .root
                .as_ref()
                .is_some_and(|root| path.starts_with(root))
        {
            self.show_files("");
        }
        Ok(())
    }

    pub(super) fn delete_explorer_items(&mut self) -> io::Result<()> {
        use std::os::windows::fs::MetadataExt;
        let Some(root) = &self.root else {
            return Ok(());
        };
        let mut paths: Vec<PathBuf> = Vec::new();
        for path in list_selection(self.list)
            .into_iter()
            .filter_map(|row| row_path(self.list_items.get(row)?))
        {
            if path == root
                || !path.starts_with(root)
                || paths.iter().any(|parent| path.starts_with(parent))
            {
                continue;
            }
            for parent in path
                .ancestors()
                .skip(1)
                .take_while(|parent| *parent != root)
            {
                if fs::symlink_metadata(parent)?.file_attributes() & 0x400 != 0 {
                    return Err(io::Error::other(crate::i18n::text(
                        "ui.items.in.linked.folders.cannot.be.moved",
                    )));
                }
            }
            paths.push(path.to_owned());
        }
        if paths.is_empty() {
            self.report(crate::i18n::text("ui.select.files.or.folders.to.move.to"));
            return Ok(());
        }
        let count = paths.len();
        let prompt = if count == 1 {
            crate::i18n::message(
                "ui.move.to.the.recycle.bin",
                &[(file_name(&paths[0])).to_string()],
            )
        } else {
            crate::i18n::message(
                "ui.move.the.selected.items.to.the.recycle",
                &[(count).to_string()],
            )
        };
        if ui::prompt(self.window, &prompt, MB_OKCANCEL | MB_ICONWARNING) != 1 {
            return Ok(());
        }
        video_edit::check_move(&paths)?;
        let mut media_paths = paths.clone();
        media_paths.extend(
            paths
                .iter()
                .map(|path| video_edit::project_path(self.root.as_deref(), path)),
        );
        let released_video = self.release_video_files(&media_paths);
        let result = recycle_paths(self.window, &paths);
        paths.retain(|path| {
            fs::symlink_metadata(path).is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
        });
        let (projects, project_result) =
            video_edit::remove_projects(self.window, self.root.as_deref(), &paths);
        let removed = |path: &Path| {
            paths
                .iter()
                .chain(&projects)
                .any(|parent| path.starts_with(parent))
        };
        if !paths.is_empty() {
            for index in (0..self.documents.len()).rev() {
                let doc = &mut self.documents[index];
                if doc.path.as_deref().is_some_and(removed) {
                    if doc.modified() || doc.audio.as_ref().is_some_and(audio_view::View::busy) {
                        doc.path = None;
                        doc.build_buttons = build::Buttons::default();
                        doc.label =
                            crate::i18n::message("ui.unsaved", std::slice::from_ref(&doc.label));
                    } else {
                        self.remove_document(index, false);
                    }
                } else if doc
                    .archive_member
                    .as_ref()
                    .is_some_and(|(source, _)| removed(source))
                {
                    self.remove_document(index, false);
                }
            }
            self.expanded.retain(|path| !removed(path));
            self.recently_closed.retain(|path| !removed(path));
            self.explorer_selection = self.explorer_selection.take().filter(|path| !removed(path));
            self.explorer.selected.retain(|path| !removed(path));
            self.explorer.archive.reset();
            if let Some(root) = &self.root
                && let Ok(files) = text::files(root)
            {
                self.files = files;
            }
            self.show_files("");
            self.layout();
            self.update_status();
            self.request_git_refresh();
            self.queue_session_save();
            unsafe {
                SetFocus(self.list);
            }
        } else if released_video {
            self.layout_videos();
        }
        let completed = result?;
        project_result?;
        let deleted = paths.len();
        self.report(if completed && deleted == count {
            crate::i18n::text("ui.moved.to.the.recycle.bin")
        } else if deleted > 0 {
            crate::i18n::text("ui.some.items.were.moved.to.the.recycle")
        } else {
            crate::i18n::text("ui.the.recycle.bin.operation.was.canceled.or")
        });
        Ok(())
    }

    pub(super) fn rebase_explorer_paths(&mut self, before: &Path, after: &Path) {
        self.explorer.archive.reset();
        for index in 0..self.documents.len() {
            if self.documents[index]
                .data_view
                .as_ref()
                .and_then(data_view::View::edited_pretty)
                .is_some()
                && self.documents[index]
                    .path
                    .as_deref()
                    .is_some_and(|path| path.starts_with(before))
            {
                self.sync_pretty_to_source(index);
            }
        }
        let mut changed_language = Vec::new();
        for (index, doc) in self.documents.iter_mut().enumerate() {
            let Some(path) = doc
                .path
                .as_deref()
                .and_then(|path| rebase(path, before, after))
            else {
                continue;
            };
            let language = if doc.audio.is_some() || doc.video.is_some() || doc.pdf().is_some() {
                Language::Plain
            } else {
                Language::from_path(&path)
            };
            if doc.language != language {
                changed_language.push(index);
                doc.data_view = None;
            } else if !data_view::supports(language, Some(&path)) {
                doc.data_view = None;
            }
            if !doc.is_raster() && doc.pdf().is_none() && !image_view::is_svg(&path) {
                doc.image = None;
            }
            doc.label = file_name(&path).into_owned();
            doc.language = language;
            doc.build_buttons = self.build_tools.buttons(Some(&path));
            doc.path = Some(path);
        }
        for index in changed_language {
            self.format(index, true);
        }
        self.expanded = self
            .expanded
            .drain()
            .map(|path| rebase(&path, before, after).unwrap_or(path))
            .collect();
        for path in &mut self.recently_closed {
            if let Some(updated) = rebase(path, before, after) {
                *path = updated;
            }
        }
        for path in &mut self.explorer.selected {
            if let Some(updated) = rebase(path, before, after) {
                *path = updated;
            }
        }
        self.rebase_terminal_paths(|path| rebase(path, before, after));
        self.layout();
    }
}

pub(super) fn row_path(item: &ListItem) -> Option<&Path> {
    match item {
        ListItem::Folder { path, .. }
        | ListItem::Archive { path, .. }
        | ListItem::File(path, Some(_)) => Some(path),
        _ => None,
    }
}

pub(super) fn rebase(path: &Path, before: &Path, after: &Path) -> Option<PathBuf> {
    for candidate in path.ancestors() {
        if same_path(candidate, before) {
            let rest = path.strip_prefix(candidate).ok()?;
            return Some(if rest.as_os_str().is_empty() {
                after.to_owned()
            } else {
                after.join(rest)
            });
        }
    }
    None
}

pub(super) fn validate_component(name: &str) -> io::Result<()> {
    let first = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let reserved = matches!(
        first.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || first
        .strip_prefix("COM")
        .or_else(|| first.strip_prefix("LPT"))
        .is_some_and(|suffix| {
            matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        });
    if name.is_empty()
        || name.ends_with(['.', ' '])
        || name.encode_utf16().count() > 255
        || reserved
        || name.chars().any(|ch| {
            ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        })
    {
        Err(io::Error::other(crate::i18n::text(
            "ui.explorer.invalid_name",
        )))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rename_cannot_overwrite_and_accepts_case_only_changes() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("maker-move-test-{}", std::process::id()));
        fs::create_dir(&root)?;
        let source = root.join("before.txt");
        let other = root.join("other.txt");
        let renamed = root.join("Before.txt");
        let result = (|| {
            fs::write(&source, "one")?;
            fs::write(&other, "two")?;
            assert!(move_path(&source, &other).is_err());
            assert_eq!(fs::read_to_string(&other)?, "two");
            move_path(&source, &renamed)?;
            assert!(
                fs::read_dir(&root)?
                    .flatten()
                    .any(|entry| entry.file_name() == "Before.txt")
            );
            Ok(())
        })();
        fs::remove_file(renamed).ok();
        fs::remove_file(source).ok();
        fs::remove_file(other).ok();
        fs::remove_dir(root).ok();
        result
    }
}
