use std::{fs, io, path::Path};

use config::{Config, ConfigError, File};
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
    /// Never written to new configs; still read from old ones.
    #[serde(skip_serializing)]
    pub rustytime: Rustytime,
    pub store: StoreConfig,
    pub server: ServerConfig,
}

impl Settings {
    /// Reads `$RT_CONFIG` (default `~/.config/rustytime/config/config.toml`), creating it if missing.
    /// `$RT_DATA` forces an `fs` store at that path.
    pub fn new() -> Result<Self, ConfigError> {
        let path =
            expand(&env("RT_CONFIG").unwrap_or("~/.config/rustytime/config/config.toml".into()))?;
        if !Path::new(&path).exists() {
            create_config(&path)
                .map_err(|e| ConfigError::Message(format!("creating {path}: {e}")))?;
        }

        let mut s: Self = Config::builder()
            .add_source(File::from(Path::new(&path)))
            .build()?
            .try_deserialize()?;
        s.rustytime.home = expand(&s.rustytime.home)?;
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
}

/// Expands `~` and env vars.
fn expand(s: &str) -> Result<String, ConfigError> {
    shellexpand::full(s)
        .map(|x| x.to_string())
        .map_err(|e| ConfigError::Message(e.to_string()))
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
            let s = Settings::new().unwrap();
            assert_eq!(s.rustytime.home, default_home(home));
            assert!(home.join(".config/rustytime/config/config.toml").is_file());
        });
    }

    #[test]
    fn empty_config_falls_back_to_defaults() {
        with_home("empty", |home| {
            write_config(home, "");
            assert_eq!(Settings::new().unwrap().rustytime.home, default_home(home));
        });
    }

    #[test]
    fn corrupt_config_is_an_error() {
        with_home("corrupt", |home| {
            write_config(home, "this is = = not toml");
            assert!(Settings::new().is_err());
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
            assert_eq!(Settings::new().unwrap().rustytime.home, "/custom");
        });
    }

    #[test]
    fn creates_config_when_only_non_toml_files_exist() {
        with_home("only-bak", |home| {
            fs::create_dir_all(config_dir(home)).unwrap();
            fs::write(config_dir(home).join("foo.bak"), "garbage = = =").unwrap();
            assert_eq!(Settings::new().unwrap().rustytime.home, default_home(home));
            assert!(config_dir(home).join("config.toml").is_file());
        });
    }

    #[test]
    fn expands_tilde_and_env_vars_in_home() {
        with_home("expand", |home| {
            write_config(home, "[rustytime]\nhome = \"~/data\"\n");
            assert_eq!(
                Settings::new().unwrap().rustytime.home,
                home.join("data").to_string_lossy()
            );

            std::env::set_var("RUSTYTIME_TEST_DIR", "/from-env");
            write_config(home, "[rustytime]\nhome = \"$RUSTYTIME_TEST_DIR/x\"\n");
            let s = Settings::new();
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
            assert!(Settings::new().is_err());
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
            assert_eq!(Settings::new().unwrap().rustytime.home, "/a");
        });
    }

    #[test]
    fn new_config_has_store_section_not_home() {
        with_home("new-store", |home| {
            Settings::new().unwrap();
            let c = fs::read_to_string(config_dir(home).join("config.toml")).unwrap();
            assert!(c.contains("[store]") && c.contains("kind = \"fs\""), "{c}");
            assert!(!c.contains("[rustytime]"), "{c}");
        });
    }

    #[test]
    fn expands_tilde_in_store_path() {
        with_home("store-tilde", |home| {
            write_config(home, "[store]\nkind = \"fs\"\npath = \"~/tt\"\n");
            let s = Settings::new().unwrap();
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
            let s = Settings::new();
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
            let created = Settings::new().map(|s| s.store);
            fs::write(&path, "[store]\nkind = \"remote\"\nurl = \"http://h:1\"\n").unwrap();
            let read = Settings::new().map(|s| s.store);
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
            let s = Settings::new();
            std::env::set_var("RT_DATA", "");
            let empty = Settings::new();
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

    #[test]
    fn unwritable_home_is_an_error_not_a_panic() {
        with_home("unwritable", |home| {
            // HOME is a regular file, so the config dir can't be created.
            let file = home.join("not-a-dir");
            fs::write(&file, "").unwrap();
            std::env::set_var("HOME", &file);
            assert!(Settings::new().is_err());
        });
    }
}
