use super::*;
use std::sync::LazyLock;

const CLASS: &str = "MakerMediaPicker";
const UP: usize = 1;
const LOCATION: usize = 2;
const FILTER: usize = 3;
const FILES: usize = 4;
const NATIVE: usize = 5;
const INSERT: usize = 6;
const CANCEL: usize = 7;
const DRAW: usize = 8;
const LB_GETCURSEL: u32 = 0x0188;
const LB_SETCURSEL: u32 = 0x0186;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Target {
    Image(Handle),
    Audio { editor: Handle, frame: usize },
    AudioTrack { editor: Handle, start: usize },
    Video { editor: Handle, audio: bool },
    Codex(Handle),
}

impl Target {
    fn editor(self) -> Handle {
        match self {
            Self::Image(editor)
            | Self::Codex(editor)
            | Self::Audio { editor, .. }
            | Self::AudioTrack { editor, .. }
            | Self::Video { editor, .. } => editor,
        }
    }

    fn accepts(self, path: &Path) -> bool {
        match self {
            Self::Image(_) => image_view::is_raster(path) || image_view::is_svg(path),
            Self::Audio { .. } | Self::AudioTrack { .. } | Self::Video { audio: true, .. } => {
                audio_view::supported(path)
            }
            Self::Video { audio: false, .. } => image_view::is_raster(path),
            Self::Codex(_) => true,
        }
    }

    fn title(self) -> &'static str {
        i18n::text(match self {
            Self::Image(_) | Self::Video { audio: false, .. } => "media.picker.image",
            Self::Audio { .. } | Self::Video { audio: true, .. } => "media.picker.audio",
            Self::AudioTrack { .. } => "audio.project.add",
            Self::Codex(_) => "codex.attach",
        })
    }

    fn filter(self) -> &'static str {
        i18n::text(match self {
            Self::Image(_) => "media.picker.image.filter",
            Self::Video { audio: false, .. } => "video.edit.image_filter",
            Self::Audio { .. } | Self::AudioTrack { .. } | Self::Video { audio: true, .. } => {
                "media.picker.audio.filter"
            }
            Self::Codex(_) => "codex.attach",
        })
    }

    fn attachments(self) -> bool {
        matches!(self, Self::Codex(_))
    }
}

struct Entry {
    path: PathBuf,
    directory: bool,
    name: String,
    lower_name: String,
}

impl Entry {
    fn new(path: PathBuf, directory: bool) -> Self {
        let name = file_name(&path).into_owned();
        let lower_name = name.to_lowercase();
        Self {
            path,
            directory,
            name,
            lower_name,
        }
    }
}

struct Picker {
    window: Handle,
    owner: Handle,
    target: Target,
    controls: [Handle; 8],
    folder: Option<PathBuf>,
    entries: Vec<Entry>,
    rows: Vec<usize>,
    error: Option<String>,
}

impl Picker {
    fn control(&self, id: usize) -> Handle {
        self.controls[id - 1]
    }

    fn layout(&self) {
        let dpi = unsafe { GetDpiForWindow(self.window) }.max(96) as i32;
        let px = |n| n * dpi / 96;
        let area = bounds(self.window);
        let (left, right) = (px(16), area.right - px(16));
        let row = px(30);
        let footer = area.bottom - px(16) - row;
        let list_top = px(92);
        let list_bottom = footer - px(34);
        for (id, x, y, w, h) in [
            (UP, left, px(16), px(78), row),
            (LOCATION, left + px(86), px(16), right - left - px(86), row),
            (FILTER, left, px(54), right - left, row),
            (FILES, left, list_top, right - left, list_bottom - list_top),
            (NATIVE, left, footer, px(172), row),
            (CANCEL, right - px(88), footer, px(88), row),
            (INSERT, right - px(184), footer, px(88), row),
        ] {
            place(self.control(id), x, y, w.max(0), h.max(0));
            show(self.control(id), id != NATIVE || !self.target.attachments());
        }
        send(self.control(FILES), LB_SETITEMHEIGHT, 0, px(25) as isize);
        let draw = self.control(DRAW);
        place(draw, left + px(180), footer, px(108), row);
        show(
            draw,
            matches!(self.target, Target::Video { audio: false, .. }),
        );
    }

