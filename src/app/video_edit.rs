use super::*;
use project::{Clip, Effect, Key, Kind, Pose, Project, Store};
use render::Source;
use resvg::tiny_skia::Pixmap;
use std::sync::{LazyLock, atomic::AtomicU32};

mod project;
mod render;
#[cfg(test)]
mod tests;
mod ui_window;
use ui_window::*;
pub(super) use ui_window::{draw_new, keyboard};

pub(super) fn tr(key: &'static str) -> &'static str {
    i18n::lookup(&format!("video.edit.{key}")).unwrap_or(key)
}

thread_local! { static EDITOR: RefCell<Option<Editor>> = const { RefCell::new(None) }; }

struct Frame {
    size: (u32, u32),
    pixels: Vec<u8>,
}

struct Job {
    result: mpsc::Receiver<io::Result<()>>,
    cancelled: Arc<AtomicBool>,
    progress: Arc<AtomicU32>,
    path: PathBuf,
    preview: bool,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

#[derive(Clone, Copy)]
enum Gesture {
    Scrub,
    Clip {
        index: usize,
        from: f64,
        start: f64,
        end: f64,
        span: f64,
    },
    Pose {
        index: usize,
        key: usize,
        from: Point,
        before: Pose,
        mode: u8,
    },
}

struct Editor {
    window: Handle,
    document: Handle,
    source: PathBuf,
    store: Store,
    project: Project,
    facts: Source,
    probe: Option<mpsc::Receiver<io::Result<Source>>>,
    has_facts: bool,
    source_error: Option<String>,
    time: f64,
    frame: Option<Frame>,
    requested_time: f64,
    frame_job: Option<mpsc::Receiver<io::Result<Frame>>>,
    assets: Vec<Option<Pixmap>>,
    composed: Option<AlphaBitmap>,
    controls: Controls,
    selected: Option<usize>,
    key: usize,
    gesture: Option<Gesture>,
    job: Option<Job>,
}

fn with_editor<T>(f: impl FnOnce(&mut Editor) -> T) -> Option<T> {
    EDITOR.with(|slot| slot.try_borrow_mut().ok()?.as_mut().map(f))
}

fn worker<T: Send + 'static>(
    operation: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<mpsc::Receiver<io::Result<T>>> {
    let (sender, receiver) = mpsc::channel();
    thread::Builder::new()
        .name("maker-video-edit".into())
        .spawn(move || {
            let _ = sender.send(operation());
        })?;
    Ok(receiver)
}

fn poll<T>(operation: &mut Option<mpsc::Receiver<io::Result<T>>>) -> Option<io::Result<T>> {
    let result = match operation.as_ref()?.try_recv() {
        Ok(result) => result,
        Err(mpsc::TryRecvError::Empty) => return None,
        Err(mpsc::TryRecvError::Disconnected) => Err(io::Error::other(tr("export_error"))),
    };
    *operation = None;
    Some(result)
}

impl Editor {
    fn open(
        owner: Handle,
        document: Handle,
        root: Option<&Path>,
        source: PathBuf,
    ) -> io::Result<()> {
        if with_editor(|editor| {
            if editor.document == document
                || same_path(&source, &editor.store.0.join("preview.mp4"))
            {
                show(editor.window, true);
                unsafe { SetForegroundWindow(editor.window) };
                editor.reload_assets();
                true
            } else {
                false
            }
        })
        .unwrap_or(false)
        {
            return Ok(());
        }
        if with_editor(|editor| editor.job.is_some()).unwrap_or(false) {
            return Err(io::Error::other(tr("finish_render")));
        }
        if let Some(window) = with_editor(|editor| editor.window) {
            unsafe { DestroyWindow(window) };
        }
        static REGISTER: LazyLock<io::Result<()>> = LazyLock::new(register);
        REGISTER
            .as_ref()
            .map_err(|error| io::Error::other(error.to_string()))?;
        let store = Store::new(root, &source);
        let project = store.load()?;
        let path = source.clone();
        let probe = worker(move || render::probe(&path))?;
        let window = tool_window(
            CLASS,
            &format!("{} — {}", tr("title"), file_name(&source)),
            owner,
            Point { x: 1130, y: 760 },
        )?;
        enable_window_resize(window);
        if let Some(paint) = PAINT.get() {
            title_theme(
                window,
                paint.chrome_rgb & 255 < 128,
                paint.chrome_rgb,
                paint.foreground,
            );
        }
        let controls = match Controls::create(window) {
            Ok(controls) => controls,
            Err(error) => {
                unsafe { DestroyWindow(window) };
                return Err(error);
            }
        };
        let mut editor = Editor {
            window,
            document,
            source,
            store,
            project,
            facts: Source::default(),
            probe: Some(probe),
            has_facts: false,
            source_error: None,
            time: 0.0,
            frame: None,
            requested_time: -1.0,
            frame_job: None,
            assets: Vec::new(),
            composed: None,
            controls,
            selected: None,
            key: 0,
            gesture: None,
            job: None,
        };
        editor.layout();
        editor.status(tr("loading"));
        editor.reload_assets();
        editor.inspector();
        editor.set_busy(false);
        EDITOR.with_borrow_mut(|slot| *slot = Some(editor));
        unsafe { SetTimer(window, TIMER, 60, 0) };
        show(window, true);
        unsafe { SetForegroundWindow(window) };
        Ok(())
    }

    fn length(&self) -> f64 {
        self.project.duration(self.facts.length)
    }

    fn status(&self, message: &str) {
        title(self.controls.status, message);
    }

    fn reload_assets(&mut self) {
        let mut failed = None;
        self.assets = self
            .project
            .clips
            .iter()
            .map(|clip| match render::asset(&self.store, clip) {
                Ok(asset) => asset,
                Err(error) => {
                    failed.get_or_insert_with(|| format!("{}: {error}", clip.name));
                    None
                }
            })
            .collect();
        self.repaint_preview();
        if let Some(error) = failed {
            self.status(&error);
        }
    }

    fn repaint_preview(&mut self) {
        let (size, pixels) = self.frame.as_ref().map_or_else(
            || {
                let size = self.facts.size(640);
                (size, render::black(size))
            },
            |frame| (frame.size, frame.pixels.clone()),
        );
        let rgba = render::composite(
            &self.project,
            &self.assets,
            self.preview_time(),
            size,
            pixels,
        );
        let mut bgra = rgba;
        for pixel in bgra.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        self.composed = AlphaBitmap::new(size.0 as i32, size.1 as i32, &bgra).ok();
        repaint(self.controls.preview);
        repaint(self.controls.timeline);
    }

    fn request_frame(&mut self) {
        if self.frame_job.is_some() || !self.has_facts || self.requested_time == self.time {
            return;
        }
        self.requested_time = self.time;
        let path = self.source.clone();
        let time = self.preview_time();
        let source = self.facts;
        let size = source.size(640);
        if time >= source.length {
            self.frame = None;
            self.repaint_preview();
            return;
        }
        match worker(move || {
            render::frame(&path, source, time, size).map(|pixels| Frame { pixels, size })
        }) {
            Ok(job) => self.frame_job = Some(job),
            Err(error) => self.status(&error.to_string()),
        }
    }

    fn seek(&mut self, time: f64) {
        self.time = time.clamp(0.0, self.length());
        self.repaint_preview();
        self.request_frame();
    }

    fn preview_time(&self) -> f64 {
        self.time.min((self.length() - 0.000_001).max(0.0))
    }

    fn tick(&mut self) -> Option<(Handle, PathBuf)> {
        if let Some(result) = poll(&mut self.probe) {
            match result {
                Ok(facts) => {
                    self.facts = facts;
                    self.has_facts = true;
                    self.status(tr("ready"));
                    self.seek(self.time);
                    if self.selected.is_none() {
                        self.inspector();
                    }
                }
                Err(error) => {
                    let message = error.to_string();
                    self.status(&message);
                    self.source_error = Some(message);
                }
            }
        }
        if let Some(result) = poll(&mut self.frame_job) {
            match result {
                Ok(frame) if self.time == self.requested_time => {
                    self.frame = Some(frame);
                    self.repaint_preview();
                }
                Ok(_) => {}
                Err(error) if self.time == self.requested_time => {
                    self.frame = None;
                    self.repaint_preview();
                    self.status(&error.to_string());
                }
                Err(_) => {}
            }
            self.request_frame();
        }
        let job = self.job.as_ref()?;
        let result = match job.result.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => {
                self.status(&format!(
                    "{} {}%",
                    tr("rendering"),
                    job.progress.load(Ordering::Relaxed)
                ));
                return None;
            }
            Err(mpsc::TryRecvError::Disconnected) => Err(io::Error::other(tr("export_error"))),
        };
        let job = self.job.take().unwrap();
        self.set_busy(false);
        match result {
            Ok(()) if job.preview => {
                show(self.window, false);
                Some((self.document, job.path.clone()))
            }
            Ok(()) => {
                self.status(tr("exported"));
                None
            }
            Err(error) => {
                self.status(&error.to_string());
                None
            }
        }
    }

    fn save(&self) -> io::Result<()> {
        self.store.save(&self.project)?;
        self.status(tr("saved"));
        Ok(())
    }

    fn add(&mut self, clip: Clip) -> io::Result<()> {
        let asset = render::asset(&self.store, &clip)?;
        self.add_prepared(clip, asset)
    }

    fn add_prepared(&mut self, mut clip: Clip, asset: Option<Pixmap>) -> io::Result<()> {
        clip.start = clip.start.min(86_399.0);
        clip.end = clip.end.min(86_400.0).max(clip.start + 0.01);
        let mut next = self.project.clone();
        next.clips.push(clip);
        self.store.save(&next)?;
        self.project = next;
        self.selected = Some(self.project.clips.len() - 1);
        self.key = 0;
        self.assets.push(asset);
        self.repaint_preview();
        self.inspector();
        self.status(tr("saved"));
        Ok(())
    }

    fn add_file(&mut self, file: &Path, audio: bool) -> io::Result<()> {
        let extension = file
            .extension()
            .and_then(OsStr::to_str)
            .ok_or_else(|| io::Error::other(tr("source_error")))?;
        let (length, asset) = if audio {
            (render::audio_length(file)?, None)
        } else {
            (3.0, Some(render::image_asset(file)?))
        };
        let mut input = fs::File::open(file)?;
        let name = self
            .store
            .add_asset(extension, |output| io::copy(&mut input, output).map(|_| ()))?;
        let mut clip = Clip::new(
            self.time,
            file_name(file).into_owned(),
            if audio {
                Kind::Audio {
                    asset: name.clone(),
                    offset: 0.0,
                    volume: 1.0,
                    fade: 0.0,
                }
            } else {
                Kind::Image {
                    asset: name.clone(),
                }
            },
        );
        clip.end = self.time + length;
        let result = self.add_prepared(clip, asset);
        if result.is_err() {
            let _ = fs::remove_file(self.store.asset(&name));
        }
        result
    }

    fn check_render_ready(&self) -> io::Result<()> {
        if self.job.is_some() {
            return Err(io::Error::other(tr("finish_render")));
        }
        if !self.has_facts {
            return Err(io::Error::other(
                self.source_error
                    .as_deref()
                    .unwrap_or_else(|| tr("loading"))
                    .to_owned(),
            ));
        }
        Ok(())
    }

    fn render(&mut self, output: PathBuf, preview: bool) -> io::Result<()> {
        self.check_render_ready()?;
        let cancelled = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(AtomicU32::new(0));
        let (stop, activity) = (Arc::clone(&cancelled), Arc::clone(&progress));
        let (source, facts, project, store, destination) = (
            self.source.clone(),
            self.facts,
            self.project.clone(),
            self.store.clone(),
            output.clone(),
        );
        let result = worker(move || {
            render::export(
                &source,
                facts,
                &project,
                &store,
                &destination,
                preview,
                &stop,
                &activity,
            )
        })?;
        self.job = Some(Job {
            result,
            cancelled,
            progress,
            path: output,
            preview,
        });
        self.set_busy(true);
        self.status(tr("rendering"));
        Ok(())
    }
}

impl App {
    pub(super) fn open_video_editor(&mut self, index: usize) -> io::Result<()> {
        let doc = &self.documents[index];
        let path = doc
            .path
            .clone()
            .ok_or_else(|| io::Error::other(tr("source_error")))?;
        if let Some(source) = Store::source_for_preview(&path) {
            let index = if let Some(index) = self.find_open_path(&source) {
                index
            } else {
                self.open_path(&source)?;
                self.find_open_path(&source)
                    .ok_or_else(|| io::Error::other(tr("source_error")))?
            };
            return Editor::open(
                self.window,
                self.documents[index].editor,
                self.root.as_deref(),
                source,
            );
        }
        Editor::open(self.window, doc.editor, self.root.as_deref(), path)
    }

    pub(super) fn insert_video_asset(
        &mut self,
        handle: Handle,
        path: &Path,
        audio: bool,
    ) -> io::Result<()> {
        with_editor(|editor| {
            if editor.document == handle {
                editor.add_file(path, audio)
            } else {
                Err(io::Error::other(tr("source_error")))
            }
        })
        .unwrap_or_else(|| Err(io::Error::other(tr("source_error"))))
    }
}

pub(super) fn focus(handle: Handle) {
    with_editor(|editor| {
        if editor.document == handle {
            unsafe { SetForegroundWindow(editor.window) };
        }
    });
}

pub(super) fn close_for(handle: Handle) {
    if let Some(window) =
        with_editor(|editor| (editor.document == handle).then_some(editor.window)).flatten()
    {
        unsafe { DestroyWindow(window) };
    }
}

pub(super) fn check_move(paths: &[PathBuf]) -> io::Result<()> {
    if with_editor(|editor| {
        editor.job.is_some() && paths.iter().any(|path| editor.source.starts_with(path))
    })
    .unwrap_or(false)
    {
        Err(io::Error::other(tr("finish_render")))
    } else {
        Ok(())
    }
}

pub(super) fn project_path(root: Option<&Path>, path: &Path) -> PathBuf {
    Store::new(root, path).0
}

pub(super) fn initialize_project(root: Option<&Path>, path: &Path) -> io::Result<()> {
    Store::new(root, path).initialize()
}

pub(super) fn rename(
    root: Option<&Path>,
    before: &Path,
    after: &Path,
    move_source: impl FnOnce() -> io::Result<()>,
) -> io::Result<Option<(PathBuf, PathBuf)>> {
    check_move(&[before.to_owned()])?;
    let old = Store::new(root, before);
    let new = Store::new(root, after);
    let moved = old.0.is_dir();
    if moved {
        fs::create_dir_all(new.0.parent().unwrap())?;
        move_path(&old.0, &new.0)?;
    }
    if let Err(error) = move_source() {
        if moved {
            move_path(&new.0, &old.0)?;
        }
        return Err(error);
    }
    with_editor(|editor| {
        if let Ok(relative) = editor.source.strip_prefix(before) {
            editor.source = if relative.as_os_str().is_empty() {
                after.to_owned()
            } else {
                after.join(relative)
            };
            editor.store = Store::new(root, &editor.source);
            if !editor.has_facts {
                editor.source_error = None;
                let path = editor.source.clone();
                match worker(move || render::probe(&path)) {
                    Ok(probe) => editor.probe = Some(probe),
                    Err(error) => {
                        editor.probe = None;
                        editor.source_error = Some(error.to_string());
                        editor.status(&error.to_string());
                    }
                }
            }
            editor.requested_time = -1.0;
            editor.request_frame();
            title(
                editor.window,
                &format!("{} — {}", tr("title"), file_name(&editor.source)),
            );
        }
    });
    Ok(moved.then_some((old.0, new.0)))
}

pub(super) fn remove_projects(
    owner: Handle,
    root: Option<&Path>,
    removed: &[PathBuf],
) -> (Vec<PathBuf>, io::Result<()>) {
    let projects: Vec<_> = removed
        .iter()
        .map(|path| Store::new(root, path).0)
        .filter(|path| path.is_dir())
        .collect();
    if projects.is_empty() {
        return (projects, Ok(()));
    }
    let result = recycle_paths(owner, &projects).and_then(|completed| {
        if completed {
            Ok(())
        } else {
            Err(io::Error::other(tr("remove_error")))
        }
    });
    let removed = projects
        .into_iter()
        .filter(|path| {
            fs::symlink_metadata(path).is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
        })
        .collect();
    (removed, result)
}
