//! The API end to end over real HTTP on a loopback port.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use todai_core::api::{API_VERSION, BoardInfo, BoardView, DecisionState, Events, Health, board_id};
use todai_core::store::{Actor, Kind, Log};

use super::*;

struct Fixture {
    server: Handle,
    log: Log,
    dir: tempfile::TempDir,
    agent: ureq::Agent,
}

impl Fixture {
    fn new() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let log = Log::new(dir.path().join("b.jsonl"));
        log.append(Actor::Agent, |_| {
            Ok(Kind::DecisionAdd { id: "d1".into(), title: "Ship?".into(), context: None, options: vec![] })
        })
        .unwrap();
        let cfg = Config { listen: "127.0.0.1:0".into(), dir: dir.path().join("server"), boards: vec![log.path().into()] };
        let server = Server::bind(&cfg).unwrap().spawn();
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(10)))
            .build()
            .into();
        Fixture { server, log, dir, agent }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.server.addr)
    }

    fn auth(&self) -> String {
        format!("Bearer {}", self.server.token)
    }

    fn get(&self, path: &str) -> (u16, Value) {
        let mut r = self.agent.get(self.url(path)).header("Authorization", self.auth()).call().unwrap();
        (r.status().as_u16(), r.body_mut().read_json().unwrap_or(Value::Null))
    }

    fn post(&self, path: &str, body: Value) -> (u16, Value) {
        let mut r = self.agent.post(self.url(path)).header("Authorization", self.auth()).send_json(body).unwrap();
        (r.status().as_u16(), r.body_mut().read_json().unwrap_or(Value::Null))
    }

    fn id(&self) -> String {
        board_id(self.log.path())
    }
}

#[test]
fn token_is_required_except_for_health() {
    let f = Fixture::new();
    let mut r = f.agent.get(f.url("/api/health")).call().unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.body_mut().read_json::<Health>().unwrap().api, API_VERSION);
    let r = f.agent.get(f.url("/api/v2/boards")).call().unwrap();
    assert_eq!(r.status(), 401);
    let r = f.agent.get(f.url("/api/v2/boards")).header("Authorization", "Bearer nope").call().unwrap();
    assert_eq!(r.status(), 401);
    assert_eq!(f.get("/api/v2/boards").0, 200);
}

#[test]
fn web_app_is_served_without_a_token() {
    let f = Fixture::new();
    let mut r = f.agent.get(f.url("/")).call().unwrap();
    assert_eq!(r.status(), 200);
    let csp = r.headers().get("Content-Security-Policy").expect("CSP on the page").to_str().unwrap().to_owned();
    assert!(csp.contains("script-src 'self'") && !csp.contains("unsafe"), "{csp}");
    assert!(r.body_mut().read_to_string().unwrap().contains("/app.js"));
    assert!(csp.contains("worker-src 'self'"), "the service worker may load: {csp}");
    for (path, ctype) in [
        ("/app.js", "text/javascript"),
        ("/markdown.js", "text/javascript"),
        ("/flow.js", "text/javascript"),
        ("/sw.js", "text/javascript"),
        ("/app.css", "text/css"),
        ("/manifest.webmanifest", "application/manifest+json"),
        ("/icon-192.png", "image/png"),
        ("/icon-512.png", "image/png"),
    ] {
        let r = f.agent.get(f.url(path)).call().unwrap();
        assert_eq!(r.status(), 200, "{path}");
        assert!(r.headers().get("Content-Type").unwrap().to_str().unwrap().starts_with(ctype), "{path}");
    }
    assert_eq!(f.agent.get(f.url("/nope")).call().unwrap().status(), 404);
    assert_eq!(f.agent.get(f.url("/api/v2/boards")).call().unwrap().status(), 401, "data still needs the token");
}

#[test]
fn pair_url_keeps_the_token_out_of_the_request() {
    assert_eq!(pair_url("http://box:7341/", "ab12"), "http://box:7341/#token=ab12");
}

#[test]
fn unversioned_and_unknown_versions_are_refused() {
    let f = Fixture::new();
    let (status, err) = f.get("/api/boards");
    assert_eq!(status, 404);
    assert!(err["error"].as_str().unwrap().contains("/api/v2"), "{err}");
    assert_eq!(f.get("/api/v1/boards").0, 404, "v1 is gone");
    assert_eq!(f.get("/api/v3/boards").0, 404);
}

