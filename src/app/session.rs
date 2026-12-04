use super::panes::PaneTree;
use super::*;
use std::{
    collections::HashMap,
    ffi::OsString,
    io::{BufReader, BufWriter, Read, Write},
    os::windows::ffi::{OsStrExt, OsStringExt},
};

const MAGIC: &[u8] = b"MAKER-SESSION\x01";
const PANE_APPENDIX: u8 = b'P';
const PANE_APPENDIX_VERSION: u8 = 1;
const TERMINAL_LAYOUT_APPENDIX: u8 = b'T';
const TERMINAL_TABS_APPENDIX: u8 = b'S';
const NEW_TABS_APPENDIX: u8 = b'N';
const MAX_ITEMS: usize = 16_384;
const MAX_BUFFER: usize = 64 * 1024 * 1024;
const MAX_DRAFT: usize = 176 * 1024 * 1024;
const MAX_SESSION: u64 = 256 * 1024 * 1024;
pub(super) const TIMER: usize = 4;

struct Entry {
    path: Option<PathBuf>,
    label: String,
    draft: Option<String>,
    encoding: Encoding,
    position: Selection,
    scroll: Point,
}

#[derive(Default)]
struct Session {
    root: Option<PathBuf>,
    open: Vec<Entry>,
    active: Option<usize>,
    other: Option<usize>,
    active_right: bool,
    sidebar: bool,
    expanded: Vec<PathBuf>,
    selected: Option<PathBuf>,
    top: usize,
    untitled: usize,
    recent: Vec<PathBuf>,
    terminal: terminal::SavedPanel,
    terminal_tabs: Vec<(usize, u8, PathBuf)>,
    lower_terminal_group: Option<usize>,
    new_tabs: Vec<usize>,
    git_view: bool,
    window: Option<SavedWindow>,
    editor_layout: Option<(bool, i32, i32)>,
    secondary: Option<PathBuf>,
    fullscreen: bool,
    groups: Vec<usize>,
    editor_panes: Option<EditorLayout>,
}

struct EditorLayout {
    tree: PaneTree,
    groups: Vec<usize>,
    selected: Vec<Option<usize>>,
}

impl EditorLayout {
    fn legacy(state: &Session) -> Self {
        let mut tree = PaneTree::new(0);
        let mut groups = vec![0; state.open.len()];
        let mut selected = vec![state.active];
        if let (Some(active), Some(other)) = (state.active, state.other)
            && active != other
            && active < groups.len()
            && other < groups.len()
        {
            let (stacked, ratio, _) = state.editor_layout.unwrap_or((false, 50, 50));
            tree.split(0, 1, 0, stacked, true);
            tree.set_ratio(0, ratio);
            for (group, legacy) in groups.iter_mut().zip(&state.groups) {
                *group = *legacy;
            }
            groups[active] = usize::from(state.active_right);
            groups[other] = usize::from(!state.active_right);
            selected = vec![Some(active), Some(other)];
            if state.active_right {
                selected.swap(0, 1);
            }
        }
        Self {
            tree,
            groups,
            selected,
        }
    }

    fn prune(&mut self, present: &HashSet<usize>) {
        if present.is_empty() {
            self.tree = PaneTree::new(0);
            return;
        }
        for pane in self.tree.groups() {
            if !present.contains(&pane) {
                self.tree.remove(pane);
            }
        }
    }

    fn write(&self, writer: &mut impl Write) -> io::Result<()> {
        write_pane_tree(writer, &self.tree)?;
        write_u32(writer, self.groups.len())?;
        for &group in &self.groups {
            write_u32(writer, group)?;
        }
        write_u32(writer, self.selected.len())?;
        for &selected in &self.selected {
            write_index(writer, selected)?;
        }
        Ok(())
    }

    fn read(reader: &mut impl Read, documents: usize) -> io::Result<Self> {
        let mut remaining = MAX_EDITOR_PANES * 2 - 1;
        let mut panes = HashSet::new();
        let mut dividers = HashSet::new();
        let tree = read_pane_tree(reader, &mut remaining, &mut panes, &mut dividers)?;
        if read_count(reader, MAX_ITEMS)? != documents {
            return Err(invalid());
        }
        let mut groups = Vec::with_capacity(documents);
        for _ in 0..documents {
            let group = read_u32(reader)?;
            if !panes.contains(&group) {
                return Err(invalid());
            }
            groups.push(group);
        }
        let count = read_count(reader, MAX_EDITOR_PANES)?;
        let mut selected = Vec::with_capacity(count);
        for group in 0..count {
            selected.push(read_index(reader)?.filter(|&index| groups.get(index) == Some(&group)));
        }
        Ok(Self {
            tree,
            groups,
            selected,
        })
    }
}

impl App {
    pub(super) fn queue_session_save(&self) {
        if self.detached {
            return;
        }
        unsafe {
            SetTimer(self.window, TIMER, 850, 0);
        }
    }

    pub(super) fn save_session(&self) -> io::Result<()> {
        unsafe {
            KillTimer(self.window, TIMER);
        }
        if self.detached {
            return Ok(());
        }
        if self.fresh_window
            && self.root.is_none()
            && !self.documents.iter().any(|doc| {
                !doc.is_preview()
                    && (session_path(doc).is_some() || doc.modified() || doc.is_terminal())
            })
        {
            return Ok(());
        }
        let state = self.session_snapshot()?;
        let path = session_file()?;
        fs::create_dir_all(path.parent().expect("session file has a parent"))?;
        text::write_atomically(&path, |file| {
            let mut writer = BufWriter::new(file);
            state.write(&mut writer)?;
            writer.flush()
        })
    }