    fn navigate(&mut self, folder: Option<PathBuf>) -> io::Result<()> {
        let mut entries: Vec<_> = if let Some(folder) = &folder {
            browser::local_entries(folder)?
                .filter(|(path, directory)| *directory || self.target.accepts(path))
                .map(|(path, directory)| Entry::new(path, directory))
                .collect()
        } else {
            drive_roots().map(|path| Entry::new(path, true)).collect()
        };
        entries.sort_by(|a, b| {
            (!a.directory, &a.lower_name, &a.name).cmp(&(!b.directory, &b.lower_name, &b.name))
        });
        self.folder = folder;
        self.entries = entries;
        self.sync_location();
        title(self.control(FILTER), "");
        enable_control(self.control(UP), self.folder.is_some());
        self.filter_rows();
        Ok(())
    }

    fn sync_location(&self) {
        let label = self.folder.as_deref().map_or_else(
            || i18n::text("media.picker.drives").into(),
            |path| path.as_os_str().to_string_lossy(),
        );
        title(self.control(LOCATION), &label);
    }

    fn filter_rows(&mut self) {
        let filter = caption(self.control(FILTER)).trim().to_lowercase();
        let list = self.control(FILES);
        painting(list, false);
        send(list, LB_RESETCONTENT, 0, 0);
        self.rows.clear();
        for (index, entry) in self.entries.iter().enumerate() {
            if !entry.lower_name.contains(&filter) {
                continue;
            }
            let icon = if entry.directory {
                chrome::folder_icon(&entry.path, false)
            } else {
                chrome::file_icon(Some(&entry.path))
            };
            list_entry(list, &entry.name, icon);
            self.rows.push(index);
        }
        if !filter.is_empty() && !self.rows.is_empty() {
            self.select_row(0);
        }
        painting(list, true);
        repaint(list);
        self.update_selection();
    }

    fn selected(&self) -> Option<&Entry> {
        let list = self.control(FILES);
        if self.target.attachments() {
            return list_selection(list)
                .into_iter()
                .filter_map(|row| self.entry_at(row))
                .min_by_key(|entry| entry.directory);
        }
        self.entry_at(usize::try_from(send(list, LB_GETCURSEL, 0, 0)).ok()?)
    }

    fn entry_at(&self, row: usize) -> Option<&Entry> {
        self.rows
            .get(row)
            .and_then(|&index| self.entries.get(index))
    }

    fn select_row(&self, row: usize) {
        let list = self.control(FILES);
        if self.target.attachments() {
            list_set_caret(list, row);
            send(list, LB_SETSEL, 1, row as isize);
        } else {
            send(list, LB_SETCURSEL, row, 0);
        }
    }

    fn update_selection(&mut self) {
        let insert = self.control(INSERT);
        title(
            insert,
            i18n::text(if self.selected().is_some_and(|entry| entry.directory) {
                "ui.open"
            } else if self.target.attachments() {
                "codex.attach_selected"
            } else {
                "media.picker.insert"
            }),
        );
        enable_control(insert, self.selected().is_some());
        self.error = None;
        repaint(self.window);
    }

    fn up(&mut self) -> io::Result<()> {
        let Some(folder) = self.folder.clone() else {
            return Ok(());
        };
        self.navigate(folder.parent().map(Path::to_owned))?;
        if let Some(row) = self
            .rows
            .iter()
            .position(|&index| same_path(&self.entries[index].path, &folder))
        {
            self.select_row(row);
            self.update_selection();
        }
        Ok(())
    }

    fn read_location(&self) -> io::Result<PathBuf> {
        let input = caption(self.control(LOCATION));
        let input = input.trim().trim_matches('"');
        let base = self.folder.clone().map_or_else(std::env::current_dir, Ok)?;
        let direct = Path::new(input);
        if self.folder.is_none() && !direct.is_absolute() {
            return Err(io::Error::other(i18n::text(
                "ui.enter.the.full.path.including.the.drive",
            )));
        }
        std::path::absolute(browser::target_path(&base, input)?)
    }

    fn choose(&mut self, id: usize) -> io::Result<Option<PathBuf>> {
        let path = if id == LOCATION {
            self.read_location()?
        } else if let Some(entry) = self.selected() {
            entry.path.clone()
        } else {
            return Ok(None);
        };
        let info = fs::metadata(&path)?;
        if info.is_dir() {
            self.navigate(Some(path))?;
            return Ok(None);
        }
        if !info.is_file() || !self.target.accepts(&path) {
            return Err(io::Error::other(i18n::text("media.picker.unsupported")));
        }
        Ok(Some(path))
    }