#[test]
fn token_and_registry_persist() {
    let f = Fixture::new();
    let dir = f.dir.path().join("server");
    assert_eq!(registry::load_token(&dir).unwrap(), f.server.token);
    let mode = std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(dir.join("token")).unwrap().permissions());
    assert_eq!(mode & 0o777, 0o600);
    assert_eq!(Registry::load(&dir).unwrap().list(), vec![Board::new(f.log.path().into())]);
    assert_eq!(local(&dir).unwrap(), (f.server.addr, f.server.token.clone()));
}

#[test]
fn lists_and_reads_boards() {
    let f = Fixture::new();
    let (status, boards) = f.get("/api/v2/boards");
    assert_eq!(status, 200);
    let tmp = f.dir.path().to_string_lossy().into_owned();
    assert!(!boards.to_string().contains(&tmp), "no server paths in responses: {boards}");
    let boards: Vec<BoardInfo> = serde_json::from_value(boards).unwrap();
    assert_eq!(boards, vec![BoardInfo::new(f.log.path())]);

    // Parsed into the contract types, so a shape change fails here first.
    let (status, board) = f.get(&format!("/api/v2/boards/{}", f.id()));
    assert_eq!(status, 200);
    let board: BoardView = serde_json::from_value(board).unwrap();
    assert_eq!(board.board.name, "b");
    assert_eq!((board.decisions[0].title.as_str(), board.decisions[0].status), ("Ship?", DecisionState::Pending));
    assert_eq!(board.last_seq, 1);

    assert_eq!(f.get("/api/v2/boards/0000000000000000").0, 404);
    assert_eq!(f.get("/api/nope").0, 404);
}

#[test]
fn events_after_seq() {
    let f = Fixture::new();
    let (_, all) = f.get(&format!("/api/v2/boards/{}/events", f.id()));
    let all: Events = serde_json::from_value(all).unwrap();
    assert_eq!((all.events.len(), all.last_seq, all.reset), (1, 1, false));

    let (_, none) = f.get(&format!("/api/v2/boards/{}/events?after=1", f.id()));
    assert_eq!(serde_json::from_value::<Events>(none).unwrap().events, vec![]);

    // Past the end: the file was replaced, so the client gets everything again.
    let (_, reset) = f.get(&format!("/api/v2/boards/{}/events?after=9", f.id()));
    let reset: Events = serde_json::from_value(reset).unwrap();
    assert!(reset.reset);
    assert_eq!(reset.events.len(), 1);

    assert_eq!(f.get(&format!("/api/v2/boards/{}/events?after=x", f.id())).0, 400);
}

#[test]
fn long_poll_wakes_on_append() {
    let f = Fixture::new();
    let log = f.log.clone();
    let writer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(400));
        log.append(Actor::Agent, |s| Ok(Kind::TodoAdd { id: s.next_todo_id(), title: "Push".into(), context: None }))
            .unwrap();
    });
    let start = Instant::now();
    let (_, ev) = f.get(&format!("/api/v2/boards/{}/events?after=1&wait=10", f.id()));
    let ev: Events = serde_json::from_value(ev).unwrap();
    assert!(start.elapsed() < Duration::from_secs(2), "woken by the append, not the timeout or the safety re-check");
    assert_eq!(ev.last_seq, 2);
    assert!(matches!(&ev.events[0].kind, Kind::TodoAdd { title, .. } if title == "Push"));
    writer.join().unwrap();

    let start = Instant::now();
    let (_, ev) = f.get(&format!("/api/v2/boards/{}/events?after=2&wait=1", f.id()));
    assert!(start.elapsed() >= Duration::from_secs(1));
    assert_eq!(serde_json::from_value::<Events>(ev).unwrap().events, vec![]);
}

