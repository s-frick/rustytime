## Rusty Time - A simple time tracking tool

A cli(maybe later more) to easily track your project times right in your terminal. This project is in a very early stage, things may change quickly.

This project is inspired by [Watson](https://github.com/TailorDev/Watson), which currently has an uncertain future and is not being maintained. However, since I want to use some features of Watson that are a bit buggy at the moment I started to develop my own time tracking CLI in Rust. Maybe someone will find it useful.

## What's working

A constantly changing list of things that work or should work in future.

- [x] Start a frame
  - [x] with tags
    - [ ] you'll be asked for confirmation if it's the first time you using a tag
  - [x] with start time, `--at "15:04"`
  - [x] with stopping of current running frame, start time also works here
- [x] Stop a frame
  - [x] with stop time, `--at "15:04"`
- [ ] configuration
  - [x] store, where the data is stored (`[store]`, see Configuration)
  - [ ] tag confirmation
  - [ ] stop on start
  - [ ] allow start/stop times in future
  - [ ] ...
- [x] Frame Log
  - [x] basic Frame Log functionality `rustytime log`
  - [x] pretty log `rustytime log --format pretty`
  - [x] json log `rustytime log --format json`
  - [x] csv log `rustytime log --format csv`
  - [x] yaml log `rustytime log --format yaml`
  - [x] filter by tags, time ranges
- [x] Aggregations
- [x] Reports `rt report`

## Install

```shell
cargo install rustytime
```

## Configuration

The config lives in `~/.config/rustytime/config/config.toml` and is created on first run. The `[store]` section selects where frames are stored:

```toml
[store]
kind = "fs"            # JSON files under <path>/data (the only adapter so far)
path = "~/timetracking" # optional, default ~/.config/rustytime; ~ and $VARS are expanded
```

`[rustytime] home = "..."` from older configs is deprecated but still honored as the `fs` path when `store.path` is not set; rustytime never rewrites your config. Planned adapters: `remote` (client of an `rt server`), `postgres`, `sqlite`, `git`.

## Usage

### Start a frame

Start a frame with tags "rustytime" and "cli" now.

```shell
rt start +rustytime +cli
```

Start a frame with tags "rustytime" and "cli" at "15:04".

```shell
rt start +rustytime +cli --at "15:04"
```

### Stop a frame

Stop the current frame now.

```shell
rt stop
```

Stop the current frame at "15:04".

```shell
rt stop --at "15:04"
```

### Status

Get the current status.

```shell
rt status
```

### Log

#### Json log of all frames.

```shell
rt log --format json
```

or short

```shell
rt log --format j
```

#### Csv log of all frames.

```shell
rt log --format csv
```

or short

```shell
rt log --format c
```

#### Yaml log of all frames.

```shell
rt log --format yaml
```

or short

```shell
rt log --format y
```

#### Filter by date

```shell
rt log --from 2026-11-01 --to 2026-12-01
```

or short

```shell
rt log -f 2026-11-01 -t 2026-12-01
```

#### Filter by tags

Only frames containing all given tags.

```shell
rt log +kunde +dev
```

#### Range shortcuts

Instead of `--from`/`--to` use exactly one of `--today`, `--yesterday`, `--week`, `--last-week`, `--month`, `--last-month` (ISO weeks Mon–Sun, calendar months, local time).

```shell
rt log --last-week
```

### Report

Sum up tracked time per tag combination. Frames are split at midnight/week/month boundaries and clipped to the range; a running frame is ignored.

```shell
rt report +kunde
```

Shows every tag combination containing `kunde` plus a total. Multiple tags are AND-combined. Group by period with `--by day|week|month`, choose the output with `--format pretty|json|yaml|csv` (default pretty). Range options are the same as for `log`.

```shell
rt report +kunde --by week --last-month --format csv
```