    fn session_snapshot(&self) -> io::Result<Session> {
        let split = matches!(self.dock.tree, PaneTree::Split { .. });
        let save = |doc: &Document| {
            !doc.is_preview()
                && doc.codex.is_none()
                && doc.terminal_move.is_none()
                && (split || doc.browser.is_none() || session_path(doc).is_some())
        };
        let docs: Vec<_> = self.documents.iter().filter(|doc| save(doc)).collect();
        let saved_indices: HashMap<_, _> = docs
            .iter()
            .enumerate()
            .map(|(index, doc)| (doc.editor, index))
            .collect();
        let mut selected = vec![None; self.editor_panes.len()];
        for (index, doc) in docs.iter().enumerate() {
            selected[doc.group] = Some(index);
        }
        for (group, pane) in self.editor_panes.iter().enumerate() {
            if let Some(index) = pane
                .selected
                .and_then(|handle| saved_indices.get(&handle).copied())
                .filter(|&index| docs[index].group == group)
            {
                selected[group] = Some(index);
            }
        }
        let mut editor_panes = EditorLayout {
            tree: self.dock.tree.clone(),
            groups: docs.iter().map(|doc| doc.group).collect(),
            selected,
        };
        editor_panes.prune(&editor_panes.groups.iter().copied().collect());
        let groups = editor_panes.tree.groups();
        let active = self
            .active
            .and_then(|index| saved_indices.get(&self.documents[index].editor).copied())
            .or_else(|| {
                groups
                    .iter()
                    .find_map(|&group| editor_panes.selected.get(group).copied().flatten())
            })
            .or_else(|| (!docs.is_empty()).then_some(0));
        let mut legacy_layout = (false, 50, self.dock.sidebar_ratio);
        let mut legacy_groups = vec![0; docs.len()];
        let (other, active_right) = if let (Some(active), [first, second]) =
            (active, groups.as_slice())
            && let PaneTree::Split { stacked, ratio, .. } = &editor_panes.tree
        {
            legacy_layout = (*stacked, *ratio, self.dock.sidebar_ratio);
            let right = docs[active].group == *second;
            let other_group = if right { *first } else { *second };
            legacy_groups = docs
                .iter()
                .map(|doc| usize::from(doc.group == *second))
                .collect();
            let companion = editor_panes
                .selected
                .get(other_group)
                .copied()
                .flatten()
                .or_else(|| docs.iter().position(|doc| doc.group == other_group));
            (companion, right)
        } else {
            (None, false)
        };
        let mut state = Session {
            root: self.root.clone(),
            active,
            other,
            active_right,
            sidebar: self.sidebar,
            expanded: self.expanded.iter().cloned().collect(),
            selected: self.explorer_selection.clone(),
            top: if self.is_tree() {
                send(self.list, LB_GETTOPINDEX, 0, 0).max(0) as usize
            } else {
                self.explorer_top
            },
            untitled: self.untitled,
            recent: self
                .recently_closed
                .iter()
                .rev()
                .take(128)
                .cloned()
                .collect(),
            terminal: terminal::SavedPanel::default(),
            terminal_tabs: Vec::new(),
            lower_terminal_group: self.terminal.lower_group,
            new_tabs: Vec::new(),
            git_view: self.git.open,
            window: self.fullscreen.or_else(|| window_placement(self.window)),
            fullscreen: self.fullscreen.is_some(),
            groups: legacy_groups,
            editor_layout: Some(legacy_layout),
            editor_panes: Some(editor_panes),
            secondary: self
                .secondary_browser
                .as_ref()
                .and_then(browser::Browser::folder)
                .map(Path::to_owned),
            open: Vec::new(),
        };
        state.recent.reverse();
        for doc in docs {
            let mut path = session_path(doc);
            if let Some(view) = doc.browser.as_ref().filter(|view| view.folder().is_none()) {
                state.new_tabs.push(state.open.len());
                path = Some(view.base());
            }
            if let Some(tab) = &doc.terminal {
                let (shell, path) = tab.saved();
                state.terminal_tabs.push((state.open.len(), shell, path));
                state.open.push(Entry {
                    path: None,
                    label: doc.label.clone(),
                    draft: None,
                    encoding: Encoding::default(),
                    position: Selection::default(),
                    scroll: Point::default(),
                });
                continue;
            }
            if let Some(view) = &doc.video {
                let (position, scroll) = view.saved().store();
                state.open.push(Entry {
                    path: path.map(Path::to_owned),
                    label: doc.label.clone(),
                    draft: None,
                    encoding: Encoding::default(),
                    position,
                    scroll,
                });
                continue;
            }
            if let Some(pdf) = doc.pdf() {
                state.open.push(Entry {
                    path: path.map(Path::to_owned),
                    label: doc.label.clone(),
                    draft: (pdf.dirty() || path.is_none_or(|path| !image_view::is_pdf(path)))
                        .then(|| pdf.draft())
                        .transpose()?,
                    encoding: Encoding::default(),
                    position: Selection {
                        start: pdf.page(),
                        end: pdf.page(),
                    },
                    scroll: Point::default(),
                });
                continue;
            }
            let editor = doc.content_editor();
            let mut scroll = Point::default();
            send(editor, EM_GETSCROLLPOS, 0, &mut scroll as *mut _ as isize);
            let draft = if let Some(view) = &doc.audio {
                if view.is_project() {
                    Some(view.project_draft(path.unwrap())?)
                } else {
                    let needs_draft = view.dirty()
                        || doc
                            .path
                            .as_deref()
                            .is_none_or(|path| !audio_view::supported(path));
                    needs_draft.then(|| view.session_draft()).transpose()?
                }
            } else if !doc.modified() {
                None
            } else if doc.is_raster() {
                let raster = doc
                    .image
                    .as_ref()
                    .and_then(|view| view.raster.as_ref())
                    .expect("dirty image pixels");
                Some(raster.draft()?)
            } else {
                Some(editor_text(editor))
            };
            state.open.push(Entry {
                path: path.map(Path::to_owned),
                label: doc.label.clone(),
                draft,
                encoding: doc.encoding,
                position: doc.audio.as_ref().map_or_else(
                    || {
                        doc.cached_text
                            .as_ref()
                            .map_or_else(|| selection(editor), |cache| cache.selection)
                    },
                    |view| Selection {
                        start: view.cursor.anchor as i32,
                        end: view.cursor.frame as i32,
                    },
                ),
                scroll: doc.audio.as_ref().map_or_else(
                    || {
                        doc.cached_text
                            .as_ref()
                            .map_or(scroll, |cache| cache.scroll)
                    },
                    |view| view.tab_state().volume.store(),
                ),
            });
        }
        Ok(state)
    }

    pub(super) fn restore_session(&mut self) -> bool {
        let state = session_file().and_then(|path| {
            let file = fs::File::open(path)?;
            if file.metadata()?.len() > MAX_SESSION {
                return Err(invalid());
            }
            Session::read(&mut BufReader::new(file))
        });
        let state = match state {
            Ok(state) => state,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return false,
            Err(_) => {
                self.report(crate::i18n::text(
                    "ui.could.not.read.the.previous.workspace.state",
                ));
                return false;
            }
        };
        self.restore_session_state(state)
    }

