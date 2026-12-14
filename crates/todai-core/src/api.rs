//! Wire types of the todai server's HTTP API, shared by the server and its
//! clients. The endpoints are documented in `docs/server.md`.
//!
//! These types are the contract, not the internal `store` types: a refactor
//! of `State` must not change what clients see. The views below are built
//! from `State` in one place ([`BoardView::new`]); changing a field here is a
//! breaking change and needs a new [`API_VERSION`].

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::store::{DecisionStatus, Event, State};

/// Version of the routes under `/api/v{N}` and of the types in this module.
pub const API_VERSION: u32 = 2;

/// Prefix of every versioned route, e.g. `/api/v2/boards`.
pub fn prefix() -> String {
    format!("/api/v{API_VERSION}")
}

/// Where `todai-server` listens unless told otherwise.
pub const DEFAULT_LISTEN: &str = "127.0.0.1:7341";

/// Longest long-poll a client may ask for, in seconds.
pub const MAX_WAIT_SECS: u64 = 60;

/// `GET /api/health`: unversioned, so a client can check compatibility
/// before using anything else.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Health {
    /// The server's release, for display.
    pub version: String,
    /// The API it speaks; a client compares it with its own [`API_VERSION`].
    pub api: u32,
}

/// One registered board, as listed by `GET /api/v2/boards`. Never carries
/// the board's path: token holders don't get to see the server's directory
/// layout (API v1 did).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct BoardInfo {
    /// Opaque id used in URLs; see [`board_id`].
    pub id: String,
    /// The file name without `.jsonl`.
    pub name: String,
    /// The project the board belongs to, to tell same-named boards apart;
    /// see [`board_project`].
    pub project: String,
}

impl BoardInfo {
    pub fn new(path: &Path) -> BoardInfo {
        BoardInfo { id: board_id(path), name: board_name(path), project: board_project(path) }
    }
}

/// `POST /api/v2/boards`: start serving the board at `path` (absolute).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Register {
    pub path: PathBuf,
}

/// `GET /api/v2/summaries`: a served board with what the board list shows
/// about it. Added in todai 0.7 without a version bump: a new route, no
/// existing shape changed.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct BoardSummaryView {
    pub board: BoardInfo,
    /// Decisions and todos waiting for the operator.
    pub waiting: usize,
    /// Elaborations the operator asked for, not answered yet.
    pub asked: usize,
    /// Unix ms of the newest event (or the file's age, if it has none), and
    /// of the newest agent event (0 if none).
    pub last: u64,
    pub last_agent: u64,
    pub archived: bool,
    /// Nothing waits, and no one wrote for a week: a hint to archive.
    pub stale: bool,
    /// Unix ms since the operator is away on this board; absent while they
    /// are here.
    /// Added after v2 shipped: absent from older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub away: Option<u64>,
}

impl BoardSummaryView {
    pub fn new(path: &Path, now: u64) -> BoardSummaryView {
        let s = crate::boards::Summary::load(path);
        BoardSummaryView {
            board: BoardInfo::new(path),
            waiting: s.waiting,
            asked: s.asked,
            last: s.last,
            last_agent: s.last_agent,
            archived: crate::boards::is_archived(path),
            stale: s.is_stale(now),
            away: s.away,
        }
    }
}

/// `POST /api/v2/boards/{id}/siblings`: create an empty board `name` in the
/// same project as board `id` (an agent then runs `todai attach NAME`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct NewBoard {
    pub name: String,
}

/// `GET /api/v2/boards/{id}/events?after=SEQ&wait=SECS`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Events {
    /// Events with `seq > after`, in order.
    pub events: Vec<Event>,
    pub last_seq: u64,
    /// `after` was past the end of the log (the file was replaced): `events`
    /// is the whole log and the client must start over from it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reset: bool,
}

