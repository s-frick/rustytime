//! Store as JSON files: `<path>/data/frames` (array) and `<path>/data/state`
//! (running frame, absent when nothing runs).
// ponytail: no file locking, concurrent rt processes can race; use a transactional adapter (sqlite/postgres) if that matters

use super::{Query, Store, StoreError};
use crate::frame::{Frame, Running, Tag};
use chrono::NaiveDateTime;
use serde::{de::DeserializeOwned, Serialize};
use std::{
    fs, io,
    io::Write,
    path::{Path, PathBuf},
};

pub struct FsStore {
    frames: PathBuf,
    state: PathBuf,
}

impl FsStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        let data = path.into().join("data");
        Self {
            frames: data.join("frames"),
            state: data.join("state"),
        }
    }

    fn all_frames(&self) -> Result<Vec<Frame>, StoreError> {
        Ok(read(&self.frames)?.unwrap_or_default())
    }

    /// All frames plus the running frame, unless it is stale (already stored
    /// as a frame: crash between writing frames and replacing state).
    fn load(&self) -> Result<(Vec<Frame>, Option<Running>), StoreError> {
        let frames = self.all_frames()?;
        let running = read::<Running>(&self.state)?.filter(|r| {
            !frames
                .iter()
                .any(|f| f.start == r.start && f.tags == r.tags)
        });
        Ok((frames, running))
    }

    /// Appends the frame closing `running` at `at`. Must happen before state changes.
    fn close(
        &self,
        mut frames: Vec<Frame>,
        running: &Running,
        at: NaiveDateTime,
    ) -> Result<Frame, StoreError> {
        let f = Frame::close(running, at)?;
        frames.push(f.clone());
        write(&self.frames, &frames)?;
        Ok(f)
    }
}

impl Store for FsStore {
    fn running(&self) -> Result<Option<Running>, StoreError> {
        if !self.state.exists() {
            return Ok(None);
        }
        Ok(self.load()?.1)
    }

    fn start(&self, tags: Vec<Tag>, at: NaiveDateTime) -> Result<Option<Frame>, StoreError> {
        let (frames, running) = self.load()?;
        let closed = running.map(|r| self.close(frames, &r, at)).transpose()?;
        write(&self.state, &Running { tags, start: at })?;
        Ok(closed)
    }

    fn stop(&self, at: NaiveDateTime) -> Result<Frame, StoreError> {
        let (frames, running) = self.load()?;
        let f = self.close(frames, &running.ok_or(StoreError::NotRunning)?, at)?;
        fs::remove_file(&self.state).map_err(|e| backend("removing", &self.state, e))?;
        Ok(f)
    }

    fn frames(&self, q: &Query) -> Result<Vec<Frame>, StoreError> {
        let mut xs = self.all_frames()?;
        xs.retain(|f| f.matches(q));
        xs.sort_by_key(|f| f.start);
        Ok(xs)
    }

    fn update(
        &self,
        id: &str,
        start: NaiveDateTime,
        end: NaiveDateTime,
        tags: Vec<Tag>,
    ) -> Result<Frame, StoreError> {
        let mut frames = self.all_frames()?;
        let i = super::position(&frames, id)?;
        let f = Frame::close(&Running { tags, start }, end)?;
        frames[i] = f.clone();
        write(&self.frames, &frames)?;
        Ok(f)
    }

    fn delete(&self, id: &str) -> Result<Frame, StoreError> {
        let mut frames = self.all_frames()?;
        let f = frames.remove(super::position(&frames, id)?);
        write(&self.frames, &frames)?;
        Ok(f)
    }
}

fn backend(action: &str, path: &Path, e: impl std::fmt::Display) -> StoreError {
    StoreError::Backend(format!("Failed {} {}: {}", action, path.display(), e))
}

/// Missing file → None. Unreadable → Backend, unparsable → Corrupt.
/// (Treating an unreadable frames file as empty would let the next write wipe it.)
fn read<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, StoreError> {
    let contents = match fs::read_to_string(path) {
        Ok(c) => c,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(backend("reading", path, e)),
    };
    serde_json::from_str(&contents)
        .map(Some)
        .map_err(|e| StoreError::Corrupt {
            what: path.display().to_string(),
            detail: e.to_string(),
        })
}

/// Writes to a temp file, fsyncs and renames it over `path`, so the file is
/// never left empty or truncated if writing fails or the process dies.
fn write<T: Serialize>(path: &Path, value: &T) -> Result<(), StoreError> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let res = (|| -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut file = fs::File::create(&tmp)?;
        file.write_all(&serde_json::to_vec(value)?)?;
        file.sync_all()?;
        fs::rename(&tmp, path)
    })();
    res.map_err(|e| backend("writing", path, e))
}