    fn restore_session_state(&mut self, mut state: Session) -> bool {
        let mut editor_panes = state
            .editor_panes
            .take()
            .unwrap_or_else(|| EditorLayout::legacy(&state));
        state.migrate_terminal_panel(&mut editor_panes, self.settings.terminal_dock);
        let lower_terminal_group = state.lower_terminal_group;
        let mut terminal_tabs: HashMap<_, _> = state
            .terminal_tabs
            .into_iter()
            .map(|(index, shell, path)| (index, (shell, path)))
            .collect();
        let new_tabs: HashSet<_> = state.new_tabs.into_iter().collect();
        let keep_empty_tabs = editor_panes.tree.groups().len() > 1;
        if let Some(saved) = state.window {
            position_main_window(self.window, saved);
            if state.fullscreen {
                self.fullscreen = Some(saved);
            }
        }
        if let Some(root) = state.root.filter(|path| path.is_dir()) {
            self.expanded = state
                .expanded
                .into_iter()
                .filter(|path| path.starts_with(&root))
                .collect();
            self.explorer_selection = state.selected.filter(|path| path.starts_with(&root));
            self.files = text::files(&root).unwrap_or_default();
            self.explorer_top = state.top;
            self.root = Some(root);
        }
        self.sidebar = state.sidebar;
        self.git.open = state.git_view;
        self.untitled = state.untitled;
        self.recently_closed = state.recent;
        let mut index_map = Vec::new();
        let mut positions = Vec::new();
        let mut skipped = 0;
        for (saved, entry) in state.open.into_iter().enumerate() {
            if let Some((shell, directory)) = terminal_tabs.remove(&saved) {
                let group = editor_panes.groups.get(saved).copied().unwrap_or(0);
                let restored = if directory.is_dir() {
                    self.restore_terminal_tab(shell, directory, Some(entry.label), group)
                        .ok()
                } else {
                    None
                };
                index_map.push(restored);
                skipped += usize::from(restored.is_none());
                continue;
            }
            if new_tabs.contains(&saved) {
                let before = self.documents.len();
                let opened = entry
                    .path
                    .filter(|path| path.is_dir())
                    .or_else(|| self.root.clone())
                    .map_or_else(std::env::current_dir, Ok)
                    .and_then(|base| self.add_browser(base, false))
                    .is_ok();
                index_map.push(opened.then_some(before));
                skipped += usize::from(!opened);
                continue;
            }
            if entry.path.is_none() && entry.draft.is_none() && !keep_empty_tabs {
                index_map.push(None);
                continue;
            }
            if entry.draft.is_none()
                && let Some(path) = entry
                    .path
                    .as_ref()
                    .filter(|path| video_view::opens_as_video(path))
            {
                let before = self.documents.len();
                let playback = video_view::Playback::restore(entry.position, entry.scroll);
                let opened = self
                    .add_video_document(path.clone(), entry.label, playback, None)
                    .is_ok();
                index_map.push(opened.then_some(before));
                skipped += usize::from(!opened);
                continue;
            }
            let pdf_draft = entry
                .draft
                .as_deref()
                .and_then(image_view::pdf::draft_bytes);
            let pdf_path = entry
                .path
                .as_deref()
                .filter(|path| entry.draft.is_none() && image_view::is_pdf(path) && path.is_file());
            if pdf_draft.is_some() || pdf_path.is_some() {
                let before = self.documents.len();
                let dirty = pdf_draft.is_some();
                let bytes = pdf_draft.unwrap_or_else(|| fs::read(pdf_path.unwrap()));
                let opened = bytes
                    .and_then(|bytes| {
                        self.add_pdf_document(
                            entry.path,
                            entry.label,
                            bytes,
                            dirty,
                            entry.position.start,
                            None,
                        )
                    })
                    .is_ok();
                index_map.push(opened.then_some(before));
                skipped += usize::from(!opened);
                continue;
            }
            if let Some(path) = entry
                .path
                .as_deref()
                .filter(|path| audio_view::is_project(path))
            {
                let before = self.documents.len();
                let tab = audio_view::TabState {
                    cursor: audio_view::Cursor {
                        anchor: entry.position.start.max(0) as usize,
                        frame: entry.position.end.max(0) as usize,
                    },
                    volume: media_volume::Volume::restore(entry.scroll).unwrap_or_default(),
                };
                let opened = audio_view::restore_project(path, entry.draft.as_deref())
                    .and_then(|(data, dirty)| {
                        self.add_sound_document(
                            path.to_owned(),
                            entry.label,
                            data,
                            dirty,
                            tab,
                            None,
                        )
                    })
                    .is_ok();
                index_map.push(opened.then_some(before));
                skipped += usize::from(!opened);
                continue;
            }
            let audio_draft = entry
                .draft
                .as_deref()
                .filter(|draft| audio_view::is_draft(draft));
            let audio_path = entry
                .path
                .as_deref()
                .filter(|path| entry.draft.is_none() && audio_view::supported(path));
            if audio_draft.is_some() || audio_path.is_some_and(Path::is_file) {
                let payload = match audio_draft {
                    Some(draft) => audio_view::read_draft(draft),
                    None => audio_view::open(audio_path.unwrap()),
                };
                let tab = audio_view::TabState {
                    cursor: audio_view::Cursor {
                        anchor: entry.position.start.max(0) as usize,
                        frame: entry.position.end.max(0) as usize,
                    },
                    volume: media_volume::Volume::restore(entry.scroll).unwrap_or_default(),
                };
                let before = self.documents.len();
                let opened = payload
                    .and_then(|wave| {
                        self.add_audio_document(
                            entry.path,
                            entry.label,
                            wave,
                            audio_draft.is_some(),
                            tab,
                            None,
                        )
                    })
                    .is_ok();
                index_map.push(opened.then_some(before));
                skipped += usize::from(!opened);
                continue;
            }
            if let Some(draft) = entry
                .draft
                .as_deref()
                .filter(|draft| image_view::is_draft(draft))
            {
                let before = self.documents.len();
                let opened = image_view::read_draft(draft)
                    .and_then(|raster| self.add_raster_draft(entry.path, entry.label, raster))
                    .is_ok();
                index_map.push(opened.then_some(before));
                skipped += usize::from(!opened);
                continue;
            }
            if entry.draft.is_none()
                && let Some(folder) = entry.path.as_ref().filter(|path| path.is_dir())
            {
                let before = self.documents.len();
                let opened = self.add_browser(folder.clone(), true).is_ok();
                index_map.push(opened.then_some(before));
                skipped += usize::from(!opened);
                continue;
            }
            if entry.draft.is_none()
                && let Some(path) = entry
                    .path
                    .as_ref()
                    .filter(|path| image_view::is_raster(path))
            {
                let before = self.documents.len();
                let opened = self
                    .add_raster_document(path.clone(), entry.label, None)
                    .is_ok();
                index_map.push(opened.then_some(before));
                skipped += usize::from(!opened);
                continue;
            }
            let dirty = entry.draft.is_some();
            let disk_text = dirty.then(|| match entry.path.as_deref() {
                Some(path) => text::read(path).ok().map(|(source, _)| {
                    let units = source
                        .encode_utf16()
                        .map(|unit| if unit == 10 { 13 } else { unit })
                        .collect();
                    tab_cache::SavedText::from_units(units)
                }),
                None => Some(tab_cache::SavedText::from_units(Vec::new())),
            });
            let payload = match (entry.draft, &entry.path) {
                (Some(code), _) => Ok((code, entry.encoding)),
                (None, Some(path)) if path.is_file() => text::read(path),
                (None, None) => Ok((String::new(), entry.encoding)),
                _ => Err(invalid()),
            };
            let before = self.documents.len();
            let opened = payload
                .and_then(|(code, encoding)| {
                    if code.len() > MAX_BUFFER {
                        return Err(invalid());
                    }
                    self.add_document(entry.path, entry.label, &code, encoding)
                })
                .is_ok();
            index_map.push(opened.then_some(before));
            if opened {
                let doc = &mut self.documents[before];
                if let Some(saved) = disk_text {
                    doc.saved_text = saved;
                    doc.sync_source_modified();
                    doc.dirty = doc.modified();
                }
                positions.push((doc.editor, entry.position, entry.scroll));
            } else {
                skipped += 1;
            }
        }
        self.restore_editor_panes(editor_panes, state.active, &index_map);
        for &index in index_map.iter().flatten() {
            let doc = &mut self.documents[index];
            if !doc.is_raster()
                && doc.audio.is_none()
                && let Some(path) = doc.path.as_deref()
                && let Ok(Some(view)) = image_view::View::for_svg_file(self.window, path)
            {
                doc.image = Some(view);
            }
        }
        if let Some((_, _, sidebar_ratio)) = state.editor_layout {
            self.dock.sidebar_ratio = sidebar_ratio.clamp(22, 78);
        }
        self.secondary_browser = state
            .secondary
            .filter(|path| path.is_dir())
            .and_then(|path| browser::Browser::new(self.window, path, true).ok());
        self.show_files("");
        self.terminal.lower_group =
            lower_terminal_group.filter(|&group| self.dock.tree.contains(group));
        self.layout();
        self.request_git_refresh();
        for (editor, position, scroll) in positions {
            let length = editor_size(editor).min(i32::MAX as usize) as i32;
            select(
                editor,
                position.start.clamp(0, length),
                position.end.clamp(0, length),
            );
            send(editor, EM_SETSCROLLPOS, 0, &scroll as *const _ as isize);
        }
        if let Some(index) = self.active {
            self.tab_reveal(index);
        }
        self.update_status();
        if skipped > 0 {
            self.report(&crate::i18n::message(
                "ui.skipped.files.that.could.not.be.opened",
                &[(skipped).to_string()],
            ));
        }
        state.window.is_some_and(|window| window.maximized)
    }

