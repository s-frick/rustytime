use std::{collections::BTreeMap, fs, io, path::Path};

use config::{Config, ConfigError, File, FileFormat};
use serde::{Deserialize, Serialize};

/// Deprecated: only used as the fs store path when `store.path` is unset.
#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Rustytime {
    pub home: String,
}

impl Default for Rustytime {
    fn default() -> Self {
        let home = shellexpand::full("~/.config/rustytime")
            .unwrap()
            .to_string();
        Self { home }
    }
}

/// Which Store adapter to use (`[store]`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum StoreConfig {
    Fs {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
    },
    /// Client of `rt server`.
    Remote {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        token: Option<String>,
    },
    /// `postgres://user:pass@host/db`; env vars are expanded (e.g. `$RT_PG_PASSWORD`).
    Postgres { url: String },
}

/// `rt server` settings (`[server]`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerConfig {
    pub bind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind: "127.0.0.1:7878".into(),
            token: None,
        }
    }
}

impl Default for StoreConfig {
    fn default() -> Self {
        StoreConfig::Fs { path: None }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Settings {
    /// Active profile; `--profile` and `$RT_PROFILE` win. After loading: the effective name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Never written to new configs; still read from old ones.
    #[serde(skip_serializing)]
    pub rustytime: Rustytime,
    /// The `default` profile; after loading: the active profile's store.
    pub store: StoreConfig,
    pub server: ServerConfig,
    /// Named stores (`[profiles.<name>]`); after loading also holds `default`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub profiles: BTreeMap<String, StoreConfig>,
}

impl Settings {
    /// Reads `$RT_CONFIG` (default `~/.config/rustytime/config/config.toml`), creating it if missing.
    /// The store is the one of `profile`, else `$RT_PROFILE`, else `profile = ".."`, else `[store]`.
    /// `$RT_DATA` forces an `fs` store at that path.
    pub fn new(profile: Option<&str>) -> Result<Self, ConfigError> {
        let path = config_path()?;
        if !Path::new(&path).exists() {
            create_config(&path)
                .map_err(|e| ConfigError::Message(format!("creating {path}: {e}")))?;
        }

        let text =
            fs::read_to_string(&path).map_err(|e| ConfigError::Message(format!("{path}: {e}")))?;
        let mut s = parse(&path, &text)?;
        s.rustytime.home = expand(&s.rustytime.home)?;
        let name = profile
            .map(String::from)
            .or(env("RT_PROFILE"))
            .or(s.profile.take())
            .unwrap_or("default".into())
            .to_lowercase(); // the config crate lowercases keys
        let default = s.store.clone();
        s.profiles.entry("default".into()).or_insert(default);
        s.store = s.profiles.get(&name).cloned().ok_or_else(|| {
            let known: Vec<_> = s.profiles.keys().map(String::as_str).collect();
            ConfigError::Message(format!(
                "unknown profile \"{name}\"; configured: {}",
                known.join(", ")
            ))
        })?;
        s.profile = Some(name);
        if let Some(p) = env("RT_DATA") {
            s.store = StoreConfig::Fs { path: Some(p) };
        }
        if let Some(t) = &mut s.server.token {
            *t = expand(t)?;
        }
        match &mut s.store {
            StoreConfig::Fs { path: Some(x) }
            | StoreConfig::Remote { token: Some(x), .. }
            | StoreConfig::Postgres { url: x } => *x = expand(x)?,
            _ => {}
        }
        Ok(s)
    }

    /// `rt profile use`: makes `name` the active profile by setting the top-level `profile` line.
    /// Everything else in the file, comments included, stays as it is.
    pub fn use_profile(&self, name: &str) -> Result<(), ConfigError> {
        let name = &name.to_lowercase();
        if !self.profiles.contains_key(name) {
            return Err(ConfigError::Message(format!("unknown profile \"{name}\"")));
        }
        let path = config_path()?;
        let io = |e: io::Error| ConfigError::Message(format!("{path}: {e}"));
        let text = set_profile_line(&fs::read_to_string(&path).map_err(io)?, name);
        fs::write(&path, text).map_err(io)
    }
}

/// The path of the config file that [`Settings::new`] reads: `$RT_CONFIG`, else the default.
pub fn config_path() -> Result<String, ConfigError> {
    expand(&env("RT_CONFIG").unwrap_or("~/.config/rustytime/config/config.toml".into()))
}

/// The settings in the config file's `text`. An error gives the path, the position and the
/// reason, but never quotes the file: a line may hold a secret.
fn parse(path: &str, text: &str) -> Result<Settings, ConfigError> {
    let fail = |at: Option<std::ops::Range<usize>>, why: String| {
        let at = at.map(|at| position(text, at.start)).unwrap_or_default();
        ConfigError::Message(format!("{path}: {at}{why}"))
    };
    if let Err(e) = text.parse::<toml::Table>() {
        return Err(fail(e.span(), e.message().replace('\n', ", ")));
    }
    Config::builder()
        .add_source(File::from_str(text, FileFormat::Toml))
        .build()
        .and_then(Config::try_deserialize)
        // The config crate knows no positions; toml's own reading of the same text does.
        .map_err(|e| {
            let at = toml::from_str::<Settings>(text)
                .err()
                .and_then(|e| e.span());
            fail(at, reason(&e.to_string()))
        })
}

/// `line L, column C: ` of the byte offset `at` in `text`; the end of the text is the end of its
/// last line.
fn position(text: &str, at: usize) -> String {
    let before = text.get(..at).unwrap_or(text);
    let before = if at < text.len() {
        before
    } else {
        text.trim_end()
    };
    let line = before.matches('\n').count() + 1;
    let column = before
        .rsplit('\n')
        .next()
        .unwrap_or_default()
        .chars()
        .count()
        + 1;
    format!("line {line}, column {column}: ")
}

/// A deserialisation error's message without the offending value: only what is known to be
/// fixed text or a key survives.
fn reason(msg: &str) -> String {
    // serde: "<what> <the value>, expected <fixed text>", the config crate adds " for key `<key>`".
    const WHAT: [&str; 10] = [
        "invalid type: boolean",
        "invalid type: integer",
        "invalid type: floating point",
        "invalid type: string",
        "invalid type: sequence",
        "invalid type: map",
        "invalid type",
        "invalid value",
        "invalid length",
        "unknown variant",
    ];
    let what = WHAT.into_iter().find(|w| msg.starts_with(w));
    match (what, msg.rsplit_once(", expected ")) {
        (Some(what), Some((_, expected))) => format!("{what}, expected {expected}"),
        _ if msg.starts_with("missing field `") => msg.into(),
        _ => "invalid value".into(),
    }
}

/// Replaces the top-level `profile = ..` line (it can only stand before the first table), else
/// puts one first.
fn set_profile_line(toml: &str, name: &str) -> String {
    let line = format!("profile = {}", toml::Value::from(name));
    let mut lines: Vec<&str> = toml.lines().collect();
    let top = lines
        .iter()
        .position(|l| l.trim_start().starts_with('['))
        .unwrap_or(lines.len());
    let is_profile = |l: &&str| {
        l.trim_start()
            .strip_prefix("profile")
            .is_some_and(|r| r.trim_start().starts_with('='))
    };
    match lines[..top].iter().position(is_profile) {
        Some(i) => lines[i] = &line,
        None => lines.insert(0, &line),
    }
    lines.join("\n") + "\n"
}

/// `url` for showing: `user:password@` (or a token in its place) before the host becomes `***@`.
pub(crate) fn sans_credentials(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.into();
    };
    let (authority, path) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    match authority.rsplit_once('@') {
        Some((_, host)) => format!("{scheme}://***@{host}{path}"),
        None => url.into(),
    }
}

/// Expands `~` and env vars. An error names the variable, never its value.
fn expand(s: &str) -> Result<String, ConfigError> {
    shellexpand::full(s).map(|x| x.to_string()).map_err(|e| {
        ConfigError::Message(match e.cause {
            std::env::VarError::NotUnicode(_) => {
                format!("environment variable {} is not valid unicode", e.var_name)
            }
            _ => e.to_string(),
        })
    })
}

/// Set and non-empty.
fn env(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.is_empty())
}

