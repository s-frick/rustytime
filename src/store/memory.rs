//! In-memory Store, for tests only.

use super::{Query, Store, StoreError};
use crate::frame::{Frame, Running, Tag};
use chrono::NaiveDateTime;
use std::sync::Mutex;

#[derive(Default)]
pub struct MemoryStore(Mutex<(Vec<Frame>, Option<Running>)>);

impl Store for MemoryStore {
    fn running(&self) -> Result<Option<Running>, StoreError> {
        Ok(self.0.lock().unwrap().1.clone())
    }

    fn start(&self, tags: Vec<Tag>, at: NaiveDateTime) -> Result<Option<Frame>, StoreError> {
        let mut g = self.0.lock().unwrap();
        let closed = g.1.as_ref().map(|r| Frame::close(r, at)).transpose()?;
        g.0.extend(closed.clone());
        g.1 = Some(Running { tags, start: at });
        Ok(closed)
    }

    fn stop(&self, at: NaiveDateTime) -> Result<Frame, StoreError> {
        let mut g = self.0.lock().unwrap();
        let f = Frame::close(g.1.as_ref().ok_or(StoreError::NotRunning)?, at)?;
        g.0.push(f.clone());
        g.1 = None;
        Ok(f)
    }

    fn frames(&self, q: &Query) -> Result<Vec<Frame>, StoreError> {
        let mut xs: Vec<_> = self
            .0
            .lock()
            .unwrap()
            .0
            .iter()
            .filter(|f| q.matches(f))
            .cloned()
            .collect();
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
        let mut g = self.0.lock().unwrap();
        let i = super::position(&g.0, id)?;
        let f = Frame::close(&Running { tags, start }, end)?;
        g.0[i] = f.clone();
        Ok(f)
    }

    fn delete(&self, id: &str) -> Result<Frame, StoreError> {
        let mut g = self.0.lock().unwrap();
        let i = super::position(&g.0, id)?;
        Ok(g.0.remove(i))
    }
}
