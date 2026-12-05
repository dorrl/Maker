use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Mutex,
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct Options {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub work_details: bool,
}

pub(super) fn path() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join("Maker")
            .join("codex-settings.json"),
    )
}

impl Options {
    pub fn load(path: &Path) -> Self {
        fs::File::open(path)
            .ok()
            .and_then(|file| serde_json::from_reader(io::BufReader::new(file)).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path, previous: &Self) -> io::Result<()> {
        static WRITE: Mutex<()> = Mutex::new(());
        let _write = WRITE.lock().unwrap_or_else(|error| error.into_inner());
        let mut stored = Self::load(path);
        if self.model != previous.model || self.effort != previous.effort {
            stored.model.clone_from(&self.model);
            stored.effort.clone_from(&self.effort);
        }
        if self.work_details != previous.work_details {
            stored.work_details = self.work_details;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        crate::text::write_atomically(path, |file| {
            serde_json::to_writer_pretty(file, &stored).map_err(io::Error::other)
        })
    }
}