/// `GET /api/v2/changes?cursor=C&wait=SECS`: what changed on any served
/// board since `cursor`, in one long-poll. Added in todai 0.8 without a
/// version bump (a new route).
///
/// Without a cursor the answer comes at once and is a baseline: every
/// served board, `new`, with no events. Pass `cursor` back on the next call.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ChangeFeed {
    /// Opaque; hand it back as `cursor`. It encodes each board's last seq.
    pub cursor: String,
    /// Boards with new events, and boards served since the cursor.
    pub boards: Vec<BoardChange>,
    /// Ids of boards no longer served (forgotten, archived, file deleted).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct BoardChange {
    pub board: BoardInfo,
    pub last_seq: u64,
    /// Events after the cursor's seq for this board; empty when `new`
    /// (fetch the board or `events?after=0` for those).
    pub events: Vec<Event>,
    /// The board wasn't in the cursor: it was registered (or created,
    /// unarchived) since.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub new: bool,
    /// The file was replaced: `events` is the whole log; start over.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reset: bool,
}

/// The feed cursor: board id → last seq seen. Opaque to clients; encoded as
/// `id:seq` pairs joined by `,` (`-` for no boards).
pub fn encode_cursor(seqs: &std::collections::BTreeMap<String, u64>) -> String {
    if seqs.is_empty() {
        return "-".into();
    }
    seqs.iter().map(|(id, seq)| format!("{id}:{seq}")).collect::<Vec<_>>().join(",")
}

/// `None` for a malformed cursor.
pub fn decode_cursor(s: &str) -> Option<std::collections::BTreeMap<String, u64>> {
    if s == "-" {
        return Some(Default::default());
    }
    s.split(',')
        .map(|kv| {
            let (id, seq) = kv.split_once(':')?;
            (!id.is_empty() && id.bytes().all(|b| b.is_ascii_hexdigit())).then_some(())?;
            Some((id.to_owned(), seq.parse().ok()?))
        })
        .collect()
}