    #[cfg(test)]
    pub(super) fn restore_split_test_session(&mut self, svg: PathBuf) -> io::Result<()> {
        let mut tree = PaneTree::new(0);
        assert!(tree.split(0, 1, 0, false, true));
        assert!(tree.split(0, 2, 1, true, true));
        assert!(tree.split(1, 3, 2, true, true));
        let folder = std::env::current_dir()?;
        let snapshot = Session {
            open: (0..4)
                .map(|pane| Entry {
                    path: (pane == 2).then(|| svg.clone()),
                    label: format!("Tab {pane}"),
                    draft: None,
                    encoding: Encoding::default(),
                    position: Selection::default(),
                    scroll: Point::default(),
                })
                .collect(),
            active: Some(2),
            editor_layout: Some((false, 50, 50)),
            editor_panes: Some(EditorLayout {
                tree,
                groups: vec![0, 1, 2, 3],
                selected: vec![Some(0), Some(1), Some(2), Some(3)],
            }),
            terminal: terminal::SavedPanel {
                tabs: vec![(0, folder); 4],
                active: 1,
                panes: vec![0, 3, 1, 2],
                ..Default::default()
            },
            ..Default::default()
        };
        let mut data = Vec::new();
        snapshot.write(&mut data)?;
        self.restore_session_state(Session::read(&mut data.as_slice())?);
        Ok(())
    }

    fn restore_editor_panes(
        &mut self,
        mut layout: EditorLayout,
        active: Option<usize>,
        index_map: &[Option<usize>],
    ) {
        let resolve = |index: Option<usize>| index.and_then(|i| *index_map.get(i)?);
        let loaded_groups: Vec<_> = index_map
            .iter()
            .enumerate()
            .filter_map(|(saved, loaded)| {
                loaded.map(|index| (index, layout.groups.get(saved).copied().unwrap_or(0)))
            })
            .collect();
        let mut fallback = HashMap::new();
        for &(index, group) in &loaded_groups {
            fallback.insert(group, index);
        }
        layout.prune(&fallback.keys().copied().collect());
        let groups = layout.tree.groups();
        let ready = groups
            .iter()
            .all(|&group| self.ensure_editor_pane(group).is_ok())
            && layout
                .tree
                .layout(Rect::default(), 0)
                .dividers
                .into_iter()
                .all(|divider| self.dock.ensure_splitter(self.window, divider.id).is_ok());
        self.active = resolve(active).or(self.active);
        if !ready {
            self.dock.tree = PaneTree::new(0);
            for doc in &mut self.documents {
                doc.group = 0;
            }
            self.editor_panes[0].selected = self.active.map(|index| self.documents[index].editor);
            return;
        }
        for (index, group) in loaded_groups {
            self.documents[index].group = group;
        }
        for group in groups {
            let selected = resolve(layout.selected.get(group).copied().flatten())
                .filter(|&index| self.documents[index].group == group)
                .or_else(|| fallback.get(&group).copied());
            self.editor_panes[group].selected = selected.map(|index| self.documents[index].editor);
        }
        if let Some(index) = self.active {
            self.editor_panes[self.documents[index].group].selected =
                Some(self.documents[index].editor);
        }
        self.dock.tree = layout.tree;
    }

    pub(super) fn prepare_session_exit(&mut self) -> bool {
        if self
            .documents
            .iter()
            .filter_map(|doc| doc.codex.as_ref())
            .any(codex::Tab::busy)
        {
            self.report(i18n::text("codex.stop_first"));
            return false;
        }
        if self.explorer.archive.is_extracting() {
            self.report(crate::i18n::text(
                "ui.you.can.close.the.window.when.extraction",
            ));
            return false;
        }
        for index in 0..self.documents.len() {
            if let Err(error) = self.finish_audio(index) {
                self.report(&error.to_string());
                return false;
            }
        }
        if self.detached {
            return self.confirm_all_documents();
        }
        match self.save_session() {
            Ok(()) => true,
            Err(error) => {
                self.show_error(io::Error::other(crate::i18n::message(
                    "ui.could.not.save.the.previous.workspace.state",
                    &[(error).to_string()],
                )));
                self.confirm_all_documents()
            }
        }
    }
}

