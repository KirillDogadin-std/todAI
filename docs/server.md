# Server

`todai-server` serves boards over HTTP, so you can answer them from
somewhere other than the machine the agents run on: the desktop window on
another computer, or the built-in web app on your phone. It is a separate, headless
binary (about 1.4 MB, a few MB of memory, no GL); `todai serve` runs the same
server from the main binary.

Board files stay the source of truth. Agents keep writing them directly, and
nothing about agent integration changes. The server reads the files, follows
them for live updates, and appends the operator's actions through the same
locked append as every other writer.

```
 agents ──todai add-decision…──▶ board.jsonl ◀── todai window (local tabs)
                                     ▲
                          todai-server (reads, appends operator events)
                                     ▲  HTTP + bearer token
                 todai window on another machine (remote tabs), web app, curl
```

## Run it

```sh
cargo build --release -p todai-server      # or: cargo install --path crates/todai-server
todai-server [--listen ADDR] [FILE...]     # serve; FILEs are registered too
todai-server token [--rotate]              # print (or replace) the main access token
todai-server device add NAME [--agent]     # a token for one device (or one remote agent), printed once
todai-server device list | revoke NAME     # device names and roles; cut off one device
todai-server boards                        # list registered boards; (missing) if the file is gone
todai-server forget FILE                   # stop serving a board
todai-server prune                         # forget boards whose file was deleted (also done at startup)
todai-server pair [--host HOST] [--device NAME]   # link + QR code that open the web app with a device token
todai-server service install [--listen ADDR] [--no-start] [--dry-run]   # run at login (systemd user unit)
todai-server service status | uninstall
```

`service install` is opt-in and reversible: it writes
`~/.config/systemd/user/todai-server.service` (running this same binary,
`todai serve` if you ran it as `todai`), records what it wrote in the state
dir (`service.json`), and enables it. `uninstall` disables it and deletes
the unit only if it is still what `install` wrote. Linux only for now.

