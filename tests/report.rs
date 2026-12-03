//! Black-box tests for `rt report` and the shared range/tag args on `rt log`.
//! Each test runs the real binary against an isolated HOME seeded with frames.

use chrono::{Datelike, Duration, Local, NaiveDate, NaiveDateTime};
use std::process::{Command, Output};

type F<'a> = (&'a str, &'a str, &'a [&'a str]);

fn ts(s: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
}

/// Run `rt` with a fresh HOME containing `frames` (and optionally a running frame).
fn run(name: &str, frames: &[F], running: Option<F>, args: &[&str]) -> Output {
    let home = std::env::temp_dir().join(format!("rustytime-report-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let data = home.join(".config/rustytime/data");
    std::fs::create_dir_all(&data).unwrap();
    let json: Vec<_> = frames
        .iter()
        .enumerate()
        .map(|(i, (s, e, t))| {
            serde_json::json!({"id": format!("id{i}"), "start": ts(s), "end": ts(e), "tags": t})
        })
        .collect();
    std::fs::write(data.join("frames"), serde_json::to_string(&json).unwrap()).unwrap();
    if let Some((s, _, t)) = running {
        let st = serde_json::json!({"start": ts(s), "tags": t});
        std::fs::write(data.join("state"), st.to_string()).unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_rt"))
        .args(args)
        .env("HOME", &home)
        .env_remove("RT_CONFIG")
        .env_remove("RT_DATA")
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&home);
    out
}

#[derive(Debug, PartialEq)]
struct Row {
    period: String,
    start: String,
    end: String,
    kind: String,
    tags: String,
    minutes: i64,
    hours: String,
}

/// `rt report ... --format csv`, asserting success and the exact header.
fn csv(name: &str, frames: &[F], args: &[&str]) -> Vec<Row> {
    let mut a = vec!["report"];
    a.extend_from_slice(args);
    a.extend_from_slice(&["--format", "csv"]);
    let out = run(name, frames, None, &a);
    assert!(out.status.success(), "{out:?}");
    let s = String::from_utf8(out.stdout).unwrap();
    let mut lines = s.lines().filter(|l| !l.is_empty());
    assert_eq!(
        lines.next(),
        Some("period,period_start,period_end,kind,tags,minutes,hours")
    );
    lines
        .map(|l| {
            let c: Vec<_> = l.split(',').collect();
            assert_eq!(c.len(), 7, "{l}");
            Row {
                period: c[0].into(),
                start: c[1].into(),
                end: c[2].into(),
                kind: c[3].into(),
                tags: c[4].into(),
                minutes: c[5].parse().unwrap(),
                hours: c[6].into(),
            }
        })
        .collect()
}

fn row(
    period: &str,
    start: &str,
    end: &str,
    kind: &str,
    tags: &str,
    minutes: i64,
    hours: &str,
) -> Row {
    Row {
        period: period.into(),
        start: start.into(),
        end: end.into(),
        kind: kind.into(),
        tags: tags.into(),
        minutes,
        hours: hours.into(),
    }
}

/// (kind, tags, minutes) — for tests that don't care about period columns.
fn short(rows: &[Row]) -> Vec<(&str, &str, i64)> {
    rows.iter()
        .map(|r| (r.kind.as_str(), r.tags.as_str(), r.minutes))
        .collect()
}

const SAMPLE: &[F] = &[
    ("2026-11-30 08:00", "2026-11-30 11:00", &["kunde", "dev"]),
    (
        "2026-11-30 11:00",
        "2026-11-30 12:00",
        &["kunde", "dev", "review"],
    ),
    ("2026-11-30 13:00", "2026-11-30 13:30", &["kunde"]),
    ("2026-11-30 14:00", "2026-11-30 16:00", &["intern"]),
];

// --- filter & combinations -------------------------------------------------

#[test]
fn single_tag_lists_all_its_combinations_and_total() {
    let rows = csv("single-tag", SAMPLE, &["+kunde"]);
    assert_eq!(
        short(&rows),
        [
            ("combo", "dev kunde", 180),
            ("combo", "dev kunde review", 60),
            ("combo", "kunde", 30),
            ("total", "kunde", 270),
        ]
    );
}

#[test]
fn multiple_tags_are_and_and_break_down_supersets() {
    let rows = csv("and-tags", SAMPLE, &["+kunde", "+dev"]);
    assert_eq!(
        short(&rows),
        [
            ("combo", "dev kunde", 180),
            ("combo", "dev kunde review", 60),
            ("total", "dev kunde", 240),
        ]
    );
}

#[test]
fn no_filter_reports_everything() {
    let rows = csv("no-filter", SAMPLE, &[]);
    assert_eq!(
        short(&rows),
        [
            ("combo", "dev kunde", 180),
            ("combo", "intern", 120),
            ("combo", "dev kunde review", 60),
            ("combo", "kunde", 30),
            ("total", "", 390),
        ]
    );
}

#[test]
fn tag_order_and_duplicates_do_not_split_combinations() {
    let frames: &[F] = &[
        ("2026-11-30 08:00", "2026-11-30 09:00", &["kunde", "dev"]),
        ("2026-11-30 09:00", "2026-11-30 10:00", &["dev", "kunde"]),
        (
            "2026-11-30 10:00",
            "2026-11-30 11:00",
            &["dev", "kunde", "dev"],
        ),
    ];
    let rows = csv("normalize", frames, &[]);
    assert_eq!(
        short(&rows),
        [("combo", "dev kunde", 180), ("total", "", 180)]
    );
}

#[test]
fn unknown_tag_yields_no_rows_but_succeeds() {
    // No match: exit 0, csv prints only the header.
    assert_eq!(csv("unknown-tag", SAMPLE, &["+nope"]), []);
}

#[test]
fn report_rejects_tag_without_plus() {
    let out = run("no-plus", SAMPLE, None, &["report", "kunde"]);
    assert!(!out.status.success());
}

#[test]
fn running_frame_is_ignored() {
    let frames: &[F] = &[("2026-11-30 08:00", "2026-11-30 09:00", &["a"])];
    let out = run(
        "running",
        frames,
        Some(("2026-11-30 09:00", "", &["a"])),
        &["report", "--format", "csv"],
    );
    assert!(out.status.success(), "{out:?}");
    let s = String::from_utf8(out.stdout).unwrap();
    assert!(s.contains(",total,,60,1.00"), "{s}");
}

// --- output shape -----------------------------------------------------------

#[test]
fn without_by_period_is_total_spanning_data_extent() {
    let rows = csv("no-by", SAMPLE, &["+intern"]);
    assert_eq!(
        rows,
        [
            row(
                "total",
                "2026-11-30",
                "2026-11-30",
                "combo",
                "intern",
                120,
                "2.00"
            ),
            row(
                "total",
                "2026-11-30",
                "2026-11-30",
                "total",
                "intern",
                120,
                "2.00"
            ),
        ]
    );
}

#[test]
fn hours_have_two_decimals() {
    let frames: &[F] = &[("2026-11-30 08:00", "2026-11-30 09:05", &["a"])];
    let rows = csv("hours", frames, &[]);
    assert_eq!(rows[0].minutes, 65);
    assert_eq!(rows[0].hours, "1.08");
}

#[test]
fn json_has_flat_records_with_numeric_durations() {
    let out = run(
        "json",
        SAMPLE,
        None,
        &["report", "+intern", "--format", "json"],
    );
    assert!(out.status.success(), "{out:?}");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let rec = &v.as_array().unwrap()[0];
    assert_eq!(rec["period"], "total");
    assert_eq!(rec["period_start"], "2026-11-30");
    assert_eq!(rec["period_end"], "2026-11-30");
    assert_eq!(rec["kind"], "combo");
    assert_eq!(rec["tags"], "intern");
    assert_eq!(rec["minutes"], 120);
    assert_eq!(rec["hours"].as_f64(), Some(2.0));
}

#[test]
fn yaml_output_works() {
    let out = run("yaml", SAMPLE, None, &["report", "--format", "yaml"]);
    assert!(out.status.success(), "{out:?}");
    let s = String::from_utf8(out.stdout).unwrap();
    assert!(s.contains("kind: total"), "{s}");
}

#[test]
fn pretty_is_default_and_shows_durations() {
    let out = run("pretty", SAMPLE, None, &["report", "+kunde"]);
    assert!(out.status.success(), "{out:?}");
    let s = String::from_utf8(out.stdout).unwrap();
    assert!(s.contains("4h 30m"), "{s}");
    assert!(s.contains("dev kunde review"), "{s}");
    assert!(!s.contains("period_start"), "default must not be csv: {s}");
}

// --- periods & clipping -----------------------------------------------------

#[test]
fn by_day_clips_frame_over_midnight() {
    let frames: &[F] = &[("2026-11-30 23:00", "2026-12-01 01:00", &["a"])];
    let rows = csv("midnight", frames, &["--by", "day"]);
    assert_eq!(
        rows,
        [
            row(
                "2026-11-30",
                "2026-11-30",
                "2026-11-30",
                "combo",
                "a",
                60,
                "1.00"
            ),
            row(
                "2026-11-30",
                "2026-11-30",
                "2026-11-30",
                "total",
                "",
                60,
                "1.00"
            ),
            row(
                "2026-12-01",
                "2026-12-01",
                "2026-12-01",
                "combo",
                "a",
                60,
                "1.00"
            ),
            row(
                "2026-12-01",
                "2026-12-01",
                "2026-12-01",
                "total",
                "",
                60,
                "1.00"
            ),
            row(
                "total",
                "2026-11-30",
                "2026-12-01",
                "total",
                "",
                120,
                "2.00"
            ),
        ]
    );
}

#[test]
fn by_day_skips_empty_days() {
    let frames: &[F] = &[
        ("2026-11-28 08:00", "2026-11-28 09:00", &["a"]),
        ("2026-11-30 08:00", "2026-11-30 09:00", &["a"]),
    ];
    let rows = csv("skip-empty", frames, &["--by", "day"]);
    let periods: Vec<_> = rows.iter().map(|r| r.period.as_str()).collect();
    assert_eq!(
        periods,
        [
            "2026-11-28",
            "2026-11-28",
            "2026-11-30",
            "2026-11-30",
            "total"
        ]
    );
}

#[test]
fn by_week_uses_iso_weeks_across_year_boundary() {
    // 2026 has 53 ISO weeks: W53 = Mon 2026-12-28 .. Sun 2027-01-03.
    let frames: &[F] = &[
        ("2026-12-27 10:00", "2026-12-27 11:00", &["a"]), // Sun, W52
        ("2026-12-28 10:00", "2026-12-28 11:00", &["a"]), // Mon, W53
        ("2027-01-03 10:00", "2027-01-03 11:00", &["a"]), // Sun, still W53
        ("2027-01-04 10:00", "2027-01-04 11:00", &["a"]), // Mon, 2027-W01
    ];
    let rows = csv("iso-week", frames, &["--by", "week"]);
    let totals: Vec<_> = rows
        .iter()
        .filter(|r| r.kind == "total")
        .map(|r| {
            (
                r.period.as_str(),
                r.start.as_str(),
                r.end.as_str(),
                r.minutes,
            )
        })
        .collect();
    assert_eq!(
        totals,
        [
            ("2026-W52", "2026-12-21", "2026-12-27", 60),
            ("2026-W53", "2026-12-28", "2027-01-03", 120),
            ("2027-W01", "2027-01-04", "2027-01-10", 60),
            ("total", "2026-12-27", "2027-01-04", 240),
        ]
    );
}

#[test]
fn by_month_clips_frame_over_month_end() {
    let frames: &[F] = &[("2026-11-30 23:30", "2026-12-01 00:15", &["a"])];
    let rows = csv("month", frames, &["--by", "month"]);
    let totals: Vec<_> = rows
        .iter()
        .filter(|r| r.kind == "total")
        .map(|r| {
            (
                r.period.as_str(),
                r.start.as_str(),
                r.end.as_str(),
                r.minutes,
            )
        })
        .collect();
    assert_eq!(
        totals,
        [
            ("2026-11", "2026-11-01", "2026-11-30", 30),
            ("2026-12", "2026-12-01", "2026-12-31", 15),
            ("total", "2026-11-30", "2026-12-01", 45),
        ]
    );
}

#[test]
fn from_to_clip_durations_and_period_bounds() {
    let frames: &[F] = &[
        ("2026-11-30 11:00", "2026-11-30 13:00", &["a"]),
        ("2026-12-02 08:00", "2026-12-02 10:00", &["a"]),
    ];
    let rows = csv(
        "range-clip",
        frames,
        &[
            "--by",
            "week",
            "--from",
            "2026-11-30 12:00:00",
            "--to",
            "2026-12-02 09:00:00",
        ],
    );
    let totals: Vec<_> = rows
        .iter()
        .filter(|r| r.kind == "total")
        .map(|r| {
            (
                r.period.as_str(),
                r.start.as_str(),
                r.end.as_str(),
                r.minutes,
            )
        })
        .collect();
    // W49 = 2026-11-30 .. 2026-12-06, clipped to the range.
    assert_eq!(
        totals,
        [
            ("2026-W49", "2026-11-30", "2026-12-02", 120),
            ("total", "2026-11-30", "2026-12-02", 120),
        ]
    );
}

#[test]
fn bare_to_date_includes_that_day_and_clips_period() {
    let frames: &[F] = &[
        ("2026-12-01 08:00", "2026-12-01 09:00", &["a"]),
        ("2026-12-03 08:00", "2026-12-03 09:00", &["a"]),
    ];
    let rows = csv(
        "bare-to",
        frames,
        &[
            "--by",
            "month",
            "--from",
            "2026-12-01",
            "--to",
            "2026-12-02",
        ],
    );
    let totals: Vec<_> = rows
        .iter()
        .filter(|r| r.kind == "total")
        .map(|r| {
            (
                r.period.as_str(),
                r.start.as_str(),
                r.end.as_str(),
                r.minutes,
            )
        })
        .collect();
    assert_eq!(
        totals,
        [
            ("2026-12", "2026-12-01", "2026-12-02", 60),
            ("total", "2026-12-01", "2026-12-02", 60),
        ]
    );
}

#[test]
fn pretty_labels_make_periods_clear() {
    let frames: &[F] = &[("2026-11-30 08:00", "2026-11-30 09:00", &["a"])];
    for (by, label) in [
        ("day", "2026-11-30 (Mo)"),
        ("week", "2026-W49 (Mo 30.11. – So 06.12.)"),
        ("month", "2026-11 (November)"),
    ] {
        let out = run(
            &format!("label-{by}"),
            frames,
            None,
            &["report", "--by", by],
        );
        assert!(out.status.success(), "{out:?}");
        let s = String::from_utf8(out.stdout).unwrap();
        assert!(s.contains(label), "--by {by}: missing {label:?} in\n{s}");
    }
}

#[test]
fn pretty_week_label_is_clipped_to_range() {
    let frames: &[F] = &[("2026-12-01 08:00", "2026-12-01 09:00", &["a"])];
    let out = run(
        "label-clip",
        frames,
        None,
        &[
            "report",
            "--by",
            "week",
            "--from",
            "2026-12-01",
            "--to",
            "2026-12-31",
        ],
    );
    let s = String::from_utf8(out.stdout).unwrap();
    assert!(s.contains("2026-W49 (Di 01.12. – So 06.12.)"), "{s}");
}

#[test]
fn report_rejects_from_after_to() {
    let out = run(
        "report-from-after-to",
        SAMPLE,
        None,
        &[
            "report",
            "--from",
            "2026-12-01",
            "--to",
            "2026-11-30 10:00:00",
        ],
    );
    assert!(!out.status.success());
}

// --- range shortcuts --------------------------------------------------------

fn at(d: NaiveDate, h: u32) -> String {
    d.and_hms_opt(h, 0, 0)
        .unwrap()
        .format("%Y-%m-%d %H:%M")
        .to_string()
}

fn monday(d: NaiveDate) -> NaiveDate {
    d - Duration::days(d.weekday().num_days_from_monday() as i64)
}

fn first_of_month(d: NaiveDate) -> NaiveDate {
    d.with_day(1).unwrap()
}

/// One 1h frame on each interesting day; tag = which shortcut(s) it belongs to is computed.
fn shortcut_total(name: &str, shortcut: &str, days: &[NaiveDate]) -> i64 {
    let starts: Vec<_> = days.iter().map(|d| at(*d, 10)).collect();
    let ends: Vec<_> = days.iter().map(|d| at(*d, 11)).collect();
    let frames: Vec<F> = starts
        .iter()
        .zip(&ends)
        .map(|(s, e)| (s.as_str(), e.as_str(), &["a"][..]))
        .collect();
    let rows = csv(name, &frames, &[shortcut]);
    rows.iter()
        .filter(|r| r.kind == "total")
        .map(|r| r.minutes)
        .sum()
}

fn sample_days() -> Vec<NaiveDate> {
    let today = Local::now().date_naive();
    let mut days = vec![
        today,
        today - Duration::days(1),
        today - Duration::days(7),
        today - Duration::days(40),
        monday(today),
        monday(today) - Duration::days(1),
        first_of_month(today),
        first_of_month(today) - Duration::days(1),
    ];
    days.sort();
    days.dedup();
    days
}

fn expected(days: &[NaiveDate], from: NaiveDate, to_incl: NaiveDate) -> i64 {
    days.iter()
        .filter(|d| **d >= from && **d <= to_incl)
        .count() as i64
        * 60
}

#[test]
fn shortcuts_select_whole_periods() {
    let today = Local::now().date_naive();
    let days = sample_days();
    let mon = monday(today);
    let first = first_of_month(today);
    let last_month_first = first_of_month(first - Duration::days(1));
    let next_month_first = first_of_month(first + Duration::days(32));
    let cases = [
        ("--today", today, today),
        (
            "--yesterday",
            today - Duration::days(1),
            today - Duration::days(1),
        ),
        ("--week", mon, mon + Duration::days(6)),
        (
            "--last-week",
            mon - Duration::days(7),
            mon - Duration::days(1),
        ),
        ("--month", first, next_month_first - Duration::days(1)),
        ("--last-month", last_month_first, first - Duration::days(1)),
    ];
    for (flag, from, to) in cases {
        let name = format!("sc{}", flag.trim_start_matches('-'));
        assert_eq!(
            shortcut_total(&name, flag, &days),
            expected(&days, from, to),
            "{flag}: {from}..={to}, days {days:?}"
        );
    }
}

#[test]
fn shortcuts_conflict_with_each_other_and_from_to() {
    for args in [
        &["report", "--week", "--month"][..],
        &["report", "--today", "--from", "2026-11-30"],
        &["report", "--last-week", "--to", "2026-11-30"],
        &["log", "--week", "--from", "2026-11-30"],
    ] {
        let out = run("conflict", SAMPLE, None, args);
        assert!(!out.status.success(), "{args:?} must fail");
    }
}

#[test]
fn from_alone_is_open_ended() {
    let rows = csv("from-only", SAMPLE, &["--from", "2026-11-30 13:00:00"]);
    assert_eq!(rows.last().unwrap().minutes, 150);
}

// --- log gets the same range args and tag filter ----------------------------

fn log_csv_tags(name: &str, args: &[&str]) -> Vec<String> {
    let mut a = vec!["log", "--format", "csv"];
    a.extend_from_slice(args);
    let out = run(name, SAMPLE, None, &a);
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .skip(1)
        .map(|l| l.rsplit(',').next().unwrap().to_string())
        .collect()
}

#[test]
fn log_filters_by_tags_with_and() {
    assert_eq!(
        log_csv_tags("log-and", &["+kunde", "+dev"]),
        ["kunde dev", "kunde dev review"]
    );
}

#[test]
fn log_accepts_shortcuts() {
    let today = Local::now().date_naive();
    let s = at(today, 10);
    let e = at(today, 11);
    let frames: &[F] = &[
        (s.as_str(), e.as_str(), &["today"]),
        ("2020-01-01 10:00", "2020-01-01 11:00", &["old"]),
    ];
    let out = run(
        "log-today",
        frames,
        None,
        &["log", "--format", "csv", "--today"],
    );
    assert!(out.status.success(), "{out:?}");
    let s = String::from_utf8(out.stdout).unwrap();
    assert!(s.contains("today") && !s.contains("old"), "{s}");
}
