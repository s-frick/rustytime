//! Frames, the Running frame and Tags (see CONTEXT.md).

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
    pub fn close(running: &Running, end: NaiveDateTime) -> Result<Frame, StopBeforeStart> {
        if end < running.start {
            return Err(StopBeforeStart {
                start: running.start,
                end,
            });
        }
        Ok(Frame::new(running.start, end, running.tags.clone()))
    }
}

/// Closing a running frame at a time before its start.
#[derive(Debug, PartialEq)]
pub struct StopBeforeStart {
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
}

/// The running frame. Field order is the on-disk state format.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Running {
    pub tags: Vec<Tag>,
    pub start: NaiveDateTime,
}
