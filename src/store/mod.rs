//! The Store seam: where Frames and the Running frame live (see CONTEXT.md).
//! Adapters: `fs` (default), `remote` (client of `rt server`), `postgres`, `memory` (tests). Callers pass all times; a Store never reads the clock.

use crate::frame::{Frame, Running, StopBeforeStart, Tag};
use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};
use std::fmt;

pub mod fs;
#[cfg(test)]
pub mod memory;
pub mod postgres;
pub mod remote;
#[cfg(test)]
mod tests;

/// Builds the configured adapter. fs path: `store.path`, else legacy `rustytime.home`.
pub fn open(s: &crate::settings::Settings) -> Result<Box<dyn Store>, StoreError> {
    match &s.store {
        crate::settings::StoreConfig::Fs { path } => Ok(Box::new(fs::FsStore::new(
            path.as_ref().unwrap_or(&s.rustytime.home),
        ))),
        crate::settings::StoreConfig::Remote { url, token } => {
            Ok(Box::new(remote::RemoteStore::new(url, token.clone())))
        }
        crate::settings::StoreConfig::Postgres { url } => {
            Ok(Box::new(postgres::PgStore::new(url)?))
        }
    }
}

/// Which frames `Store::frames` returns.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Query {
    /// Frames ending after `from` (overlap, frames are not clipped).
    pub from: Option<NaiveDateTime>,
    /// Frames starting before `to` (exclusive).
    pub to: Option<NaiveDateTime>,
    /// AND: frames having all of these tags.
    pub tags: Vec<Tag>,
}

impl Query {
    /// `f` overlaps `[from, to)` (strict) and has all of `tags`.
    pub fn matches(&self, f: &Frame) -> bool {
        self.from.is_none_or(|t| f.end > t)
            && self.to.is_none_or(|t| f.start < t)
            && self.tags.iter().all(|t| f.tags.contains(t))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum StoreError {
    /// `stop` with no running frame.
    NotRunning,
    /// Closing a running frame at a time before its start.
    StopBeforeStart {
        start: NaiveDateTime,
        end: NaiveDateTime,
    },
    /// `update`/`delete` of a frame id that is not stored.
    NotFound,
    /// Stored data exists but can't be understood (`what` names it, e.g. a file path).
    Corrupt { what: String, detail: String },
    /// Anything else the backend reports (I/O, SQL, HTTP).
    Backend(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            StoreError::NotRunning => write!(f, "No frame started."),
            StoreError::StopBeforeStart { start, end } => {
                write!(f, "Stop time {} is before start time {}.", end, start)
            }
            StoreError::NotFound => write!(f, "No such frame."),
            StoreError::Corrupt { what, detail } => {
                write!(f, "Failed parsing {}: {}", what, detail)
            }
            StoreError::Backend(e) => write!(f, "{}", e),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<StopBeforeStart> for StoreError {
    fn from(e: StopBeforeStart) -> Self {
        StoreError::StopBeforeStart {
            start: e.start,
            end: e.end,
        }
    }
}

/// Every adapter must pass the contract tests in `tests.rs`.
pub trait Store: Send + Sync {
    /// The running frame, if any. A stale running frame counts as none.
    fn running(&self) -> Result<Option<Running>, StoreError>;

    /// Atomically closes the running frame at `at` (if any) and starts a new one at `at`.
    /// Returns the closed frame. `StopBeforeStart` leaves everything unchanged.
    fn start(&self, tags: Vec<Tag>, at: NaiveDateTime) -> Result<Option<Frame>, StoreError>;

    /// Atomically closes the running frame at `at` and stores it.
    /// `NotRunning` / `StopBeforeStart` leave everything unchanged.
    fn stop(&self, at: NaiveDateTime) -> Result<Frame, StoreError>;

    /// Stored frames matching `q`, sorted by start.
    fn frames(&self, q: &Query) -> Result<Vec<Frame>, StoreError>;

    /// Atomically replaces the stored frame `id` by one with these values (and so a new id).
    /// `NotFound` / `StopBeforeStart` (`end` before `start`) leave everything unchanged.
    fn update(
        &self,
        id: &str,
        start: NaiveDateTime,
        end: NaiveDateTime,
        tags: Vec<Tag>,
    ) -> Result<Frame, StoreError>;

    /// Removes the stored frame `id` and returns it. `NotFound` leaves everything unchanged.
    /// Of several identical frames (same id) only one is updated or removed.
    fn delete(&self, id: &str) -> Result<Frame, StoreError>;
}

/// Index of the stored frame `id` (fs and memory adapters).
fn position(frames: &[Frame], id: &str) -> Result<usize, StoreError> {
    frames
        .iter()
        .position(|f| f.id == id)
        .ok_or(StoreError::NotFound)
}
