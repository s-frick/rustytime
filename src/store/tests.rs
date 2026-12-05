//! Contract tests every Store adapter must pass, plus fs-specific and config tests.

use super::{
    fs::FsStore, memory::MemoryStore, open, postgres::PgStore, remote::RemoteStore, Query, Store,
    StoreError,
};
use crate::frame::{Frame, Running};
use crate::server::spawn;
use crate::settings::Settings;
use chrono::NaiveDateTime;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

fn t(s: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
}

fn tags(xs: &[&str]) -> Vec<String> {
    xs.iter().map(|s| s.to_string()).collect()
}

/// Fresh, empty, unique directory (not created: adapters must create what they need).
fn temp_dir(name: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let n = N.fetch_add(1, Ordering::SeqCst);
    let d = std::env::temp_dir().join(format!("rustytime-store-{}-{name}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

/// Runs the contract against an adapter: one #[test] per contract case.
macro_rules! contract {
    ($adapter:ident, $make:expr $(, #[$m:meta])*) => {
        mod $adapter {
            use super::*;

            fn store() -> Box<dyn Store> {
                let make: fn() -> Box<dyn Store> = $make;
                make()
            }

            #[test]
            $(#[$m])*
            fn empty_store_has_nothing() {
                let s = store();
                assert_eq!(s.running().unwrap(), None);
                assert_eq!(s.frames(&Query::default()).unwrap(), vec![]);
            }

            #[test]
            $(#[$m])*
            fn start_then_running() {
                let s = store();
                assert_eq!(
                    s.start(tags(&["a", "b"]), t("2026-11-30 08:00")).unwrap(),
                    None
                );
                let r = s.running().unwrap().unwrap();
                assert_eq!(r.start, t("2026-11-30 08:00"));
                assert_eq!(r.tags, tags(&["a", "b"]));
            }

            #[test]
            $(#[$m])*
            fn stop_closes_and_stores_frame() {
                let s = store();
                s.start(tags(&["a"]), t("2026-11-30 08:00")).unwrap();
                let f = s.stop(t("2026-11-30 09:30")).unwrap();
                assert_eq!(
                    f,
                    Frame::new(t("2026-11-30 08:00"), t("2026-11-30 09:30"), tags(&["a"]))
                );
                assert_eq!(s.running().unwrap(), None);
                assert_eq!(s.frames(&Query::default()).unwrap(), vec![f]);
            }

            #[test]
            $(#[$m])*
            fn start_while_running_auto_stops_at_same_time() {
                let s = store();
                s.start(tags(&["a"]), t("2026-11-30 08:00")).unwrap();
                let closed = s
                    .start(tags(&["b"]), t("2026-11-30 10:00"))
                    .unwrap()
                    .unwrap();
                assert_eq!(closed.end, t("2026-11-30 10:00"));
                assert_eq!(closed.tags, tags(&["a"]));
                let r = s.running().unwrap().unwrap();
                assert_eq!((r.start, r.tags), (t("2026-11-30 10:00"), tags(&["b"])));
                assert_eq!(s.frames(&Query::default()).unwrap(), vec![closed]);
            }

            #[test]
            $(#[$m])*
            fn stop_without_running_is_not_running() {
                let s = store();
                assert_eq!(s.stop(t("2026-11-30 08:00")), Err(StoreError::NotRunning));
                assert_eq!(s.frames(&Query::default()).unwrap(), vec![]);
            }

            #[test]
            $(#[$m])*
            fn stop_before_start_changes_nothing() {
                let s = store();
                s.start(tags(&["a"]), t("2026-11-30 08:00")).unwrap();
                assert_eq!(
                    s.stop(t("2026-11-30 07:00")),
                    Err(StoreError::StopBeforeStart {
                        start: t("2026-11-30 08:00"),
                        end: t("2026-11-30 07:00")
                    })
                );
                assert_eq!(s.running().unwrap().unwrap().start, t("2026-11-30 08:00"));
                assert_eq!(s.frames(&Query::default()).unwrap(), vec![]);
            }

            #[test]
            $(#[$m])*
            fn start_before_running_start_changes_nothing() {
                let s = store();
                s.start(tags(&["a"]), t("2026-11-30 08:00")).unwrap();
                assert!(matches!(
                    s.start(tags(&["b"]), t("2026-11-30 07:00")),
                    Err(StoreError::StopBeforeStart { .. })
                ));
                assert_eq!(s.running().unwrap().unwrap().tags, tags(&["a"]));
                assert_eq!(s.frames(&Query::default()).unwrap(), vec![]);
            }

            #[test]
            $(#[$m])*
            fn zero_length_frame_is_allowed() {
                let s = store();
                s.start(tags(&["a"]), t("2026-11-30 08:00")).unwrap();
                assert_eq!(
                    s.stop(t("2026-11-30 08:00")).unwrap().end,
                    t("2026-11-30 08:00")
                );
            }

            /// a 08-09, b 10-11, a+b 12-13 — stored out of order.
            fn seeded() -> Box<dyn Store> {
                let s = store();
                for (tg, a, b) in [
                    (&["b"][..], "2026-11-30 10:00", "2026-11-30 11:00"),
                    (&["a"][..], "2026-11-30 08:00", "2026-11-30 09:00"),
                    (&["a", "b"][..], "2026-11-30 12:00", "2026-11-30 13:00"),
                ] {
                    s.start(tags(tg), t(a)).unwrap();
                    s.stop(t(b)).unwrap();
                }
                s
            }

            fn starts(s: &dyn Store, q: Query) -> Vec<String> {
                s.frames(&q)
                    .unwrap()
                    .iter()
                    .map(|f| f.start.format("%H").to_string())
                    .collect()
            }

            #[test]
            $(#[$m])*
            fn frames_are_sorted_by_start() {
                assert_eq!(starts(&*seeded(), Query::default()), ["08", "10", "12"]);
            }

            #[test]
            $(#[$m])*
            fn frames_filter_by_overlap() {
                let s = seeded();
                let q = |from: Option<&str>, to: Option<&str>| Query {
                    from: from.map(t),
                    to: to.map(t),
                    tags: vec![],
                };
                // Partially overlapping frames are included whole.
                assert_eq!(
                    starts(&*s, q(Some("2026-11-30 08:30"), Some("2026-11-30 10:30"))),
                    ["08", "10"]
                );
                // Touching ends are excluded: [from, to) overlap is strict.
                assert_eq!(
                    starts(&*s, q(Some("2026-11-30 09:00"), Some("2026-11-30 10:00"))),
                    Vec::<String>::new()
                );
                assert_eq!(starts(&*s, q(Some("2026-11-30 11:00"), None)), ["12"]);
                assert_eq!(starts(&*s, q(None, Some("2026-11-30 10:00"))), ["08"]);
            }

            #[test]
            $(#[$m])*
            fn frames_filter_by_tags_with_and() {
                let s = seeded();
                let q = |tg: &[&str]| Query {
                    tags: tags(tg),
                    ..Query::default()
                };
                assert_eq!(starts(&*s, q(&["a"])), ["08", "12"]);
                assert_eq!(starts(&*s, q(&["a", "b"])), ["12"]);
                assert_eq!(starts(&*s, q(&["nope"])), Vec::<String>::new());
            }

            #[test]
            $(#[$m])*
            fn running_frame_is_not_in_frames() {
                let s = seeded();
                s.start(tags(&["a"]), t("2026-11-30 14:00")).unwrap();
                assert_eq!(s.frames(&Query::default()).unwrap().len(), 3);
            }

            #[test]
            $(#[$m])*
            fn update_replaces_one_frame() {
                let s = seeded();
                let old = s.frames(&Query::default()).unwrap().remove(0);
                let new = s
                    .update(&old.id, t("2026-11-30 07:00"), t("2026-11-30 09:15"), tags(&["c"]))
                    .unwrap();
                assert_eq!(
                    new,
                    Frame::new(t("2026-11-30 07:00"), t("2026-11-30 09:15"), tags(&["c"]))
                );
                let all = s.frames(&Query::default()).unwrap();
                assert_eq!(all.len(), 3);
                assert_eq!(all[0], new);
                assert_eq!(starts(&*s, Query::default()), ["07", "10", "12"]);
            }

            #[test]
            $(#[$m])*
            fn update_with_end_before_start_changes_nothing() {
                let s = seeded();
                let before = s.frames(&Query::default()).unwrap();
                let r = s.update(&before[0].id, t("2026-11-30 09:00"), t("2026-11-30 08:00"), tags(&["a"]));
                assert!(matches!(r, Err(StoreError::StopBeforeStart { .. })), "{r:?}");
                assert_eq!(s.frames(&Query::default()).unwrap(), before);
            }

            #[test]
            $(#[$m])*
            fn delete_removes_one_frame() {
                let s = seeded();
                let old = s.frames(&Query::default()).unwrap().remove(1);
                assert_eq!(s.delete(&old.id).unwrap(), old);
                assert_eq!(starts(&*s, Query::default()), ["08", "12"]);
            }

            #[test]
            $(#[$m])*
            fn unknown_id_is_not_found() {
                let s = seeded();
                let r = s.update("nope", t("2026-11-30 08:00"), t("2026-11-30 09:00"), tags(&["a"]));
                assert_eq!(r, Err(StoreError::NotFound));
                assert_eq!(s.delete("nope"), Err(StoreError::NotFound));
                assert_eq!(s.frames(&Query::default()).unwrap().len(), 3);
            }

            #[test]
            $(#[$m])*
            fn identical_frames_are_updated_and_deleted_one_at_a_time() {
                let s = seeded();
                let all = s.frames(&Query::default()).unwrap();
                // Make the 10-11 frame a copy of the 08-09 one (same id).
                let twin = s
                    .update(&all[1].id, all[0].start, all[0].end, all[0].tags.clone())
                    .unwrap();
                assert_eq!(twin.id, all[0].id);
                assert_eq!(starts(&*s, Query::default()), ["08", "08", "12"]);
                s.delete(&twin.id).unwrap();
                assert_eq!(starts(&*s, Query::default()), ["08", "12"]);
                s.update(&twin.id, t("2026-11-30 14:00"), t("2026-11-30 15:00"), tags(&["a"]))
                    .unwrap();
                assert_eq!(starts(&*s, Query::default()), ["12", "14"]);
            }
        }
    };
}

contract!(memory, || Box::new(MemoryStore::default()));
contract!(fs, || Box::new(FsStore::new(temp_dir("contract"))));
contract!(remote, || Box::new(remote_store("secret")));
contract!(postgres, pg_store, #[ignore = "needs RT_TEST_PG_URL"]);

contract!(postgres_scoped, pg_scoped_store, #[ignore = "needs RT_TEST_PG_URL"]);

/// Connection config for a fresh schema of the `RT_TEST_PG_URL` database.
// ponytail: test schemas are never dropped; point RT_TEST_PG_URL at a throwaway DB.
fn pg_cfg() -> ::postgres::Config {
    use ::postgres::{Config, NoTls};
    static N: AtomicUsize = AtomicUsize::new(0);
    let schema = format!(
        "rt_test_{}_{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    );
    let mut cfg: Config = std::env::var("RT_TEST_PG_URL")
        .expect("RT_TEST_PG_URL")
        .parse()
        .unwrap();
    cfg.connect(NoTls)
        .unwrap()
        .batch_execute(&format!(
            "DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema}"
        ))
        .unwrap();
    cfg.options(&format!("-c search_path={schema}"));
    cfg
}

fn pg_store() -> Box<dyn Store> {
    Box::new(PgStore::connect(pg_cfg()).unwrap())
}

/// PgStore of a non-default scope, next to a default scope that already holds data.
fn pg_scoped_store() -> Box<dyn Store> {
    let cfg = pg_cfg();
    let default = PgStore::connect(cfg.clone()).unwrap();
    default.start(tags(&["a"]), t("2026-11-30 08:00")).unwrap();
    default.start(tags(&["a"]), t("2026-11-30 09:00")).unwrap();
    Box::new(PgStore::connect_scoped(cfg, "s").unwrap())
}

/// Fresh server (own MemoryStore, token "secret") and a client sending `token`.
fn remote_store(token: &str) -> RemoteStore {
    let addr = spawn(
        Box::new(MemoryStore::default()),
        "127.0.0.1:0",
        Some("secret".into()),
    )
    .unwrap();
    RemoteStore::new(&format!("http://{addr}"), Some(token.into()))
}

// --- postgres-specific ------------------------------------------------------

mod pg_only {
    use super::*;
    use ::postgres::NoTls;

    /// Default scope and scope "s" in the same fresh schema.
    fn pair() -> (PgStore, PgStore) {
        let cfg = pg_cfg();
        (
            PgStore::connect(cfg.clone()).unwrap(),
            PgStore::connect_scoped(cfg, "s").unwrap(),
        )
    }

    fn all(s: &PgStore) -> Vec<Frame> {
        s.frames(&Query::default()).unwrap()
    }

    #[test]
    #[ignore = "needs RT_TEST_PG_URL"]
    fn scopes_have_separate_running_frames_and_frames() {
        let (a, b) = pair();
        a.start(tags(&["x"]), t("2026-11-30 08:00")).unwrap();
        assert_eq!(b.running().unwrap(), None);
        assert_eq!(b.stop(t("2026-11-30 09:00")), Err(StoreError::NotRunning));
        // Starting in one scope does not close the other scope's running frame.
        assert_eq!(b.start(tags(&["y"]), t("2026-11-30 08:30")).unwrap(), None);
        assert_eq!(a.running().unwrap().unwrap().tags, tags(&["x"]));
        assert_eq!(b.running().unwrap().unwrap().tags, tags(&["y"]));

        let fb = b.stop(t("2026-11-30 09:00")).unwrap();
        assert_eq!(fb.tags, tags(&["y"]));
        assert_eq!(a.running().unwrap().unwrap().tags, tags(&["x"]));
        assert_eq!(all(&a), vec![]);
        let fa = a.stop(t("2026-11-30 10:00")).unwrap();
        assert_eq!(all(&a), vec![fa]);
        assert_eq!(all(&b), vec![fb]);
    }

    #[test]
    #[ignore = "needs RT_TEST_PG_URL"]
    fn update_and_delete_stay_in_scope_even_for_equal_ids() {
        let (a, b) = pair();
        for s in [&a, &b] {
            s.start(tags(&["x"]), t("2026-11-30 08:00")).unwrap();
            s.stop(t("2026-11-30 09:00")).unwrap();
        }
        let f = all(&a).remove(0);
        assert_eq!(all(&b), vec![f.clone()]);

        assert_eq!(a.delete(&f.id).unwrap(), f);
        assert_eq!(all(&a), vec![]);
        assert_eq!(all(&b), vec![f.clone()]);
        // Gone in this scope: the other scope's frame with that id is out of reach.
        assert_eq!(a.delete(&f.id), Err(StoreError::NotFound));
        assert_eq!(
            a.update(&f.id, f.start, f.end, tags(&["z"])),
            Err(StoreError::NotFound)
        );
        assert_eq!(all(&b), vec![f.clone()]);

        let new = b.update(&f.id, f.start, f.end, tags(&["z"])).unwrap();
        assert_eq!(all(&b), vec![new]);
        assert_eq!(all(&a), vec![]);
    }

    /// The layout before scopes, holding one frame and a running frame.
    fn old_db() -> ::postgres::Config {
        let cfg = pg_cfg();
        cfg.connect(NoTls)
            .unwrap()
            .batch_execute(
                r#"
CREATE TABLE rt_frames (
    id text NOT NULL,
    start timestamp NOT NULL,
    "end" timestamp NOT NULL,
    tags text[] NOT NULL
);
CREATE TABLE rt_running (
    one boolean PRIMARY KEY DEFAULT true CHECK (one),
    tags text[] NOT NULL,
    start timestamp NOT NULL
);
INSERT INTO rt_frames VALUES ('abc', '2026-11-30 08:00', '2026-11-30 09:00', '{a}');
INSERT INTO rt_running (tags, start) VALUES ('{b}', '2026-11-30 10:00');
"#,
            )
            .unwrap();
        cfg
    }

    #[test]
    #[ignore = "needs RT_TEST_PG_URL"]
    fn old_layout_is_upgraded_into_the_default_scope() {
        let cfg = old_db();
        // Twice: the upgrade runs on every connect.
        for _ in 0..2 {
            let s = PgStore::connect(cfg.clone()).unwrap();
            assert_eq!(
                all(&s),
                vec![Frame {
                    id: "abc".into(),
                    start: t("2026-11-30 08:00"),
                    end: t("2026-11-30 09:00"),
                    tags: tags(&["a"]),
                }]
            );
            assert_eq!(
                s.running().unwrap(),
                Some(Running {
                    tags: tags(&["b"]),
                    start: t("2026-11-30 10:00")
                })
            );
        }
        let other = PgStore::connect_scoped(cfg.clone(), "s").unwrap();
        assert_eq!(all(&other), vec![]);
        assert_eq!(other.running().unwrap(), None);
        // The one-row limit is gone ...
        other.start(tags(&["c"]), t("2026-11-30 11:00")).unwrap();
        assert!(PgStore::connect(cfg).unwrap().running().unwrap().is_some());
    }

    #[test]
    #[ignore = "needs RT_TEST_PG_URL"]
    fn at_most_one_running_row_per_scope() {
        // ... and one row per scope holds instead, in upgraded and in new databases.
        for cfg in [old_db(), pg_cfg()] {
            PgStore::connect_scoped(cfg.clone(), "s")
                .unwrap()
                .start(tags(&["c"]), t("2026-11-30 11:00"))
                .unwrap();
            let r = cfg.connect(NoTls).unwrap().execute(
                "INSERT INTO rt_running (scope_id, tags, start) VALUES ('s', '{d}', now())",
                &[],
            );
            assert!(r.is_err());
        }
    }

    #[test]
    #[ignore = "needs RT_TEST_PG_URL"]
    fn concurrent_connects_upgrade_once() {
        let cfg = old_db();
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let cfg = cfg.clone();
                std::thread::spawn(move || PgStore::connect(cfg).map(|s| all(&s).len()))
            })
            .collect();
        for th in threads {
            assert_eq!(th.join().unwrap(), Ok(1));
        }
    }
}

// --- remote-specific --------------------------------------------------------

mod remote_only {
    use super::*;

    #[test]
    fn wrong_token_is_unauthorized() {
        let msg = remote_store("wrong")
            .running()
            .unwrap_err()
            .to_string()
            .to_lowercase();
        assert!(msg.contains("unauthorized") || msg.contains("401"), "{msg}");
    }

    #[test]
    fn unreachable_server_is_backend_error() {
        // Bind and drop: nobody listens on that port anymore.
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let s = RemoteStore::new(&format!("http://127.0.0.1:{port}"), None);
        let r = s.running();
        assert!(matches!(r, Err(StoreError::Backend(_))), "{r:?}");
    }
}

// --- fs-specific ------------------------------------------------------------

mod fs_only {
    use super::*;

    fn seed(dir: &std::path::Path, frames: Option<&str>, state: Option<&str>) {
        std::fs::create_dir_all(dir.join("data")).unwrap();
        if let Some(c) = frames {
            std::fs::write(dir.join("data/frames"), c).unwrap();
        }
        if let Some(c) = state {
            std::fs::write(dir.join("data/state"), c).unwrap();
        }
    }

    const LEGACY_FRAMES: &str = r#"[{"id":"abc","start":"2026-11-30T08:00:00","end":"2026-11-30T09:00:00","tags":["kunde","dev"]}]"#;

    #[test]
    fn reads_existing_files_unchanged() {
        let d = temp_dir("legacy");
        seed(
            &d,
            Some(LEGACY_FRAMES),
            Some(r#"{"tags":["x"],"start":"2026-11-30T10:00:00"}"#),
        );
        let s = FsStore::new(&d);
        let f = &s.frames(&Query::default()).unwrap()[0];
        assert_eq!(f.id, "abc");
        assert_eq!(f.tags, tags(&["kunde", "dev"]));
        assert_eq!(
            s.running().unwrap(),
            Some(Running {
                tags: tags(&["x"]),
                start: t("2026-11-30 10:00")
            })
        );
    }

    #[test]
    fn writes_same_format_as_before() {
        let d = temp_dir("format");
        let s = FsStore::new(&d);
        s.start(tags(&["a"]), t("2026-11-30 08:00")).unwrap();
        let state: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(d.join("data/state")).unwrap()).unwrap();
        assert_eq!(
            state,
            serde_json::json!({"tags": ["a"], "start": "2026-11-30T08:00:00"})
        );

        let f = s.stop(t("2026-11-30 09:00")).unwrap();
        assert!(!d.join("data/state").exists());
        let frames: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(d.join("data/frames")).unwrap()).unwrap();
        assert_eq!(
            frames,
            serde_json::json!([{"id": f.id, "start": "2026-11-30T08:00:00", "end": "2026-11-30T09:00:00", "tags": ["a"]}])
        );
    }

    #[test]
    fn appends_to_existing_frames() {
        let d = temp_dir("append");
        seed(&d, Some(LEGACY_FRAMES), None);
        let s = FsStore::new(&d);
        s.start(tags(&["a"]), t("2026-11-30 10:00")).unwrap();
        s.stop(t("2026-11-30 11:00")).unwrap();
        let ids: Vec<_> = s
            .frames(&Query::default())
            .unwrap()
            .into_iter()
            .map(|f| f.id)
            .collect();
        assert_eq!(ids.len(), 2);
        assert_eq!(ids[0], "abc");
    }

    #[test]
    fn corrupt_frames_is_an_error_naming_the_file() {
        let d = temp_dir("corrupt-frames");
        seed(&d, Some("not json"), None);
        match FsStore::new(&d).frames(&Query::default()) {
            Err(StoreError::Corrupt { what, .. }) => {
                assert!(what.ends_with("data/frames"), "{what}")
            }
            r => panic!("expected Corrupt, got {r:?}"),
        }
    }

    #[test]
    fn corrupt_state_is_an_error() {
        let d = temp_dir("corrupt-state");
        seed(&d, None, Some("{"));
        assert!(matches!(
            FsStore::new(&d).running(),
            Err(StoreError::Corrupt { .. })
        ));
    }

    #[test]
    fn corrupt_frames_is_never_overwritten() {
        let d = temp_dir("corrupt-keep");
        seed(
            &d,
            Some("not json"),
            Some(r#"{"tags":["x"],"start":"2026-11-30T10:00:00"}"#),
        );
        let s = FsStore::new(&d);
        assert!(s.stop(t("2026-11-30 11:00")).is_err());
        assert_eq!(
            std::fs::read_to_string(d.join("data/frames")).unwrap(),
            "not json"
        );
        assert!(
            d.join("data/state").exists(),
            "state must survive a failed stop"
        );
    }

    /// Crash after the frame was written but before state was replaced/removed.
    fn crashed(name: &str) -> (PathBuf, FsStore) {
        let d = temp_dir(name);
        seed(
            &d,
            Some(LEGACY_FRAMES),
            Some(r#"{"tags":["kunde","dev"],"start":"2026-11-30T08:00:00"}"#),
        );
        let s = FsStore::new(&d);
        (d, s)
    }

    #[test]
    fn stale_running_frame_counts_as_none() {
        let (_, s) = crashed("stale-running");
        assert_eq!(s.running().unwrap(), None);
    }

    #[test]
    fn stale_running_frame_is_not_stopped_twice() {
        let (_, s) = crashed("stale-stop");
        assert_eq!(s.stop(t("2026-11-30 11:00")), Err(StoreError::NotRunning));
        assert_eq!(s.frames(&Query::default()).unwrap().len(), 1);
    }

    #[test]
    fn start_replaces_stale_running_frame_without_closing_it() {
        let (d, s) = crashed("stale-start");
        assert_eq!(s.start(tags(&["b"]), t("2026-11-30 11:00")).unwrap(), None);
        assert_eq!(s.frames(&Query::default()).unwrap().len(), 1);
        assert_eq!(s.running().unwrap().unwrap().tags, tags(&["b"]));
        assert!(d.join("data/state").exists());
    }

    #[test]
    fn running_with_same_start_but_other_tags_is_not_stale() {
        let d = temp_dir("not-stale");
        seed(
            &d,
            Some(LEGACY_FRAMES),
            Some(r#"{"tags":["other"],"start":"2026-11-30T08:00:00"}"#),
        );
        assert!(FsStore::new(&d).running().unwrap().is_some());
    }
}

// --- config → adapter -------------------------------------------------------

mod config {
    use super::*;

    fn settings(toml: &str) -> Settings {
        toml::from_str(toml).unwrap()
    }

    /// Opens the store from config and records one frame.
    fn run_one_frame(s: &Settings) {
        let store = open(s).unwrap();
        store.start(tags(&["a"]), t("2026-11-30 08:00")).unwrap();
        store.stop(t("2026-11-30 09:00")).unwrap();
    }

    #[test]
    fn store_section_selects_fs_with_path() {
        let d = temp_dir("cfg-path");
        let s = settings(&format!(
            "[store]\nkind = \"fs\"\npath = {:?}\n",
            d.to_str().unwrap()
        ));
        run_one_frame(&s);
        assert!(d.join("data/frames").is_file());
    }

    #[test]
    fn missing_store_section_uses_legacy_home() {
        let d = temp_dir("cfg-legacy");
        let s = settings(&format!("[rustytime]\nhome = {:?}\n", d.to_str().unwrap()));
        run_one_frame(&s);
        assert!(d.join("data/frames").is_file());
    }

    #[test]
    fn store_path_wins_over_legacy_home() {
        let (a, b) = (temp_dir("cfg-home"), temp_dir("cfg-store"));
        let s = settings(&format!(
            "[rustytime]\nhome = {:?}\n[store]\nkind = \"fs\"\npath = {:?}\n",
            a.to_str().unwrap(),
            b.to_str().unwrap()
        ));
        run_one_frame(&s);
        assert!(b.join("data/frames").is_file());
        assert!(!a.join("data/frames").exists());
    }

    #[test]
    fn fs_without_path_uses_legacy_home() {
        let d = temp_dir("cfg-nopath");
        let s = settings(&format!(
            "[rustytime]\nhome = {:?}\n[store]\nkind = \"fs\"\n",
            d.to_str().unwrap()
        ));
        run_one_frame(&s);
        assert!(d.join("data/frames").is_file());
    }

    #[test]
    fn unknown_kind_is_a_config_error() {
        assert!(toml::from_str::<Settings>("[store]\nkind = \"nope\"\n").is_err());
    }

    #[test]
    fn memory_is_not_selectable() {
        assert!(toml::from_str::<Settings>("[store]\nkind = \"memory\"\n").is_err());
    }

    #[test]
    fn remote_parses_with_optional_token() {
        use crate::settings::StoreConfig;
        let s = settings("[store]\nkind = \"remote\"\nurl = \"http://h:1\"\ntoken = \"x\"\n");
        assert_eq!(
            s.store,
            StoreConfig::Remote {
                url: "http://h:1".into(),
                token: Some("x".into())
            }
        );
        let s = settings("[store]\nkind = \"remote\"\nurl = \"http://h:1\"\n");
        assert_eq!(
            s.store,
            StoreConfig::Remote {
                url: "http://h:1".into(),
                token: None
            }
        );
        assert!(
            toml::from_str::<Settings>("[store]\nkind = \"remote\"\n").is_err(),
            "url is required"
        );
    }

    #[test]
    fn postgres_parses_with_url() {
        use crate::settings::StoreConfig;
        let s = settings("[store]\nkind = \"postgres\"\nurl = \"postgres://u@h/db\"\n");
        assert_eq!(
            s.store,
            StoreConfig::Postgres {
                url: "postgres://u@h/db".into()
            }
        );
        assert!(
            toml::from_str::<Settings>("[store]\nkind = \"postgres\"\n").is_err(),
            "url is required"
        );
    }

    #[test]
    fn server_section_defaults() {
        let s = settings("");
        assert_eq!(s.server.bind, "127.0.0.1:7878");
        assert_eq!(s.server.token, None);
        let s = settings("[server]\ntoken = \"x\"\n");
        assert_eq!(
            (s.server.bind.as_str(), s.server.token.as_deref()),
            ("127.0.0.1:7878", Some("x"))
        );
    }

    #[test]
    fn remote_config_opens_working_store() {
        let addr = spawn(
            Box::new(MemoryStore::default()),
            "127.0.0.1:0",
            Some("secret".into()),
        )
        .unwrap();
        let s = settings(&format!(
            "[store]\nkind = \"remote\"\nurl = \"http://{addr}\"\ntoken = \"secret\"\n"
        ));
        run_one_frame(&s);
        assert_eq!(
            open(&s).unwrap().frames(&Query::default()).unwrap().len(),
            1
        );
    }
}
