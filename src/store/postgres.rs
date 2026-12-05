//! Store in PostgreSQL: tables `rt_frames` and `rt_running` (at most one row per scope),
//! created on connect. `start`/`stop` run in one transaction each.
//! Several scopes live side by side in one database (column `scope_id`, `''` is the default
//! scope); a `PgStore` is bound to one scope and every statement is restricted to it.
// ponytail: NoTls only; fine for a Postgres on the same host, add postgres-native-tls for remote DBs.

use super::{Query, Store, StoreError};
use crate::frame::{Frame, Running, Tag};
use chrono::{NaiveDateTime, SubsecRound};
use postgres::{Client, Config, NoTls, Transaction};
use std::sync::Mutex;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS rt_frames (
    scope_id text NOT NULL DEFAULT '',
    id text NOT NULL,
    start timestamp NOT NULL,
    "end" timestamp NOT NULL,
    tags text[] NOT NULL
);
CREATE TABLE IF NOT EXISTS rt_running (
    scope_id text NOT NULL DEFAULT '',
    tags text[] NOT NULL,
    start timestamp NOT NULL
);
-- Indexes, and the upgrade of tables from before scopes (rows land in the default scope; the
-- one-row limit of rt_running, column "one", becomes one row per scope). Each index is created
-- last and marks its table as done, so later connects take no table locks here.
-- rt_running first: same lock order as `close`.
DO $$ BEGIN
    IF to_regclass('rt_running_scope') IS NULL THEN
        ALTER TABLE rt_running
            ADD COLUMN IF NOT EXISTS scope_id text NOT NULL DEFAULT '',
            DROP COLUMN IF EXISTS one;
        CREATE UNIQUE INDEX IF NOT EXISTS rt_running_scope ON rt_running (scope_id);
    END IF;
    IF to_regclass('rt_frames_scope_id') IS NULL THEN
        ALTER TABLE rt_frames ADD COLUMN IF NOT EXISTS scope_id text NOT NULL DEFAULT '';
        CREATE INDEX IF NOT EXISTS rt_frames_scope_id ON rt_frames (scope_id, id);
    END IF;
END $$;
"#;

pub struct PgStore {
    cfg: Config,
    scope: String,
    client: Mutex<Client>,
}

fn backend(e: postgres::Error) -> StoreError {
    // Display of a server-side error is just "db error"; show the server's message.
    match e.as_db_error() {
        Some(db) => StoreError::Backend(format!("postgres: {db}")),
        None => StoreError::Backend(format!("postgres: {e}")),
    }
}

/// Postgres keeps microseconds; truncate up front so frames (and their ids) round-trip.
fn micros(t: NaiveDateTime) -> NaiveDateTime {
    t.trunc_subsecs(6)
}

impl PgStore {
    /// `url`: `postgres://user:pass@host/db` or `host=… user=… dbname=…`.
    pub fn new(url: &str) -> Result<Self, StoreError> {
        Self::connect(url.parse().map_err(backend)?)
    }

    /// Like `new`, but bound to `scope` instead of the default scope `""`.
    #[allow(dead_code)] // no caller in the binary yet
    pub fn scoped(url: &str, scope: &str) -> Result<Self, StoreError> {
        Self::connect_scoped(url.parse().map_err(backend)?, scope)
    }

    pub fn connect(cfg: Config) -> Result<Self, StoreError> {
        Self::connect_scoped(cfg, "")
    }

    pub fn connect_scoped(cfg: Config, scope: &str) -> Result<Self, StoreError> {
        let mut client = cfg.connect(NoTls).map_err(backend)?;
        client.batch_execute(SCHEMA).map_err(backend)?;
        Ok(Self {
            cfg,
            scope: scope.into(),
            client: Mutex::new(client),
        })
    }

    /// Runs `f` in a transaction; any error rolls back. If the connection turns out dead
    /// (long-running `rt server` vs. DB restart), reconnects and retries once.
    // ponytail: a commit whose ack got lost is retried too (start → extra zero-length frame); rare, needs idempotency keys to fix.
    fn tx<T>(
        &self,
        f: impl Fn(&mut Transaction) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let mut c = self.client.lock().unwrap_or_else(|e| e.into_inner());
        match run(&mut c, &f) {
            Err(_) if c.is_closed() => {
                *c = self.cfg.connect(NoTls).map_err(backend)?;
                run(&mut c, &f)
            }
            r => r,
        }
    }
}

