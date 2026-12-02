mod cli;
mod rtime;
mod settings;

use clap::Parser;

use crate::cli::Cli;
use settings::Settings;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() {
    let cmd = Cli::parse().cmd;
    if let cli::Commands::Log { range, .. } | cli::Commands::Report { range, .. } = &cmd {
        if let (Some(from), Some(to)) = range.bounds() {
            if from > to {
                eprintln!("--from must not be after --to.");
                std::process::exit(1);
            }
        }
    }
    if let cli::Commands::Version = cmd {
        println!("RustyTime v{}", VERSION);
        return;
    }
    let settings = Settings::new().unwrap_or_else(|e| {
        eprintln!("ERRO: Failed loading config: {}", e);
        std::process::exit(1);
    });
    let rtime = rtime::RTime::new(settings);

    match cmd {
        // TODO: make commands separate structs
        cli::Commands::Start { at, tags } => rtime.start(cli::Commands::Start { at, tags }),
        cli::Commands::Stop { at } => {
            if !rtime.stop(at) {
                eprintln!("No frame started.");
                std::process::exit(1);
            }
        }
        cli::Commands::Status => rtime.status(),
        cli::Commands::Log { format, tags, range } => {
            let (from, to) = range.bounds();
            rtime.log(format, &tags, from, to)
        }
        cli::Commands::Report { format, tags, by, range } => {
            let (from, to) = range.bounds();
            rtime.report(format, &tags, by, from, to)
        }
        cli::Commands::Version => unreachable!(),
    }
}
