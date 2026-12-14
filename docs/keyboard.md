# Keyboard and mouse

todai has two input modes. Switch with `Ctrl+Shift+M` or the `vim` / `mouse`
button; the choice is saved.

- **vim** (default): single-key commands below are on.
- **mouse**: single-key commands are off, so stray letters do nothing.
  Everything else (clicks, `Ctrl` shortcuts, `Enter` to submit) is the same.

The mouse works in both modes. `?` or `F1` shows this reference in the window.
The status bar shows the current state: `NORMAL`, `INSERT`, `VISUAL`,
`ELABORATE`, or `MOUSE`.

## Normal mode

| Keys | Action |
|---|---|
| `j` `k` · `↓` `↑` | next / previous row (section headers are rows too) |
| `gg` · `G` | first / last row |
| `[` · `]` | previous / next section |
| `Ctrl+d` · `Ctrl+u` | 5 rows down / up |
| `h` · `←` | go to the section header; on a header, collapse it; in the elaborations column, back to the left |
| `l` · `→` | on a header, expand it; on an item, jump to its elaborations column |
| `Enter` · `i` · `a` | answer the item (decision resolution or todo note); toggle a section; on an elaboration, jump to its item |
| `1`–`9` | pick option N into the answer, then `Enter` submits |
| `x` | todo done ↔ not done; reopen a resolved decision |
| `space` | select / unselect an item or an elaboration (multi-select) |
| `d` | remove the selected finished items and elaborations, or the one under the cursor, from the board (asks first); pending items stay; removing an unanswered elaboration cancels it |
| `Esc` | clear the selection |
| `o` · `za` | on an item or elaboration thread: expand / collapse it (`zo` / `zc` too); a collapsed item shows only its title |
| `zR` · `zM` | expand / collapse the selected items and elaborations, or all of them when nothing is selected; ones already in that state stay |
| `K` | zoom: open the item or elaboration thread under the cursor in the overlay |
| `f` | flow: the session's activities as a tree (also `Ctrl+Shift+F` and **Flow** in the top bar) |
| `e` | elaborate on the whole item; on a thread, follow up on its newest answer |
| `v` · `V` | select text in the item (visual mode) / select all of it |
| `za` · `space` | on a section header: toggle the section (`zo` open, `zc` close) |
| `gt` · `gT` | next / previous tab |
| `gb` | the board list (also `Ctrl+O`) |
| `gA` | away / back on every open board: agents assume answers instead of waiting, for you to audit when back (also `Ctrl+Shift+A` and **Away** in the top bar) |

## Visual mode (selecting text)

Starts with the caret at the beginning of the item's text and no selection,
like moving the cursor in vim before pressing `v`.

| Keys | Action |
|---|---|
| `h` `l` · `w` `b` `e` | move by character / word |
| `0` `^` `$` | line start / first non-blank / line end |
| `j` `k` | move by wrapped row |
| `gg` `G` | start / end of the text |
| `v` | set the selection anchor here (again: drop it) |
| `o` | swap the selection ends |
| `y` | copy the selection (the whole text if none) and leave visual mode |
| `Enter` | elaborate on the selection (on the word under the caret if none) |
| `Esc` | cancel |

## Zoom (overlay)

A large panel over the dimmed board for reading an item (title, status,
context as markdown, options, its elaboration threads) or a long thread. It owns the
keyboard while open; arrows, PageUp/PageDown, Home/End and `Esc` also work in
mouse mode.

| Keys | Action |
|---|---|
| `j` `k` · `Down` `Up` | scroll |
| `Ctrl+d` · `Ctrl+u` · `PageDown` · `PageUp` | scroll a page |
| `gg` · `G` · `Home` · `End` | top / bottom |
| `n` · `p` | next / previous item (as the left column lists them) or thread |
| `e` | elaborate on the item / follow up on the thread's newest answer |
| `Esc` · `q` | close (clicking outside closes too) |

## Flow (overlay)

