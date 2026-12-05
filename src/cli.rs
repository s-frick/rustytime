use core::fmt;
use std::error::Error;

use chrono::{Datelike, Days, Local, Months, NaiveDate, NaiveDateTime, NaiveTime, ParseError};
use clap::{Args, Parser, Subcommand, ValueEnum};

#[derive(Debug, Parser)]
#[command(name = "rt")] //  rr - rusty times
#[command(bin_name = "rt")]
pub struct Cli {
    /// Use this profile instead of the active one (also: `$RT_PROFILE`).
    #[arg(long, global = true)]
    pub profile: Option<String>,
    #[command(subcommand)]
    pub cmd: Commands,
}

#[derive(Debug, Subcommand, Clone)]
pub enum Commands {
    Start {
        #[arg(value_parser = parse_date, short, long)]
        at: Option<NaiveDateTime>,
        #[arg(value_parser = parse_tags, required = true)]
        tags: Vec<String>,
    },
    Stop {
        #[arg(value_parser = parse_date, short, long)]
        at: Option<NaiveDateTime>,
    },
    Status,
    Log {
        #[arg(long, num_args = 0..=1, value_name="FORMAT", default_value_t = Format::Json, default_missing_value = "json", value_enum)]
        format: Format,
        /// Only frames containing all of these tags.
        #[arg(value_parser = parse_tags)]
        tags: Vec<String>,
        #[command(flatten)]
        range: Range,
    },
    /// Sum up tracked time per tag combination.
    Report {
        #[arg(long, num_args = 0..=1, value_name="FORMAT", default_value_t = Format::Pretty, default_missing_value = "pretty", value_enum)]
        format: Format,
        /// Only frames containing all of these tags.
        #[arg(value_parser = parse_tags)]
        tags: Vec<String>,
        /// Group by period.
        #[arg(long, value_enum)]
        by: Option<By>,
        #[command(flatten)]
        range: Range,
    },
    /// Correct a stored frame; what is not given stays as it is.
    Edit {
        /// Frame id from `rt log`, or a unique prefix of it.
        id: String,
        #[arg(value_parser = parse_date, short, long)]
        start: Option<NaiveDateTime>,
        #[arg(value_parser = parse_date, short, long)]
        end: Option<NaiveDateTime>,
        /// Replace the frame's tags by these.
        #[arg(value_parser = parse_tags)]
        tags: Vec<String>,
    },
    /// Remove a stored frame.
    Delete {
        /// Frame id from `rt log`, or a unique prefix of it.
        id: String,
    },
    /// Serve the configured store over HTTP (foreground).
    Server {
        /// Address to listen on (default: `[server] bind`, 127.0.0.1:7878).
        #[arg(long)]
        bind: Option<String>,
    },
    /// List the configured profiles, or switch the active one.
    Profile {
        #[command(subcommand)]
        cmd: Option<ProfileCmd>,
    },
    Version,
}

#[derive(Debug, Subcommand, Clone)]
pub enum ProfileCmd {
    /// Make this profile the active one.
    Use { name: String },
}

/// Time range: `--from`/`--to` or exactly one shortcut.
#[derive(Debug, Args, Clone)]
pub struct Range {
    #[arg(value_parser = parse_date, short, long, conflicts_with = "shortcut")]
    pub from: Option<NaiveDateTime>,
    #[arg(value_parser = parse_date_end, short, long, conflicts_with = "shortcut")]
    pub to: Option<NaiveDateTime>,
    #[arg(long, group = "shortcut")]
    pub today: bool,
    #[arg(long, group = "shortcut")]
    pub yesterday: bool,
    /// Current ISO week (Mon–Sun).
    #[arg(long, group = "shortcut")]
    pub week: bool,
    #[arg(long, group = "shortcut")]
    pub last_week: bool,
    /// Current calendar month.
    #[arg(long, group = "shortcut")]
    pub month: bool,
    #[arg(long, group = "shortcut")]
    pub last_month: bool,
}