    fn choose_attachments(&mut self, id: usize) -> io::Result<Vec<PathBuf>> {
        if id != LOCATION {
            let files: Vec<_> = list_selection(self.control(FILES))
                .into_iter()
                .filter_map(|row| self.entry_at(row))
                .filter(|entry| !entry.directory)
                .map(|entry| entry.path.clone())
                .collect();
            if !files.is_empty() {
                return Ok(files);
            }
        }
        Ok(self.choose(id)?.into_iter().collect())
    }
}

thread_local! {
    static PICKER: RefCell<Option<Picker>> = const { RefCell::new(None) };
}

fn with_picker<T>(f: impl FnOnce(&mut Picker) -> T) -> Option<T> {
    PICKER
        .try_with(|slot| slot.try_borrow_mut().ok()?.as_mut().map(f))
        .ok()
        .flatten()
}

fn open(owner: Handle, target: Target, folder: PathBuf, dpi: i32) -> io::Result<()> {
    static REGISTERED: LazyLock<io::Result<()>> =
        LazyLock::new(|| register_class(CLASS, procedure));
    REGISTERED
        .as_ref()
        .map_err(|error| io::Error::other(error.to_string()))?;
    if let Some((window, current)) = with_picker(|picker| (picker.window, picker.target)) {
        if current == target {
            unsafe { SetForegroundWindow(window) };
            return Ok(());
        }
        unsafe { DestroyWindow(window) };
    }
    let (width, height) = if target.attachments() {
        (510, 390)
    } else {
        (654, 482)
    };
    let window = tool_window(
        CLASS,
        target.title(),
        owner,
        Point {
            x: width * dpi / 96,
            y: height * dpi / 96,
        },
    )?;
    let button = |id| child(window, id, "BUTTON", "", BS_OWNERDRAW | WS_TABSTOP);
    let input = |id| ui::input(window, id, "", WS_BORDER | ES_AUTOHSCROLL | WS_TABSTOP);
    let controls = (|| {
        Ok::<_, io::Error>([
            button(UP)?,
            input(LOCATION)?,
            input(FILTER)?,
            child(
                window,
                FILES,
                "LISTBOX",
                "",
                WS_BORDER
                    | WS_TABSTOP
                    | WS_VSCROLL
                    | LBS_HASSTRINGS
                    | LBS_NOTIFY
                    | LBS_OWNERDRAWFIXED
                    | LBS_NOINTEGRALHEIGHT
                    | if target.attachments() {
                        LBS_EXTENDEDSEL
                    } else {
                        0
                    },
            )?,
            button(NATIVE)?,
            button(INSERT)?,
            button(CANCEL)?,
            child(
                window,
                DRAW,
                "BUTTON",
                video_edit::tr("draw"),
                BS_OWNERDRAW | WS_TABSTOP,
            )?,
        ])
    })();
    let controls = match controls {
        Ok(controls) => controls,
        Err(error) => {
            unsafe { DestroyWindow(window) };
            return Err(error);
        }
    };
    let mut picker = Picker {
        window,
        owner,
        target,
        controls,
        folder: None,
        entries: Vec::new(),
        rows: Vec::new(),
        error: None,
    };
    if let Err(error) = picker.navigate(Some(folder)) {
        let _ = picker.navigate(None);
        picker.error = Some(error.to_string());
    }
    PICKER.with_borrow_mut(|slot| *slot = Some(picker));
    refresh();
    show(window, true);
    unsafe {
        SetForegroundWindow(window);
        SetFocus(controls[FILTER - 1]);
    }
    Ok(())
}

pub(super) fn refresh() {
    let Some(palette) = PAINT.get() else {
        return;
    };
    with_picker(|picker| {
        title(picker.window, picker.target.title());
        title_theme(
            picker.window,
            palette.chrome_rgb & 255 < 128,
            palette.chrome_rgb,
            palette.foreground,
        );
        title(picker.control(UP), i18n::text("media.picker.up"));
        title(picker.control(NATIVE), i18n::text("media.picker.native"));
        title(picker.control(CANCEL), i18n::text("image.cancel"));
        edit_hint(picker.control(FILTER), i18n::text("media.picker.search"));
        for control in picker.controls {
            set_font(control, palette.font);
        }
        picker.layout();
        let error = picker.error.take();
        picker.update_selection();
        picker.error = error;
    });
}

