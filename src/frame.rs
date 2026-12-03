//! Frames, the Running frame and Tags (see CONTEXT.md).

use crate::store::{Query, StoreError};
use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub type Tag = String;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub id: String,
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub tags: Vec<Tag>,
}

impl Frame {
    pub fn new(start: NaiveDateTime, end: NaiveDateTime, tags: Vec<Tag>) -> Frame {
        let hash = Sha256::new()
            .chain(start.to_string())
            .chain(end.to_string())
            .chain(tags.join(","))
            .finalize();
        Frame {
            id: format!("{:x}", hash),
            start,
            end,
            tags,
        }
    }

    /// Closes `running` at `end`; the only place `end < start` is rejected.
    pub fn close(running: &Running, end: NaiveDateTime) -> Result<Frame, StoreError> {
        if end < running.start {
            return Err(StoreError::StopBeforeStart {
                start: running.start,
                end,
            });
        }
        Ok(Frame::new(running.start, end, running.tags.clone()))
    }

    /// Overlaps `[q.from, q.to)` (strict) and has all of `q.tags`.
    pub fn matches(&self, q: &Query) -> bool {
        q.from.is_none_or(|t| self.end > t)
            && q.to.is_none_or(|t| self.start < t)
            && q.tags.iter().all(|t| self.tags.contains(t))
    }
}

/// The running frame. Field order is the on-disk state format.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Running {
    pub tags: Vec<Tag>,
    pub start: NaiveDateTime,
}
