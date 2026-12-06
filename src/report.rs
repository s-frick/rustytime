//! Reports: frames summed per period and tag set. Pure, so the CLI and the server share it.

use crate::frame::{Frame, Tag};
use chrono::{Datelike, Days, Duration, Months, NaiveDate, NaiveDateTime, NaiveTime};
use clap::ValueEnum;
use serde::Serialize;
use std::{cmp::Reverse, collections::BTreeMap, str::FromStr};

#[derive(ValueEnum, Debug, Copy, Clone, PartialEq, Eq)]
pub enum By {
    Day,
    Week,
    Month,
}

/// `day`, `week` or `month`, any case: how the server reads `by=`.
impl FromStr for By {
    type Err = String;

    fn from_str(s: &str) -> Result<By, String> {
        match s.to_ascii_lowercase().as_str() {
            "day" => Ok(By::Day),
            "week" => Ok(By::Week),
            "month" => Ok(By::Month),
            _ => Err("expected day, week or month".to_string()),
        }
    }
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

#[derive(Debug, Serialize)]
pub struct Row {
    pub(crate) period: String,
    pub(crate) period_start: NaiveDate,
    pub(crate) period_end: NaiveDate,
    pub(crate) kind: &'static str,
    pub(crate) tags: String,
    pub(crate) minutes: i64,
    pub(crate) hours: f64,
}

fn row(
    period: &str,
    start: NaiveDate,
    end: NaiveDate,
    kind: &'static str,
    tags: String,
    secs: i64,
) -> Row {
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
/// period and exact tag set (`frames` are already filtered by tags; `filter` only
/// labels the totals). Each period ends with a total row; with `by` a
/// grand total follows.
pub fn aggregate(
    frames: &[Frame],
    filter: &[Tag],
    by: Option<By>,
    from: Option<NaiveDateTime>,
    to: Option<NaiveDateTime>,
) -> Vec<Row> {
    // first day of period -> (key, last day, tag set -> seconds)
    let mut periods: BTreeMap<NaiveDate, (String, NaiveDate, BTreeMap<String, i64>)> =
        BTreeMap::new();
    let mut extent: Option<(NaiveDateTime, NaiveDateTime)> = None;
    for f in frames {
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
    let Some((min, max)) = extent else {
        return vec![];
    };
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
        rows.push(row(
            "total",
            total_start,
            total_end,
            "total",
            filter_key,
            grand,
        ));
    }
    rows
}
