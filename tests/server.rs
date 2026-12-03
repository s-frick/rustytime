//! Black-box tests for `rt server` and the `remote` store, using the real binary.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

/// Fresh HOME with `config` as config.toml; removed on drop.
struct Home(PathBuf);

impl Home {
    fn new(name: &str, config: &str) -> Self {
        let home =
            std::env::temp_dir().join(format!("rustytime-server-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let dir = home.join(".config/rustytime/config");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.toml"), config).unwrap();
        Home(home)
    }

    fn rt(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_rt"))
            .args(args)
            .env("HOME", &self.0)
            .env_remove("RT_CONFIG")
            .env_remove("RT_DATA")
            .output()
            .unwrap()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Kills the child even when the test panics.
struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn rt_cmd(home: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_rt"));
    c.args(args)
        .env("HOME", home)
        .env_remove("RT_CONFIG")
        .env_remove("RT_DATA")
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    c
}

/// Starts `rt server --bind 127.0.0.1:0`, returns the guard and the bound address.
fn start_server(home: &Home) -> (Server, String) {
    let mut s = Server(
        rt_cmd(&home.0, &["server", "--bind", "127.0.0.1:0"])
            .spawn()
            .unwrap(),
    );
    let mut err = BufReader::new(s.0.stderr.take().unwrap());
    let mut line = String::new();
    err.read_line(&mut line).unwrap();
    let addr = line
        .trim()
        .strip_prefix("listening on ")
        .unwrap_or_else(|| panic!("first stderr line: {line:?}"));
    let addr = addr.to_string();
    // Keep draining the request log so the pipe never fills up.
    std::thread::spawn(move || for _ in err.lines() {});
    (s, addr)
}

/// Runs `rt server ...` expecting it to exit on its own within 5s; returns (success, stderr).
fn server_exits(home: &Home, args: &[&str]) -> (bool, String) {
    let mut s = Server(rt_cmd(&home.0, args).spawn().unwrap());
    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        if let Some(st) = s.0.try_wait().unwrap() {
            break st;
        }
        assert!(Instant::now() < deadline, "rt {args:?} kept running");
        std::thread::sleep(Duration::from_millis(50));
    };
    let mut err = String::new();
    std::io::Read::read_to_string(s.0.stderr.as_mut().unwrap(), &mut err).unwrap();
    (status.success(), err)
}

#[test]
fn remote_client_writes_to_server_store() {
    let a = Home::new("a", "[server]\ntoken = \"secret\"\n");
    let (_server, addr) = start_server(&a);
    let b = Home::new(
        "b",
        &format!("[store]\nkind = \"remote\"\nurl = \"http://{addr}\"\ntoken = \"secret\"\n"),
    );

    let out = b.rt(&["start", "--at", "2026-11-30 08:00:00", "+x"]);
    assert!(out.status.success(), "{out:?}");
    let out = b.rt(&["stop", "--at", "2026-11-30 09:00:00"]);
    assert!(out.status.success(), "{out:?}");

    let frames = std::fs::read_to_string(a.0.join(".config/rustytime/data/frames")).unwrap();
    let frames: serde_json::Value = serde_json::from_str(&frames).unwrap();
    assert_eq!(frames[0]["start"], "2026-11-30T08:00:00");
    assert_eq!(frames[0]["end"], "2026-11-30T09:00:00");
    assert_eq!(frames[0]["tags"], serde_json::json!(["x"]));

    let out = b.rt(&["log"]);
    assert!(out.status.success(), "{out:?}");
    let log: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(log, frames);
}

#[test]
fn wrong_token_fails_client_command() {
    let a = Home::new("tok-a", "[server]\ntoken = \"secret\"\n");
    let (_server, addr) = start_server(&a);
    let b = Home::new(
        "tok-b",
        &format!("[store]\nkind = \"remote\"\nurl = \"http://{addr}\"\ntoken = \"nope\"\n"),
    );
    let out = b.rt(&["status"]);
    assert!(!out.status.success(), "{out:?}");
    assert!(!a.0.join(".config/rustytime/data/state").exists());
}

#[test]
fn server_refuses_remote_store() {
    let h = Home::new(
        "remote-store",
        "[store]\nkind = \"remote\"\nurl = \"http://127.0.0.1:1\"\n",
    );
    let (ok, err) = server_exits(&h, &["server", "--bind", "127.0.0.1:0"]);
    assert!(!ok);
    assert!(err.contains("remote"), "{err}");
}

#[test]
fn server_refuses_public_bind_without_token() {
    let h = Home::new("public", "");
    let (ok, err) = server_exits(&h, &["server", "--bind", "0.0.0.0:0"]);
    assert!(!ok);
    assert!(err.contains("token"), "{err}");
}

#[test]
fn web_app_is_served_without_token() {
    let a = Home::new("web", "[server]\ntoken = \"secret\"\n");
    let (_server, addr) = start_server(&a);
    let mut r = ureq::get(format!("http://{addr}/")).call().unwrap();
    assert_eq!(r.status(), 200);
    let ctype = r.headers()["content-type"].to_str().unwrap().to_string();
    assert!(ctype.starts_with("text/html"), "{ctype}");
    assert!(r.headers().contains_key("content-security-policy"));
    let body = r.body_mut().read_to_string().unwrap();
    assert!(body.contains("<title>rustytime</title>"), "{body}");
    // What installing it to a home screen needs.
    let mut m = ureq::get(format!("http://{addr}/manifest.webmanifest"))
        .call()
        .unwrap();
    let m: serde_json::Value = m.body_mut().read_json().unwrap();
    for icon in m["icons"].as_array().unwrap() {
        let src = icon["src"].as_str().unwrap();
        let r = ureq::get(format!("http://{addr}{src}")).call().unwrap();
        assert_eq!(r.headers()["content-type"], "image/png", "{src}");
    }
    // The API behind it still needs the token.
    let api = ureq::get(format!("http://{addr}/v1/running")).call();
    assert!(matches!(api, Err(ureq::Error::StatusCode(401))), "{api:?}");
}