fn session_path(doc: &Document) -> Option<&Path> {
    doc.browser
        .as_ref()
        .and_then(browser::Browser::folder)
        .or(doc.path.as_deref())
}

fn session_file() -> io::Result<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(|path| PathBuf::from(path).join("Maker").join("session.bin"))
        .ok_or_else(|| {
            io::Error::other(crate::i18n::text(
                "ui.there.is.no.folder.for.saving.workspace",
            ))
        })
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid Maker session")
}

impl Session {
    fn write(&self, writer: &mut impl Write) -> io::Result<()> {
        let draft_bytes: usize = self
            .open
            .iter()
            .filter_map(|entry| entry.draft.as_ref().map(String::len))
            .sum();
        if draft_bytes > MAX_SESSION as usize - MAX_BUFFER || self.open.len() > MAX_ITEMS {
            return Err(invalid());
        }
        writer.write_all(MAGIC)?;
        write_path(writer, self.root.as_deref())?;
        write_index(writer, self.active)?;
        write_index(writer, self.other)?;
        writer.write_all(&[u8::from(self.active_right), u8::from(self.sidebar)])?;
        write_paths(writer, &self.expanded)?;
        write_path(writer, self.selected.as_deref())?;
        write_u32(writer, self.top)?;
        write_u32(writer, self.untitled)?;
        write_paths(writer, &self.recent)?;
        write_u32(writer, self.open.len())?;
        for entry in &self.open {
            write_path(writer, entry.path.as_deref())?;
            write_string(writer, &entry.label)?;
            writer.write_all(&[u8::from(entry.encoding.bom), u8::from(entry.encoding.crlf)])?;
            for value in [
                entry.position.start,
                entry.position.end,
                entry.scroll.x,
                entry.scroll.y,
            ] {
                writer.write_all(&value.to_le_bytes())?;
            }
            writer.write_all(&[u8::from(entry.draft.is_some())])?;
            if let Some(draft) = &entry.draft {
                write_string(writer, draft)?;
            }
        }
        writer.write_all(&[u8::from(self.terminal.visible)])?;
        write_u32(writer, self.terminal.active)?;
        write_u32(writer, self.terminal.tabs.len())?;
        for (shell, path) in &self.terminal.tabs {
            writer.write_all(&[*shell])?;
            write_path(writer, Some(path))?;
        }
        writer.write_all(&[u8::from(self.git_view), u8::from(self.window.is_some())])?;
        if let Some(window) = self.window {
            writer.write_all(&[u8::from(window.maximized)])?;
            for coordinate in [
                window.normal.left,
                window.normal.top,
                window.normal.right,
                window.normal.bottom,
            ] {
                writer.write_all(&coordinate.to_le_bytes())?;
            }
        }
        if let Some((stacked, ratio, sidebar_ratio)) = self.editor_layout {
            writer.write_all(&[u8::from(stacked)])?;
            writer.write_all(&ratio.to_le_bytes())?;
            writer.write_all(&sidebar_ratio.to_le_bytes())?;
            write_path(writer, self.secondary.as_deref())?;
            writer.write_all(&[u8::from(self.fullscreen)])?;
            write_u32(writer, self.groups.len())?;
            for group in &self.groups {
                writer.write_all(&[u8::from(*group == 1)])?;
            }
            if let Some(panes) = &self.editor_panes {
                writer.write_all(&[PANE_APPENDIX, PANE_APPENDIX_VERSION])?;
                panes.write(writer)?;
                write_u32(writer, self.terminal.panes.len())?;
                for &index in &self.terminal.panes {
                    write_u32(writer, index)?;
                }
                if let Some(layout) = &self.terminal.layout {
                    writer.write_all(&[TERMINAL_LAYOUT_APPENDIX])?;
                    write_pane_tree(writer, layout)?;
                }
                if !self.terminal_tabs.is_empty() || self.lower_terminal_group.is_some() {
                    writer.write_all(&[TERMINAL_TABS_APPENDIX])?;
                    write_index(writer, self.lower_terminal_group)?;
                    write_u32(writer, self.terminal_tabs.len())?;
                    for (index, shell, path) in &self.terminal_tabs {
                        write_u32(writer, *index)?;
                        writer.write_all(&[*shell])?;
                        write_path(writer, Some(path))?;
                    }
                }
                if !self.new_tabs.is_empty() {
                    writer.write_all(&[NEW_TABS_APPENDIX])?;
                    write_u32(writer, self.new_tabs.len())?;
                    for &index in &self.new_tabs {
                        write_u32(writer, index)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn read(reader: &mut impl Read) -> io::Result<Self> {
        let mut magic = [0u8; MAGIC.len()];
        reader.read_exact(&mut magic)?;
        if magic != MAGIC {
            return Err(invalid());
        }
        let mut state = Self {
            root: read_path(reader)?,
            active: read_index(reader)?,
            other: read_index(reader)?,
            active_right: read_bool(reader)?,
            sidebar: read_bool(reader)?,
            expanded: read_paths(reader)?,
            selected: read_path(reader)?,
            top: read_u32(reader)?,
            untitled: read_u32(reader)?,
            recent: read_paths(reader)?,
            ..Self::default()
        };
        let count = read_count(reader, MAX_ITEMS)?;
        for _ in 0..count {
            let path = read_path(reader)?;
            let label = read_string(reader, 4096)?;
            let encoding = Encoding {
                bom: read_bool(reader)?,
                crlf: read_bool(reader)?,
            };
            let position = Selection {
                start: read_i32(reader)?,
                end: read_i32(reader)?,
            };
            let scroll = Point {
                x: read_i32(reader)?,
                y: read_i32(reader)?,
            };
            let draft = if read_bool(reader)? {
                Some(read_string(reader, MAX_DRAFT)?)
            } else {
                None
            };
            state.open.push(Entry {
                path,
                label,
                draft,
                encoding,
                position,
                scroll,
            });
        }
        state.terminal.visible = read_bool(reader)?;
        state.terminal.active = read_u32(reader)?;
        let count = read_count(reader, 500)?;
        for _ in 0..count {
            let shell = read_byte(reader)?;
            let path = read_path(reader)?.ok_or_else(invalid)?;
            state.terminal.tabs.push((shell, path));
        }
        state.git_view = match read_bool(reader) {
            Ok(value) => value,
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => false,
            Err(error) => return Err(error),
        };
        match read_bool(reader) {
            Ok(true) => {
                state.window = Some(SavedWindow {
                    maximized: read_bool(reader)?,
                    normal: Rect {
                        left: read_i32(reader)?,
                        top: read_i32(reader)?,
                        right: read_i32(reader)?,
                        bottom: read_i32(reader)?,
                    },
                });
            }
            Ok(false) => {}
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {}
            Err(error) => return Err(error),
        }
        match read_bool(reader) {
            Ok(stacked) => {
                state.editor_layout = Some((stacked, read_i32(reader)?, read_i32(reader)?));
                state.secondary = read_path(reader)?;
                match read_bool(reader) {
                    Ok(fullscreen) => {
                        state.fullscreen = fullscreen;
                        let count = read_count(reader, MAX_ITEMS)?;
                        for _ in 0..count {
                            state.groups.push(usize::from(read_bool(reader)?));
                        }
                        state.read_pane_appendix(reader)?;
                    }
                    Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {}
                    Err(error) => return Err(error),
                }
            }
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {}
            Err(error) => return Err(error),
        }
        Ok(state)
    }

    fn read_pane_appendix(&mut self, reader: &mut impl Read) -> io::Result<()> {
        match read_byte(reader) {
            Ok(PANE_APPENDIX) => {}
            Ok(_) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(error) => return Err(error),
        }
        if read_byte(reader)? != PANE_APPENDIX_VERSION {
            return Ok(());
        }
        self.editor_panes = Some(EditorLayout::read(reader, self.open.len())?);
        let count = read_count(reader, self.terminal.tabs.len())?;
        let mut seen = HashSet::new();
        for _ in 0..count {
            let index = read_u32(reader)?;
            if index >= self.terminal.tabs.len() || !seen.insert(index) {
                return Err(invalid());
            }
            self.terminal.panes.push(index);
        }
        let mut appendix = read_optional_byte(reader)?;
        if appendix == Some(TERMINAL_LAYOUT_APPENDIX) {
            if !(2..=terminal::MAX_SPLIT_PANES).contains(&count) {
                return Err(invalid());
            }
            let mut slots = HashSet::new();
            let layout = read_pane_tree(
                reader,
                &mut (count * 2 - 1),
                &mut slots,
                &mut HashSet::new(),
            )?;
            if slots.len() != count || slots.iter().any(|&slot| slot >= count) {
                return Err(invalid());
            }
            self.terminal.layout = Some(layout);
            appendix = read_optional_byte(reader)?;
        }
        if appendix == Some(TERMINAL_TABS_APPENDIX) {
            self.lower_terminal_group = read_index(reader)?;
            let count = read_count(reader, self.open.len())?;
            let mut seen = HashSet::new();
            for _ in 0..count {
                let index = read_u32(reader)?;
                if index >= self.open.len() || !seen.insert(index) {
                    return Err(invalid());
                }
                let shell = read_byte(reader)?;
                let path = read_path(reader)?.ok_or_else(invalid)?;
                self.terminal_tabs.push((index, shell, path));
            }
            appendix = read_optional_byte(reader)?;
        }
        if appendix == Some(NEW_TABS_APPENDIX) {
            let count = read_count(reader, self.open.len())?;
            let mut seen: HashSet<_> = self
                .terminal_tabs
                .iter()
                .map(|&(index, _, _)| index)
                .collect();
            for _ in 0..count {
                let index = read_u32(reader)?;
                if index >= self.open.len() || !seen.insert(index) {
                    return Err(invalid());
                }
                self.new_tabs.push(index);
            }
        }
        Ok(())
    }

    fn migrate_terminal_panel(&mut self, editor: &mut EditorLayout, dock: text::TerminalDock) {
        let terminal = std::mem::take(&mut self.terminal);
        if terminal.tabs.is_empty() {
            return;
        }
        let mut primary = self
            .active
            .and_then(|index| editor.groups.get(index).copied())
            .unwrap_or_else(|| editor.tree.groups()[0]);
        let old_groups = editor.tree.groups();
        let free_groups: Vec<_> = (0..MAX_EDITOR_PANES)
            .filter(|id| !old_groups.contains(id))
            .collect();
        let mut free_dividers = (0..MAX_EDITOR_PANES).filter(|&id| !editor.tree.has_divider(id));
        let mut slot_groups = Vec::new();
        if terminal.visible {
            // The old dock becomes a branch of the ordinary editor layout.
            let mut slots = terminal.panes.clone();
            if slots.is_empty() || !slots.contains(&terminal.active) {
                if let Some(first) = slots.first_mut() {
                    *first = terminal.active;
                } else {
                    slots.push(terminal.active);
                }
            }
            let count = slots.len().min(free_groups.len());
            if count > 0 {
                let divider = free_dividers.next().unwrap();
                primary = free_groups[0];
                slot_groups.extend(slots.into_iter().take(count).zip(free_groups));
                let mut branch =
                    if let Some(tree) = terminal.layout.filter(|_| count == terminal.panes.len()) {
                        tree
                    } else {
                        let mut tree = PaneTree::new(0);
                        for slot in 1..count {
                            tree.split(slot - 1, slot, slot - 1, false, true);
                        }
                        tree
                    };
                branch.remap_panes(&|slot| slot_groups[slot].1);
                branch.remap_dividers(&mut free_dividers);
                let stacked = dock == text::TerminalDock::Bottom;
                let after = stacked
                    || dock == text::TerminalDock::Right
                    || dock == text::TerminalDock::Sidebar && self.sidebar;
                let original = std::mem::replace(&mut editor.tree, PaneTree::new(primary));
                let (first, second) = if after {
                    (original, branch)
                } else {
                    (branch, original)
                };
                editor.tree = PaneTree::Split {
                    divider,
                    stacked,
                    ratio: if after { 66 } else { 34 },
                    first: Box::new(first),
                    second: Box::new(second),
                };
                self.lower_terminal_group = stacked.then_some(primary);
            }
        }
        editor.selected.resize(
            editor.tree.groups().into_iter().max().unwrap_or(0) + 1,
            None,
        );
        let mut next_number = 0;
        for (old, (shell, path)) in terminal.tabs.into_iter().enumerate() {
            let index = self.open.len();
            let assigned = slot_groups
                .iter()
                .find(|(saved, _)| *saved == old)
                .map(|&(_, group)| group);
            let group = assigned.unwrap_or(primary);
            next_number += 1;
            self.open.push(Entry {
                path: None,
                label: format!(
                    "{} {next_number}",
                    if shell == 1 { "CMD" } else { "PowerShell" }
                ),
                draft: None,
                encoding: Encoding::default(),
                position: Selection::default(),
                scroll: Default::default(),
            });
            self.terminal_tabs.push((index, shell, path));
            editor.groups.push(group);
            if assigned.is_some() || editor.selected[group].is_none() {
                editor.selected[group] = Some(index);
            }
            if (terminal.visible || self.active.is_none()) && old == terminal.active {
                self.active = Some(index);
                editor.selected[group] = Some(index);
            }
        }
    }
}

fn read_optional_byte(reader: &mut impl Read) -> io::Result<Option<u8>> {
    match read_byte(reader) {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(None),
        Err(error) => Err(error),
    }
}

fn write_pane_tree(writer: &mut impl Write, tree: &PaneTree) -> io::Result<()> {
    match tree {
        PaneTree::Pane(group) => {
            writer.write_all(&[0])?;
            write_u32(writer, *group)
        }
        PaneTree::Split {
            divider,
            stacked,
            ratio,
            first,
            second,
        } => {
            writer.write_all(&[1])?;
            write_u32(writer, *divider)?;
            writer.write_all(&[u8::from(*stacked)])?;
            writer.write_all(&ratio.to_le_bytes())?;
            write_pane_tree(writer, first)?;
            write_pane_tree(writer, second)
        }
    }
}

fn read_pane_tree(
    reader: &mut impl Read,
    remaining: &mut usize,
    panes: &mut HashSet<usize>,
    dividers: &mut HashSet<usize>,
) -> io::Result<PaneTree> {
    *remaining = remaining.checked_sub(1).ok_or_else(invalid)?;
    match read_byte(reader)? {
        0 => {
            let group = read_count(reader, MAX_EDITOR_PANES - 1)?;
            if !panes.insert(group) {
                return Err(invalid());
            }
            Ok(PaneTree::Pane(group))
        }
        1 => {
            let divider = read_count(reader, MAX_EDITOR_PANES - 1)?;
            if !dividers.insert(divider) {
                return Err(invalid());
            }
            let stacked = read_bool(reader)?;
            let ratio = read_i32(reader)?.clamp(18, 82);
            let first = read_pane_tree(reader, remaining, panes, dividers)?;
            let second = read_pane_tree(reader, remaining, panes, dividers)?;
            Ok(PaneTree::Split {
                divider,
                stacked,
                ratio,
                first: Box::new(first),
                second: Box::new(second),
            })
        }
        _ => Err(invalid()),
    }
}

fn write_u32(writer: &mut impl Write, value: usize) -> io::Result<()> {
    writer.write_all(&u32::try_from(value).map_err(|_| invalid())?.to_le_bytes())
}

fn read_i32(reader: &mut impl Read) -> io::Result<i32> {
    let mut bytes = [0; 4];
    reader.read_exact(&mut bytes)?;
    Ok(i32::from_le_bytes(bytes))
}

fn read_u32(reader: &mut impl Read) -> io::Result<usize> {
    Ok(read_i32(reader)? as u32 as usize)
}

fn read_count(reader: &mut impl Read, max: usize) -> io::Result<usize> {
    let n = read_u32(reader)?;
    if n > max { Err(invalid()) } else { Ok(n) }
}

fn write_index(writer: &mut impl Write, index: Option<usize>) -> io::Result<()> {
    write_u32(writer, index.map_or(0, |value| value + 1))
}

fn read_index(reader: &mut impl Read) -> io::Result<Option<usize>> {
    Ok(read_u32(reader)?.checked_sub(1))
}

fn read_byte(reader: &mut impl Read) -> io::Result<u8> {
    let mut byte = [0];
    reader.read_exact(&mut byte)?;
    Ok(byte[0])
}

fn read_bool(reader: &mut impl Read) -> io::Result<bool> {
    match read_byte(reader)? {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(invalid()),
    }
}

fn write_string(writer: &mut impl Write, value: &str) -> io::Result<()> {
    write_u32(writer, value.len())?;
    writer.write_all(value.as_bytes())
}

fn read_string(reader: &mut impl Read, max: usize) -> io::Result<String> {
    let len = read_count(reader, max)?;
    let mut bytes = vec![0; len];
    reader.read_exact(&mut bytes)?;
    String::from_utf8(bytes).map_err(|_| invalid())
}

fn write_path(writer: &mut impl Write, path: Option<&Path>) -> io::Result<()> {
    let Some(path) = path else {
        return write_u32(writer, 0);
    };
    let units: Vec<u16> = path.as_os_str().encode_wide().collect();
    write_u32(writer, units.len() + 1)?;
    for unit in units {
        writer.write_all(&unit.to_le_bytes())?;
    }
    Ok(())
}

fn read_path(reader: &mut impl Read) -> io::Result<Option<PathBuf>> {
    let count = read_count(reader, 32_768)?;
    if count == 0 {
        return Ok(None);
    }
    let mut units = Vec::with_capacity(count - 1);
    for _ in 1..count {
        let mut bytes = [0; 2];
        reader.read_exact(&mut bytes)?;
        units.push(u16::from_le_bytes(bytes));
    }
    let name = PathBuf::from(OsString::from_wide(&units));
    if name.is_absolute() && !units.contains(&0) {
        Ok(Some(name))
    } else {
        Err(invalid())
    }
}

fn write_paths(writer: &mut impl Write, paths: &[PathBuf]) -> io::Result<()> {
    write_u32(writer, paths.len().min(MAX_ITEMS))?;
    for path in paths.iter().take(MAX_ITEMS) {
        write_path(writer, Some(path))?;
    }
    Ok(())
}

fn read_paths(reader: &mut impl Read) -> io::Result<Vec<PathBuf>> {
    let count = read_count(reader, MAX_ITEMS)?;
    (0..count)
        .map(|_| read_path(reader)?.ok_or_else(invalid))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_pane_session_restores_terminal_name_and_order() -> io::Result<()> {
        let _ole = Ole::init()?;
        let class = "MakerMixedTerminalSessionTest";
        setup(class, window_proc)?;
        chrome::register()?;
        terminal::register()?;
        let window = main_window(class)?;
        let mut app = App::new(window)?;
        app.terminal_command(terminal::NEW_CMD)?;
        assert!(app.documents[0].browser.is_some());
        assert_eq!(app.untitled, 0);
        let lower = app.active_group();
        let terminal = app.active.unwrap();
        let directory = app.documents[terminal]
            .terminal
            .as_ref()
            .unwrap()
            .directory()
            .to_owned();
        app.documents[terminal].label = "Build 콘솔".into();
        app.new_document()?;
        let file = app.active.unwrap();
        let label = app.documents[file].label.clone();
        let state = app.session_snapshot()?;
        let mut bytes = Vec::new();
        state.write(&mut bytes)?;
        let restored_window = main_window(class)?;
        let mut restored = App::new(restored_window)?;
        restored.restore_session_state(Session::read(&mut bytes.as_slice())?);
        assert_eq!(restored.editor_groups(), [0, lower]);
        assert!(restored.documents[0].browser.is_some());
        assert_eq!(restored.terminal.lower_group, Some(lower));
        assert_eq!(restored.active, Some(file));
        assert_eq!(restored.documents[file].label, label);
        assert_eq!(restored.documents[terminal].group, lower);
        assert_eq!(restored.documents[terminal].label, "Build 콘솔");
        assert_eq!(
            restored.documents[terminal]
                .terminal
                .as_ref()
                .unwrap()
                .saved(),
            (1, directory)
        );
        assert!(!is_shown(restored.documents[terminal].editor));
        restored.activate(terminal, true);
        assert!(is_shown(restored.documents[terminal].editor));
        unsafe {
            DestroyWindow(window);
            DestroyWindow(restored_window);
        }
        Ok(())
    }
    #[test]
    fn preserves_editor_and_explorer_split_sizes() {
        let session = Session {
            active: Some(1),
            other: Some(2),
            active_right: true,
            open: (0..3)
                .map(|index| Entry {
                    path: None,
                    label: index.to_string(),
                    draft: Some(String::new()),
                    encoding: Encoding::default(),
                    position: Selection::default(),
                    scroll: Point::default(),
                })
                .collect(),
            editor_layout: Some((true, 63, 37)),
            secondary: Some(PathBuf::from(r"C:\dev\second")),
            groups: vec![0, 1, 0],
            fullscreen: true,
            ..Session::default()
        };
        let mut bytes = Vec::new();
        session.write(&mut bytes).unwrap();
        let restored = Session::read(&mut bytes.as_slice()).unwrap();
        assert_eq!(restored.editor_layout, session.editor_layout);
        assert_eq!(restored.secondary, session.secondary);
        assert_eq!(restored.groups, session.groups);
        assert!(restored.fullscreen);
        assert!(restored.editor_panes.is_none());
        let legacy = EditorLayout::legacy(&restored);
        assert_eq!(legacy.tree.groups(), [0, 1]);
        assert_eq!(legacy.groups, [0, 1, 0]);
        assert_eq!(legacy.selected, [Some(2), Some(1)]);
        let layout = legacy.tree.layout(Rect::from_size(0, 0, 120, 100), 0);
        assert!(layout.dividers[0].stacked);
        assert_eq!(layout.panes[0].1.height(), 63);
    }

    #[test]
    fn preserves_nested_editor_panes_and_terminal_order() {
        let mut tree = PaneTree::new(0);
        assert!(tree.split(0, 3, 11, false, true));
        assert!(tree.split(3, 7, 13, true, true));
        assert!(tree.split(0, 1, 12, true, true));
        assert!(tree.set_ratio(13, 68));
        let editor = EditorLayout {
            tree,
            groups: vec![7, 1, 3, 0],
            selected: vec![Some(3), Some(1), None, Some(2), None, None, None, Some(0)],
        };
        let area = Rect::from_size(12, 30, 1130, 640);
        let expected = editor.tree.layout(area, 6);
        let mut terminal_layout = PaneTree::new(0);
        assert!(terminal_layout.split(0, 1, 0, true, false));
        assert!(terminal_layout.split(1, 2, 1, false, true));
        let expected_terminal = terminal_layout.layout(area, 3);
        let session = Session {
            active: Some(0),
            open: (0..4)
                .map(|index| Entry {
                    path: None,
                    label: index.to_string(),
                    draft: Some("draft".to_owned()),
                    encoding: Encoding::default(),
                    position: Selection::default(),
                    scroll: Point::default(),
                })
                .collect(),
            terminal: terminal::SavedPanel {
                visible: true,
                active: 2,
                tabs: (0..4).map(|_| (0, PathBuf::from(r"C:\dev"))).collect(),
                panes: vec![3, 0, 2],
                layout: Some(terminal_layout),
            },
            editor_layout: Some((false, 50, 35)),
            editor_panes: Some(editor),
            groups: vec![0; 4],
            ..Session::default()
        };
        let mut bytes = Vec::new();
        session.write(&mut bytes).unwrap();
        let restored = Session::read(&mut bytes.as_slice()).unwrap();
        assert_eq!(restored.active, Some(0));
        assert_eq!(restored.terminal.active, 2);
        assert_eq!(restored.terminal.panes, [3, 0, 2]);
        assert!(restored.terminal.layout.unwrap().layout(area, 3).panes == expected_terminal.panes);
        let mut editor = restored.editor_panes.unwrap();
        assert_eq!(editor.groups, [7, 1, 3, 0]);
        assert_eq!(editor.selected, session.editor_panes.unwrap().selected);
        let layout = editor.tree.layout(area, 6);
        assert!(layout.panes == expected.panes);
        assert_eq!(
            layout
                .dividers
                .iter()
                .map(|divider| divider.id)
                .collect::<Vec<_>>(),
            [11, 12, 13]
        );
        editor.prune(&HashSet::from([1, 3, 7]));
        assert_eq!(editor.tree.groups(), [1, 3, 7]);
    }

    #[test]
    fn preserves_unicode_drafts_and_tab_selection() {
        let session = Session {
            active: Some(0),
            window: Some(SavedWindow {
                normal: Rect::from_size(-700, 20, 860, 580),
                maximized: true,
            }),
            open: vec![Entry {
                path: Some(PathBuf::from(r"C:\dev\한글.rs")),
                label: "한글.rs".into(),
                draft: Some("fn 이름() {} 🦀\n".into()),
                encoding: Encoding {
                    bom: true,
                    crlf: true,
                },
                position: Selection { start: 4, end: 6 },
                scroll: Point { x: 7, y: 30 },
            }],
            ..Session::default()
        };
        let mut bytes = Vec::new();
        session.write(&mut bytes).unwrap();
        let read = Session::read(&mut bytes.as_slice()).unwrap();
        assert_eq!(read.active, Some(0));
        assert_eq!(read.open[0].draft, session.open[0].draft);
        assert_eq!(read.open[0].path, session.open[0].path);
        assert_eq!(read.open[0].position, session.open[0].position);
        assert!(read.open[0].encoding.crlf);
        let window = read.window.expect("saved window");
        assert_eq!(window.normal.left, -700);
        assert_eq!(window.normal.width(), 860);
        assert!(window.maximized);

        let previous = &bytes[..bytes.len() - 18];
        assert!(Session::read(&mut &previous[..]).unwrap().window.is_none());
    }
}