fn create_config(path: &str) -> io::Result<()> {
    if let Some(dir) = Path::new(path).parent() {
        fs::create_dir_all(dir)?;
    }
    let toml = toml::to_string_pretty(&Settings::default()).map_err(io::Error::other)?;
    fs::write(path, toml)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{path::Path, sync::Mutex};

    // HOME is process-global; tests touching it must not run concurrently.
    static HOME_LOCK: Mutex<()> = Mutex::new(());

    fn with_home(name: &str, f: impl FnOnce(&Path)) {
        let _g = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let home =
            std::env::temp_dir().join(format!("rustytime-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&home).unwrap();
        let old = std::env::var_os("HOME");
        std::env::set_var("HOME", &home);
        std::env::remove_var("RT_CONFIG");
        std::env::remove_var("RT_DATA");
        std::env::remove_var("RT_PROFILE");
        f(&home);
        match old {
            Some(v) => std::env::set_var("HOME", v),
            None => std::env::remove_var("HOME"),
        }
        let _ = fs::remove_dir_all(&home);
    }

    fn write_config(home: &Path, content: &str) {
        let dir = home.join(".config/rustytime/config");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("config.toml"), content).unwrap();
    }

    fn default_home(home: &Path) -> String {
        home.join(".config/rustytime")
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn creates_default_config_when_missing() {
        with_home("fresh", |home| {
            let s = Settings::new(None).unwrap();
            assert_eq!(s.rustytime.home, default_home(home));
            assert!(home.join(".config/rustytime/config/config.toml").is_file());
        });
    }

    #[test]
    fn empty_config_falls_back_to_defaults() {
        with_home("empty", |home| {
            write_config(home, "");
            assert_eq!(
                Settings::new(None).unwrap().rustytime.home,
                default_home(home)
            );
        });
    }

    #[test]
    fn corrupt_config_is_an_error() {
        with_home("corrupt", |home| {
            write_config(home, "this is = = not toml");
            assert!(Settings::new(None).is_err());
        });
    }

    fn config_dir(home: &Path) -> std::path::PathBuf {
        home.join(".config/rustytime/config")
    }

    #[test]
    fn ignores_non_toml_files_next_to_config() {
        with_home("non-toml", |home| {
            write_config(home, "[rustytime]\nhome = \"/custom\"\n");
            fs::write(config_dir(home).join("config.toml~"), "garbage = = =").unwrap();
            fs::write(config_dir(home).join(".config.toml.swp"), "garbage = = =").unwrap();
            assert_eq!(Settings::new(None).unwrap().rustytime.home, "/custom");
        });
    }

    #[test]
    fn creates_config_when_only_non_toml_files_exist() {
        with_home("only-bak", |home| {
            fs::create_dir_all(config_dir(home)).unwrap();
            fs::write(config_dir(home).join("foo.bak"), "garbage = = =").unwrap();
            assert_eq!(
                Settings::new(None).unwrap().rustytime.home,
                default_home(home)
            );
            assert!(config_dir(home).join("config.toml").is_file());
        });
    }

    #[test]
    fn expands_tilde_and_env_vars_in_home() {
        with_home("expand", |home| {
            write_config(home, "[rustytime]\nhome = \"~/data\"\n");
            assert_eq!(
                Settings::new(None).unwrap().rustytime.home,
                home.join("data").to_string_lossy()
            );

            std::env::set_var("RUSTYTIME_TEST_DIR", "/from-env");
            write_config(home, "[rustytime]\nhome = \"$RUSTYTIME_TEST_DIR/x\"\n");
            let s = Settings::new(None);
            std::env::remove_var("RUSTYTIME_TEST_DIR");
            assert_eq!(s.unwrap().rustytime.home, "/from-env/x");
        });
    }

    #[test]
    fn undefined_env_var_in_home_is_an_error() {
        with_home("undefined-var", |home| {
            std::env::remove_var("RUSTYTIME_TEST_UNDEFINED");
            write_config(
                home,
                "[rustytime]\nhome = \"$RUSTYTIME_TEST_UNDEFINED/x\"\n",
            );
            assert!(Settings::new(None).is_err());
        });
    }

    #[test]
    fn only_config_toml_is_read() {
        with_home("single-file", |home| {
            write_config(home, "[rustytime]\nhome = \"/a\"\n");
            fs::write(
                config_dir(home).join("zz.toml"),
                "[rustytime]\nhome = \"/b\"\n",
            )
            .unwrap();
            assert_eq!(Settings::new(None).unwrap().rustytime.home, "/a");
        });
    }

    #[test]
    fn new_config_has_store_section_not_home() {
        with_home("new-store", |home| {
            Settings::new(None).unwrap();
            let c = fs::read_to_string(config_dir(home).join("config.toml")).unwrap();
            assert!(c.contains("[store]") && c.contains("kind = \"fs\""), "{c}");
            assert!(!c.contains("[rustytime]"), "{c}");
        });
    }

    #[test]
    fn expands_tilde_in_store_path() {
        with_home("store-tilde", |home| {
            write_config(home, "[store]\nkind = \"fs\"\npath = \"~/tt\"\n");
            let s = Settings::new(None).unwrap();
            assert_eq!(
                s.store,
                StoreConfig::Fs {
                    path: Some(home.join("tt").to_string_lossy().into_owned())
                }
            );
        });
    }

    #[test]
    fn expands_env_vars_in_tokens() {
        with_home("token-expand", |home| {
            std::env::set_var("RUSTYTIME_TEST_TOKEN", "t0k");
            write_config(
                home,
                "[server]\ntoken = \"$RUSTYTIME_TEST_TOKEN\"\n[store]\nkind = \"remote\"\nurl = \"http://h:1\"\ntoken = \"$RUSTYTIME_TEST_TOKEN\"\n",
            );
            let s = Settings::new(None);
            std::env::remove_var("RUSTYTIME_TEST_TOKEN");
            let s = s.unwrap();
            assert_eq!(
                s.store,
                StoreConfig::Remote {
                    url: "http://h:1".into(),
                    token: Some("t0k".into())
                }
            );
            assert_eq!(s.server.token.as_deref(), Some("t0k"));
        });
    }

    #[test]
    fn rt_config_selects_and_creates_config_file() {
        with_home("rt-config", |home| {
            let path = home.join("elsewhere/rt.toml");
            std::env::set_var("RT_CONFIG", &path);
            let created = Settings::new(None).map(|s| s.store);
            fs::write(&path, "[store]\nkind = \"remote\"\nurl = \"http://h:1\"\n").unwrap();
            let read = Settings::new(None).map(|s| s.store);
            std::env::remove_var("RT_CONFIG");
            assert_eq!(created.unwrap(), StoreConfig::Fs { path: None });
            assert!(path.is_file());
            assert!(!config_dir(home).join("config.toml").exists());
            assert_eq!(
                read.unwrap(),
                StoreConfig::Remote {
                    url: "http://h:1".into(),
                    token: None
                }
            );
        });
    }

    #[test]
    fn rt_data_forces_fs_store_at_expanded_path() {
        with_home("rt-data", |home| {
            write_config(home, "[store]\nkind = \"remote\"\nurl = \"http://h:1\"\n");
            std::env::set_var("RT_DATA", "~/srv");
            let s = Settings::new(None);
            std::env::set_var("RT_DATA", "");
            let empty = Settings::new(None);
            std::env::remove_var("RT_DATA");
            let want = StoreConfig::Fs {
                path: Some(home.join("srv").to_string_lossy().into_owned()),
            };
            assert_eq!(s.unwrap().store, want);
            assert!(
                matches!(empty.unwrap().store, StoreConfig::Remote { .. }),
                "empty RT_DATA is unset"
            );
        });
    }

    const PROFILES: &str = "# mine\n[store]\nkind = \"fs\"\npath = \"/d\"\n\n[profiles.side]\nkind = \"remote\"\nurl = \"http://h:1\"\n";

    #[test]
    fn profile_is_picked_by_argument_then_env_then_config() {
        with_home("profiles", |home| {
            let side = StoreConfig::Remote {
                url: "http://h:1".into(),
                token: None,
            };
            let main = StoreConfig::Fs {
                path: Some("/d".into()),
            };
            write_config(home, PROFILES);
            let s = Settings::new(None).unwrap();
            assert_eq!(s.store, main);
            assert_eq!(s.profile.as_deref(), Some("default"));
            assert_eq!(Settings::new(Some("Side")).unwrap().store, side);
            assert!(Settings::new(Some("nope")).is_err());

            write_config(home, &format!("profile = \"side\"\n{PROFILES}"));
            assert_eq!(Settings::new(None).unwrap().store, side);
            std::env::set_var("RT_PROFILE", "default");
            let by_env = Settings::new(None);
            let by_arg = Settings::new(Some("side"));
            std::env::remove_var("RT_PROFILE");
            assert_eq!(by_env.unwrap().store, main);
            assert_eq!(by_arg.unwrap().store, side);
        });
    }

    #[test]
    fn use_profile_rewrites_only_the_profile_line() {
        with_home("use-profile", |home| {
            write_config(home, PROFILES);
            let s = Settings::new(None).unwrap();
            assert!(s.use_profile("nope").is_err());
            s.use_profile("side").unwrap();
            assert_eq!(
                Settings::new(None).unwrap().profile.as_deref(),
                Some("side")
            );
            s.use_profile("default").unwrap();
            let c = fs::read_to_string(config_dir(home).join("config.toml")).unwrap();
            assert_eq!(c, format!("profile = \"default\"\n{PROFILES}"));
        });
    }

    #[test]
    fn unwritable_home_is_an_error_not_a_panic() {
        with_home("unwritable", |home| {
            // HOME is a regular file, so the config dir can't be created.
            let file = home.join("not-a-dir");
            fs::write(&file, "").unwrap();
            std::env::set_var("HOME", &file);
            assert!(Settings::new(None).is_err());
        });
    }

    const SECRET: &str = "s3cr3t-hunter2";

    /// The error of loading `config`, which must never quote [`SECRET`].
    fn load_error(home: &Path, config: &str) -> String {
        write_config(home, config);
        let e = Settings::new(None).expect_err(config).to_string();
        assert!(!e.contains(SECRET), "{config:?} leaks: {e}");
        e
    }

    /// [`load_error`] of a file that does not parse: starts with the file's path.
    fn parse_error(home: &Path, config: &str) -> String {
        let e = load_error(home, config);
        let path = config_dir(home).join("config.toml");
        assert!(e.starts_with(&*path.to_string_lossy()), "{config:?}: {e}");
        e
    }

    #[test]
    fn syntax_errors_give_the_position_but_do_not_quote_the_line() {
        with_home("syntax-leak", |home| {
            for (config, at) in [
                ("[server]\ntoken = \"s3cr3t-hunter2\n", "line 2, column 24"),
                ("[server]\ntoken = s3cr3t-hunter2\n", "line 2, column 9"),
                (
                    "[server]\ntoken = \"s3cr3t-hunter2\" bind = 1\n",
                    "line 2, column 26",
                ),
                (
                    "[server]\ntoken = \"s3cr3t-hunter2\\q\"\n",
                    "line 2, column 26",
                ),
                (
                    "[server]\ntoken = \"\"\"s3cr3t-hunter2\n",
                    "line 2, column 26",
                ),
                // A neighbouring line.
                (
                    "[server]\ntoken = \"s3cr3t-hunter2\"\nbind = = 1\n",
                    "line 3, column 8",
                ),
                (
                    "[server]\ntoken = \"s3cr3t-hunter2\"\ntoken = \"x\"\n",
                    "line 3, column 1",
                ),
            ] {
                let e = parse_error(home, config);
                assert!(e.contains(at), "{config:?}: {e}");
            }
            let e = parse_error(home, "[server]\ntoken = \"s3cr3t-hunter2\n");
            assert!(
                e.ends_with("line 2, column 24: invalid basic string"),
                "{e}"
            );
        });
    }

    #[test]
    fn type_errors_do_not_quote_the_value() {
        with_home("type-leak", |home| {
            for (config, why) in [
                (
                    "server = \"s3cr3t-hunter2\"\n",
                    "invalid type: string, expected struct ServerConfig",
                ),
                (
                    "profiles = \"s3cr3t-hunter2\"\n",
                    "invalid type: string, expected a map",
                ),
                (
                    "[profiles]\nx = \"s3cr3t-hunter2\"\n",
                    "invalid type: string, expected",
                ),
                (
                    "[store]\nkind = \"s3cr3t-hunter2\"\n",
                    "unknown variant, expected one of `fs`, `remote`, `postgres`",
                ),
                (
                    "[profiles.x]\nkind = \"nope\"\nurl = \"postgres://u:s3cr3t-hunter2@h/db\"\n",
                    "unknown variant, expected one of `fs`, `remote`, `postgres`",
                ),
                (
                    "[store]\nkind = \"remote\"\ntoken = \"s3cr3t-hunter2\"\n",
                    "missing field `url`",
                ),
                (
                    "[server]\nbind = [7]\ntoken = \"s3cr3t-hunter2\"\n",
                    "invalid type: sequence, expected a string for key `server.bind`",
                ),
            ] {
                let e = parse_error(home, config);
                assert!(e.contains(why), "{config:?}: {e}");
            }
        });
    }

    #[test]
    fn undefined_variable_and_unknown_profile_are_named_without_the_value() {
        with_home("named-leak", |home| {
            std::env::remove_var("RUSTYTIME_TEST_UNDEFINED");
            let e = load_error(
                home,
                "[server]\ntoken = \"s3cr3t-hunter2$RUSTYTIME_TEST_UNDEFINED\"\n",
            );
            assert!(e.contains("RUSTYTIME_TEST_UNDEFINED"), "{e}");
            let e = load_error(
                home,
                "profile = \"nope\"\n[server]\ntoken = \"s3cr3t-hunter2\"\n",
            );
            assert!(e.contains("unknown profile \"nope\""), "{e}");
        });
    }

    #[cfg(unix)]
    #[test]
    fn a_variable_that_is_not_unicode_is_named_without_its_value() {
        use std::os::unix::ffi::OsStrExt;
        with_home("not-unicode", |home| {
            let value = std::ffi::OsStr::from_bytes(b"s3cr3t-hunter2\xff");
            std::env::set_var("RUSTYTIME_TEST_BYTES", value);
            write_config(home, "[server]\ntoken = \"$RUSTYTIME_TEST_BYTES\"\n");
            let e = Settings::new(None).map(|_| ());
            std::env::remove_var("RUSTYTIME_TEST_BYTES");
            let e = e.unwrap_err().to_string();
            assert!(
                e.contains("RUSTYTIME_TEST_BYTES") && !e.contains(SECRET),
                "{e}"
            );
        });
    }
}
