| PUT | `/v1/frames/<id>` | `{"start": "2026-11-30T08:00:00", "end": "2026-11-30T09:00:00", "tags": [..]}` | the corrected frame (it gets a new id) |
| DELETE | `/v1/frames/<id>` | | the removed frame |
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
- [x] Correct or remove frames `rt edit`, `rt delete`
- [x] Aggregations
- [x] Reports `rt report`
- [x] Server mode `rt server` and `remote` store
- [x] Web app served by `rt server` (start/stop, status, log with edit/delete, report), installable on phones

## Install

```shell
cargo install rustytime
```

The crate can also be used as a library; its API is not stable yet.

## Configuration

The config lives in `~/.config/rustytime/config/config.toml` and is created on first run. The `[store]` section selects where frames are stored:

```toml
[store]
kind = "fs"            # JSON files under <path>/data; or "postgres", or "remote" (see Server mode)
path = "~/timetracking" # optional, default ~/.config/rustytime; ~ and $VARS are expanded
```

To store frames in PostgreSQL (e.g. on the server), use a `postgres` store. Tables `rt_frames` and `rt_running` are created on first connect; the connection is unencrypted, so keep the database on the same host or a private network.

```toml
[store]
kind = "postgres"
url = "postgres://rt:$RT_PG_PASSWORD@localhost/rt"   # $VARS are expanded
```

From v0.8.0 on, the first connect to an existing database upgrades its tables: `rt_frames` and `rt_running` gain a column `scope_id` (a scope is a separate body of data in the same database; `rt` uses the default scope `''`, where existing rows stay and keep working unchanged), and `rt_running` trades its column `one` for a unique index on `scope_id`. Going back to an older version does not undo this. An older `rt` keeps working on such a database as long as it holds only the default scope.

### Profiles

To keep several stores apart (say, main job and side job), give each a name under `[profiles.<name>]`; the keys are the same as in `[store]`, which is the profile `default`:

```toml
profile = "main"       # the active profile; must stand above the first [section]

[store]
kind = "fs"

[profiles.main]
kind = "remote"
url = "https://rt.example.org"
token = "$RT_TOKEN_MAIN"

[profiles.side]
kind = "fs"
path = "~/side-job"
```

```shell
rt profile              # list them, * marks the active one
rt profile use side     # switch for good (sets the `profile` line in the config)
rt --profile main log   # for one command
RT_PROFILE=side rt log  # for a shell or, with direnv, a directory
```

`--profile` wins over `RT_PROFILE`, which wins over the config.

Environment overrides (empty counts as unset):

- `RT_CONFIG=/path/config.toml` reads (and on first run creates) that file instead.
- `RT_PROFILE=name` selects that profile, whatever the config says.
- `RT_DATA=/path` forces an `fs` store at that path (frames under `/path/data`), whatever the profile says.

`[rustytime] home = "..."` from older configs is deprecated but still honored as the `fs` path when `store.path` is not set. Apart from the `profile` line set by `rt profile use`, rustytime never rewrites your config. Planned adapters: `sqlite`, `git`.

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

### Edit and delete

Correct a stored frame or remove it. The frame is named by its id from `rt log` (the first column of `--format pretty`); a unique prefix is enough. `edit` changes only what you give: `--start`, `--end` and/or tags, which replace the frame's tags. A corrected frame gets a new id.

```shell
rt log --today --format pretty
rt edit 45284564 --end "17:30" +kunde +dev
rt delete 45284564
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

### Server mode

Run `rt server` on one machine and point your other machines at it; all of them then track into the same store. It serves the store configured on the server (it refuses a `remote` store) and logs one line per request to stderr.

```shell
rt server                     # binds [server] bind, default 127.0.0.1:7878
rt server --bind 0.0.0.0:7878
RT_DATA=/srv/rt RT_CONFIG=/etc/rt/server.toml rt server
```

To try it on one machine, give the server its own config and data, and set your normal config to `kind = "remote"`, `url = "http://127.0.0.1:7878"`:

```shell
RT_CONFIG=/tmp/rt-server.toml RT_DATA=/tmp/rt-data rt server
```

Server config:

```toml
[server]
bind = "127.0.0.1:7878"
token = "$RT_TOKEN"   # $VARS are expanded; required unless bind is loopback
```

Client config:

```toml
[store]
kind = "remote"
url = "https://rt.example.com"
token = "$RT_TOKEN"
```

The server speaks plain HTTP. Off your own machine, put TLS in front with a reverse proxy (Caddy, nginx) or reach it over Tailscale. Without a token it only binds to loopback.

All routes need `Authorization: Bearer <token>` and speak JSON:

| Method | Path | Body / query | Returns |
|---|---|---|---|
| GET | `/v1/running` | | running frame or `null` |
| POST | `/v1/start` | `{"tags": [..], "at": "2026-11-30T08:00:00"}` | the closed frame or `null` |
| POST | `/v1/stop` | `{"at": "2026-11-30T09:00:00"}` | the closed frame |
| GET | `/v1/frames` | `?from=&to=&tag=a&tag=b` (tags AND-combined) | frames |
| GET | `/v1/report` | `?from=&to=&tag=a&by=day\|week\|month` | the rows of `rt report --format json` |

Times are naive local times sent by the client; devices in different time zones are not normalized.

#### Web app

Open the server's address in a browser (e.g. `http://127.0.0.1:7878/`) to track from your phone: start/stop with tags and an optional time, status, log and report with the same range and tag filters as the CLI, and JSON/CSV/YAML export. Tap a log entry to correct its times or tags, or to delete it. Tags are entered without the `+`. `GET /` itself needs no token (the page holds no data); enter the `[server] token` under settings, it is kept in that browser's local storage. Use it over TLS or Tailscale like the rest of the API.

The page can be installed to the home screen ("Install app" in Chrome, "Add to Home Screen" in Safari) and then opens like an app. Browsers only offer that over HTTPS (or on `localhost`), e.g. behind a reverse proxy or `tailscale serve`.

To migrate, copy your `data/` directory (e.g. `~/.config/rustytime/data`) to the server.

#### NixOS

The flake has a module that runs `rt server` as a systemd service (user `rustytime`, `fs` store in `/var/lib/rustytime` unless you set another):

```nix
{
  imports = [ inputs.rustytime.nixosModules.default ];

  services.rustytime = {
    enable = true;
    settings.server.token = "$RT_TOKEN";              # settings = the config.toml
    environmentFile = "/run/secrets/rustytime.env";   # RT_TOKEN=...
  };
}
```