impl Range {
    /// Resolves shortcuts to `[from, to)`.
    pub fn bounds(&self) -> (Option<NaiveDateTime>, Option<NaiveDateTime>) {
        let today = Local::now().date_naive();
        let first = today.with_day(1).unwrap();
        let shortcuts = [
            (self.today, today, By::Day),
            (self.yesterday, today - Days::new(1), By::Day),
            (self.week, today, By::Week),
            (self.last_week, today - Days::new(7), By::Week),
            (self.month, today, By::Month),
            (self.last_month, first - Days::new(1), By::Month),
        ];
        match shortcuts.iter().find(|s| s.0) {
            Some(&(_, d, by)) => {
                let (_, start, next) = period(d, by);
                (
                    Some(start.and_time(NaiveTime::MIN)),
                    Some(next.and_time(NaiveTime::MIN)),
                )
            }
            None => (self.from, self.to),
        }
    }
}

#[derive(ValueEnum, Debug, Copy, Clone, PartialEq, Eq)]
pub enum By {
    Day,
    Week,
    Month,
}

/// Period containing `d`: (key, first day, first day of the next period).
pub fn period(d: NaiveDate, by: By) -> (String, NaiveDate, NaiveDate) {
    match by {
        By::Day => (d.to_string(), d, d + Days::new(1)),
        By::Week => {
            let w = d.iso_week();
            let mon = d - Days::new(d.weekday().num_days_from_monday() as u64);
            (
                format!("{}-W{:02}", w.year(), w.week()),
                mon,
                mon + Days::new(7),
            )
        }
        By::Month => {
            let first = d.with_day(1).unwrap();
            (d.format("%Y-%m").to_string(), first, first + Months::new(1))
        }
    }
}

#[derive(ValueEnum, Debug, Copy, Clone, PartialEq, Eq)]
pub enum Format {
    #[value(alias("p"))]
    Pretty,
    #[value(alias("j"))]
    Json,
    #[value(alias("y"))]
    Yaml,
    #[value(alias("c"))]
    Csv,
}

#[derive(Debug)]
struct TagParseError {
    details: String,
}

impl TagParseError {
    fn new(details: &str) -> Self {
        Self {
            details: details.to_string(),
        }
    }
}

impl fmt::Display for TagParseError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}", self.details)
    }
}
impl Error for TagParseError {
    fn description(&self) -> &str {
        &self.details
    }
}

fn parse_tags(arg: &str) -> Result<String, TagParseError> {
    match arg.strip_prefix('+') {
        Some("") => Err(TagParseError::new("Tag must not be empty")),
        Some(t) => Ok(t.to_string()),
        None => Err(TagParseError::new("Tag must start with '+'")),
    }
}

fn parse_day(arg: &str) -> Result<NaiveDate, ParseError> {
    // MM-DD: chrono needs a year, so assume the current one.
    let this_year = format!("{}-{}", Local::now().year(), arg);
    NaiveDate::parse_from_str(arg, "%d.%m.%Y")
        .or(NaiveDate::parse_from_str(arg, "%Y-%m-%d"))
        .or(NaiveDate::parse_from_str(&this_year, "%Y-%m-%d"))
}

/// Exclusive upper bound: a bare date means "up to and including that day".
fn parse_date_end(arg: &str) -> Result<NaiveDateTime, ParseError> {
    match parse_day(arg) {
        Ok(d) => Ok(d.succ_opt().unwrap_or(d).and_time(NaiveTime::MIN)),
        Err(_) => parse_date(arg),
    }
}