pub(super) fn close_for(editor: Handle) {
    if let Some(window) =
        with_picker(|picker| (picker.target.editor() == editor).then_some(picker.window)).flatten()
    {
        unsafe { DestroyWindow(window) };
    }
}

fn show_picker_error(error: io::Error) {
    with_picker(|picker| {
        picker.error = Some(error.to_string());
        repaint(picker.window);
    });
}

fn insert_files(window: Handle, paths: Vec<PathBuf>) {
    let Some((owner, target)) =
        with_picker(|picker| (picker.window == window).then_some((picker.owner, picker.target)))
            .flatten()
    else {
        return;
    };
    match with_app(|app| match target {
        Target::Codex(editor) => app.attach_codex_picker_files(editor, paths),
        _ => app.insert_media_file(target, &paths[0]),
    }) {
        Some(Ok(())) => {
            unsafe {
                DestroyWindow(window);
                SetForegroundWindow(owner);
            }
            if let Target::Video { editor, .. } = target {
                video_edit::focus(editor);
            } else {
                with_app(|app| app.focus_editor());
            }
        }
        Some(Err(error)) => show_picker_error(error),
        None => {}
    }
}

fn action(window: Handle, id: usize) {
    if id == DRAW {
        match video_edit::draw_new() {
            Ok(()) => {
                unsafe { DestroyWindow(window) };
            }
            Err(error) => show_picker_error(error),
        }
        return;
    }
    if matches!(id, LOCATION | FILES | FILTER | INSERT)
        && let Some(result) = with_picker(|picker| {
            picker
                .target
                .attachments()
                .then(|| picker.choose_attachments(id))
        })
        .flatten()
    {
        match result {
            Ok(paths) if !paths.is_empty() => insert_files(window, paths),
            Ok(_) => {}
            Err(error) => show_picker_error(error),
        }
        return;
    }
    let chosen = match id {
        CANCEL => {
            unsafe { DestroyWindow(window) };
            return;
        }
        NATIVE => {
            let Some((folder, filter)) =
                with_picker(|picker| (picker.folder.clone(), picker.target.filter()))
            else {
                return;
            };
            folder
                .map_or_else(std::env::current_dir, Ok)
                .and_then(|folder| select_file_dialog(window, &folder, filter))
        }
        UP => with_picker(|picker| picker.up().map(|_| None)).unwrap_or(Ok(None)),
        LOCATION | FILES | FILTER | INSERT => {
            with_picker(|picker| picker.choose(id)).unwrap_or(Ok(None))
        }
        _ => return,
    };
    match chosen {
        Ok(Some(path)) => insert_files(window, vec![path]),
        Ok(None) => {}
        Err(error) => show_picker_error(error),
    }
}

pub(super) fn key(target: Handle, key: i32) -> Option<bool> {
    let (window, filter, location, list) = with_picker(|picker| {
        is_child(picker.window, target).then(|| {
            (
                picker.window,
                picker.control(FILTER),
                picker.control(LOCATION),
                picker.control(FILES),
            )
        })
    })
    .flatten()?;
    let down = |code| unsafe { GetKeyState(code) < 0 };
    match key {
        27 => action(window, CANCEL),
        13 => action(window, unsafe { GetDlgCtrlID(target) } as usize),
        9 => next_dialog_control(window, target, down(0x10)),
        0x26 if down(0x12) => action(window, UP),
        0x28 if target == filter => {
            if send(list, LB_GETCOUNT, 0, 0) > 0 {
                with_picker(|picker| {
                    if picker.selected().is_none() {
                        picker.select_row(0);
                    }
                    picker.update_selection();
                });
                unsafe { SetFocus(list) };
            }
        }
        0x4c | 0x46 if down(0x11) => {
            let input = if key == 0x4c { location } else { filter };
            unsafe { SetFocus(input) };
            send(input, 0x00b1, 0, -1); // EM_SETSEL
        }
        _ => return Some(false),
    }
    Some(true)
}