/// `GET /api/v2/boards/{id}`: the board as the operator sees it. Trashed
/// items are already gone; elaborations are in request order.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct BoardView {
    pub board: BoardInfo,
    /// Seq of the last event folded in; pass it as `after` to follow changes.
    pub last_seq: u64,
    pub decisions: Vec<DecisionView>,
    pub todos: Vec<TodoView>,
    pub elaborations: Vec<ElabView>,
    /// Unix ms since the operator is away; absent while they are here. Added after v2
    /// shipped, like every `#[serde(default)]` field here: absent from
    /// older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub away: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct DecisionView {
    pub id: String,
    pub title: String,
    pub context: Option<String>,
    /// Quick-pick answers; the operator may still answer anything.
    pub options: Vec<String>,
    pub status: DecisionState,
    /// The operator's answer, while `status` is `resolved`.
    pub resolution: Option<String>,
    /// The answer an agent assumed while the operator was away; the
    /// decision stays `pending` until the operator audits it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assumed: Option<AssumedView>,
    /// Decisions assumed on top of this one (transitively), which may no
    /// longer apply if its answer changes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub affects: Vec<String>,
    /// Decisions this one was assumed on top of (transitively) whose audit
    /// changed the agent's answer: it may no longer apply.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed_under: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct AssumedView {
    pub text: String,
    /// The decisions whose answer led to this question.
    pub after: Vec<String>,
    /// Resolved with a different answer than the one assumed.
    pub changed: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DecisionState {
    Pending,
    Resolved,
    Withdrawn,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct TodoView {
    pub id: String,
    pub title: String,
    pub context: Option<String>,
    pub done: bool,
    /// The operator's note when marking it done.
    pub note: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ElabView {
    pub rid: String,
    /// The decision or todo it is about.
    pub target: String,
    /// The text the operator selected.
    pub selection: String,
    pub note: Option<String>,
    /// The elaboration this one follows up on; `None` starts a thread.
    pub parent: Option<String>,
    /// The agent's answer as markdown, once there is one.
    pub answer: Option<String>,
}

impl BoardView {
    /// The only place internal state turns into API types.
    pub fn new(board: BoardInfo, s: &State) -> BoardView {
        let decisions = s
            .decisions
            .iter()
            .map(|d| {
                let (status, resolution) = match &d.status {
                    DecisionStatus::Pending => (DecisionState::Pending, None),
                    DecisionStatus::Resolved { text, .. } => (DecisionState::Resolved, Some(text.clone())),
                    DecisionStatus::Withdrawn => (DecisionState::Withdrawn, None),
                };
                DecisionView {
                    id: d.id.clone(),
                    title: d.title.clone(),
                    context: d.context.clone(),
                    options: d.options.clone(),
                    status,
                    resolution,
                    assumed: d.assumed.as_ref().map(|a| AssumedView {
                        text: a.text.clone(),
                        after: a.after.clone(),
                        changed: d.assumption_changed(),
                    }),
                    affects: s.dependents(&d.id).iter().map(|x| x.id.clone()).collect(),
                    changed_under: s.changed_under(&d.id).iter().map(|x| x.id.clone()).collect(),
                }
            })
            .collect();
        let todos = s
            .todos
            .iter()
            .map(|t| TodoView {
                id: t.id.clone(),
                title: t.title.clone(),
                context: t.context.clone(),
                done: t.done.is_some(),
                note: t.done.clone().flatten(),
            })
            .collect();
        let elaborations = s
            .elabs
            .iter()
            .map(|e| ElabView {
                rid: e.rid.clone(),
                target: e.target.clone(),
                selection: e.selection.clone(),
                note: e.note.clone(),
                parent: e.parent.clone(),
                answer: e.answer.clone(),
            })
            .collect();
        BoardView { board, last_seq: s.last_seq, decisions, todos, elaborations, away: s.away }
    }
}

/// `GET /api/v2/boards/{id}/flow`: the session's flow, the activities the
/// operator chose, as nodes in the order they were added (a parent always
/// comes before its children).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct FlowView {
    pub board: BoardInfo,
    pub last_seq: u64,
    /// The deepest active node: what is being done now.
    pub current: Option<String>,
    pub nodes: Vec<FlowNodeView>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct FlowNodeView {
    pub id: String,
    pub title: String,
    pub parent: Option<String>,
    /// Markdown, written by the agent.
    pub summary: Option<String>,
    /// Board items (decisions, todos) it links; some may have been removed.
    pub links: Vec<String>,
    /// Files, branches, commits.
    pub pointers: Vec<String>,
    /// `active`, `parked`, `done` or `dropped`.
    pub status: String,
    /// `agent` or `operator`: who set the status last.
    pub status_by: String,
    pub status_note: Option<String>,
    /// Unix ms when it was added.
    pub ts: u64,
}

impl FlowView {
    pub fn new(board: BoardInfo, s: &State) -> FlowView {
        let nodes = s
            .flows
            .iter()
            .map(|f| FlowNodeView {
                id: f.id.clone(),
                title: f.title.clone(),
                parent: f.parent.clone(),
                summary: f.summary.clone(),
                links: f.links.clone(),
                pointers: f.pointers.clone(),
                status: f.status.as_str().to_owned(),
                status_by: match f.status_by {
                    crate::store::Actor::Agent => "agent",
                    crate::store::Actor::Operator => "operator",
                }
                .to_owned(),
                status_note: f.status_note.clone(),
                ts: f.ts,
            })
            .collect();
        FlowView { board, last_seq: s.last_seq, current: crate::flow::current(s).map(|f| f.id.clone()), nodes }
    }
}

/// The body of every non-2xx reply.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ApiError {
    pub error: String,
}

/// A stable id for a board path: 16 hex digits of its FNV-1a hash. URLs carry
/// this instead of the path, so clients can never name arbitrary files.
pub fn board_id(path: &Path) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in path.as_os_str().as_encoded_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// The folder holding `.agents/todai/` for a board in a project, else the
/// folder the file is in (`/` for a file at the root).
pub fn board_project(path: &Path) -> String {
    let mut dir = path.parent().unwrap_or(path);
    // An archived board (`.agents/todai/archive/x.jsonl`) keeps its project.
    if dir.file_name().is_some_and(|d| d == crate::boards::ARCHIVE)
        && let Some(up) = dir.parent()
        && up.file_name().is_some_and(|t| t == "todai")
    {
        dir = up;
    }
    let root = match (dir.file_name(), dir.parent()) {
        (Some(t), Some(agents)) if t == "todai" && agents.file_name().is_some_and(|a| a == ".agents") => {
            agents.parent().unwrap_or(agents)
        }
        _ => dir,
    };
    root.file_name().map_or_else(|| root.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned())
}

pub fn board_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    name.strip_suffix(".jsonl").unwrap_or(&name).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Actor, Kind};

    #[test]
    fn board_view_covers_every_status() {
        let ev = |seq, by, kind| Event { seq, ts: 0, by, kind };
        let s = |s: &str| s.to_owned();
        let events = [
            ev(1, Actor::Agent, Kind::DecisionAdd { id: s("d1"), title: s("A?"), context: None, options: vec![s("x")] }),
            ev(2, Actor::Agent, Kind::DecisionAdd { id: s("d2"), title: s("B?"), context: Some(s("c")), options: vec![] }),
            ev(3, Actor::Agent, Kind::DecisionAdd { id: s("d3"), title: s("C?"), context: None, options: vec![] }),
            ev(4, Actor::Agent, Kind::TodoAdd { id: s("t1"), title: s("Do"), context: None }),
            ev(5, Actor::Operator, Kind::DecisionResolve { id: s("d1"), text: s("x") }),
            ev(6, Actor::Agent, Kind::DecisionWithdraw { id: s("d2") }),
            ev(7, Actor::Operator, Kind::TodoDone { id: s("t1"), note: Some(s("ok")) }),
            ev(8, Actor::Operator, Kind::ElabRequest { rid: s("r1"), target: s("d3"), selection: s("C"), note: None, parent: None }),
            ev(9, Actor::Agent, Kind::ElabAdd { rid: s("r1"), text_md: s("**C** is") }),
        ];
        let state = State::fold(&events).unwrap();
        let view = BoardView::new(BoardInfo::new(Path::new("/b.jsonl")), &state);
        let statuses: Vec<_> = view.decisions.iter().map(|d| (d.status, d.resolution.as_deref())).collect();
        assert_eq!(
            statuses,
            [(DecisionState::Resolved, Some("x")), (DecisionState::Withdrawn, None), (DecisionState::Pending, None)]
        );
        assert_eq!((view.todos[0].done, view.todos[0].note.as_deref()), (true, Some("ok")));
        assert_eq!(view.elaborations[0].answer.as_deref(), Some("**C** is"));
        assert_eq!(view.last_seq, 9);

        // The JSON shape clients rely on; a change here needs a new API_VERSION.
        let json = serde_json::to_value(&view.decisions[0]).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"id": "d1", "title": "A?", "context": null, "options": ["x"], "status": "resolved", "resolution": "x"})
        );
        let board = serde_json::to_value(&view.board).unwrap();
        assert_eq!(board, serde_json::json!({"id": board_id(Path::new("/b.jsonl")), "name": "b", "project": "/"}));
        let back: BoardView = serde_json::from_value(serde_json::to_value(&view).unwrap()).unwrap();
        assert_eq!(back, view);
    }

    #[test]
    fn cursors_round_trip_and_refuse_junk() {
        let m: std::collections::BTreeMap<String, u64> = [("ab12".to_owned(), 3), ("cd".to_owned(), 0)].into();
        assert_eq!(encode_cursor(&m), "ab12:3,cd:0");
        assert_eq!(decode_cursor(&encode_cursor(&m)), Some(m));
        assert_eq!(decode_cursor("-"), Some(Default::default()));
        for bad in ["", "x", "ab:", "zz:1", "ab:1,", "ab:-1"] {
            assert_eq!(decode_cursor(bad), None, "{bad}");
        }
    }

    #[test]
    fn board_id_is_stable() {
        // Changing the hash would orphan every remote tab saved in a session.
        assert_eq!(board_id(Path::new("/a/b.jsonl")), board_id(Path::new("/a/b.jsonl")));
        assert_ne!(board_id(Path::new("/a/b.jsonl")), board_id(Path::new("/a/c.jsonl")));
        assert_eq!(board_id(Path::new("")), "cbf29ce484222325");
        assert_eq!(board_name(Path::new("/x/.agents/todai/board.jsonl")), "board");
    }

    #[test]
    fn project_names_the_folder_not_the_path() {
        let p = |s: &str| board_project(Path::new(s));
        assert_eq!(p("/home/u/code/todai/.agents/todai/main.jsonl"), "todai");
        assert_eq!(p("/home/u/notes/plan.jsonl"), "notes");
        assert_eq!(p("/srv/todai/x.jsonl"), "todai", "a folder named todai outside .agents is just a folder");
        assert_eq!(p("/x.jsonl"), "/");
        assert_eq!(p("/home/u/code/todai/.agents/todai/archive/old.jsonl"), "todai", "archived boards keep it");
        assert_eq!(p("/home/u/archive/x.jsonl"), "archive", "a folder named archive elsewhere is just a folder");
    }
}