The session's activities as a tree: what the agent is doing (the **now**
node and the active path above it), what was set aside (**parked**, amber),
done and dropped. Agents add a node each time you choose what to work on
(`todai flow add`). The selected node's details sit beside the tree: where
it sits, its status, the agent's summary, the board items it links and its
pointers (files, branches, commits). The **Flow** button says how many
activities are parked; a folded node shows how many parked ones it hides.
It owns the keyboard while open; arrows, `Enter`, Home/End and `Esc` also
work in mouse mode, and the buttons do the rest.

| Keys | Action |
|---|---|
| `j` `k` · `Down` `Up` · `gg` `G` | move |
| `h` · `Left` | fold the node, or go to its parent |
| `l` · `Right` | unfold the node, or go to its first child |
| `Enter` · `o` · `space` | fold / unfold |
| `1`–`9` | open the Nth linked item in the zoom overlay; `Esc` comes back to the tree, and closing the tree leaves the board's cursor on that item |
| `a` · `p` · `x` · `X` | switch to it (active) / park / done / drop; the agent is told |
| `c` | jump to what is being done now |
| `Esc` · `q` · `f` | close (clicking outside closes too) |

Click a node to select it, its triangle (or double-click) to fold it.

## Typing

Answer fields, todo notes and the elaboration message:

| Keys | Action |
|---|---|
| `Enter` | submit |
| `Shift+Enter` | newline |
| `Esc` | stop typing (the draft is kept); cancels an elaboration message |

## Anywhere

| Keys | Action |
|---|---|
| `?` · `F1` | cheatsheet |
| `Ctrl+Shift+M` | vim ↔ mouse mode |
| `Ctrl+Shift+L` | dark ↔ light theme |
| `Ctrl+Tab` · `Ctrl+Shift+Tab` · `Ctrl+1`–`9` | switch tab |
| `Ctrl+W` | close the tab (also its `×`); asks first if items wait for you or you started an answer |
| `Ctrl+O` | the board list (also `gb`, and **Boards** in the top bar) |
| `Ctrl+Shift+F` | the flow tree (also `f`, and **Flow** in the top bar) |
| `Ctrl+Shift+A` | away / back (also `gA`, and **Away** in the top bar) |
| `Ctrl+Q` | close the window, after confirming (`Enter`/`y`, `Esc`/`n`); closing it from the compositor asks too; tabs are restored next time |
| `Ctrl +` · `Ctrl -` | zoom; also moves the two-column breakpoint |

## Board list

Every tracked board, grouped by project: the boards todai opened or an
agent attached (boards never opened through todai aren't listed), plus
the boards of every server you saved a token for (`todai open --server URL
--token T`), shown as `project @ host` and fetched in the background; a
server that can't be reached gets a one-line note. Each row
shows what waits for you, elaborations you asked for, last activity, and
`open` / `stale` / `archived` badges. A board is **stale** when nothing
waits on it and no agent wrote for 7 days. It owns the keyboard while open.

| Keys | Action |
|---|---|
| `j` `k` · `Down` `Up` · `gg` `G` | move |
| `Enter` · click the name | open the board (or switch to its tab) |
| `space` · checkbox | mark (actions apply to marked boards, else the one under the cursor) |
| `/` | filter by name or project; in mouse mode just type. `Enter` keeps it, `Esc` clears it |
| `a` | archive (moves the file to `.agents/todai/archive/`); on an archived board, unarchive |
| `d` | delete: moves the file to the trash, after asking (local boards only: servers only archive) |
| `n` | new empty board in the selected board's project (on its server, for a server's board); type a name, `Enter`. The agent then runs `todai attach NAME` |
| `c` | add a todai server (also **Add server**): type its address, `Tab` or `Enter`, paste the token, `Enter`. Its boards open as background tabs and new ones follow, like `todai open --server URL --token T`; the token is saved |
| `S` | archive every stale board, after asking |
| `.` | show / hide archived boards |
| `s` | sort by project / by last activity |
| `Esc` · `q` · `Ctrl+O` | clear the filter, then the marks, then close |

## Mouse

- Click any card to put the cursor there; click fields and buttons as usual.
- **Elaborate on part of an item:** drag-select text in its title or context,
  then press `Enter`, right-click → *Elaborate on selection*, or click
  **Elaborate**. With no selection, those act on the whole item.
