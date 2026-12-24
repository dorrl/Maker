use super::*;
use serde::{Deserialize, Serialize};
use std::io::Write;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Project {
    version: u32,
    pub(super) length: f64,
    pub(super) clips: Vec<Clip>,
}

impl Default for Project {
    fn default() -> Self {
        Self {
            version: 1,
            length: 10.0,
            clips: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Clip {
    pub(super) start: f64,
    pub(super) end: f64,
    pub(super) name: String,
    pub(super) kind: Kind,
    pub(super) keys: Vec<Key>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Kind {
    Image {
        asset: String,
    },
    Text {
        value: String,
        family: String,
        size: u32,
        weight: u32,
        color: [u8; 3],
    },
    Audio {
        asset: String,
        offset: f64,
        volume: f64,
        fade: f64,
    },
    Section {
        rate: f64,
        effect: Effect,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Effect {
    #[default]
    None,
    Gray,
    Sepia,
    Bright,
    Fade,
}

impl Effect {
    pub(super) const ALL: [Self; 5] = [
        Self::None,
        Self::Gray,
        Self::Sepia,
        Self::Bright,
        Self::Fade,
    ];

    pub(super) fn label(self) -> &'static str {
        tr(match self {
            Self::None => "effect.none",
            Self::Gray => "effect.gray",
            Self::Sepia => "effect.sepia",
            Self::Bright => "effect.bright",
            Self::Fade => "effect.fade",
        })
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub(super) struct Pose {
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) width: f64,
    pub(super) angle: f64,
}

impl Default for Pose {
    fn default() -> Self {
        Self {
            x: 0.5,
            y: 0.5,
            width: 0.33,
            angle: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub(super) struct Key {
    pub(super) time: f64,
    pub(super) pose: Pose,
    pub(super) outgoing: [f64; 2],
    pub(super) incoming: [f64; 2],
}

impl Key {
    pub(super) fn new(time: f64, pose: Pose) -> Self {
        Self {
            time,
            pose,
            outgoing: [0.0; 2],
            incoming: [0.0; 2],
        }
    }
}

impl Clip {
    pub(super) fn new(start: f64, name: String, kind: Kind) -> Self {
        Self {
            start,
            end: start + 3.0,
            name,
            kind,
            keys: vec![Key::new(0.0, Pose::default())],
        }
    }

    pub(super) fn visual(&self) -> bool {
        matches!(self.kind, Kind::Image { .. } | Kind::Text { .. })
    }

    pub(super) fn pose(&self, time: f64) -> Pose {
        let local = time - self.start;
        let next = self.keys.partition_point(|key| key.time <= local);
        let first = self.keys[next.saturating_sub(1)];
        let Some(last) = self.keys.get(next).filter(|_| next > 0) else {
            return first.pose;
        };
        let t = ((local - first.time) / (last.time - first.time)).clamp(0.0, 1.0);
        let ease = cubic(0.0, 0.0, 1.0, 1.0, t);
        let path = |a: f64, b: f64, axis: usize| {
            let delta = b - a;
            cubic(
                a,
                a + delta / 3.0 + first.outgoing[axis],
                b - delta / 3.0 + last.incoming[axis],
                b,
                ease,
            )
        };
        Pose {
            x: path(first.pose.x, last.pose.x, 0),
            y: path(first.pose.y, last.pose.y, 1),
            width: first.pose.width + (last.pose.width - first.pose.width) * ease,
            angle: first.pose.angle + (last.pose.angle - first.pose.angle) * ease,
        }
    }
}

fn cubic(a: f64, b: f64, c: f64, d: f64, t: f64) -> f64 {
    let u = 1.0 - t;
    u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d
}

#[derive(Clone, Copy)]
pub(super) struct Segment {
    pub(super) start: f64,
    pub(super) end: f64,
    pub(super) rate: f64,
}

impl Segment {
    pub(super) fn duration(self) -> f64 {
        (self.end - self.start) / self.rate
    }
}

impl Project {
    pub(super) fn duration(&self, source: f64) -> f64 {
        self.clips
            .iter()
            .map(|clip| clip.end)
            .fold(if source > 0.0 { source } else { self.length }, f64::max)
    }

    pub(super) fn segments(&self, length: f64, source_end: f64) -> Vec<Segment> {
        let mut cuts = vec![0.0, length];
        if source_end > 0.0 && source_end < length {
            cuts.push(source_end);
        }
        for clip in self
            .clips
            .iter()
            .filter(|clip| matches!(clip.kind, Kind::Section { .. }))
        {
            cuts.extend([clip.start, clip.end]);
        }
        cuts.sort_by(f64::total_cmp);
        cuts.dedup();
        let mut segments: Vec<Segment> = Vec::new();
        for pair in cuts.windows(2) {
            let (start, end) = (pair[0], pair[1]);
            let rate = self
                .clips
                .iter()
                .rev()
                .find_map(|clip| match clip.kind {
                    Kind::Section { rate, .. } if clip.start <= start && clip.end >= end => {
                        Some(rate)
                    }
                    _ => None,
                })
                .unwrap_or(1.0);
            if let Some(previous) = segments.last_mut()
                && previous.rate == rate
                && start != source_end
            {
                previous.end = end;
            } else {
                segments.push(Segment { start, end, rate });
            }
        }
        segments
    }
}

#[derive(Clone)]
pub(super) struct Store(pub(super) PathBuf);

impl Store {
    pub(super) fn new(root: Option<&Path>, source: &Path) -> Self {
        let root = root
            .filter(|root| source.starts_with(root))
            .or_else(|| source.parent())
            .unwrap_or(Path::new("."));
        let relative = source.strip_prefix(root).unwrap_or(source);
        Self(root.join(".maker").join("video").join(relative))
    }

    pub(super) fn load(&self) -> io::Result<Project> {
        match fs::File::open(self.0.join("project.json")) {
            Ok(file) => {
                let project: Project = serde_json::from_reader(io::BufReader::new(file))?;
                if project.version != 1
                    || !valid_time(project.length)
                    || project.length < 0.1
                    || project.clips.iter().any(|clip| {
                        !valid_time(clip.start)
                            || !valid_time(clip.end)
                            || clip.end <= clip.start
                            || clip.keys.is_empty()
                            || clip
                                .keys
                                .windows(2)
                                .any(|keys| keys[0].time >= keys[1].time)
                            || clip.keys.iter().any(|key| {
                                !valid_time(key.time) || !(0.001..=4.0).contains(&key.pose.width)
                            })
                            || match &clip.kind {
                                Kind::Image { asset } => !asset_name(asset),
                                Kind::Audio {
                                    asset,
                                    offset,
                                    volume,
                                    fade,
                                } => {
                                    !asset_name(asset)
                                        || !valid_time(*offset)
                                        || !valid_time(*fade)
                                        || !(0.0..=4.0).contains(volume)
                                }
                                Kind::Section { rate, .. } => !(0.25..=4.0).contains(rate),
                                Kind::Text { size, .. } => !(1..=720).contains(size),
                            }
                    })
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        tr("invalid_project"),
                    ));
                }
                Ok(project)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Project::default()),
            Err(error) => Err(error),
        }
    }

    pub(super) fn source_for_preview(preview: &Path) -> Option<PathBuf> {
        let folder = preview.parent()?;
        if preview.file_name()? != "preview.mp4" || !folder.join("project.json").is_file() {
            return None;
        }
        folder.ancestors().find_map(|ancestor| {
            let maker = ancestor.parent()?;
            if ancestor.file_name()? != "video" || maker.file_name()? != ".maker" {
                return None;
            }
            let source = maker.parent()?.join(folder.strip_prefix(ancestor).ok()?);
            source.is_file().then_some(source)
        })
    }

    pub(super) fn save(&self, project: &Project) -> io::Result<()> {
        fs::create_dir_all(&self.0)?;
        text::write_atomically(&self.0.join("project.json"), |file| {
            write_project(file, project)
        })
    }

    pub(super) fn initialize(&self) -> io::Result<()> {
        fs::create_dir_all(&self.0)?;
        let path = self.0.join("project.json");
        let mut file = match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && path.is_file() => {
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        let result = write_project(&mut file, &Project::default()).and_then(|()| file.sync_all());
        drop(file);
        if result.is_err() {
            let _ = fs::remove_file(path);
        }
        result
    }

    pub(super) fn asset(&self, name: &str) -> PathBuf {
        self.0.join("assets").join(name)
    }

    pub(super) fn add_asset(
        &self,
        extension: &str,
        write: impl FnOnce(&mut fs::File) -> io::Result<()>,
    ) -> io::Result<String> {
        let directory = self.0.join("assets");
        fs::create_dir_all(&directory)?;
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("{timestamp}-{}-{id}.{extension}", std::process::id());
        let path = directory.join(&name);
        text::write_atomically(&path, write)?;
        Ok(name)
    }
}

fn write_project(file: &mut fs::File, project: &Project) -> io::Result<()> {
    serde_json::to_writer_pretty(&mut *file, project)?;
    file.write_all(b"\n")
}

fn asset_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['/', '\\', ':']) && name != "." && name != ".."
}

pub(super) fn valid_time(value: f64) -> bool {
    (0.0..=86_400.0).contains(&value)
}
