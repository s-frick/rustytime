# rustytime domain

**Frame**: a finished stretch of tracked time: `start`, `end`, a set of **Tags**, and an `id` (content hash of start, end, tags).

**Running frame** (`Running`): the frame currently being tracked; has `start` and tags but no end yet. At most one per Store. Closing it at a time `end` turns it into a Frame (`Frame::close`); `end` before `start` is rejected.

**Stale running frame**: a Running frame whose start and tags already appear on a stored Frame, i.e. it was closed but the running entry was left behind (crash between two file writes). Treated as "nothing running". Only possible in adapters without transactions (fs).

**Tag**: a label on a frame, written `+tag` on the command line, stored without `+`.

**Tag combination**: the exact, sorted, de-duplicated set of tags of a frame. Reports sum time per Tag combination.

**Tag filter**: tags given to `log`/`report`; a frame matches if it has *all* of them (AND).

**Period**: a calendar day, ISO week (Mon–Sun, `2026-W49`) or calendar month a report groups by.

**Store**: where Frames and the Running frame live, for exactly one user. The seam between the commands and persistence; the interface is `running`, `start`, `stop`, `frames`, `update`, `delete`. Never reads the clock: callers pass the time.

**Adapter** (of the Store): one way of persisting: `fs` (JSON files, default), `remote` (client of `rt server`), `postgres`, `memory` (tests only); planned: `sqlite`, `git`.

**Profile**: a named Store configuration on the client. Exactly one Profile is active per command; `[store]` is the Profile `default`.

**Server** (`rt server`): serves one Store for one user over HTTP, so several devices share it through the `remote` adapter. Times are naive local times supplied by the client; tracking from devices in different time zones is not normalized.
