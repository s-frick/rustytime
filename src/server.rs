//! `rt server`: the configured Store over HTTP/JSON, single user.
//! `handle` is the HTTP-agnostic core; `spawn_gate` wires it to tiny_http.
//! A [`Gate`] decides which Store a request works on; `spawn` serves with the built-in one,
//! [`SharedToken`], and an embedder passes its own to `spawn_gate`.
//! Per request: body cap, the gate's own routes, the assets, then `/v1` on the gate's Store.
//!
//! All routes under `/v1`, with [`SharedToken`] `Authorization: Bearer <token>`:
//! `GET running` → `Running|null`, `POST start {tags,at}` → `Frame|null`,
//! `POST stop {at}` → `Frame`, `GET frames?from=&to=&tag=a&tag=b` → `[Frame]`,
//! `PUT frames/<id> {start,end,tags}` → the new `Frame`, `DELETE frames/<id>` → the removed `Frame`,
//! `GET report?from=&to=&tag=&by=day|week|month` → the rows of `rt report --format json`.
//! `GET /` (no token) is the web app, a client of these routes; its manifest and icons are served the same way.
//! Errors: serialized `StoreError`; 404 NotFound, 409 NotRunning/StopBeforeStart, 500 Corrupt/Backend,
//! 401 bad token, 404 unknown route, 400 bad body/query.

use crate::cli::By;
use crate::store::{Query, Store, StoreError};
use chrono::NaiveDateTime;
use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::net::SocketAddr;
use std::sync::Mutex;

pub struct Request<'a> {
    pub method: &'a str,
    /// Without query string.
    pub path: &'a str,
    /// Without `?`.
    pub query: &'a str,
    /// (name, value), as sent.
    pub headers: &'a [(&'a str, &'a str)],
    pub body: &'a [u8],
}

impl<'a> Request<'a> {
    /// The first header `name`, ignoring case.
    pub fn header(&self, name: &str) -> Option<&'a str> {
        let h = self.headers.iter().find(|h| h.0.eq_ignore_ascii_case(name));
        h.map(|h| h.1)
    }
}

#[derive(Deserialize)]
struct StartBody {
    tags: Vec<String>,
    at: NaiveDateTime,
}

#[derive(Deserialize)]
struct StopBody {
    at: NaiveDateTime,
}

#[derive(Deserialize)]
struct FrameBody {
    start: NaiveDateTime,
    end: NaiveDateTime,
    tags: Vec<String>,
}

/// Prefix of the routes addressing one frame by id.
const FRAME: &str = "/v1/frames/";

pub struct Response {
    pub status: u16,
    /// (name, value). `spawn_gate` adds `Content-Type: application/json` and the page's
    /// `Content-Security-Policy` unless a header of that name is here.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// Decides which Store a request works on.
pub trait Gate {
    /// Routes of its own, tried before everything built in; `None` = not mine.
    fn route(&self, _req: &Request) -> Option<Response> {
        None
    }