#[test]
fn operator_actions_are_appended_and_validated() {
    let f = Fixture::new();
    let actions = format!("/api/v2/boards/{}/actions", f.id());

    let (status, ev) = f.post(&actions, json!({"type": "decision.resolve", "id": "d1", "text": "yes"}));
    assert_eq!(status, 200, "{ev}");
    assert_eq!((ev["seq"].as_u64(), ev["by"].as_str()), (Some(2), Some("operator")));
    let (_, state) = f.log.load_state().unwrap();
    assert!(matches!(&state.decisions[0].status, todai_core::store::DecisionStatus::Resolved { text, .. } if text == "yes"));

    // The server assigns elaboration ids, whatever the client sent.
    let ask = json!({"type": "elab.request", "rid": "", "target": "d1", "selection": "Ship"});
    let (status, ev) = f.post(&actions, ask);
    assert_eq!((status, ev["rid"].as_str()), (200, Some("r1")));

    let (status, err) = f.post(&actions, json!({"type": "decision.resolve", "id": "d9", "text": "x"}));
    assert_eq!(status, 422);
    assert!(err["error"].as_str().unwrap().contains("d9"), "{err}");

    let agent_kind = json!({"type": "todo.add", "id": "t1", "title": "sneaky"});
    assert_eq!(f.post(&actions, agent_kind).0, 403);
    assert_eq!(f.post(&actions, json!({"type": "nope"})).0, 400);
    assert_eq!(f.log.load().unwrap().len(), 3, "refused actions are never written");
}

#[test]
fn register_and_forget() {
    let f = Fixture::new();
    let other = f.dir.path().join("other.jsonl");
    let (status, _) = f.post("/api/v2/boards", json!({"path": other}));
    assert_eq!(status, 422, "the file must exist");
    std::fs::write(&other, "").unwrap();
    assert_eq!(f.post("/api/v2/boards", json!({"path": "rel.jsonl"})).0, 422);
    assert_eq!(f.post("/api/v2/boards", json!({"path": f.dir.path().join("server/token")})).0, 422);

    let (status, info) = f.post("/api/v2/boards", json!({"path": other}));
    assert_eq!(status, 201);
    assert_eq!(info["id"], board_id(&other));
    assert_eq!(f.get("/api/v2/boards").1.as_array().unwrap().len(), 2);

    let del = |id: &str| {
        let r = f.agent.delete(f.url(&format!("/api/v2/boards/{id}"))).header("Authorization", f.auth()).call();
        r.unwrap().status().as_u16()
    };
    assert_eq!(del(&board_id(&other)), 204);
    assert_eq!(del(&board_id(&other)), 404);
    assert_eq!(f.get("/api/v2/boards").1.as_array().unwrap().len(), 1);
}

#[test]
fn prune_forgets_only_boards_whose_file_is_gone() {
    let f = Fixture::new();
    let gone = f.dir.path().join("gone.jsonl");
    std::fs::write(&gone, "").unwrap();
    assert_eq!(f.post("/api/v2/boards", json!({"path": gone})).0, 201);
    std::fs::remove_file(&gone).unwrap();

    // What `todai-server prune` does: a second Registry on the same dir.
    let registry = Registry::load(&f.dir.path().join("server")).unwrap();
    assert_eq!(registry.prune().unwrap(), vec![Board::new(gone)]);
    let (_, boards) = f.get("/api/v2/boards");
    let boards: Vec<BoardInfo> = serde_json::from_value(boards).unwrap();
    assert_eq!(boards, vec![BoardInfo::new(f.log.path())], "the board whose file exists stays");

    assert_eq!(registry.prune().unwrap(), vec![], "nothing left to prune");
}

#[test]
fn a_board_deleted_while_running_reads_as_absent() {
    let f = Fixture::new();
    let gone = f.dir.path().join("gone.jsonl");
    std::fs::write(&gone, "").unwrap();
    assert_eq!(f.post("/api/v2/boards", json!({"path": gone})).0, 201);
    assert_eq!(f.get("/api/v2/boards").1.as_array().unwrap().len(), 2);
    std::fs::remove_file(&gone).unwrap();

    let (_, boards) = f.get("/api/v2/boards");
    let boards: Vec<BoardInfo> = serde_json::from_value(boards).unwrap();
    assert_eq!(boards, vec![BoardInfo::new(f.log.path())]);
    let id = board_id(&gone);
    assert_eq!(f.get(&format!("/api/v2/boards/{id}")).0, 404);
    assert_eq!(f.get(&format!("/api/v2/boards/{id}/events")).0, 404);
    let (status, _) = f.post(&format!("/api/v2/boards/{id}/actions"), json!({"type": "decision.resolve", "id": "d1", "text": "x"}));
    assert_eq!(status, 404);
    assert!(!gone.exists(), "an action must not recreate the file");

    // Still registered, so it comes back with its file.
    std::fs::write(&gone, "").unwrap();
    assert_eq!(f.get(&format!("/api/v2/boards/{id}")).0, 200);
}