- **Follow up** on an answered elaboration asks about the answer, in the same
  thread. Selecting text in a thread (`v`) and pressing `Enter` follows up on
  the turn that holds it. Each thread is one card, oldest turn first.
- Section headers toggle on click.
- **Select** items or elaborations with their checkboxes (or **Select
  all** in Done). Shift-click a checkbox to select everything between it
  and the last one you clicked, within Pending, Done or the elaborations.
- **Fold** an item card with its **-** / **+** toggle; a collapsed card
  shows only its title (click it to expand).
- While anything is selected, an **action bar** at the bottom offers
  **Expand** / **Collapse** for everything selected (already expanded or
  collapsed ones stay so), **🗑 Delete** (asks first; only finished items
  and elaborations, pending ones stay), and **Deselect all**.
- **Zoom** on an item card opens the item in the overlay, with **Prev** /
  **Next**, **Elaborate** and **×**.
- **Away** in the top bar tells the agents on every open board that you
  are away: they stop waiting and assume answers instead. Back (**I'm
  back**), the decisions they assumed wait at the top of Pending under
  **Audit**, each under the decision it depends on, saying what was
  assumed, what it depends on and what changing it affects. **Keep**
  accepts the agent's answer; any other answer goes back to the agent as
  a change to rework.
- **Elaborations** fold: **more** / **less**, or click a collapsed preview.
  **Zoom** (or double-click the card) opens one in the overlay, with
  **Prev** / **Next**, **Follow up** and **×**.

## Layout

- Left: an accordion with **Pending** (decisions, then todos) and **Done**
  (resolved decisions, withdrawn ones struck through, finished todos).
- Right: **Elaborations**, once the window fits about 120 characters of body
  text. Narrower windows show them as an accordion section on the left.
- Elaborations collapse to a two-line preview. By default an answer stays
  open while it is the newest one or its item is still pending, and
  unanswered requests are always open; your own expand / collapse wins.

## Terminal (todai-tui)

`todai-tui` uses the same keymap (the code is shared), with these
differences, because terminals can't send some chords:

| Window | Terminal |
|---|---|
| `Ctrl+Tab` · `Ctrl+Shift+Tab` · `Ctrl+1`–`9` | `gt` · `gT` · `Alt+1`–`9` |
| `Shift+Enter` (newline while typing) | `Alt+Enter` or `Ctrl+J`; `Shift+Enter` where the terminal supports the kitty keyboard protocol |
| `Ctrl+Q` (quit, asks first) | `Ctrl+Q`, `Ctrl+C`, or `q` in normal mode |
| `Ctrl+Shift+M` (vim / mouse) | none: always vim keys; the mouse works too |
| `Ctrl+Shift+L` (theme) | none: the terminal's own colours |
| `Ctrl +` · `Ctrl -` (zoom) | none: elaborations get their own column at 120 columns |
| `Ctrl+Shift+F` · **Flow** button (flow tree) | `f`; the tree and details sit side by side from 90 columns |
| `Ctrl+Shift+A` · **Away** button | `gA`; the status line shows `AWAY` |

While typing: `Ctrl+A` / `Ctrl+E` line start / end, `Ctrl+U` delete to line
start, `Ctrl+W` or `Alt+Backspace` delete a word (so `Ctrl+W` closes the tab
only when you aren't typing). Pasting works as one insertion.

The board list works the same; the mouse wheel moves its cursor and a click
on a row opens that board.

Mouse: the wheel scrolls the column under it (or the zoom overlay); a click
puts the cursor on a card, toggles a section header, picks an option (and
starts typing), ticks a checkbox (shift-click for a range), or folds an
elaboration (click its id). Clicking the cursor card again starts typing
its answer. Text selection for elaborating is `v` only; hold `Shift` to
select with your terminal as usual.

`y` in visual mode copies through the terminal (OSC 52), so it reaches your
clipboard over SSH too. In tmux, enable it with `set -g set-clipboard on`;
a terminal without OSC 52 support ignores it.

## Web app

The web app served by `todai-server` has a smaller set of its own (`j`/`k`,
`Enter`, `1`–`9`, `e`, ...), listed in [server.md](server.md#web-app) and
behind `?` in the app.