extern "system" fn procedure(window: Handle, message: u32, wp: usize, lp: isize) -> isize {
    match message {
        WM_PAINT => buffered_paint(window, |dc, area| {
            if let Some(palette) = PAINT.get() {
                fill(dc, area, palette.chrome);
                with_picker(|picker| {
                    let list = relative_rect(picker.control(FILES), window);
                    let footer = relative_rect(picker.control(NATIVE), window);
                    let message = picker
                        .error
                        .as_deref()
                        .or_else(|| {
                            picker
                                .rows
                                .is_empty()
                                .then(|| i18n::text("media.picker.empty"))
                        })
                        .unwrap_or("");
                    draw_label(
                        dc,
                        Rect {
                            left: list.left,
                            top: list.bottom,
                            right: list.right,
                            bottom: footer.top,
                        },
                        message,
                        palette.font,
                        palette.foreground,
                        false,
                    );
                });
            }
        }),
        WM_ERASEBKGND => return 1,
        WM_CLOSE => action(window, CANCEL),
        WM_DESTROY => {
            let _ = PICKER.try_with(|slot| {
                if let Ok(mut active) = slot.try_borrow_mut()
                    && active
                        .as_ref()
                        .is_some_and(|picker| picker.window == window)
                {
                    active.take();
                }
            });
        }
        WM_SIZE => {
            with_picker(|picker| picker.layout());
        }
        WM_DPICHANGED => {
            let rect = unsafe { &*(lp as *const Rect) };
            place(window, rect.left, rect.top, rect.width(), rect.height());
            refresh();
        }
        WM_COMMAND => match (wp & 0xffff, wp >> 16) {
            (UP | NATIVE | INSERT | CANCEL | DRAW, 0) => action(window, wp & 0xffff),
            (FILES, 1) => {
                with_picker(Picker::update_selection);
            }
            (FILES, 2) => action(window, FILES),
            (FILTER, event) if event == EN_CHANGE as usize => {
                with_picker(Picker::filter_rows);
            }
            _ => {}
        },
        WM_DRAWITEM => {
            if let Some(palette) = PAINT.get() {
                let item = unsafe { &*(lp as *const DrawItem) };
                if item.id as usize == FILES {
                    chrome::paint_file_row(
                        item,
                        palette,
                        unsafe { GetDpiForWindow(window) }.max(96) as i32,
                    );
                } else {
                    ui::dialog_button(item, palette, item.id as usize == INSERT, palette.chrome);
                }
                return 1;
            }
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            if let Some(palette) = PAINT.get() {
                let (background, brush) = if message == WM_CTLCOLOREDIT {
                    (palette.control_rgb, palette.control)
                } else {
                    (palette.panel_rgb, palette.panel)
                };
                unsafe {
                    SetTextColor(wp as Handle, palette.foreground);
                    SetBkColor(wp as Handle, background);
                }
                return brush;
            }
        }
        _ => return unsafe { DefWindowProcW(window, message, wp, lp) },
    }
    0
}

impl App {
    pub(super) fn open_media_picker(&self, target: Target) -> io::Result<()> {
        let folder = self
            .documents
            .iter()
            .find(|doc| doc.editor == target.editor())
            .and_then(|doc| doc.path.as_deref())
            .and_then(audio_view::source_folder)
            .filter(|path| path.is_dir())
            .or(self.root.as_deref())
            .map(Path::to_owned)
            .map_or_else(std::env::current_dir, Ok)?;
        open(self.window, target, folder, self.dpi)
    }

    fn insert_media_file(&mut self, target: Target, path: &Path) -> io::Result<()> {
        if !target.accepts(path) {
            return Err(io::Error::other(i18n::text("media.picker.unsupported")));
        }
        let index = self
            .documents
            .iter()
            .position(|doc| doc.editor == target.editor())
            .ok_or_else(|| io::Error::other(i18n::text("media.picker.target")))?;
        match target {
            Target::Image(_) if self.documents[index].image.is_some() => {
                self.insert_image_file(index, path)?;
                if self.active != Some(index) {
                    self.activate(index, false);
                }
                Ok(())
            }
            Target::Audio { frame, .. } if self.documents[index].audio.is_some() => {
                self.insert_audio_file(index, frame, path)
            }
            Target::AudioTrack { start, .. } if self.documents[index].audio.is_some() => {
                self.add_audio_track(index, Some(path), start)
            }
            Target::Video { editor, audio } if self.documents[index].video.is_some() => {
                self.insert_video_asset(editor, path, audio)
            }
            _ => Err(io::Error::other(i18n::text("media.picker.target"))),
        }
    }

    #[cfg(test)]
    pub(super) fn read_test_codex_selection(
        &self,
        editor: Handle,
        paths: &[PathBuf],
    ) -> io::Result<Vec<PathBuf>> {
        let result = with_picker(|picker| {
            assert!(picker.target == Target::Codex(editor));
            assert!(!is_shown(picker.control(NATIVE)));
            for path in paths {
                let row = picker
                    .rows
                    .iter()
                    .position(|&index| &picker.entries[index].path == path)
                    .unwrap();
                picker.select_row(row);
            }
            picker.update_selection();
            assert_eq!(
                caption(picker.control(INSERT)),
                i18n::text("codex.attach_selected")
            );
            picker.choose_attachments(INSERT)
        })
        .expect("the Codex button opened the Maker picker");
        close_for(editor);
        result
    }