fn run<T>(
    c: &mut Client,
    f: &impl Fn(&mut Transaction) -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    let mut tx = c.transaction().map_err(backend)?;
    let r = f(&mut tx)?;
    tx.commit().map_err(backend)?;
    Ok(r)
}

/// Removes the running frame of `scope` (if any) and stores it closed at `at`.
fn close(
    tx: &mut Transaction,
    scope: &str,
    at: NaiveDateTime,
) -> Result<Option<Frame>, StoreError> {
    let Some(row) = tx
        .query_opt(
            "DELETE FROM rt_running WHERE scope_id = $1 RETURNING tags, start",
            &[&scope],
        )
        .map_err(backend)?
    else {
        return Ok(None);
    };
    let f = Frame::close(
        &Running {
            tags: row.get(0),
            start: row.get(1),
        },
        at,
    )?;
    tx.execute(
        r#"INSERT INTO rt_frames (scope_id, id, start, "end", tags) VALUES ($1, $2, $3, $4, $5)"#,
        &[&scope, &f.id, &f.start, &f.end, &f.tags],
    )
    .map_err(backend)?;
    Ok(Some(f))
}

impl Store for PgStore {
    fn running(&self) -> Result<Option<Running>, StoreError> {
        self.tx(|tx| {
            Ok(tx
                .query_opt(
                    "SELECT tags, start FROM rt_running WHERE scope_id = $1",
                    &[&self.scope],
                )
                .map_err(backend)?
                .map(|r| Running {
                    tags: r.get(0),
                    start: r.get(1),
                }))
        })
    }

    fn start(&self, tags: Vec<Tag>, at: NaiveDateTime) -> Result<Option<Frame>, StoreError> {
        let at = micros(at);
        self.tx(|tx| {
            let closed = close(tx, &self.scope, at)?;
            tx.execute(
                "INSERT INTO rt_running (scope_id, tags, start) VALUES ($1, $2, $3)",
                &[&self.scope, &tags, &at],
            )
            .map_err(backend)?;
            Ok(closed)
        })
    }

    fn stop(&self, at: NaiveDateTime) -> Result<Frame, StoreError> {
        let at = micros(at);
        self.tx(|tx| close(tx, &self.scope, at)?.ok_or(StoreError::NotRunning))
    }

    fn frames(&self, q: &Query) -> Result<Vec<Frame>, StoreError> {
        self.tx(|tx| {
            let rows = tx
                .query(
                    r#"SELECT id, start, "end", tags FROM rt_frames
                       WHERE scope_id = $4
                         AND ($1::timestamp IS NULL OR "end" > $1)
                         AND ($2::timestamp IS NULL OR start < $2)
                         AND tags @> $3
                       ORDER BY start"#,
                    &[&q.from, &q.to, &q.tags, &self.scope],
                )
                .map_err(backend)?;
            Ok(rows
                .iter()
                .map(|r| Frame {
                    id: r.get(0),
                    start: r.get(1),
                    end: r.get(2),
                    tags: r.get(3),
                })
                .collect())
        })
    }

    fn update(
        &self,
        id: &str,
        start: NaiveDateTime,
        end: NaiveDateTime,
        tags: Vec<Tag>,
    ) -> Result<Frame, StoreError> {
        let f = Frame::close(
            &Running {
                tags,
                start: micros(start),
            },
            micros(end),
        )?;
        self.tx(|tx| {
            let n = tx
                .execute(
                    r#"UPDATE rt_frames SET id = $2, start = $3, "end" = $4, tags = $5
                       WHERE ctid = (SELECT ctid FROM rt_frames
                                     WHERE scope_id = $6 AND id = $1 LIMIT 1)"#,
                    &[&id, &f.id, &f.start, &f.end, &f.tags, &self.scope],
                )
                .map_err(backend)?;
            if n == 0 {
                return Err(StoreError::NotFound);
            }
            Ok(f.clone())
        })
    }

    fn delete(&self, id: &str) -> Result<Frame, StoreError> {
        self.tx(|tx| {
            let row = tx
                .query_opt(
                    r#"DELETE FROM rt_frames
                       WHERE ctid = (SELECT ctid FROM rt_frames
                                     WHERE scope_id = $2 AND id = $1 LIMIT 1)
                       RETURNING id, start, "end", tags"#,
                    &[&id, &self.scope],
                )
                .map_err(backend)?
                .ok_or(StoreError::NotFound)?;
            Ok(Frame {
                id: row.get(0),
                start: row.get(1),
                end: row.get(2),
                tags: row.get(3),
            })
        })
    }
}