#[test]
fn forget_from_the_cli_reaches_a_running_server() {
    let f = Fixture::new();
    // What `todai-server forget` does: a second Registry on the same dir.
    assert!(Registry::load(&f.dir.path().join("server")).unwrap().remove(&f.id()).unwrap());
    assert_eq!(f.get("/api/v2/boards").1, json!([]));
    assert_eq!(f.get(&format!("/api/v2/boards/{}", f.id())).0, 404);
}

#[test]
fn summaries_list_what_waits() {
    let f = Fixture::new();
    let (status, rows) = f.get("/api/v2/summaries");
    assert_eq!(status, 200);
    let rows: Vec<todai_core::api::BoardSummaryView> = serde_json::from_value(rows).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].board, BoardInfo::new(f.log.path()));
    assert_eq!((rows[0].waiting, rows[0].archived, rows[0].stale), (1, false, false), "d1 waits");
    assert!(rows[0].last > 0 && rows[0].last_agent > 0);
}

#[test]
fn archive_moves_the_board_and_gives_it_a_new_id() {
    let f = Fixture::new();
    // The fixture's board isn't under .agents/todai: put one where boards live.
    let live = f.dir.path().join("proj/.agents/todai/main.jsonl");
    std::fs::create_dir_all(live.parent().unwrap()).unwrap();
    std::fs::write(&live, "").unwrap();
    assert_eq!(f.post("/api/v2/boards", json!({"path": live})).0, 201);
    let old = board_id(&live);

    let (status, moved) = f.post(&format!("/api/v2/boards/{old}/archive"), json!({}));
    assert_eq!(status, 200, "{moved}");
    let moved: BoardInfo = serde_json::from_value(moved).unwrap();
    let archived = f.dir.path().join("proj/.agents/todai/archive/main.jsonl");
    assert!(archived.exists() && !live.exists());
    assert_eq!((moved.id.as_str(), moved.project.as_str()), (board_id(&archived).as_str(), "proj"));
    assert_eq!(f.get(&format!("/api/v2/boards/{old}")).0, 404, "the old id is gone");
    let (_, rows) = f.get("/api/v2/summaries");
    let rows: Vec<todai_core::api::BoardSummaryView> = serde_json::from_value(rows).unwrap();
    assert!(rows.iter().any(|r| r.board.id == moved.id && r.archived));

    // Archiving twice conflicts; unarchiving brings back the old id.
    assert_eq!(f.post(&format!("/api/v2/boards/{}/archive", moved.id), json!({})).0, 409);
    let (status, back) = f.post(&format!("/api/v2/boards/{}/unarchive", moved.id), json!({}));
    assert_eq!((status, back["id"].as_str()), (200, Some(old.as_str())));
    assert!(live.exists());

    // An agent attached `main` again meanwhile: unarchiving onto it conflicts.
    let (_, again) = f.post(&format!("/api/v2/boards/{old}/archive"), json!({}));
    std::fs::write(&live, "").unwrap();
    assert_eq!(f.post(&format!("/api/v2/boards/{}/unarchive", again["id"].as_str().unwrap()), json!({})).0, 409);
}

#[test]
fn there_is_no_delete_through_the_api() {
    let f = Fixture::new();
    // DELETE /boards/{id} only unregisters; the file stays.
    let r = f.agent.delete(f.url(&format!("/api/v2/boards/{}", f.id()))).header("Authorization", f.auth()).call();
    assert_eq!(r.unwrap().status().as_u16(), 204);
    assert!(f.log.path().exists());
}

