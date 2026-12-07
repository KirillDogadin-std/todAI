# 💀 todai

A small native board where your coding agent puts **decisions it needs from
you** and **things only you can do by hand**, so they stop scrolling past in
chat. You answer in the window; the agent picks the answers up without being
interrupted.

![The board: pending decisions and todos on the left, the agent's elaborations on the right](docs/screenshots/board.png)

- **Native and light:** Rust + egui, one ~10 MB binary, ~40–55 MB of memory (PSS).
- **Keyboard first, mouse friendly:** vim-style navigation, a selection mode
  for asking "what does *this* part mean?", and a mouse mode with no
  single-key surprises.
- **Agent agnostic and opt-in:** works with Claude Code, pi, Codex, OpenCode,
  or anything with a shell. Nothing is installed or active until you ask.
- **Plain data:** each board is an append-only JSONL file you can read, grep,
  or commit.
- **In a terminal too:** `todai-tui` is the same board and keys in a
  terminal (~3 MB binary, ~9 MB of memory), for SSH sessions and machines
  without a GL stack.
- **Answer from elsewhere:** an optional headless server shares boards over
  HTTP with the window on another machine, and serves a web app for your
  phone, paired with a QR code ([docs/server.md](docs/server.md)).

## Install

**Prebuilt (Linux x86_64, glibc 2.30+):** download `todai-*-x86_64-linux-gnu.tar.gz` (releases may also carry `aarch64-linux-gnu` and `aarch64-apple-darwin` builds)
from [Releases](../../releases), then

```sh
tar xzf todai-*-x86_64-linux-gnu.tar.gz
install -m755 todai-*/todai ~/.local/bin/
install -m755 todai-*/todai-tui ~/.local/bin/   # optional: the terminal board
```

**From source** (stable Rust; the repo pins `stable`):

```sh
git clone https://github.com/KirillDogadin-std/todAI && cd todAI
cargo install --path .
cargo install --path crates/todai-tui   # optional: the terminal board
```

Runs on Wayland and X11. It needs a GL driver at runtime, plus `notify-send`
if you want desktop notifications.

## Use it with your agent

```sh
todai setup
```

Choose your agents and where to install (this project only, or every project).
Setup lists every file it will write or change and asks first.
`todai setup --remove` undoes exactly that.

Then, in a session, tell your agent **"use todai"**. It runs `todai attach`,
which creates `.agents/todai/board.jsonl` at the repo root and opens the window, and
from then on sends its questions and manual steps to the board.

| Agent | What setup installs | How your answers reach the agent |
|---|---|---|
| Claude Code | a skill and two hooks | injected after its next tool call; it cannot finish while answers are unread |
| pi | a skill and an extension | steers the running agent, or starts a turn when it is idle |
| Codex, OpenCode, others | a skill in `.agents/skills` | the agent checks `todai inbox` between steps, `todai wait` when blocked |

No setup at all? Any agent with a shell can use todai: tell it to run
`todai guide`. Details: [docs/agents.md](docs/agents.md).

## Use the board

```sh
todai FILE              # open a board (a new tab if the window is already open)
todai                   # raise the window, or reopen last session's tabs
examples/demo.sh        # a populated demo board to play with
```

| | |
|---|---|
| Answer a decision | type in its field (or press `1`–`9` for an option), `Enter` |
| Finish a todo | **Done**, or `x`; add an optional note for the agent |
| Ask what something means | select the text (mouse, or `v`), then `Enter` / right-click / **Elaborate**; add a message |
| Read a long item or answer | **Zoom** on the item or elaboration (double-click an elaboration), or `K`: a large overlay over the dimmed board |
| Change your mind | **Reopen** a decision or **Undo** a todo in *Done* |
| Clean up | select finished items or elaborations (checkbox, shift-click for a range, or `space`), then **🗑 Delete** in the action bar (or `d`) |

Prefer a terminal? Run `todai-tui` instead of the window: same board, same
keys ([differences](docs/keyboard.md#terminal-todai-tui)). While it runs,
boards your agents attach open as tabs in it (unless the window is already
running). To make `todai attach` never start the window, set
`"frontend": "tui"` in `~/.config/todai/config.json`.

When the window isn't focused, new posts from the agent show up as a desktop
notification. The window shows *Pending* and *Done* as collapsible sections; elaborations
get their own column when the window is wide enough. `?` shows every key.
Full reference: [docs/keyboard.md](docs/keyboard.md).

| Zoom on a long elaboration | Light theme, *Done* expanded |
|---|---|
| ![Zoom overlay over the dimmed board](docs/screenshots/zoom.png) | ![Light theme with resolved, withdrawn and finished items](docs/screenshots/light.png) |

Screenshots show `examples/demo.sh`.

## Commands

| | |
|---|---|
| `todai open [FILE...]` | open boards in the window (`--foreground` to run attached) |
| `todai tabs` | list open tabs |
| `todai-tui [FILE...]` | the board in a terminal; `--server URL [--token T] [BOARD...]` for a server's boards |
| `todai open --server URL [--token T] [BOARD...]` | open boards from a todai server |
| `todai serve` / `todai-server` | serve boards over HTTP ([docs/server.md](docs/server.md)) |
| `todai setup` | install agent integrations (`--agent`, `--scope`, `--dry-run`, `--remove`) |
| `todai attach [NAME]` | *agent*: start using `.agents/todai/NAME.jsonl` and print its path |
| `todai guide` | *agent*: print the protocol |
| `todai add-decision BOARD TITLE [-c CONTEXT] [-o OPTION]...` | *agent*: ask |
| `todai add-todo BOARD TITLE [-c CONTEXT]` | *agent*: hand over a manual step |
| `todai inbox BOARD` / `todai wait BOARD` | *agent*: read new answers / block until there are some |
| `todai elaborate BOARD rN [TEXT\|-]` | *agent*: answer an elaboration request |
| `todai withdraw BOARD dN` | *agent*: drop a decision |
| `todai flow add\|update\|status BOARD ...` | *agent*: record the session's flow, the activities the operator chose, as a tree (`f` in the window) |
| `todai show BOARD [--json]` | print the board |
| `todai memory add`, `find`, `show`, `keys` | decision memory, early ([docs/memory.md](docs/memory.md)) |
| `todai resolve`, `reopen`, `done`, `undone`, `ask`, `trash` | the operator's actions, from a shell |

## Files

| Path | What |
|---|---|
| `.agents/todai/NAME.jsonl` | a board (one per workflow); gitignore it or commit it as a decision record |
| `.agents/skills/todai/` | the skill, if installed for the project (linked from `.claude/skills/todai` for Claude Code) |
| `~/.config/todai/config.json` | theme, input mode, and `frontend` (`window`, or `tui` to never start the window) |
| `~/.local/state/todai/` | open tabs, setup records, hook state, window log, saved server tokens |
| `~/.local/state/todai/server/` | the server's token, registered boards and address |
| `$XDG_RUNTIME_DIR/todai.sock` | the running window's socket |

## Docs

- [docs/agents.md](docs/agents.md): how agent integration works, per agent
- [docs/keyboard.md](docs/keyboard.md): every key and mouse action
- [docs/board-format.md](docs/board-format.md): the event log
- [docs/server.md](docs/server.md): the headless server and its HTTP API
- [docs/architecture.md](docs/architecture.md): how the code fits together

## License

[Apache-2.0](LICENSE)
