use core::fmt;
use std::error::Error;

use chrono::{Datelike, Local,NaiveDate, NaiveDateTime, NaiveTime, ParseError};
use clap::{Parser, Subcommand, ValueEnum};

#[derive(Debug, Parser)]
#[command(name = "rt")] //  rr - rusty times
#[command(bin_name = "rt")]
pub struct Cli {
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
        #[arg(value_parser = parse_date, short, long)]
        from: Option<NaiveDateTime>,
        #[arg(value_parser = parse_date_end, short, long)]
        to: Option<NaiveDateTime>,
    },
    Version,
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
    arg.strip_prefix('+')
        .map(|t| t.to_string())
        .ok_or(TagParseError::new("Tag must start with '+'"))
}

fn parse_day(arg: &str) -> Result<NaiveDate, ParseError> {
    NaiveDate::parse_from_str(arg, "%d.%m.%Y").or(NaiveDate::parse_from_str(arg, "%Y-%m-%d"))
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
        .or(NaiveDateTime::parse_from_str(&this_year, "%Y-%m-%d %H:%M:%S"))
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
        let ok = |arg: &str, want: NaiveDateTime| assert_eq!(parse_date(arg).unwrap(), want, "{arg}");
        ok("2026-11-30 17:30:15", dt("2026-11-30 17:30:15"));
        ok("30.11.2026", dt("2026-11-30 00:00:00"));
        ok("2026-11-30", dt("2026-11-30 00:00:00"));
        ok("11-30 17:30:15", dt(&format!("{y}-11-30 17:30:15")));
        ok("11-30 17:30", dt(&format!("{y}-11-30 17:30:00")));
        assert!(parse_date("j").is_err());
        assert_eq!(parse_date_end("2026-11-30").unwrap(), dt("2026-12-01 00:00:00"));
        assert_eq!(parse_date_end("2026-11-30 12:00:00").unwrap(), dt("2026-11-30 12:00:00"));
    }
}
