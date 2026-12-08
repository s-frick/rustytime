use std::process::{Command, Output};

/// Run the real `rt` binary with an isolated, empty HOME.
fn rt(name: &str, args: &[&str]) -> Output {
    let home = std::env::temp_dir().join(format!("rustytime-it-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_rt"))
        .args(args)
        .env("HOME", &home)
        .env_remove("RT_CONFIG")
        .env_remove("RT_DATA")
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&home);
    out
}

#[test]
fn log_rejects_from_after_to() {
    let out = rt(
        "from-after-to",
        &[
            "log",
            "-f",
            "2026-12-01 10:00:00",
            "-t",
            "2026-11-30 10:00:00",
        ],
    );
    assert!(!out.status.success(), "from > to must fail: {out:?}");
}

#[test]
fn log_accepts_same_bare_day_as_from_and_to() {
    // `-t` with a bare date means "end of that day", so this is a valid one-day range.
    let out = rt("same-day", &["log", "-f", "2026-11-30", "-t", "2026-11-30"]);
    assert!(out.status.success(), "{out:?}");
}

#[test]
fn edit_and_delete_address_a_frame_by_id_prefix() {
    let home = std::env::temp_dir().join(format!("rustytime-it-{}-edit", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let rt = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_rt"))
            .args(args)
            .env("HOME", &home)
            .env_remove("RT_CONFIG")
            .env_remove("RT_DATA")
            .output()
            .unwrap();
        (out.status.success(), String::from_utf8(out.stdout).unwrap())
    };
    let frames = || -> serde_json::Value { serde_json::from_str(&rt(&["log"]).1).unwrap() };

    assert!(rt(&["start", "--at", "2026-11-30 08:00:00", "+a"]).0);
    assert!(rt(&["stop", "--at", "2026-11-30 09:00:00"]).0);
    let id = frames()[0]["id"].as_str().unwrap().to_string();

    // Only what is given changes.
    let (ok, out) = rt(&["edit", &id[..8], "--end", "2026-11-30 09:30:00", "+b", "+c"]);
    assert!(ok, "{out}");
    let f = &frames()[0];
    assert_eq!(f["start"], "2026-11-30T08:00:00");
    assert_eq!(f["end"], "2026-11-30T09:30:00");
    assert_eq!(f["tags"], serde_json::json!(["b", "c"]));

    // The old id is gone, an end before the start is refused.
    assert!(!rt(&["delete", &id]).0);
    let id = f["id"].as_str().unwrap().to_string();
    assert!(!rt(&["edit", &id, "--end", "2026-11-30 07:00:00"]).0);
    assert_eq!(frames()[0]["end"], "2026-11-30T09:30:00");

    assert!(rt(&["delete", &id[..8]]).0);
    assert!(rt(&["log"]).1.contains("No frames tracked."));
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn a_remote_url_is_shown_without_its_credentials() {
    let dir = std::env::temp_dir().join(format!("rustytime-it-{}-creds", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let config = dir.join("config.toml");
    std::fs::write(
        &config,
        "[store]\nkind = \"remote\"\nurl = \"http://me:s3cr3t@127.0.0.1:1/rt\"\n\n[profiles.pg]\nkind = \"postgres\"\nurl = \"postgres://me:s3cr3t@127.0.0.1:1/rt\"\n",
    )
    .unwrap();
    let rt = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_rt"))
            .args(args)
            .env("RT_CONFIG", &config)
            .env_remove("RT_DATA")
            .env_remove("RT_PROFILE")
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap() + &String::from_utf8(out.stderr).unwrap()
    };
    let (list, unreachable, pg) = (
        rt(&["profile"]),
        rt(&["status"]),
        rt(&["--profile", "pg", "status"]),
    );
    let _ = std::fs::remove_dir_all(&dir);

    assert!(list.contains("remote http://***@127.0.0.1:1/rt"), "{list}");
    assert!(
        unreachable.contains("http://***@127.0.0.1:1/rt"),
        "{unreachable}"
    );
    for out in [list, unreachable, pg] {
        assert!(!out.contains("s3cr3t"), "{out}");
    }
}
