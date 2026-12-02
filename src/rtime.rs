use crate::{
    cli::{Commands, Format},
    settings::Settings,
};
use chrono::{Local, NaiveDateTime};
use core::panic;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, Write},
};
extern crate sha2; // 0.9.1
use sha2::{Digest, Sha256}; // 0.9.1

const FRAMES_PATH: &str = "/data/frames";
const STATE_PATH: &str = "/data/state";
const TAGS_PATH: &str = "/data/tags";

#[derive(Debug, Serialize, Deserialize)]
struct ID(String);
impl ToString for ID {
    fn to_string(&self) -> String {
        String::from(self.0.as_str())
    }
}

type Tag = String;

#[derive(Debug, Serialize, Deserialize)]
pub struct Frame {
    id: ID,
    start: NaiveDateTime,
    end: NaiveDateTime,
    tags: Vec<Tag>,
}

impl Frame {
    pub fn new(start: NaiveDateTime, end: NaiveDateTime, tags: Vec<Tag>) -> Frame {
        let hash = Sha256::new()
            .chain(start.to_string())
            .chain(end.to_string())
            .chain(tags.join(","))
            .finalize();
        Frame {
            id: ID(format!("{:x}", hash)),
            start,
            end,
            tags,
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct State {
    tags: Vec<Tag>,
    start: NaiveDateTime,
}

#[derive(Debug, Default)]
pub struct RTime {
    tags: Vec<Tag>,
    state: Option<State>,
    frames: Vec<Frame>,
    settings: Settings,
}

impl RTime {
    pub fn new(settings: Settings) -> Self {
        let state = read_state(&settings);
        let tags = read_tags(&settings);
        let frames = read_frames(&settings);
        Self {
            tags,
            state,
            frames,
            settings,
        }
    }
    pub fn start(&self, cmd: Commands) {
        if let Commands::Start { at, tags } = cmd {
            let home = self.settings.rustytime.home.clone();
            self.stop(at);

            let start_1 = at.unwrap_or_else(|| Local::now().naive_local());
            let new_state = State {
                start: start_1,
                tags,
            };

            let new_state_str = serde_json::to_string(&new_state);
            match new_state_str {
                Err(serde_json::Error { .. }) => {
                    eprintln!("ERRO: Failed serializing state");
                    std::process::exit(1);
                }

                Ok(state_str) => {
                    let path = format!("{}{}", home, STATE_PATH);
                    let prefix = match std::path::Path::new(path.as_str()).parent() {
                        Some(prefix) => prefix,
                        None => panic!("ERRO: Failed getting parent path for: {}", path),
                    };
                    if let Err(e) = std::fs::create_dir_all(prefix) {
                        panic!("ERRO: Failed creating parent path: {}", e);
                    };

                    let _ = match fs::OpenOptions::new()
                        .create_new(true)
                        .write(true)
                        .open(format!("{}{}", home, STATE_PATH))
                        .map(|mut file| file.write_all(state_str.as_bytes()))
                    {
                        Ok(f) => f,
                        Err(e) => {
                            panic!("ERRO: Failed opening state file: {}", e);
                        }
                    };

                    println!(
                        "Starting frame [{}] at {}\n",
                        new_state.tags.join(" "),
                        new_state.start
                    );
                }
            }
        }
    }

    /// Returns false if no frame was running.
    pub fn stop(&self, at: Option<NaiveDateTime>) -> bool {
        let home = self.settings.rustytime.home.clone();
        if let Some(state) = &self.state {
            let stop = at.unwrap_or_else(|| Local::now().naive_local());
            if stop < state.start {
                eprintln!(
                    "ERRO: Stop time {} is before start time {}.",
                    stop, state.start
                );
                std::process::exit(1);
            }
            // Save the frame first: state is only removed once the frame is safely on disk.
            if let Err(e) = create_frame(state, stop, &self.settings) {
                eprintln!("ERRO: Failed writing frames: {}", e);
                std::process::exit(1);
            }
            fs::remove_file(format!("{}{}", home, STATE_PATH))
                .expect("ERRO: Failed removing state_file");

            println!("Stopping frame [{}] at {}.", state.tags.join(" "), stop);
        }
        self.state.is_some()
    }

    pub fn status(&self) {
        match &self.state {
            Some(state) => println!(
                "Started frame [{}] at {}\n",
                state.tags.join(" "),
                state.start
            ),
            None => println!("No frame started."),
        }
    }

    pub fn log(&self, format: Format, from: Option<NaiveDateTime>, to: Option<NaiveDateTime>) {
        let mut filtered_frames = self
            .frames
            .iter()
            // Overlap: frames partially inside [from, to) are included.
            .filter(|f| from.map_or(true, |t| f.end > t) && to.map_or(true, |t| f.start < t))
            .collect::<Vec<_>>();

        filtered_frames.sort_by(|a, b| a.start.cmp(&b.start));
        match filtered_frames.as_slice() {
            [] => println!("No frames tracked."),
            xs @ [..] => match format {
                Format::Pretty => self.log_pretty(xs),
                Format::Json => self.log_json(xs),
                Format::Yaml => self.log_yaml(xs),
                Format::Csv => self.log_csv(xs),
            },
        }
    }

    fn log_pretty(&self, xs: &[&Frame]) {
        for f in xs {
            let mins = (f.end - f.start).num_minutes();
            println!(
                "{} - {}  {:>3}h {:02}m  [{}]",
                f.start.format("%Y-%m-%d %H:%M"),
                f.end.format("%Y-%m-%d %H:%M"),
                mins / 60,
                mins % 60,
                f.tags.join(" ")
            );
        }
    }

    fn log_json(&self, xs: &[&Frame]) {
        let str = serde_json::to_string(&xs).unwrap();
        println!("{}", str)
    }

    fn log_yaml(&self, xs: &[&Frame]) {
        let str = serde_yaml::to_string(&xs).unwrap();
        println!("{}", str)
    }

    fn log_csv(&self, xs: &[&Frame]) {
        let mut wtr = csv::Writer::from_writer(io::stdout());
        wtr.write_record(["id", "start", "end", "tags"]).unwrap();
        xs.iter().for_each(|f| {
            wtr.write_record(&[
                f.id.to_string(),
                f.start.to_string(),
                f.end.to_string(),
                f.tags.join(" "),
            ])
            .unwrap();
        });
        let _ = wtr.flush();
    }
}

/// Writes to a temp file and renames it over the old one, so the frames file
/// is never left empty or truncated if writing fails or the process dies.
fn write_all_frames(xs: Vec<Frame>, settings: &Settings) -> io::Result<()> {
    let path = format!("{}{}", settings.rustytime.home, FRAMES_PATH);
    let tmp = format!("{}.tmp", path);
    let mut file = File::create(&tmp)?;
    file.write_all(&serde_json::to_vec(&xs)?)?;
    file.sync_all()?;
    fs::rename(&tmp, &path)
}

fn write_frame(x: Frame, settings: &Settings) -> io::Result<()> {
    let mut frames = read_frames(settings);
    frames.push(x);
    write_all_frames(frames, settings)
}

fn create_frame(state: &State, at: NaiveDateTime, settings: &Settings) -> io::Result<()> {
    let frame = Frame::new(state.start, at, state.tags.clone());
    write_frame(frame, settings)
}
/// Missing file → None. Unreadable or corrupt file → error with path, exit 1.
/// (Treating an unreadable frames file as empty would let the next write wipe it.)
fn read_json<T: DeserializeOwned>(settings: &Settings, rel: &str) -> Option<T> {
    let path = format!("{}{}", settings.rustytime.home, rel);
    let contents = match fs::read_to_string(&path) {
        Ok(c) => c,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(e) => {
            eprintln!("ERRO: Failed reading {}: {}", path, e);
            std::process::exit(1);
        }
    };
    match serde_json::from_str(&contents) {
        Ok(v) => Some(v),
        Err(e) => {
            eprintln!("ERRO: Failed parsing {}: {}", path, e);
            std::process::exit(1);
        }
    }
}

fn read_state(settings: &Settings) -> Option<State> {
    read_json(settings, STATE_PATH)
}

fn read_tags(settings: &Settings) -> Vec<Tag> {
    read_json(settings, TAGS_PATH).unwrap_or_default()
}

fn read_frames(settings: &Settings) -> Vec<Frame> {
    read_json(settings, FRAMES_PATH).unwrap_or_default()
}