    #[cfg(test)]
    pub(super) fn verify_media_picker(&mut self) -> io::Result<()> {
        let folder =
            std::env::temp_dir().join(format!("maker-media-picker-{}", std::process::id()));
        fs::create_dir_all(&folder)?;
        let assets = folder.join("assets");
        fs::create_dir_all(&assets)?;
        let audio = folder.join("track.wav");
        let addition = assets.join("삽입.WAV");
        let picture = folder.join("picture.png");
        let unrelated = folder.join("notes.txt");
        let encode = |samples: &[i16]| -> io::Result<Vec<u8>> {
            let mut bytes = audio_view::blank_file(&audio)?;
            let data_size = samples.len() as u32 * 2;
            bytes[4..8].copy_from_slice(&(36 + data_size).to_le_bytes());
            bytes[40..44].copy_from_slice(&data_size.to_le_bytes());
            bytes.extend(samples.iter().flat_map(|sample| sample.to_le_bytes()));
            Ok(bytes)
        };
        fs::write(&audio, encode(&[100, 200, 300, 400])?)?;
        fs::write(&addition, encode(&[900, 901])?)?;
        fs::write(&unrelated, "notes")?;
        image::RgbaImage::new(8, 6)
            .save(&picture)
            .map_err(io::Error::other)?;

        self.open_path(&audio)?;
        let index = self.active.unwrap();
        let editor = self.documents[index].editor;
        let view = self.documents[index].audio.as_mut().unwrap();
        view.cursor = audio_view::Cursor {
            anchor: 3,
            frame: 1,
        };
        let surface = view.surface;
        assert!(self.keyboard_audio(surface, 0x2d, false, false, false));
        let target = Target::Audio { editor, frame: 1 };
        assert!(
            with_picker(|picker| {
                assert!(picker.target == target);
                assert!(
                    picker
                        .entries
                        .iter()
                        .all(|entry| entry.directory || target.accepts(&entry.path))
                );
                assert!(is_shown(picker.control(NATIVE)));
                let folder_row = picker
                    .rows
                    .iter()
                    .position(|&row| picker.entries[row].path == assets)
                    .unwrap();
                send(picker.control(FILES), LB_SETCURSEL, folder_row, 0);
                assert!(picker.choose(FILES).unwrap().is_none());
                assert_eq!(picker.folder.as_deref(), Some(assets.as_path()));
                picker.control(FILTER)
            })
            .is_some()
        );
        let filter = with_picker(|picker| picker.control(FILTER)).unwrap();
        title(filter, "삽입");
        let path = with_picker(|picker| picker.choose(FILTER))
            .unwrap()?
            .unwrap();
        assert_eq!(path, addition);
        self.insert_media_file(target, &path)?;
        assert!(self.save_document(index, false)?);
        assert_eq!(fs::read(&audio)?, encode(&[100, 900, 901, 200, 300, 400])?);
        self.remove_document(index, false);
        assert!(with_picker(|_| ()).is_none());

        self.open_path(&picture)?;
        let index = self.active.unwrap();
        let editor = self.documents[index].editor;
        let view = self.documents[index].image.as_mut().unwrap();
        let surface = view.surface;
        view.open_tools();
        assert!(self.keyboard_image(surface, 0x49, false, false, false));
        let target = Target::Image(editor);
        let chosen = with_picker(|picker| {
            assert!(picker.target == target);
            assert!(
                picker
                    .entries
                    .iter()
                    .all(|entry| entry.directory || entry.path == picture)
            );
            title(picker.control(LOCATION), &picture.to_string_lossy());
            picker.choose(LOCATION)
        })
        .unwrap()?
        .unwrap();
        self.insert_media_file(target, &chosen)?;
        assert!(self.cancel_image_insert(surface));
        self.remove_document(index, false);
        assert!(with_picker(|_| ()).is_none());
        for path in [audio, addition, picture, unrelated] {
            fs::remove_file(path)?;
        }
        fs::remove_dir(assets)?;
        fs::remove_dir(folder)?;
        Ok(())
    }
}