#[test]
fn siblings_creates_an_empty_board_next_to_another() {
    let f = Fixture::new();
    let live = f.dir.path().join("proj/.agents/todai/main.jsonl");
    std::fs::create_dir_all(live.parent().unwrap()).unwrap();
    std::fs::write(&live, "").unwrap();
    f.post("/api/v2/boards", json!({"path": live}));
    let url = format!("/api/v2/boards/{}/siblings", board_id(&live));

    let (status, made) = f.post(&url, json!({"name": "review"}));
    assert_eq!(status, 201, "{made}");
    let made: BoardInfo = serde_json::from_value(made).unwrap();
    let path = f.dir.path().join("proj/.agents/todai/review.jsonl");
    assert_eq!((made.id, made.project.as_str()), (board_id(&path), "proj"));
    assert_eq!(std::fs::read(&path).unwrap(), b"", "empty, for an agent to attach");
    assert_eq!(f.get(&format!("/api/v2/boards/{}", board_id(&path))).0, 200, "served at once");

    assert_eq!(f.post(&url, json!({"name": "review"})).0, 422, "never over an existing board");
    for bad in ["../x", "a b", "", "archive"] {
        assert_eq!(f.post(&url, json!({"name": bad})).0, 422, "{bad:?}");
    }
}

#[test]
fn wrong_tokens_lock_the_address_out() {
    let f = Fixture::new();
    let wrong = |f: &Fixture| f.agent.get(f.url("/api/v2/boards")).header("Authorization", "Bearer nope").call().unwrap();
    for _ in 0..19 {
        assert_eq!(wrong(&f).status(), 401);
    }
    assert_eq!(f.get("/api/v2/boards").0, 200, "a right token resets the count");
    for _ in 0..20 {
        assert_eq!(wrong(&f).status(), 401);
    }
    let (status, body) = f.get("/api/v2/boards");
    assert_eq!(status, 429, "locked out even with the right token: {body}");
    assert_eq!(f.agent.get(f.url("/api/health")).call().unwrap().status(), 200, "health stays open");
}

#[test]
fn device_tokens_work_until_revoked_and_agent_tokens_cannot_answer() {
    let f = Fixture::new();
    let tokens = Tokens::load(&f.dir.path().join("server")).unwrap();
    let phone = tokens.add("phone", Role::Operator).unwrap();
    let bot = tokens.add("bot", Role::Agent).unwrap();
    let get = |token: &str| f.agent.get(f.url("/api/v2/boards")).header("Authorization", format!("Bearer {token}")).call().unwrap().status();
    assert_eq!(get(&phone), 200, "a running server sees new devices at once");
    assert_eq!(get(&bot), 200, "agents may read");

    let answer = json!({"type": "decision.resolve", "id": "d1", "text": "yes"});
    let post = |token: &str| {
        f.agent.post(f.url(&format!("/api/v2/boards/{}/actions", f.id()))).header("Authorization", format!("Bearer {token}")).send_json(&answer).unwrap().status()
    };
    assert_eq!(post(&bot), 403, "an agent token never answers for the operator");
    let ask = json!({"type": "todo.add", "id": "", "title": "Plug it in"});
    let agent_post = |token: &str| {
        let mut r = f.agent.post(f.url(&format!("/api/v2/boards/{}/actions", f.id()))).header("Authorization", format!("Bearer {token}")).send_json(&ask).unwrap();
        (r.status().as_u16(), r.body_mut().read_json::<Value>().unwrap_or(Value::Null))
    };
    let (status, event) = agent_post(&bot);
    assert_eq!(status, 200, "{event}");
    assert_eq!((event["id"].as_str(), event["by"].as_str()), (Some("t1"), Some("agent")), "the server picks the id");
    assert_eq!(agent_post(&phone).0, 403, "and an operator token can't post as an agent");
    assert_eq!(post(&phone), 200);

    assert!(tokens.revoke("phone").unwrap());
    assert_eq!(get(&phone), 401);
    assert_eq!(f.get("/api/v2/boards").0, 200, "the main token is unaffected");
}