`todai-server` builds for Linux, macOS and Windows (tokens come from the
OS's random source; on Windows its files live in `%LOCALAPPDATA%\todai`
and rely on the profile's permissions instead of unix modes). The window
and the TUI need a unix socket: Linux and macOS.

It listens on `127.0.0.1:7341` by default. While it runs, `todai attach` and
`todai open FILE` register their boards with it, so boards your agents start
using show up without extra steps.

## Reach it from another machine

The server speaks plain HTTP. Binding to anything but loopback
(`--listen 0.0.0.0:7341`) exposes your boards and the token to the network
in the clear, so put it behind something that encrypts:

- **Tailscale** (or another WireGuard VPN): bind to the tailnet address, or
  `tailscale serve 7341` for HTTPS on your tailnet.
- **A reverse proxy with TLS** (Caddy, nginx) in front of `127.0.0.1:7341`.
  Registering boards is only allowed from loopback, and behind a proxy on
  the same machine every request looks like loopback, so keep the token
  secret.

Then, on the other machine:

```sh
todai open --server http://HOST:7341 --token TOKEN           # every board, and new ones as they come
todai open --server http://HOST:7341 --token TOKEN board     # by name, project/name, or id
```

Or, in the window or `todai-tui`: open the board list (`Ctrl+O`), press
`c` (or **Add server**), and type the address and token.

The token is saved (0600, `~/.local/state/todai/remotes.json`), so later
`todai open --server URL` and session restore need no flag. `$TODAI_TOKEN`
works too. The window and the TUI speak HTTPS as well (`--server
https://box.tailnet.ts.net` behind `tailscale serve`, or a proxy), checking
the certificate against Mozilla's roots: a self-signed certificate is
refused. Builds without the client's `tls` feature
(`--no-default-features`) speak plain HTTP only.

Opened without board names, the server is **followed**: boards registered
there later (an agent's `todai attach` on that machine) open as new tabs
as soon as they are registered (within 15 s from servers older than todai 0.8), in the background so the tab you're on stays. A board
opens this way once; close its tab and it stays closed. Following ends when
you close the server's last tab, and survives a restart with the session.
`todai-tui --server URL` does the same.

Remote tabs look and work like local ones. The tab title is
`board@host`, marked `…` until the server first answers and `↻` while it
doesn't (hover the tab for why). If the server goes away the status bar says so and the tab
reconnects on its own; an action that could not be sent puts your text back
in its field.

## Web app

The server also serves a small web app at `/` for answering boards from a
phone: board list by project (filter, last activity, stale and archived
boards, archive or unarchive one, the selected ones, or all stale ones,
and a New board button per project),
then a board with what waits for you,
elaboration threads and finished items. You can resolve, mark done, undo,
reopen, trash, and ask for an elaboration (select text first to ask about
just that, or tap **Ask** for the whole item). Changes show up live, on the
board list too (counts, new boards). **Everything waiting** (`#/inbox`)
puts the pending decisions and todos of every board on one page, to answer
in a row. **Flow** in a board's header (or `f`) shows the session's
activities as a tree: tap a node for the agent's summary, its linked cards
(tap one to jump to it) and pointers, and switch to, park, finish or drop
it.

**Away** in the header (or `A`) tells the agents on every served board
that you are away: they assume answers instead of waiting. Back (**I'm
back**), the decisions they assumed come first under **Audit**, each under
the one it was assumed on top of, with what was assumed, what it depends
on and what changing it affects. **Keep** accepts the agent's answer; any
other answer reaches the agent as a change to rework.

- **Install it** from the browser's menu (Add to Home screen / Install
  app) for its own icon and window; it starts without a connection and
  says it is offline. Browsers allow this (and notifications) only over
  HTTPS or on `localhost`, e.g. behind `tailscale serve`.
- **Notifications**: tap **Notify me** in the header once. While the app
  is open (in the background too, as long as the browser keeps it running),
  each board's new agent posts become one notification; tapping it opens
  the board. Nothing reaches a phone whose browser froze or closed the
  app: there is no push service behind it.
- **Keys** (with a keyboard; `?` shows them): `j`/`k` next/previous card
  or board, `Enter` answer the card (or open the board), `1`–`9` pick an
  option, `Ctrl+Enter` send from a field, `Esc` leave the field, `e` ask
  about the card, `h` board list, `a` everything waiting, `A` away /
  back, `/` filter,
  `f` flow (in it: `j`/`k` move, `h`/`l` fold, `1`–`9` open a linked card,
  `a` `p` `x` `X` switch to / park / done / drop, `c` now, `Esc` close).

To pair a phone, start the server where the phone can reach it (see below),
then on that machine:

```sh
todai-server pair --host <tailscale-name-or-LAN-IP>
todai-server pair --host https://box.tailnet.ts.net     # behind `tailscale serve`
```

Scan the QR code. The token travels in the link's `#fragment`, which
browsers never send to the server or put in logs; the app keeps it in the
browser's storage and removes it from the address bar. Anyone who sees the
QR code or link can answer your boards, same as with the token itself.
The link carries the token of device `phone` (`--device NAME` for
another), created on first use, so `todai-server device revoke phone`
cuts off that phone and nothing else; `todai-server token --rotate`
replaces the main token, which this machine's own clients use. The
pairing screen also takes a pasted token.

The app is plain HTML, CSS and JavaScript in `crates/todai-server/web/`,
built into the binary; no build step. Only same-origin scripts may run
(`Content-Security-Policy`), and board text is never parsed as HTML.

## Files

In `$XDG_STATE_HOME/todai/server/` (default `~/.local/state/todai/server/`):

| File | |
|---|---|
| `token` | the main bearer token, 0600; created on first start |
| `tokens.json` | device tokens with names and roles (`device add`), 0600 |
| `boards.json` | registered board paths |
| `addr` | where the running server answers locally; how `todai attach` finds it |
| `service.json` | what `service install` wrote, for `uninstall` |

## API

All bodies are JSON. Routes are versioned under `/api/v2`; only
`/api/health` is not, so a client can check compatibility first. Every
versioned route needs `Authorization: Bearer TOKEN` (the main token or a
device token); a missing or wrong token gets `401`. Tokens made with
`device add --agent` may read but get `403` for operator actions. Errors come back as `{"error": "..."}`.

The contract is the types in `crates/todai-core/src/api.rs`, not the
internal board state: `BoardView` and friends are built from it in one place
and tested for their JSON shape, so refactors inside todai don't reach
clients. Any change to those types bumps `API_VERSION` (and the route
prefix). Events are the [board format](board-format.md) lines, which are
stable on their own.

| Route | |
|---|---|
| `GET /api/health` | `{"version", "api"}`: todai's release and the API version (`2`); no token needed |
| `GET /api/v2/boards` | `[{"id", "name", "project"}]` |
| `POST /api/v2/boards` `{"path"}` | register an existing `.jsonl` board by absolute path; loopback only (`403` otherwise); `201` with the board |
| `DELETE /api/v2/boards/{id}` | unregister; `204`, or `404` |
| `GET /api/v2/summaries` | `[BoardSummaryView]`: each served board with what a board list shows (below) |
| `POST /api/v2/boards/{id}/archive` · `/unarchive` | move the board file into `.agents/todai/archive/` or back; `200` with the board under its **new id**; `409` if already there, or if a live board of that name exists again |
| `POST /api/v2/boards/{id}/siblings` `{"name"}` | create an empty board `name` in board `id`'s project (its `.agents/todai/`) and serve it; `201` with the new board; `422` for a bad or taken name |
| `GET /api/v2/boards/{id}` | the board as the operator sees it (`BoardView`, below) |
| `GET /api/v2/boards/{id}/flow` | the session's flow tree (`FlowView`, below) |
| `GET /api/v2/boards/{id}/events?after=SEQ&wait=SECS` | `{"events", "last_seq", "reset"?}`: events with `seq > after` |
| `GET /api/v2/changes?cursor=C&wait=SECS` | `ChangeFeed`: what changed on any served board since `cursor`, in one long-poll (below) |
| `GET /api/v2/stream?cursor=C` | the same answers pushed as server-sent events on one open response (below) |
| `POST /api/v2/boards/{id}/actions` | append one operator event (body: an event without `seq`, `ts`, `by`); returns the written event |

Any other path under `/api/` (including the unversioned `/api/boards`) gets
`404` with the version this server speaks.

### Board summaries and archiving

```json
{"board": {"id": "…", "name": "main", "project": "todai"},
 "waiting": 2, "asked": 1, "last": 1794258201740, "last_agent": 1794258201740,
 "archived": false, "stale": false}
```

`siblings` creates next to an existing board because clients never see
paths: a token holder can only add empty boards, with plain names, to
folders that already hold a served board. An agent there then runs
`todai attach NAME`.

`waiting` counts pending decisions and open todos, `asked` elaborations
waiting for an agent. `last` is the newest event in Unix ms (the file's age
if it has none), `last_agent` the newest agent event. `stale`: nothing
waits and no one wrote for a week. While the operator is away on a
board, its row also has `"away"`: Unix ms since when (todai 0.11).
These routes and types came in
todai 0.7 without bumping the API version: they are additions, and no
existing response changed.

Archiving moves the file, and a board's id is a hash of its path, so the
board gets a new id; the old one answers `404` afterwards. There is
deliberately no delete: any token holder may archive, which is reversible.
The window and the TUI can also delete, into the trash of the machine they
run on.

### Board view

```json
{
  "board": {"id": "51c50ece8bf66d5b", "name": "board", "project": "todai"},
  "last_seq": 9,
  "decisions": [{"id": "d1", "title": "A?", "context": null, "options": ["x"], "status": "resolved", "resolution": "x"}],
  "todos": [{"id": "t1", "title": "Do", "context": null, "done": true, "note": "ok"}],
  "elaborations": [{"rid": "r1", "target": "d1", "selection": "A", "note": null, "parent": null, "answer": "**A** is…"}]
}
```

While the operator is away, the view also has `"away"`: Unix ms since
when. A decision an agent answered while the operator was away also has

```json
"assumed": {"text": "steak", "after": [], "changed": false},
"affects": ["d3", "d4"],
"changed_under": []
```

It stays `pending` until the operator resolves it (the audit). `after`:
the decisions whose answer led to this question. `affects`: decisions
assumed on top of this one, transitively. `changed`: resolved with an
answer other than the assumed one; `changed_under` lists those changed
decisions it was (transitively) assumed on top of: it may no longer
apply. To go away or come back, post `{"type": "away", "on": true}` (or
`false`) to each board. These fields came in todai 0.11 without bumping
the API version: they are additions, present only when they say
something (`affects` and `changed_under` only when non-empty), so a
board that never used away looks exactly as before.

`status` is `pending`, `resolved` or `withdrawn`; `resolution` is set only
when resolved. Trashed items are left out. Elaborations with the same root
(follow `parent`) form a thread; `answer` is markdown, `null` until the agent
answers. To follow changes from here, long-poll `events` with
`after=last_seq`.

A registered board whose file is deleted while the server runs is left out
of `GET /api/v2/boards` and gets `404` on its routes; it stays registered, so
it comes back if the file does (an agent attaching with the same name).
Startup and `todai-server prune` forget it for good.

Board ids are 16 hex digits of a hash of the board's path. They are the only
way to name a board, so a client can never reach a file that wasn't
registered.

Responses never include a board's path, so a token holder doesn't learn the
server's directory layout. `name` is the file name without `.jsonl`, and
`project` tells same-named boards apart: the folder holding `.agents/todai/`
for a board in a project (`~/code/todai/.agents/todai/main.jsonl` →
`todai`), else the folder the file is in. On the server machine,
`todai-server boards` shows full paths.

API v1 (todai 0.4.0) returned `path` instead of `project`. A window and a
server that speak different versions refuse each other with a message
naming both.

### Flow view

```json
{"board": {"id": "…", "name": "main", "project": "todai"}, "last_seq": 31,
 "current": "f6",
 "nodes": [{"id": "f1", "title": "Webhook delivery", "parent": null,
            "summary": "markdown", "links": ["d1"], "pointers": ["feature/webhooks"],
            "status": "active", "status_by": "agent", "status_note": null, "ts": 1796…}]}
```

Nodes come in the order they were added, so a parent precedes its
children. `status` is `active`, `parked`, `done` or `dropped`; the active
nodes form one path from a root, and `current` is its deepest node, what is
being done now. `links` are decision and todo ids, which may have been
removed from the board since. Added in todai 0.9 without an API version
bump; older servers answer `404`. Boards with flow events can't be read by
todai before 0.9 at all: an older window or TUI shows an error for such a
board, local or remote. Update every frontend with the server.

### Following a board

Ask for `events?after=0` once and fold the result (or start from the board
view's `last_seq`), then loop on
`events?after=LAST_SEQ&wait=25`. The server answers as soon as the board
changes, or with an empty list when the wait (at most 60 s) runs out. If
`reset` is `true`, the file was replaced: drop what you have and fold the
returned events from scratch. The desktop window does exactly this
(`crates/todai-client/src/tab.rs`).

### Following a whole server

`GET /api/v2/changes` is one long-poll for every served board, for clients
that follow a server rather than one board (the board list, an inbox across
boards, opening boards as they are registered).

```json
{"cursor": "…",
 "boards": [{"board": {"id": "…", "name": "main", "project": "todai"},
             "last_seq": 12, "events": [ … ], "new": true, "reset": true}],
 "removed": ["…"]}
```

Without `cursor` it answers at once with a baseline: every served board as
`new`, without events. Pass the returned `cursor` (opaque) back, with
`wait` up to 60: the server answers as soon as a board gets events (just
those after the cursor), a board is served that wasn't (`new`, no events:
fetch it), or one stops being served (`removed`: forgotten, archived, its
file deleted). `reset` means the file was replaced and `events` is all of
it. When the wait runs out the answer is empty with the same cursor. A
malformed cursor gets `400`: start over without one. Added in todai 0.8
without an API version bump; older servers answer `404`.

`GET /api/v2/stream` pushes the same answers instead: one response that
stays open, `text/event-stream`, each answer as `event: changes` with the
`ChangeFeed` JSON as `data:` (the first is a baseline unless you pass a
`cursor`), and a `: still here` comment every 20 s. Reconnect with the
last cursor if it drops. It needs the `Authorization` header like every
route, so browsers read it with `fetch`, not `EventSource`. The web app
uses it and falls back to long-polling `/changes` when nothing arrives
within 10 s (a proxy that buffers responses). Each open stream holds one of
the 64 request threads.

### Posting actions

```sh
curl -H "Authorization: Bearer $TOKEN" -d '{"type":"decision.resolve","id":"d1","text":"yes"}' \
  http://127.0.0.1:7341/api/v2/boards/$ID/actions
```

With an operator token (the main token or a device token) only operator
event types are accepted (`decision.resolve`, `decision.reopen`,
`todo.done`, `todo.undone`, `elab.request`, `item.trash`); with an agent
token (`device add NAME --agent`) only agent types (`decision.add`,
`todo.add`, `decision.withdraw`, `elab.add`, `ack`, `flow.add`,
`flow.update`). `flow.status` is accepted from both. The other kind gets
`403`. The server assigns new ids (`id` of `decision.add` / `todo.add` /
`flow.add`, `rid` of `elab.request`), whatever the body says; read them from the
returned event. An action the board's rules refuse (unknown
id, resolving a withdrawn decision, ...) gets `422` and is not written.

## Limits

- One thread per request, at most 64 in flight (long-polls included); more
  get `503`.
- Request bodies up to 1 MB.
- An address that sends 20 wrong (or missing) tokens within 10 minutes is
  locked out for a minute (`429` for every versioned route, right token or
  not), doubling with each lockout up to an hour; a right token resets it.
  Behind a reverse proxy on the same machine every client is `127.0.0.1`,
  so one client guessing locks out all of them: there, let the proxy limit.
- No TLS or CORS in-process: the server itself speaks plain HTTP (see
  "Reach it from another machine" for HTTPS in front of it).
- The web app's files are served without a token; they hold no data.
