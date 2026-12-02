use crate::{
    cli::{period, By, Commands, Format},
    settings::Settings,
};
use chrono::{Datelike, Duration, Local, NaiveDate, NaiveDateTime, NaiveTime};
use core::panic;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    cmp::Reverse,
    collections::BTreeMap,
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

    /// AND filter: frame has every tag in `tags`.
    fn has_tags(&self, tags: &[Tag]) -> bool {
        tags.iter().all(|t| self.tags.contains(t))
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

    pub fn log(&self, format: Format, tags: &[Tag], from: Option<NaiveDateTime>, to: Option<NaiveDateTime>) {
        let mut filtered_frames = self
            .frames
            .iter()
            .filter(|f| f.has_tags(tags))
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

    pub fn report(
        &self,
        format: Format,
        tags: &[Tag],
        by: Option<By>,
        from: Option<NaiveDateTime>,
        to: Option<NaiveDateTime>,
    ) {
        let rows = aggregate(&self.frames, tags, by, from, to);
        match format {
            Format::Pretty => report_pretty(&rows, by),
            Format::Json => println!("{}", serde_json::to_string(&rows).unwrap()),
            Format::Yaml => print!("{}", serde_yaml::to_string(&rows).unwrap()),
            Format::Csv => report_csv(&rows),
        }
    }
}

#[derive(Debug, Serialize)]
struct Row {
    period: String,
    period_start: NaiveDate,
    period_end: NaiveDate,
    kind: &'static str,
    tags: String,
    minutes: i64,
    hours: f64,
}

fn row(period: &str, start: NaiveDate, end: NaiveDate, kind: &'static str, tags: String, secs: i64) -> Row {
    Row {
        period: period.to_string(),
        period_start: start,
        period_end: end,
        kind,
        tags,
        minutes: secs / 60,
        hours: (secs as f64 / 36.0).round() / 100.0,
    }
}

fn tag_key(tags: &[Tag]) -> String {
    let mut t = tags.to_vec();
    t.sort();
    t.dedup();
    t.join(" ")
}

/// Durations clipped to `[from, to)` and split at period boundaries, summed per
/// period and exact tag set. Each period ends with a total row; with `by` a
/// grand total follows.
fn aggregate(
    frames: &[Frame],
    filter: &[Tag],
    by: Option<By>,
    from: Option<NaiveDateTime>,
    to: Option<NaiveDateTime>,
) -> Vec<Row> {
    // first day of period -> (key, last day, tag set -> seconds)
    let mut periods: BTreeMap<NaiveDate, (String, NaiveDate, BTreeMap<String, i64>)> = BTreeMap::new();
    let mut extent: Option<(NaiveDateTime, NaiveDateTime)> = None;
    for f in frames.iter().filter(|f| f.has_tags(filter)) {
        let mut s = from.map_or(f.start, |t| t.max(f.start));
        let e = to.map_or(f.end, |t| t.min(f.end));
        if s >= e {
            continue;
        }
        extent = Some(extent.map_or((s, e), |(a, b)| (a.min(s), b.max(e))));
        let tags = tag_key(&f.tags);
        while s < e {
            let (key, first, next) = match by {
                Some(by) => period(s.date(), by),
                None => ("total".to_string(), NaiveDate::MIN, NaiveDate::MAX),
            };
            let end = e.min(next.and_time(NaiveTime::MIN));
            let p = periods
                .entry(first)
                .or_insert_with(|| (key, next.pred_opt().unwrap(), BTreeMap::new()));
            *p.2.entry(tags.clone()).or_default() += (end - s).num_seconds();
            s = end;
        }
    }
    let Some((min, max)) = extent else { return vec![] };
    let last_day = |t: NaiveDateTime| (t - Duration::seconds(1)).date();
    let total_start = from.unwrap_or(min).date();
    let total_end = last_day(to.unwrap_or(max));
    let filter_key = tag_key(filter);

    let mut rows = vec![];
    let mut grand = 0;
    for (first, (key, last, combos)) in periods {
        let (ps, pe) = match by {
            Some(_) => (
                from.map_or(first, |t| first.max(t.date())),
                to.map_or(last, |t| last.min(last_day(t))),
            ),
            None => (total_start, total_end),
        };
        let mut combos: Vec<_> = combos.into_iter().collect();
        combos.sort_by_key(|c| Reverse(c.1)); // stable: ties stay sorted by tags
        let total: i64 = combos.iter().map(|c| c.1).sum();
        grand += total;
        for (tags, secs) in combos {
            rows.push(row(&key, ps, pe, "combo", tags, secs));
        }
        rows.push(row(&key, ps, pe, "total", filter_key.clone(), total));
    }
    if by.is_some() {
        rows.push(row("total", total_start, total_end, "total", filter_key, grand));
    }
    rows
}

const WEEKDAYS: [&str; 7] = ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"];
const MONTHS: [&str; 12] = [
    "Januar", "Februar", "März", "April", "Mai", "Juni",
    "Juli", "August", "September", "Oktober", "November", "Dezember",
];

fn label(r: &Row, by: Option<By>) -> String {
    let (s, e) = (r.period_start, r.period_end);
    let wd = |d: NaiveDate| WEEKDAYS[d.weekday().num_days_from_monday() as usize];
    match (by, r.period.as_str()) {
        (None, _) | (_, "total") => format!("Total ({} – {})", s, e),
        (Some(By::Day), p) => format!("{} ({})", p, wd(s)),
        (Some(By::Week), p) => format!(
            "{} ({} {} – {} {})",
            p,
            wd(s),
            s.format("%d.%m."),
            wd(e),
            e.format("%d.%m.")
        ),
        (Some(By::Month), p) => format!("{} ({})", p, MONTHS[s.month0() as usize]),
    }
}

fn report_pretty(rows: &[Row], by: Option<By>) {
    if rows.is_empty() {
        println!("No frames tracked.");
        return;
    }
    let mut period = "";
    for r in rows {
        if r.period != period {
            if !period.is_empty() {
                println!();
            }
            println!("{}", label(r, by));
            period = &r.period;
        }
        let text = match (r.kind, r.tags.as_str()) {
            ("total", "") => "total".to_string(),
            ("total", t) => format!("total [{}]", t),
            (_, t) => t.to_string(),
        };
        println!("  {:>3}h {:02}m  {}", r.minutes / 60, r.minutes % 60, text);
    }
}

fn report_csv(rows: &[Row]) {
    let mut wtr = csv::Writer::from_writer(io::stdout());
    wtr.write_record(["period", "period_start", "period_end", "kind", "tags", "minutes", "hours"])
        .unwrap();
    for r in rows {
        wtr.write_record([
            r.period.clone(),
            r.period_start.to_string(),
            r.period_end.to_string(),
            r.kind.to_string(),
            r.tags.clone(),
            r.minutes.to_string(),
            format!("{:.2}", r.hours),
        ])
        .unwrap();
    }
    let _ = wtr.flush();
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