#[test]
fn the_change_feed_follows_every_board_and_the_registry() {
    let f = Fixture::new();
    let (status, base) = f.get("/api/v2/changes");
    assert_eq!(status, 200, "{base}");
    let base: todai_core::api::ChangeFeed = serde_json::from_value(base).unwrap();
    assert_eq!(base.boards.len(), 1);
    assert!(base.boards[0].new && base.boards[0].events.is_empty() && base.boards[0].last_seq == 1);

    // Nothing new: the wait runs out with an empty answer.
    let (_, idle) = f.get(&format!("/api/v2/changes?cursor={}&wait=1", base.cursor));
    let idle: todai_core::api::ChangeFeed = serde_json::from_value(idle).unwrap();
    assert!(idle.boards.is_empty() && idle.removed.is_empty());
    assert_eq!(idle.cursor, base.cursor);

    // An append wakes a waiting feed with just the new event.
    let log = f.log.clone();
    let writer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        log.append(Actor::Agent, |_| Ok(Kind::TodoAdd { id: "t1".into(), title: "x".into(), context: None })).unwrap();
    });
    let start = Instant::now();
    let (_, next) = f.get(&format!("/api/v2/changes?cursor={}&wait=30", base.cursor));
    assert!(start.elapsed() < Duration::from_secs(5), "woken by the append");
    writer.join().unwrap();
    let next: todai_core::api::ChangeFeed = serde_json::from_value(next).unwrap();
    assert_eq!(next.boards.len(), 1);
    assert_eq!(next.boards[0].events.iter().map(|e| e.seq).collect::<Vec<_>>(), [2]);

    // A board registered later shows up as new, at once.
    let other = Log::new(f.dir.path().join("other.jsonl"));
    other.append(Actor::Agent, |_| Ok(Kind::TodoAdd { id: "t1".into(), title: "y".into(), context: None })).unwrap();
    let cursor = next.cursor.clone();
    let path = other.path().to_owned();
    let url = f.url("/api/v2/boards");
    let auth = f.auth();
    let registrar = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        ureq::post(url).header("Authorization", auth).send_json(json!({"path": path})).unwrap();
    });
    let start = Instant::now();
    let (_, reg) = f.get(&format!("/api/v2/changes?cursor={cursor}&wait=30"));
    assert!(start.elapsed() < Duration::from_secs(5), "woken by the registry");
    registrar.join().unwrap();
    let reg: todai_core::api::ChangeFeed = serde_json::from_value(reg).unwrap();
    assert_eq!(reg.boards.len(), 1);
    assert!(reg.boards[0].new);
    assert_eq!(reg.boards[0].board.name, "other");

    // Forgetting it reports the removal.
    assert_eq!(f.agent.delete(f.url(&format!("/api/v2/boards/{}", board_id(other.path())))).header("Authorization", f.auth()).call().unwrap().status(), 204);
    let (_, gone) = f.get(&format!("/api/v2/changes?cursor={}&wait=5", reg.cursor));
    let gone: todai_core::api::ChangeFeed = serde_json::from_value(gone).unwrap();
    assert_eq!(gone.removed, [board_id(other.path())]);

    assert_eq!(f.get("/api/v2/changes?cursor=junk").0, 400);
}

#[test]
fn the_stream_pushes_feed_answers_as_events() {
    use std::io::{BufRead, BufReader, Write};
    let f = Fixture::new();
    assert_eq!(f.agent.get(f.url("/api/v2/stream")).call().unwrap().status(), 401);

    let mut conn = std::net::TcpStream::connect(f.server.addr).unwrap();
    conn.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    write!(conn, "GET /api/v2/stream HTTP/1.1\r\nHost: x\r\nAuthorization: {}\r\n\r\n", f.auth()).unwrap();
    let mut lines = BufReader::new(conn).lines().map(|l| l.unwrap());
    assert_eq!(lines.next().unwrap(), "HTTP/1.1 200 OK");
    assert!(lines.by_ref().take_while(|l| !l.is_empty()).any(|l| l.starts_with("Content-Type: text/event-stream")));
    let mut next_feed = || -> todai_core::api::ChangeFeed {
        loop {
            let l = lines.next().unwrap();
            if let Some(data) = l.strip_prefix("data: ") {
                return serde_json::from_str(data).unwrap();
            }
        }
    };
    let base = next_feed();
    assert!(base.boards[0].new, "first a baseline");

    let start = Instant::now();
    f.log.append(Actor::Agent, |_| Ok(Kind::TodoAdd { id: "t1".into(), title: "x".into(), context: None })).unwrap();
    let pushed = next_feed();
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(pushed.boards[0].events.len(), 1);
    assert_ne!(pushed.cursor, base.cursor);
}