fn parse_date(arg: &str) -> Result<NaiveDateTime, ParseError> {
    let today = Local::now().naive_local().date();
    let this_year = format!("{}-{}", today.year(), arg);
    // TODO: add more formats
    NaiveDateTime::parse_from_str(arg, "%Y-%m-%d %H:%M:%S")
        .or(parse_day(arg).map(|d| d.and_time(NaiveTime::MIN)))
        // chrono can't parse a datetime without a year, so assume the current one.
        .or(NaiveDateTime::parse_from_str(
            &this_year,
            "%Y-%m-%d %H:%M:%S",
        ))
        .or(NaiveDateTime::parse_from_str(&this_year, "%Y-%m-%d %H:%M"))
        .or(NaiveTime::parse_from_str(arg, "%H:%M:%S").map(|t| today.and_time(t)))
        .or(NaiveTime::parse_from_str(arg, "%H:%M").map(|t| today.and_time(t)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_date_formats() {
        let y = Local::now().year();
        let dt = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap();
        let ok =
            |arg: &str, want: NaiveDateTime| assert_eq!(parse_date(arg).unwrap(), want, "{arg}");
        ok("2026-11-30 17:30:15", dt("2026-11-30 17:30:15"));
        ok("30.11.2026", dt("2026-11-30 00:00:00"));
        ok("2026-11-30", dt("2026-11-30 00:00:00"));
        ok("11-30 17:30:15", dt(&format!("{y}-11-30 17:30:15")));
        ok("11-30 17:30", dt(&format!("{y}-11-30 17:30:00")));
        assert!(parse_date("j").is_err());
        assert_eq!(
            parse_date_end("2026-11-30").unwrap(),
            dt("2026-12-01 00:00:00")
        );
        assert_eq!(
            parse_date_end("2026-11-30 12:00:00").unwrap(),
            dt("2026-11-30 12:00:00")
        );
    }

    #[test]
    fn parses_time_only_as_today() {
        let today = Local::now().date_naive();
        assert_eq!(
            parse_date("17:30").unwrap(),
            today.and_hms_opt(17, 30, 0).unwrap()
        );
        assert_eq!(
            parse_date("17:30:15").unwrap(),
            today.and_hms_opt(17, 30, 15).unwrap()
        );
    }

    #[test]
    fn parses_month_day_without_time_as_current_year() {
        let y = Local::now().year();
        let want = NaiveDate::from_ymd_opt(y, 11, 30)
            .unwrap()
            .and_time(NaiveTime::MIN);
        assert_eq!(parse_date("11-30").unwrap(), want);
    }

    fn parse(args: &[&str]) -> Result<Commands, clap::Error> {
        Cli::try_parse_from(std::iter::once("rt").chain(args.iter().copied())).map(|c| c.cmd)
    }

    #[test]
    fn start_requires_tags() {
        assert!(parse(&["start"]).is_err());
    }

    #[test]
    fn start_rejects_tag_without_plus() {
        let err = parse(&["start", "foo"]).unwrap_err();
        assert!(err.to_string().contains("Tag must start with '+'"), "{err}");
    }

    #[test]
    fn start_strips_plus_from_tags() {
        match parse(&["start", "+a", "+b"]).unwrap() {
            Commands::Start { tags, at } => {
                assert_eq!(tags, ["a", "b"]);
                assert_eq!(at, None);
            }
            c => panic!("unexpected {c:?}"),
        }
    }

    #[test]
    fn start_rejects_empty_tag() {
        assert!(parse(&["start", "+"]).is_err());
        assert!(parse(&["start", "+a", "+"]).is_err());
    }

    #[test]
    fn end_date_rolls_over_month_and_year() {
        let dt = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap();
        assert_eq!(
            parse_date_end("30.11.2026").unwrap(),
            dt("2026-12-01 00:00:00")
        );
        assert_eq!(
            parse_date_end("31.12.2026").unwrap(),
            dt("2027-01-01 00:00:00")
        );
        assert_eq!(
            parse_date_end("2026-12-31").unwrap(),
            dt("2027-01-01 00:00:00")
        );
    }

    #[test]
    fn end_date_with_time_is_not_shifted() {
        let y = Local::now().year();
        let today = Local::now().date_naive();
        let at = |d: NaiveDate| d.and_hms_opt(17, 30, 0).unwrap();
        assert_eq!(
            parse_date_end("11-30 17:30").unwrap(),
            at(NaiveDate::from_ymd_opt(y, 11, 30).unwrap())
        );
        assert_eq!(parse_date_end("17:30").unwrap(), at(today));
    }

    #[test]
    fn rejects_invalid_dates_and_times() {
        for arg in [
            "31.02.2026",
            "00.01.2026",
            "2026-13-01",
            "2026-02-30",
            "25:00",
            "12:60",
            "12:00:61",
            "2026-11-30 24:00:00",
            "",
        ] {
            assert!(parse_date(arg).is_err(), "{arg:?} should be rejected");
            assert!(
                parse_date_end(arg).is_err(),
                "{arg:?} should be rejected as end"
            );
        }
    }

    fn log_format(args: &[&str]) -> Format {
        match parse(args).unwrap() {
            Commands::Log { format, .. } => format,
            c => panic!("unexpected {c:?}"),
        }
    }

    #[test]
    fn log_format_defaults_to_json() {
        assert_eq!(log_format(&["log"]), Format::Json);
        assert_eq!(log_format(&["log", "--format"]), Format::Json);
        assert_eq!(
            log_format(&["log", "--format", "-f", "2026-11-30"]),
            Format::Json
        );
        assert_eq!(log_format(&["log", "--format", "yaml"]), Format::Yaml);
    }
}
