//! Rusty Time as a library, so that another binary can embed `rt` with its own `rt server`.
//! The API is not stable yet.

pub mod cli;
pub mod frame;
pub mod report;
pub mod rtime;
pub mod server;
pub mod settings;
pub mod store;

use clap::Parser;

use crate::cli::{Cli, Commands, ProfileCmd};
use settings::Settings;
use store::StoreError;

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The `rt` binary: runs this process's command line; `rt server` calls `serve` with the
/// settings and the bind address.
pub fn run(serve: fn(&Settings, &str) -> !) -> ! {
    run_from(std::env::args_os(), |settings, bind| serve(settings, bind));
    std::process::exit(0)
}

/// [`run`] for the given command line (program name first). Exits the process on errors, as
/// `rt` does; returns when the command, or `serve`, is done.
pub fn run_from<I, T>(args: I, serve: impl FnOnce(&Settings, &str))
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    let Cli { cmd, profile } = Cli::parse_from(args);
    if let Commands::Log { range, .. } | Commands::Report { range, .. } = &cmd {
        if let (Some(from), Some(to)) = range.bounds() {
            if from > to {
                eprintln!("--from must not be after --to.");
                std::process::exit(1);
            }
        }
    }
    if let Commands::Version = cmd {
        println!("RustyTime v{}", VERSION);
        return;
    }
    let settings = Settings::new(profile.as_deref()).unwrap_or_else(|e| {
        eprintln!("ERRO: Failed loading config: {}", e);
        std::process::exit(1);
    });
    if let Commands::Server { bind } = cmd {
        return serve(&settings, bind.as_deref().unwrap_or(&settings.server.bind));
    }
    if let Commands::Profile { cmd } = cmd {
        return profiles(&settings, cmd);
    }
    let store = store::open(&settings).unwrap_or_else(|e| {
        eprintln!("ERRO: {}", e);
        std::process::exit(1);
    });
    let store = store.as_ref();

    let res = match cmd {
        Commands::Start { at, tags } => rtime::start(store, tags, at),
        Commands::Stop { at } => rtime::stop(store, at),
        Commands::Status => rtime::status(store),
        Commands::Log {
            format,
            tags,
            range,
        } => {
            let (from, to) = range.bounds();
            rtime::log(store, format, &tags, from, to)
        }
        Commands::Report {
            format,
            tags,
            by,
            range,
        } => {
            let (from, to) = range.bounds();
            rtime::report(store, format, &tags, by, from, to)
        }
        Commands::Edit {
            id,
            start,
            end,
            tags,
        } => rtime::edit(store, &id, start, end, tags),
        Commands::Delete { id } => rtime::delete(store, &id),
        Commands::Server { .. } | Commands::Profile { .. } | Commands::Version => unreachable!(),
    };
    match res {
        Ok(()) => {}
        Err(e @ StoreError::NotRunning) => {
            eprintln!("{}", e);
            std::process::exit(1);
        }
        Err(e) => {
            eprintln!("ERRO: {}", e);
            std::process::exit(1);
        }
    }
}

/// `rt profile`: lists the profiles (`*` = active), or switches the active one.
fn profiles(settings: &Settings, cmd: Option<ProfileCmd>) {
    let Some(ProfileCmd::Use { name }) = cmd else {
        for (name, store) in &settings.profiles {
            let mark = if settings.profile.as_ref() == Some(name) {
                '*'
            } else {
                ' '
            };
            let what = match store {
                settings::StoreConfig::Fs { path } => {
                    format!("fs {}", path.as_deref().unwrap_or_default())
                }
                settings::StoreConfig::Remote { url, .. } => {
                    format!("remote {}", settings::sans_credentials(url))
                }
                settings::StoreConfig::Postgres { .. } => "postgres".into(),
            };
            println!("{mark} {name}\t{}", what.trim());
        }
        return;
    };
    if let Err(e) = settings.use_profile(&name) {
        eprintln!("ERRO: {}", e);
        std::process::exit(1);
    }
}

/// `rt server`: serves the configured (non-remote) store until killed.
pub fn serve(settings: &Settings, bind: &str) -> ! {
    let fail = |msg: String| -> ! {
        eprintln!("ERRO: {}", msg);
        std::process::exit(1);
    };
    if let settings::StoreConfig::Remote { .. } = settings.store {
        fail("rt server can't serve a remote store; configure [store] kind = \"fs\".".into());
    }
    let store = store::open(settings).unwrap_or_else(|e| fail(e.to_string()));
    let token = settings.server.token.clone();
    let addr = server::spawn(store, bind, token).unwrap_or_else(|e| fail(e));
    eprintln!("listening on {}", addr);
    loop {
        std::thread::park();
    }
}
