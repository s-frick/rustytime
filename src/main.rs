mod cli;
mod frame;
mod rtime;
mod server;
mod settings;
mod store;

use clap::Parser;

use crate::cli::{Cli, Commands};
use settings::Settings;
use store::StoreError;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() {
    let cmd = Cli::parse().cmd;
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
    let settings = Settings::new().unwrap_or_else(|e| {
        eprintln!("ERRO: Failed loading config: {}", e);
        std::process::exit(1);
    });
    if let Commands::Server { bind } = cmd {
        serve(&settings, bind.as_deref().unwrap_or(&settings.server.bind));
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
        Commands::Server { .. } | Commands::Version => unreachable!(),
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

/// `rt server`: serves the configured (non-remote) store until killed.
fn serve(settings: &Settings, bind: &str) -> ! {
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