    /// Runs `f` on the Store this request may use, or answers with the refusal.
    fn with_store(&self, req: &Request, f: &mut dyn FnMut(&dyn Store) -> Response) -> Response;
}

/// The built-in [`Gate`]: one Store, for every request carrying the shared token, if one is set.
pub struct SharedToken {
    // ponytail: one global lock serializes all requests; fine for one user, needs a concurrent Store to lift.
    store: Mutex<Box<dyn Store>>,
    token: Option<String>,
}

impl SharedToken {
    pub fn new(store: Box<dyn Store>, token: Option<String>) -> Self {
        let store = Mutex::new(store);
        SharedToken { store, token }
    }
}

impl Gate for SharedToken {
    fn with_store(&self, req: &Request, f: &mut dyn FnMut(&dyn Store) -> Response) -> Response {
        if let Some(t) = &self.token {
            let want = format!("Bearer {t}");
            if !req
                .header("Authorization")
                .is_some_and(|a| ct_eq(a.as_bytes(), want.as_bytes()))
            {
                return json(error(401, "unauthorized"));
            }
        }
        f(self
            .store
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref())
    }
}

/// The HTTP-agnostic core: the gate's own routes, then the assets, then `/v1` on the gate's Store.
pub fn handle(gate: &dyn Gate, req: &Request) -> Response {
    if let Some(r) = gate.route(req) {
        return r;
    }
    if let Some((ctype, body)) = (req.method == "GET").then(|| asset(req.path)).flatten() {
        let headers = vec![("Content-Type".into(), ctype.into())];
        return Response {
            status: 200,
            headers,
            body,
        };
    }
    // An unknown route is the Store's 404, so the gate refuses it first.
    gate.with_store(req, &mut |store| json(api(store, req)))
}

/// A built-in answer: (status, JSON body).
fn json((status, body): (u16, Vec<u8>)) -> Response {
    Response {
        status,
        headers: Vec::new(),
        body,
    }
}

/// The `/v1` routes on `store`: (status, JSON body).
fn api(store: &dyn Store, req: &Request) -> (u16, Vec<u8>) {
    match (req.method, req.path) {
        ("GET", "/v1/running") => reply(store.running()),
        ("POST", "/v1/start") => match serde_json::from_slice::<StartBody>(req.body) {
            Ok(b) => reply(store.start(b.tags, b.at)),
            Err(e) => error(400, e),
        },
        ("POST", "/v1/stop") => match serde_json::from_slice::<StopBody>(req.body) {
            Ok(b) => reply(store.stop(b.at)),
            Err(e) => error(400, e),
        },
        ("GET", "/v1/frames") => match parse_query(req.query) {
            Ok(q) => reply(store.frames(&q)),
            Err(e) => error(400, e),
        },
        ("GET", "/v1/report") => {
            match parse_query(req.query).and_then(|q| Ok((parse_by(req.query)?, q))) {
                Ok((by, q)) => reply(
                    store
                        .frames(&q)
                        .map(|fs| crate::rtime::aggregate(&fs, &q.tags, by, q.from, q.to)),
                ),
                Err(e) => error(400, e),
            }
        }
        ("PUT", p) if p.starts_with(FRAME) => match serde_json::from_slice::<FrameBody>(req.body) {
            Ok(b) => reply(store.update(&p[FRAME.len()..], b.start, b.end, b.tags)),
            Err(e) => error(400, e),
        },
        ("DELETE", p) if p.starts_with(FRAME) => reply(store.delete(&p[FRAME.len()..])),
        _ => error(404, "not found"),
    }
}

/// The web app: one static page. It holds no data and calls `/v1` with the token the user enters.
pub fn page() -> Vec<u8> {
    include_str!("web/index.html")
        .replace("{{VERSION}}", env!("CARGO_PKG_VERSION"))
        .into_bytes()
}

/// What `GET path` serves without a token: the page and what installing it to a home screen needs.
pub fn asset(path: &str) -> Option<(&'static str, Vec<u8>)> {
    Some(match path {
        "/" => ("text/html; charset=utf-8", page()),
        "/manifest.webmanifest" => (
            "application/manifest+json",
            include_bytes!("web/manifest.webmanifest").to_vec(),
        ),
        "/icon-192.png" => ("image/png", include_bytes!("web/icon-192.png").to_vec()),
        "/icon-512.png" => ("image/png", include_bytes!("web/icon-512.png").to_vec()),
        _ => return None,
    })
}

/// The page may only talk to this server: no third-party scripts, styles or requests.
const PAGE_CSP: &str = "default-src 'none'; connect-src 'self'; manifest-src 'self'; img-src 'self'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'";

/// `by=day|week|month` of a report query; absent means one total period.
fn parse_by(q: &str) -> Result<Option<By>, String> {
    q.split('&')
        .find_map(|p| p.strip_prefix("by="))
        .map(|v| By::from_str(v, true).map_err(|e| format!("by={v}: {e}")))
        .transpose()
}

fn reply<T: Serialize>(r: Result<T, StoreError>) -> (u16, Vec<u8>) {
    match r {
        Ok(v) => (200, serde_json::to_vec(&v).unwrap()),
        Err(e) => {
            let code = match e {
                StoreError::NotFound => 404,
                StoreError::NotRunning | StoreError::StopBeforeStart { .. } => 409,
                StoreError::Corrupt { .. } | StoreError::Backend(_) => 500,
            };
            (code, serde_json::to_vec(&e).unwrap())
        }
    }
}

/// Non-Store errors: `{"error": msg}`.
fn error(code: u16, msg: impl std::fmt::Display) -> (u16, Vec<u8>) {
    (
        code,
        serde_json::json!({ "error": msg.to_string() })
            .to_string()
            .into_bytes(),
    )
}

/// Constant-time for equal lengths.
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// `from=&to=&tag=..` (percent-encoded values); unknown keys are ignored.
fn parse_query(q: &str) -> Result<Query, String> {
    let mut out = Query::default();
    for pair in q.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let v = decode(v).ok_or_else(|| format!("bad encoding: {v}"))?;
        let time = || {
            v.parse::<NaiveDateTime>()
                .map_err(|e| format!("{k}={v}: {e}"))
        };
        match k {
            "from" => out.from = Some(time()?),
            "to" => out.to = Some(time()?),
            "tag" => out.tags.push(v),
            _ => {}
        }
    }
    Ok(out)
}

