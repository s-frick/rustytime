//! The commands: thin functions over a Store. Only main decides exit codes.

use crate::{
    cli::Format,
    frame::{Frame, Tag},
    report::{aggregate, By, Row},
    store::{Query, Store, StoreError},
};
use chrono::{Datelike, Local, NaiveDate, NaiveDateTime};
use std::io;

fn now() -> NaiveDateTime {
    Local::now().naive_local()
}

fn print_stopped(f: &Frame) {
    println!("Stopping frame [{}] at {}.", f.tags.join(" "), f.end);
}

pub fn start(
    store: &dyn Store,
    tags: Vec<Tag>,
    at: Option<NaiveDateTime>,
) -> Result<(), StoreError> {
    let at = at.unwrap_or_else(now);
    let label = tags.join(" ");
    if let Some(f) = store.start(tags, at)? {
        print_stopped(&f);
    }
    println!("Starting frame [{}] at {}\n", label, at);
    Ok(())
}

pub fn stop(store: &dyn Store, at: Option<NaiveDateTime>) -> Result<(), StoreError> {
    print_stopped(&store.stop(at.unwrap_or_else(now))?);
    Ok(())
}

pub fn status(store: &dyn Store) -> Result<(), StoreError> {
    match store.running()? {
        Some(r) => println!("Started frame [{}] at {}\n", r.tags.join(" "), r.start),
        None => println!("No frame started."),
    }
    Ok(())
}

/// The stored frame whose id starts with `prefix`. Several matches are ambiguous
/// unless they are identical frames (same id).
// ponytail: loads all frames to resolve the prefix; add an id lookup to the Store if that gets slow.
fn find(store: &dyn Store, prefix: &str) -> Result<Frame, StoreError> {
    let mut xs = store.frames(&Query::default())?;
    xs.retain(|f| f.id.starts_with(prefix));
    match xs.as_slice() {
        [] => Err(StoreError::NotFound),
        [f, rest @ ..] if rest.iter().all(|g| g.id == f.id) => Ok(f.clone()),
        _ => Err(StoreError::Backend(format!(
            "Frame id {prefix} is ambiguous ({} frames).",
            xs.len()
        ))),
    }
}

fn describe(f: &Frame) -> String {
    format!("[{}] {} - {}", f.tags.join(" "), f.start, f.end)
}

/// `rt edit`: `None` / no tags keep the stored value.
pub fn edit(
    store: &dyn Store,
    id: &str,
    start: Option<NaiveDateTime>,
    end: Option<NaiveDateTime>,
    tags: Vec<Tag>,
) -> Result<(), StoreError> {
    let old = find(store, id)?;
    let tags = if tags.is_empty() { old.tags } else { tags };
    let new = store.update(
        &old.id,
        start.unwrap_or(old.start),
        end.unwrap_or(old.end),
        tags,
    )?;
    println!("Updated frame {}.", describe(&new));
    Ok(())
}

pub fn delete(store: &dyn Store, id: &str) -> Result<(), StoreError> {
    let old = find(store, id)?;
    println!("Deleted frame {}.", describe(&store.delete(&old.id)?));
    Ok(())
}

pub fn log(
    store: &dyn Store,
    format: Format,
    tags: &[Tag],
    from: Option<NaiveDateTime>,
    to: Option<NaiveDateTime>,
) -> Result<(), StoreError> {
    let xs = store.frames(&Query {
        from,
        to,
        tags: tags.to_vec(),
    })?;
    if xs.is_empty() {
        println!("No frames tracked.");
        return Ok(());
    }
    match format {
        Format::Pretty => log_pretty(&xs),
        Format::Json => println!("{}", serde_json::to_string(&xs).unwrap()),
        Format::Yaml => println!("{}", serde_yaml::to_string(&xs).unwrap()),
        Format::Csv => log_csv(&xs),
    }
    Ok(())
}

fn log_pretty(xs: &[Frame]) {
    for f in xs {
        let mins = (f.end - f.start).num_minutes();
        println!(
            "{}  {} - {}  {:>3}h {:02}m  [{}]",
            &f.id[..f.id.len().min(8)],
            f.start.format("%Y-%m-%d %H:%M"),
            f.end.format("%Y-%m-%d %H:%M"),
            mins / 60,
            mins % 60,
            f.tags.join(" ")
        );
    }
}

fn log_csv(xs: &[Frame]) {
    let mut wtr = csv::Writer::from_writer(io::stdout());
    wtr.write_record(["id", "start", "end", "tags"]).unwrap();
    xs.iter().for_each(|f| {
        wtr.write_record(&[
            f.id.clone(),
            f.start.to_string(),
            f.end.to_string(),
            f.tags.join(" "),
        ])
        .unwrap();
    });
    let _ = wtr.flush();
}

pub fn report(
    store: &dyn Store,
    format: Format,
    tags: &[Tag],
    by: Option<By>,
    from: Option<NaiveDateTime>,
    to: Option<NaiveDateTime>,
) -> Result<(), StoreError> {
    let frames = store.frames(&Query {
        from,
        to,
        tags: tags.to_vec(),
    })?;
    let rows = aggregate(&frames, tags, by, from, to);
    match format {
        Format::Pretty => report_pretty(&rows, by),
        Format::Json => println!("{}", serde_json::to_string(&rows).unwrap()),
        Format::Yaml => print!("{}", serde_yaml::to_string(&rows).unwrap()),
        Format::Csv => report_csv(&rows),
    }
    Ok(())
}

const WEEKDAYS: [&str; 7] = ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"];
const MONTHS: [&str; 12] = [
    "Januar",
    "Februar",
    "März",
    "April",
    "Mai",
    "Juni",
    "Juli",
    "August",
    "September",
    "Oktober",
    "November",
    "Dezember",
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
    wtr.write_record([
        "period",
        "period_start",
        "period_end",
        "kind",
        "tags",
        "minutes",
        "hours",
    ])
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