#[test]
fn flow_is_read_and_moved_by_both_roles() {
    let f = Fixture::new();
    let tokens = Tokens::load(&f.dir.path().join("server")).unwrap();
    let bot = tokens.add("bot", Role::Agent).unwrap();
    let actions = f.url(&format!("/api/v2/boards/{}/actions", f.id()));
    let as_bot = |body: Value| {
        let mut r = f.agent.post(&actions).header("Authorization", format!("Bearer {bot}")).send_json(&body).unwrap();
        (r.status().as_u16(), r.body_mut().read_json::<Value>().unwrap_or(Value::Null))
    };
    // The agent adds nodes through the server; it picks the ids.
    let (status, ev) = as_bot(json!({"type": "flow.add", "id": "", "title": "Feature", "links": ["d1"]}));
    assert_eq!((status, ev["id"].as_str()), (200, Some("f1")), "{ev}");
    as_bot(json!({"type": "flow.add", "id": "", "title": "Bug", "parent": "f1"}));
    as_bot(json!({"type": "flow.add", "id": "", "title": "Cascade", "parent": "f1", "status": "parked", "summary": "*later*"}));
    let add = json!({"type": "flow.add", "id": "", "title": "x"});
    assert_eq!(f.post(&format!("/api/v2/boards/{}/actions", f.id()), add).0, 403, "only agents add nodes");

    let (status, v) = f.get(&format!("/api/v2/boards/{}/flow", f.id()));
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["current"], "f2");
    assert_eq!(v["nodes"][2]["status"], "parked");
    assert_eq!(v["nodes"][2]["summary"], "*later*");
    assert_eq!(v["nodes"][0]["links"], json!(["d1"]));

    // The operator switches to the parked branch; the agent can move nodes too.
    let switch = json!({"type": "flow.status", "id": "f3", "status": "active"});
    let (status, ev) = f.post(&format!("/api/v2/boards/{}/actions", f.id()), switch);
    assert_eq!((status, ev["by"].as_str()), (200, Some("operator")), "{ev}");
    assert_eq!(as_bot(json!({"type": "flow.status", "id": "f2", "status": "done"})).0, 200);
    let (_, v) = f.get(&format!("/api/v2/boards/{}/flow", f.id()));
    assert_eq!(v["current"], "f3");
    assert_eq!(v["nodes"][2]["status_by"], "operator");
    assert_eq!(v["nodes"][1]["status"], "done");
}

#[test]
fn away_and_assumptions_show_in_views() {
    let f = Fixture::new(); // d1 pending
    let actions = format!("/api/v2/boards/{}/actions", f.id());
    let board = format!("/api/v2/boards/{}", f.id());
    assert!(f.get(&board).1.get("away").is_none());

    assert_eq!(f.post(&actions, json!({"type": "away", "on": true})).0, 200);
    let agent = |k: Kind| f.log.append(Actor::Agent, |_| Ok(k)).unwrap();
    agent(Kind::DecisionAdd { id: "d2".into(), title: "Rarity?".into(), context: None, options: vec![] });
    agent(Kind::DecisionAssume { id: "d1".into(), text: "steak".into(), after: vec![] });
    agent(Kind::DecisionAssume { id: "d2".into(), text: "rare".into(), after: vec!["d1".into()] });

    let (_, v) = f.get(&board);
    assert!(v["away"].is_u64(), "{v}");
    assert_eq!(v["decisions"][0]["assumed"], json!({"text": "steak", "after": [], "changed": false}));
    assert!(v["decisions"][0].get("changed_under").is_none(), "empty lists are left out");
    assert_eq!(v["decisions"][0]["affects"], json!(["d2"]));
    let (_, rows) = f.get("/api/v2/summaries");
    assert!(rows[0]["away"].is_u64(), "{rows}");

    assert_eq!(f.post(&actions, json!({"type": "away", "on": false})).0, 200);
    assert_eq!(f.post(&actions, json!({"type": "decision.resolve", "id": "d1", "text": "ice-cream"})).0, 200);
    let (_, v) = f.get(&board);
    assert!(v.get("away").is_none());
    assert_eq!(v["decisions"][0]["assumed"]["changed"], json!(true));
    assert_eq!(v["decisions"][1]["changed_under"], json!(["d1"]));
    // A view from an older server (no new fields) still parses.
    let mut old = v.clone();
    for d in old["decisions"].as_array_mut().unwrap() {
        for k in ["assumed", "affects", "changed_under"] {
            d.as_object_mut().unwrap().remove(k);
        }
    }
    old.as_object_mut().unwrap().remove("away");
    serde_json::from_value::<BoardView>(old).unwrap();
}