/// Percent-decoding; None on a malformed `%` or invalid UTF-8.
fn decode(s: &str) -> Option<String> {
    let mut out = Vec::with_capacity(s.len());
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hex = [bytes.next()?, bytes.next()?];
            out.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).ok()
}

/// Err if there is no token and `bind` is not loopback, or `bind` is not an address.
pub fn check_bind(bind: &str, token: Option<&str>) -> Result<(), String> {
    let addr: SocketAddr = bind.parse().map_err(|e| format!("bind {bind}: {e}"))?;
    if token.is_none() && !addr.ip().is_loopback() {
        return Err(format!(
            "bind {bind}: a [server] token is required when not on loopback"
        ));
    }
    Ok(())
}

/// [`spawn_gate`] with the built-in [`SharedToken`] gate, after [`check_bind`].
pub fn spawn(
    store: Box<dyn Store>,
    bind: &str,
    token: Option<String>,
) -> Result<SocketAddr, String> {
    check_bind(bind, token.as_deref())?;
    spawn_gate(SharedToken::new(store, token), bind)
}

/// Binds, serves on a background thread, returns the actual address.
pub fn spawn_gate(gate: impl Gate + Send + 'static, bind: &str) -> Result<SocketAddr, String> {
    let server = tiny_http::Server::http(bind).map_err(|e| format!("bind {bind}: {e}"))?;
    let addr = server.server_addr().to_ip().ok_or("not an IP address")?;
    std::thread::spawn(move || {
        for mut r in server.incoming_requests() {
            let mut body = Vec::new();
            let url = r.url().to_string();
            let (path, query) = url.split_once('?').unwrap_or((&url, ""));
            // Cap before the gate: unauthenticated clients must not exhaust memory.
            let out = match r.as_reader().take(1 << 20).read_to_end(&mut body) {
                Err(e) => json(error(400, e)),
                Ok(_) => {
                    let headers: Vec<_> = r
                        .headers()
                        .iter()
                        .map(|h| (h.field.as_str().as_str(), h.value.as_str()))
                        .collect();
                    let req = Request {
                        method: r.method().as_str(),
                        path,
                        query,
                        headers: &headers,
                        body: &body,
                    };
                    handle(&gate, &req)
                }
            };
            eprintln!("{} {path} {}", r.method(), out.status);
            let mut resp = tiny_http::Response::from_data(out.body).with_status_code(out.status);
            let defaults = [
                ("Content-Type", "application/json"),
                ("Content-Security-Policy", PAGE_CSP),
            ];
            let defaults = defaults
                .iter()
                .filter(|d| !out.headers.iter().any(|h| h.0.eq_ignore_ascii_case(d.0)));
            let headers = out.headers.iter().map(|h| (h.0.as_str(), h.1.as_str()));
            for (k, v) in headers.chain(defaults.copied()) {
                // A header that is not valid HTTP is left out.
                if let Ok(h) = tiny_http::Header::from_bytes(k, v) {
                    resp.add_header(h);
                }
            }
            let _ = r.respond(resp);
        }
    });
    Ok(addr)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{Frame, Running};
    use crate::store::{memory::MemoryStore, StoreError};
    use chrono::NaiveDateTime;

    fn t(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    fn req<'a>(
        method: &'a str,
        path: &'a str,
        query: &'a str,
        headers: &'a [(&'a str, &'a str)],
        body: &'a [u8],
    ) -> Request<'a> {
        Request {
            method,
            path,
            query,
            headers,
            body,
        }
    }

    #[test]
    fn header_lookup_ignores_case() {
        let hs = [("Cookie", "a=1"), ("ORIGIN", "http://x")];
        let r = req("GET", "/", "", &hs, b"");
        assert_eq!(r.header("cookie"), Some("a=1"));
        assert_eq!(r.header("Origin"), Some("http://x"));
        assert_eq!(r.header("Authorization"), None);
    }

    /// The built-in gate over an empty MemoryStore.
    fn shared(token: Option<&str>) -> SharedToken {
        SharedToken::new(Box::<MemoryStore>::default(), token.map(Into::into))
    }

    /// Request against `s` carrying the token "s".
    fn call(s: &dyn Gate, method: &str, path: &str, query: &str, body: &str) -> (u16, Vec<u8>) {
        let hs = [("Authorization", "Bearer s")];
        let r = handle(s, &req(method, path, query, &hs, body.as_bytes()));
        (r.status, r.body)
    }

    #[test]
    fn missing_or_wrong_token_is_401() {
        let s = shared(Some("s"));
        let r = handle(&s, &req("GET", "/v1/running", "", &[], b""));
        assert_eq!((r.status, r.body), error(401, "unauthorized"));
        for wrong in ["Bearer x", "s"] {
            let hs = [("authorization", wrong)];
            assert_eq!(
                handle(&s, &req("GET", "/v1/running", "", &hs, b"")).status,
                401
            );
        }
        // Also where there is no route: 401 before 404.
        for (method, path) in [("GET", "/v1/nope"), ("GET", "/nope"), ("POST", "/")] {
            assert_eq!(handle(&s, &req(method, path, "", &[], b"")).status, 401);
        }
    }

    #[test]
    fn assets_need_no_token() {
        let s = shared(Some("s"));
        let r = handle(&s, &req("GET", "/", "", &[], b""));
        assert_eq!((r.status, r.body), (200, page()));
        let ctype = (
            "Content-Type".to_string(),
            asset("/").unwrap().0.to_string(),
        );
        assert_eq!(r.headers, [ctype]);
    }

    /// Answers two paths itself and declines the rest; its Store is open.
    struct Own(MemoryStore);

    impl Gate for Own {
        fn route(&self, req: &Request) -> Option<Response> {
            matches!(req.path, "/" | "/v1/running").then(|| Response {
                status: 202,
                headers: vec![
                    ("Content-Type".into(), "text/plain".into()),
                    ("X-Own".into(), "yes".into()),
                ],
                body: b"own".to_vec(),
            })
        }

        fn with_store(&self, _: &Request, f: &mut dyn FnMut(&dyn Store) -> Response) -> Response {
            f(&self.0)
        }
    }

    #[test]
    fn a_gates_own_routes_win_and_the_rest_falls_through() {
        let g = Own(MemoryStore::default());
        // Over an asset and over a built-in route.
        for path in ["/", "/v1/running"] {
            let r = handle(&g, &req("GET", path, "", &[], b""));
            assert_eq!((r.status, r.body), (202, b"own".to_vec()), "{path}");
            assert_eq!(r.headers[1], ("X-Own".to_string(), "yes".to_string()));
        }
        let r = handle(&g, &req("GET", "/icon-192.png", "", &[], b""));
        assert_eq!(r.body, asset("/icon-192.png").unwrap().1);
        let r = handle(&g, &req("GET", "/v1/frames", "", &[], b""));
        assert_eq!((r.status, r.body), (200, b"[]".to_vec()));
        assert_eq!(handle(&g, &req("GET", "/nope", "", &[], b"")).status, 404);
    }

    /// Picks the Store by the `X-Store` header; refuses without one.
    #[derive(Default)]
    struct Pick {
        a: MemoryStore,
        b: MemoryStore,
    }

    impl Gate for Pick {
        fn with_store(&self, req: &Request, f: &mut dyn FnMut(&dyn Store) -> Response) -> Response {
            match req.header("x-store") {
                Some("a") => f(&self.a),
                Some("b") => f(&self.b),
                _ => Response {
                    status: 403,
                    headers: vec![("X-Why".into(), "no store".into())],
                    body: b"no".to_vec(),
                },
            }
        }
    }

    #[test]
    fn a_gate_picks_the_store_per_request() {
        let g = Pick::default();
        let start = br#"{"tags":["a"],"at":"2026-11-30T08:00:00"}"#;
        let on_a = [("X-Store", "a")];
        let on_b = [("X-Store", "b")];
        assert_eq!(
            handle(&g, &req("POST", "/v1/start", "", &on_a, start)).status,
            200
        );
        let r = handle(&g, &req("GET", "/v1/running", "", &on_a, b""));
        assert!(r.body.starts_with(b"{"), "{:?}", r.body);
        let r = handle(&g, &req("GET", "/v1/running", "", &on_b, b""));
        assert_eq!((r.status, r.body), (200, b"null".to_vec()));
        assert!(g.a.running().unwrap().is_some());
        assert!(g.b.running().unwrap().is_none());
    }

    #[test]
    fn a_gates_refusal_is_the_answer() {
        let g = Pick::default();
        let start = br#"{"tags":["a"],"at":"2026-11-30T08:00:00"}"#;
        // Also where there is no route.
        for path in ["/v1/start", "/v1/nope"] {
            let r = handle(&g, &req("POST", path, "", &[], start));
            assert_eq!((r.status, r.body), (403, b"no".to_vec()), "{path}");
            assert_eq!(r.headers, [("X-Why".to_string(), "no store".to_string())]);
        }
        assert!(g.a.running().unwrap().is_none());
        assert!(g.b.running().unwrap().is_none());
    }

    #[test]
    fn headers_reach_the_wire() {
        let addr = spawn_gate(Own(MemoryStore::default()), "127.0.0.1:0").unwrap();
        let own = ureq::get(format!("http://{addr}/v1/running"))
            .call()
            .unwrap();
        assert_eq!(own.status(), 202);
        assert_eq!(own.headers()["x-own"], "yes");
        // Its content type replaces the default; the rest of the defaults stay.
        assert_eq!(own.headers()["content-type"], "text/plain");
        assert_eq!(own.headers()["content-security-policy"], PAGE_CSP);
        let api = ureq::get(format!("http://{addr}/v1/frames"))
            .call()
            .unwrap();
        assert_eq!(api.headers()["content-type"], "application/json");
        assert_eq!(api.headers()["content-security-policy"], PAGE_CSP);
    }

    #[test]
    fn right_token_is_200() {
        let s = shared(Some("s"));
        let (code, body) = call(&s, "GET", "/v1/running", "", "");
        assert_eq!(code, 200);
        assert_eq!(
            serde_json::from_slice::<Option<Running>>(&body).unwrap(),
            None
        );
    }

    #[test]
    fn no_token_configured_accepts_requests_without_header() {
        let s = shared(None);
        assert_eq!(
            handle(&s, &req("GET", "/v1/running", "", &[], b"")).status,
            200
        );
    }

    #[test]
    fn unknown_route_is_404() {
        let s = shared(Some("s"));
        assert_eq!(call(&s, "GET", "/v1/nope", "", "").0, 404);
        assert_eq!(call(&s, "GET", "/running", "", "").0, 404);
    }

    #[test]
    fn bad_json_body_is_400() {
        let s = shared(Some("s"));
        assert_eq!(call(&s, "POST", "/v1/start", "", "not json").0, 400);
        assert_eq!(
            call(&s, "POST", "/v1/stop", "", r#"{"at":"yesterday"}"#).0,
            400
        );
    }

    #[test]
    fn start_stop_round_trip() {
        let s = shared(Some("s"));
        let (code, body) = call(
            &s,
            "POST",
            "/v1/start",
            "",
            r#"{"tags":["a"],"at":"2026-11-30T08:00:00"}"#,
        );
        assert_eq!(code, 200);
        assert_eq!(
            serde_json::from_slice::<Option<Frame>>(&body).unwrap(),
            None
        );
        let (code, body) = call(&s, "GET", "/v1/running", "", "");
        assert_eq!(code, 200);
        let want = Running {
            tags: vec!["a".into()],
            start: t("2026-11-30 08:00"),
        };
        assert_eq!(
            serde_json::from_slice::<Option<Running>>(&body).unwrap(),
            Some(want)
        );
        let (code, body) = call(
            &s,
            "POST",
            "/v1/stop",
            "",
            r#"{"at":"2026-11-30T09:00:00"}"#,
        );
        assert_eq!(code, 200);
        let f: Frame = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            f,
            Frame::new(
                t("2026-11-30 08:00"),
                t("2026-11-30 09:00"),
                vec!["a".into()]
            )
        );
    }

    #[test]
    fn stop_without_running_is_409_with_store_error() {
        let s = shared(Some("s"));
        let (code, body) = call(
            &s,
            "POST",
            "/v1/stop",
            "",
            r#"{"at":"2026-11-30T08:00:00"}"#,
        );
        assert_eq!(code, 409);
        assert_eq!(
            serde_json::from_slice::<StoreError>(&body).unwrap(),
            StoreError::NotRunning
        );
    }

    /// a 08-09, b 10-11, a+b 12-13.
    fn seeded() -> SharedToken {
        let s = MemoryStore::default();
        for (tg, a, b) in [
            (&["a"][..], "2026-11-30 08:00", "2026-11-30 09:00"),
            (&["b"][..], "2026-11-30 10:00", "2026-11-30 11:00"),
            (&["a", "b"][..], "2026-11-30 12:00", "2026-11-30 13:00"),
        ] {
            s.start(tg.iter().map(|x| x.to_string()).collect(), t(a))
                .unwrap();
            s.stop(t(b)).unwrap();
        }
        SharedToken::new(Box::new(s), Some("s".into()))
    }

    fn frame_starts(s: &dyn Gate, query: &str) -> Vec<String> {
        let (code, body) = call(s, "GET", "/v1/frames", query, "");
        assert_eq!(code, 200, "{query}: {}", String::from_utf8_lossy(&body));
        let xs: Vec<Frame> = serde_json::from_slice(&body).unwrap();
        xs.iter()
            .map(|f| f.start.format("%H").to_string())
            .collect()
    }

    #[test]
    fn frames_query_filters() {
        let s = seeded();
        assert_eq!(frame_starts(&s, ""), ["08", "10", "12"]);
        assert_eq!(frame_starts(&s, "tag=a"), ["08", "12"]);
        assert_eq!(frame_starts(&s, "tag=a&tag=b"), ["12"]);
        assert_eq!(frame_starts(&s, "from=2026-11-30T11:00:00"), ["12"]);
        assert_eq!(frame_starts(&s, "to=2026-11-30T10:00:00"), ["08"]);
        // Clients may percent-encode the colons.
        assert_eq!(
            frame_starts(
                &s,
                "from=2026-11-30T08%3A30%3A00&to=2026-11-30T10%3A30%3A00"
            ),
            ["08", "10"]
        );
    }

    #[test]
    fn report_sums_per_period() {
        let s = seeded();
        let (code, body) = call(&s, "GET", "/v1/report", "tag=a&by=day", "");
        assert_eq!(code, 200, "{}", String::from_utf8_lossy(&body));
        let rows: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let got: Vec<_> = rows
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                (
                    r["period"].as_str().unwrap(),
                    r["kind"].as_str().unwrap(),
                    r["minutes"].as_i64().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                ("2026-11-30", "combo", 60),
                ("2026-11-30", "combo", 60),
                ("2026-11-30", "total", 120),
                ("total", "total", 120)
            ]
        );
        assert_eq!(call(&s, "GET", "/v1/report", "by=year", "").0, 400);
    }

    #[test]
    fn page_carries_the_version() {
        let p = String::from_utf8(page()).unwrap();
        assert!(p.contains(concat!("rustytime ", env!("CARGO_PKG_VERSION"))));
        assert!(!p.contains("{{"));
    }

    #[test]
    fn bad_frames_query_is_400() {
        let s = seeded();
        assert_eq!(call(&s, "GET", "/v1/frames", "from=garbage", "").0, 400);
    }

    #[test]
    fn check_bind_requires_token_off_loopback() {
        assert!(check_bind("127.0.0.1:7878", None).is_ok());
        assert!(check_bind("[::1]:7878", None).is_ok());
        assert!(check_bind("0.0.0.0:7878", None).is_err());
        assert!(check_bind("0.0.0.0:7878", Some("s")).is_ok());
        assert!(check_bind("garbage", None).is_err());
        assert!(check_bind("garbage", Some("s")).is_err());
    }
}
