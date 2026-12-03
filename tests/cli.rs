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
