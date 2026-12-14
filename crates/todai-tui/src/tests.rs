//! Headless tests: drive the real app with terminal events, render into a
//! `TestBackend`, and check the board file and the screen.

use std::sync::Arc;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use todai_client::nav::{Focus, Mode, Section};
use todai_client::store::{Actor, DecisionStatus, Kind, Log, State};

use crate::app::App;
use crate::ui;

struct Harness {
    app: App,
    term: Terminal<TestBackend>,
    log: Log,
    _dir: tempfile::TempDir,
}

impl Harness {
    fn new(width: u16, height: u16) -> Harness {
        let dir = tempfile::tempdir().unwrap();
        let log = Log::new(dir.path().join("b.jsonl"));
        let agent = |k: Kind| log.append(Actor::Agent, |_| Ok(k)).unwrap();
        agent(Kind::DecisionAdd {
            id: "d1".into(),
            title: "Use egui or iced?".into(),
            context: Some("We need **low** memory.".into()),
            options: vec!["egui".into(), "iced".into()],
        });
        agent(Kind::DecisionAdd { id: "d2".into(), title: "Name it?".into(), context: None, options: vec![] });
        agent(Kind::TodoAdd { id: "t1".into(), title: "Plug in the keyboard".into(), context: None });
        let mut app = App::new(Arc::new(|| {}), None, false);
        app.open_file(log.path().to_owned());
        let term = Terminal::new(TestBackend::new(width, height)).unwrap();
        let mut h = Harness { app, term, log, _dir: dir };
        h.frame();
        h
    }

    fn frame(&mut self) {
        for o in &mut self.app.tabs {
            o.tab.reload_if_dirty_now();
        }
        self.app.tick();
        let app = &mut self.app;
        self.term.draw(|f| ui::draw(f, app)).unwrap();
    }

    /// Each event is followed by a frame, as in the real loop.
    fn send(&mut self, ev: Event) {
        self.app.on_event(ev);
        self.frame();
    }

    fn key(&mut self, code: KeyCode, m: KeyModifiers) {
        self.send(Event::Key(KeyEvent::new(code, m)));
    }

    fn keys(&mut self, s: &str) {
        for c in s.chars() {
            self.key(KeyCode::Char(c), KeyModifiers::NONE);
        }
    }

    fn enter(&mut self) {
        self.key(KeyCode::Enter, KeyModifiers::NONE);
    }

    fn esc(&mut self) {
        self.key(KeyCode::Esc, KeyModifiers::NONE);
    }

    fn click(&mut self, x: u16, y: u16) {
        let m = MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: x, row: y, modifiers: KeyModifiers::NONE };
        self.send(Event::Mouse(m));
    }

    fn state(&self) -> State {
        self.log.load_state().unwrap().1
    }

    fn nav(&self) -> &todai_client::nav::Nav {
        &self.app.tabs[0].tab.nav
    }

    fn cursor(&self) -> Option<Focus> {
        self.nav().cursor.clone()
    }

    fn screen(&self) -> String {
        let buf = self.term.backend().buffer();
        let mut s = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                s.push_str(buf[(x, y)].symbol());
            }
            s.push('\n');
        }
        s
    }

    /// Where `needle` is on screen: column and row of its first char.
    fn find(&self, needle: &str) -> (u16, u16) {
        for (y, line) in self.screen().lines().enumerate() {
            let chars: Vec<char> = line.chars().collect();
            let n: Vec<char> = needle.chars().collect();
            if let Some(x) = chars.windows(n.len()).position(|w| w == n.as_slice()) {
                return (x as u16, y as u16);
            }
        }
        panic!("{needle:?} not on screen:\n{}", self.screen());
    }
}

fn item(id: &str) -> Focus {
    Focus::Item(id.into())
}

#[test]
fn answers_a_decision_by_option_and_enter() {
    let mut h = Harness::new(80, 30);
    assert_eq!(h.cursor(), Some(Focus::Section(Section::Pending)));
    h.keys("j");
    assert_eq!(h.cursor(), Some(item("d1")));
    h.keys("2");
    assert_eq!(h.nav().mode, Mode::Insert, "picking an option starts typing");
    h.enter();
    assert!(matches!(&h.state().decision("d1").unwrap().status, DecisionStatus::Resolved { text, .. } if text == "iced"));
    assert_eq!(h.nav().mode, Mode::Normal);
}

#[test]
fn types_a_resolution_with_a_newline() {
    let mut h = Harness::new(80, 30);
    h.keys("jji");
    assert_eq!(h.cursor(), Some(item("d2")));
    assert_eq!(h.nav().mode, Mode::Insert);
    // Letters are text while typing, not commands (x would mark a todo done).
    h.keys("tod x");
    h.key(KeyCode::Enter, KeyModifiers::ALT);
    h.keys("ai");
    h.enter();
    assert!(matches!(&h.state().decision("d2").unwrap().status, DecisionStatus::Resolved { text, .. } if text == "tod x\nai"));
}

#[test]
fn esc_keeps_the_draft_and_x_marks_a_todo_done() {
    let mut h = Harness::new(80, 30);
    h.keys("jjjia note");
    h.esc();
    assert_eq!(h.nav().mode, Mode::Normal);
    assert_eq!(h.app.tabs[0].tab.drafts.get("t1").map(String::as_str), Some("a note"));
    assert!(h.screen().contains("› a note"), "{}", h.screen());
    h.keys("x");
    assert_eq!(h.state().todo("t1").unwrap().done, Some(Some("a note".into())));
}

#[test]
fn visual_selection_becomes_an_elaboration() {
    let mut h = Harness::new(80, 30);
    h.keys("jvwe");
    assert_eq!(h.nav().mode, Mode::Visual);
    h.enter();
    assert_eq!(h.nav().mode, Mode::Prompt);
    assert_eq!(h.nav().prompt.as_ref().unwrap().selection, "egui");
    assert!(h.screen().contains("Elaborate on d1"), "{}", h.screen());
    h.keys("why?");
    h.enter();
    let s = h.state();
    let r = s.elab("r1").expect("request sent");
    assert_eq!((r.target.as_str(), r.selection.as_str(), r.note.as_deref()), ("d1", "egui", Some("why?")));
}

#[test]
fn y_copies_the_visual_selection() {
    let mut h = Harness::new(80, 30);
    h.keys("jvwvey");
    assert_eq!(h.app.clipboard.as_deref(), Some("egui"));
    assert_eq!(h.nav().mode, Mode::Normal);
    assert!(h.screen().contains("copied 4 characters"), "{}", h.screen());

    h.app.clipboard = None;
    h.keys("vy");
    let all = h.app.clipboard.clone().unwrap();
    assert!(all.starts_with("Use egui or iced?") && all.contains("low"), "{all}");
}

#[test]
fn wide_terminals_split_elaborations_into_a_column() {
    let mut h = Harness::new(140, 30);
    h.log.append(Actor::Operator, |s| Ok(Kind::ElabRequest { rid: s.next_elab_id(), target: "d1".into(), selection: "low".into(), note: None, parent: None })).unwrap();
    h.log.append(Actor::Agent, |_| Ok(Kind::ElabAdd { rid: "r1".into(), text_md: "## Why\n\n- egui is *immediate*".into() })).unwrap();
    h.frame();
    let (x, _) = h.find("ELABORATIONS");
    assert!(x >= 70, "elaborations on the right:\n{}", h.screen());
    assert!(h.screen().contains("• egui is immediate"), "{}", h.screen());
    h.keys("jl");
    assert_eq!(h.cursor(), Some(Focus::Elab("r1".into())));

    let mut narrow = Harness::new(80, 40);
    narrow.log.append(Actor::Operator, |s| Ok(Kind::ElabRequest { rid: s.next_elab_id(), target: "d1".into(), selection: "low".into(), note: None, parent: None })).unwrap();
    narrow.frame();
    assert!(narrow.nav().left.contains(&Focus::Section(Section::Elabs)), "elaborations as a section");
}

#[test]
fn zoom_opens_scrolls_and_closes() {
    let mut h = Harness::new(80, 20);
    h.keys("jK");
    assert_eq!(h.nav().zoom.as_deref(), Some("d1"));
    assert!(h.screen().contains("decision · pending"), "{}", h.screen());
    h.keys("n");
    assert_eq!(h.nav().zoom.as_deref(), Some("d2"));
    h.keys("q");
    assert!(h.nav().zoom.is_none());
    assert!(!h.app.confirm_quit, "q closes the zoom, not the app");
    h.keys("q");
    assert!(h.app.confirm_quit);
    h.esc();
    assert!(!h.app.confirm_quit && !h.app.quit);
}

#[test]
fn trash_asks_first() {
    let mut h = Harness::new(80, 30);
    h.keys("jjjx"); // t1 done
    h.keys("GlGd"); // Done starts collapsed, as in the window
    assert_eq!(h.app.tabs[0].tab.confirm_trash.as_deref(), Some(&["t1".to_owned()][..]), "{:?}", h.cursor());
    assert!(h.screen().contains("Remove t1 from the board?"));
    h.keys("y");
    assert!(h.state().todo("t1").is_none());
}

#[test]
fn mouse_clicks_focus_cards_and_pick_options() {
    let mut h = Harness::new(80, 30);
    let (x, y) = h.find("Plug in the keyboard");
    h.click(x, y);
    assert_eq!(h.cursor(), Some(item("t1")));
    let (x, y) = h.find("2 iced");
    h.click(x + 1, y);
    assert_eq!(h.cursor(), Some(item("d1")));
    assert_eq!(h.nav().mode, Mode::Insert);
    h.enter();
    assert!(matches!(&h.state().decision("d1").unwrap().status, DecisionStatus::Resolved { text, .. } if text == "iced"));
    let (x, y) = h.find("PENDING");
    h.click(x, y);
    assert!(!h.nav().is_open(Section::Pending));
}

#[test]
fn global_keys_switch_close_and_quit() {
    let mut h = Harness::new(80, 30);
    let other = h._dir.path().join("other.jsonl");
    h.app.open_file(other);
    h.frame();
    assert_eq!(h.app.active, 1);
    h.key(KeyCode::Char('1'), KeyModifiers::ALT);
    assert_eq!(h.app.active, 0);
    h.keys("gt");
    assert_eq!(h.app.active, 1);
    h.key(KeyCode::Char('w'), KeyModifiers::CONTROL);
    assert_eq!(h.app.tabs.len(), 1);
    h.keys("?");
    assert!(h.app.cheatsheet.is_some());
    h.esc();
    h.key(KeyCode::Char('q'), KeyModifiers::CONTROL);
    h.keys("y");
    assert!(h.app.quit);
}

/// Prints the demo-like board, for eyeballing with `--nocapture`.
#[test]
fn snapshot() {
    let mut h = Harness::new(130, 32);
    h.log.append(Actor::Operator, |s| Ok(Kind::ElabRequest { rid: s.next_elab_id(), target: "d1".into(), selection: "low".into(), note: Some("how low?".into()), parent: None })).unwrap();
    h.log.append(Actor::Agent, |_| Ok(Kind::ElabAdd { rid: "r1".into(), text_md: "## Short\n\nAbout **40 MB**.\n\n| ui | MB |\n|---|--:|\n| egui | 40 |\n| iced | 90 |\n\n```rust\nfn main() {}\n```".into() })).unwrap();
    h.frame();
    h.keys("j");
    println!("{}", h.screen());
}

#[test]
fn boards_registered_on_a_followed_server_open_as_background_tabs() {
    use std::time::{Duration, Instant};
    use todai_client::follow::Follows;
    use todai_client::tab::Location;

    let mut h = Harness::new(100, 30);
    let dir = tempfile::tempdir().unwrap();
    let board = |name: &str| {
        let log = Log::new(dir.path().join(format!("{name}.jsonl")));
        log.append(Actor::Agent, |_| Ok(Kind::TodoAdd { id: "t1".into(), title: "x".into(), context: None })).unwrap();
        log.path().to_owned()
    };
    let first = board("first");
    let cfg = todai_server::Config { listen: "127.0.0.1:0".into(), dir: dir.path().join("server"), boards: vec![first.clone()] };
    let server = todai_server::Server::bind(&cfg).unwrap().spawn();
    let client = todai_client::remote::Client::new(&format!("http://{}", server.addr), &server.token);
    let remote = |id: String, name: &str| Location::Remote { server: client.base().into(), board: id, name: name.into() };

    // What `todai-tui --server URL` does: open the server's boards, then follow it.
    h.app.follows = Follows::with_interval(Duration::from_millis(50));
    let first_id = todai_core::api::board_id(&first);
    h.app.open_or_focus(remote(first_id.clone(), "first"));
    h.app.active = 0;
    h.app.follow(client.clone(), vec![first_id]);

    // An agent attaches on the server's machine.
    let later = board("later");
    client.register(&later).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while h.app.tabs.len() < 3 {
        assert!(Instant::now() < deadline, "the new board never opened");
        std::thread::sleep(Duration::from_millis(20));
        h.frame();
    }
    assert_eq!(h.app.tabs[2].tab.location, remote(todai_core::api::board_id(&later), "later"));
    assert_eq!(h.app.active, 0, "a background tab: the operator stays where they were");

    // Closing it keeps it closed; closing the server's last tab stops following.
    h.app.tabs.truncate(2);
    std::thread::sleep(Duration::from_millis(200));
    h.frame();
    assert_eq!(h.app.tabs.len(), 2);
    h.app.tabs.truncate(1);
    h.frame();
    assert_eq!(h.app.follows.saved(), vec![]);
}

// ---- board list (Ctrl+O, gb) and closing tabs ----

/// A harness whose board list sees `names` (projects `alpha`, `beta`) plus
/// the harness's own board, and whose trash is a temp folder.
fn with_boards(h: &mut Harness, names: &[&str]) -> Vec<std::path::PathBuf> {
    let root = h._dir.path();
    let mut paths = vec![h.log.path().to_owned()];
    for n in names {
        let (proj, name) = n.split_once('/').unwrap();
        let p = root.join(proj).join(".agents/todai").join(format!("{name}.jsonl"));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "").unwrap();
        paths.push(p);
    }
    h.app.test_tracked = Some(paths.clone());
    h.app.test_trash = Some(root.join("Trash"));
    paths
}

fn ctrl(h: &mut Harness, c: char) {
    h.key(KeyCode::Char(c), KeyModifiers::CONTROL);
}

#[test]
fn board_list_opens_moves_and_opens_a_board() {
    let mut h = Harness::new(100, 30);
    let paths = with_boards(&mut h, &["alpha/main", "beta/release"]);
    ctrl(&mut h, 'o');
    let s = h.screen();
    assert!(s.contains("Boards") && s.contains("Tracked boards") && s.contains("alpha") && s.contains("release"), "{s}");
    assert!(s.contains("3 waiting") && s.contains("open"), "the harness board has d1, d2 and t1 pending: {s}");
    // Rows by project: the harness board's temp folder (`.tmp…` sorts
    // first), alpha/main, beta/release.
    h.keys("jj");
    h.enter();
    assert!(h.app.boards.is_none());
    assert_eq!(h.app.tabs[h.app.active].tab.location, todai_client::tab::Location::File(paths[2].clone()));
    // gb opens it again; Esc closes.
    h.keys("gb");
    assert!(h.app.boards.is_some());
    h.esc();
    assert!(h.app.boards.is_none());
}

#[test]
fn board_list_archives_creates_and_deletes() {
    let mut h = Harness::new(100, 30);
    let paths = with_boards(&mut h, &["alpha/main", "alpha/old"]);
    ctrl(&mut h, 'o');
    // The harness board, alpha/main, alpha/old: archive old.
    h.keys("jja");
    assert!(!paths[2].exists() && h._dir.path().join("alpha/.agents/todai/archive/old.jsonl").exists());
    assert!(h.screen().contains("Archived old."), "{}", h.screen());
    // The cursor stays in place (now on alpha/main); n: a new board in alpha.
    h.keys("nreview");
    h.enter();
    let review = h._dir.path().join("alpha/.agents/todai/review.jsonl");
    assert!(review.exists());
    assert!(h.screen().contains("todai attach review"), "{}", h.screen());
    // d asks first; n keeps it, y moves it to the (test) trash.
    h.keys("d");
    assert!(h.screen().contains("Delete main?"), "{}", h.screen());
    h.keys("n");
    assert!(paths[1].exists());
    h.keys("d");
    h.keys("y");
    assert!(!paths[1].exists() && h._dir.path().join("Trash/files/main.jsonl").exists());
}

#[test]
fn closing_a_tab_with_pending_items_asks_first() {
    let mut h = Harness::new(100, 30);
    ctrl(&mut h, 'w');
    assert!(h.screen().contains("Close b@") || h.screen().contains("Close b?"), "{}", h.screen());
    assert!(h.screen().contains("items wait for you"));
    h.keys("n");
    assert_eq!(h.app.tabs.len(), 1);
    ctrl(&mut h, 'w');
    h.keys("y");
    assert!(h.app.tabs.is_empty());
    // With nothing open, the list is still reachable.
    with_boards(&mut h, &[]);
    h.keys("gb");
    assert!(h.app.boards.is_some());
}

#[test]
fn ctrl_w_while_typing_deletes_a_word() {
    let mut h = Harness::new(100, 30);
    h.keys("j");
    h.enter();
    h.keys("use egui");
    ctrl(&mut h, 'w');
    assert_eq!(h.app.tabs.len(), 1, "the tab stays");
    assert_eq!(h.app.tabs[0].tab.drafts.get("d1").map(String::as_str), Some("use "));
}

#[test]
fn a_saved_session_brings_remote_tabs_back() {
    use std::time::{Duration, Instant};
    use todai_client::session::Session;
    use todai_client::tab::Location;

    let h = Harness::new(100, 30);
    let cfg = todai_server::Config { listen: "127.0.0.1:0".into(), dir: h._dir.path().join("server"), boards: vec![h.log.path().into()] };
    let server = todai_server::Server::bind(&cfg).unwrap().spawn();
    let base = format!("http://{}", server.addr);
    let remote = Location::Remote { server: base.clone(), board: todai_core::api::board_id(h.log.path()), name: "b".into() };
    let unknown = Location::Remote { server: "http://nowhere:1".into(), board: "x".into(), name: "x".into() };
    todai_client::remote::with_test_tokens([(base.clone(), server.token.clone())].into());

    // A fresh frontend, as after a restart.
    let mut app = App::new(Arc::new(|| {}), None, false);
    app.restore_from(Session { tabs: vec![remote.clone(), unknown], active: 0, follow: vec![] });
    assert_eq!(app.tabs.len(), 2);
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.tabs[0].tab.state.decisions.len() != 2 {
        assert!(Instant::now() < deadline, "the remote tab never loaded: {:?}", app.tabs[0].tab.error);
        std::thread::sleep(Duration::from_millis(20));
        app.tick();
        app.tabs[0].tab.reload_if_dirty();
    }
    assert_eq!(app.tabs[0].tab.location, remote);
    assert!(app.tabs[1].tab.error.as_deref().unwrap().contains("no token saved"), "a server without a token keeps its tab, with why");
}

#[test]
fn c_in_the_board_list_connects_to_a_server() {
    let mut h = Harness::new(120, 30);
    h.app.test_tracked = Some(vec![h.log.path().to_owned()]);
    let cfg = todai_server::Config { listen: "127.0.0.1:0".into(), dir: h._dir.path().join("server"), boards: vec![h.log.path().into()] };
    let server = todai_server::Server::bind(&cfg).unwrap().spawn();
    todai_client::remote::with_test_tokens(Default::default());

    h.key(KeyCode::Char('o'), KeyModifiers::CONTROL);
    h.keys("c");
    assert!(h.screen().contains("Server:"), "{}", h.screen());
    h.keys(&server.addr.to_string());
    h.key(KeyCode::Tab, KeyModifiers::NONE);
    h.send(Event::Paste(server.token.clone()));
    assert!(!h.screen().contains(&server.token), "the token is never shown");
    h.enter();
    assert_eq!(h.app.tabs.len(), 2, "the server's board opened as a tab");
    assert_eq!(h.app.active, 0, "in the background");
    assert!(matches!(&h.app.tabs[1].tab.location, todai_client::tab::Location::Remote { name, .. } if name == "b"));
    assert!(h.screen().contains("Connected to"), "{}", h.screen());
    assert_eq!(h.app.follows.saved().len(), 1, "and followed");
}

fn with_flow(h: &mut Harness) {
    use todai_client::store::FlowStatus;
    let node = |id: &str, parent: Option<&str>, links: Vec<String>, status| {
        h.log
            .append(Actor::Agent, |_| {
                Ok(Kind::FlowAdd {
                    id: id.into(),
                    title: format!("Activity {id}"),
                    parent: parent.map(Into::into),
                    summary: Some(format!("Summary of **{id}**")),
                    links,
                    pointers: vec!["src/x.rs".into()],
                    status,
                })
            })
            .unwrap();
    };
    node("f1", None, vec!["d1".into()], FlowStatus::Active);
    node("f2", Some("f1"), vec![], FlowStatus::Active);
    node("f3", Some("f1"), vec!["t1".into(), "d2".into()], FlowStatus::Parked);
    h.frame();
}

#[test]
fn flow_tree_keys_mouse_and_links() {
    use todai_client::store::FlowStatus;
    let mut h = Harness::new(120, 30);
    with_flow(&mut h);
    let cursor = h.cursor();
    h.keys("f");
    assert!(h.nav().flow.open);
    assert_eq!(h.nav().flow.cursor.as_deref(), Some("f2"), "opens on what is being done now");
    let s = h.screen();
    assert!(s.contains("Flow · 3 activities · 1 parked"), "{s}");
    assert!(s.contains("├─ ● f2 Activity f2 now"), "{s}");
    assert!(s.contains("└─ ◐ f3 Activity f3"), "{s}");
    assert!(s.contains("Summary of f2"), "details of the selected node:\n{s}");
    assert!(s.contains(" FLOW "), "{s}");

    // q closes the tree, not the app.
    h.keys("q");
    assert!(!h.nav().flow.open);
    assert!(!h.app.confirm_quit);
    h.keys("f");

    // Clicking a node selects it; the details follow.
    let (x, y) = h.find("Activity f3");
    h.click(x, y);
    assert_eq!(h.nav().flow.cursor.as_deref(), Some("f3"));
    assert!(h.screen().contains("1 t1 Plug in the keyboard"), "{}", h.screen());
    assert_eq!(h.cursor(), cursor, "the board underneath doesn't move");

    // Switch to it: the operator's change lands in the log.
    h.keys("a");
    let s = h.state();
    assert_eq!(s.flow("f3").unwrap().status, FlowStatus::Active);
    assert_eq!(s.flow("f2").unwrap().status, FlowStatus::Parked);

    // A link opens the item over the tree; Esc comes back.
    h.keys("2");
    assert_eq!(h.nav().zoom.as_deref(), Some("d2"));
    assert!(h.screen().contains("Name it?"));
    h.esc();
    assert!(h.nav().flow.open && h.nav().zoom.is_none());
    h.esc();
    assert!(!h.nav().flow.open);
    assert_eq!(h.cursor(), Some(item("d2")));

    // Folding the root hides its children and counts the parked one.
    h.keys("f");
    h.keys("gg");
    h.enter();
    let s = h.screen();
    assert!(!s.contains("Activity f3"), "{s}");
    assert!(s.contains("+2 · 1 parked"), "{s}");
}

#[test]
fn flow_tree_narrow_and_empty() {
    let mut h = Harness::new(60, 30);
    h.keys("f");
    assert!(h.screen().contains("No flow yet."), "{}", h.screen());
    h.esc();
    with_flow(&mut h);
    h.keys("f");
    let s = h.screen();
    assert!(s.contains("Activity f2") && s.contains("Summary of f2"), "tree above details:\n{s}");
}


#[test]
fn selected_items_collapse_and_expand_together() {
    let mut h = Harness::new(80, 30);
    h.keys("j "); // d1, pending: selectable now
    h.keys("jj "); // t1
    assert_eq!(h.nav().marked.iter().collect::<Vec<_>>(), ["d1", "t1"]);
    assert!(h.screen().contains("We need low memory."), "{}", h.screen());
    assert!(h.screen().contains("zR expand · zM collapse"), "action bar");
    assert!(!h.screen().contains("d remove"), "nothing selected can be removed");

    h.keys("zM");
    let s = h.screen();
    assert!(!s.contains("We need low memory.") && s.contains("▸ d1") && s.contains("Use egui or iced?"), "{s}");
    assert!(!s.contains("2 iced"), "options hidden too");
    assert!(s.contains("▾ d2"), "unselected d2 stays expanded");

    // Expand: one already open by hand stays open.
    let (x, y) = h.find("▸ d1");
    h.click(x, y);
    assert!(h.nav().item_is_open("d1"));
    h.keys("zR");
    assert!(h.nav().item_is_open("d1") && h.nav().item_is_open("t1"));
    assert!(h.screen().contains("We need low memory."));

    // za on a card folds the card, not the section.
    h.keys("za");
    assert!(h.nav().is_open(Section::Pending));
}

#[test]
fn away_then_audit_keeps_with_enter_and_flags_what_depends() {
    let mut h = Harness::new(100, 40);
    h.keys("gA");
    assert!(h.state().away.is_some(), "gA marks the operator away");
    assert!(h.screen().contains("AWAY"), "{}", h.screen());
    let agent = |h: &Harness, id: &str, text: &str, after: &[&str]| {
        h.log
            .append(Actor::Agent, |_| {
                Ok(Kind::DecisionAssume { id: id.into(), text: text.into(), after: after.iter().map(|a| a.to_string()).collect() })
            })
            .unwrap();
    };
    agent(&h, "d2", "rare", &["d1"]);
    agent(&h, "d1", "egui", &[]);
    h.keys("gA");
    assert!(h.state().away.is_none(), "gA again: back");
    let s = h.screen();
    assert!(s.contains("Audit: 2 decided while you were away"), "{s}");
    assert!(s.contains("assumed while you were away: egui") && s.contains("changing this affects: d2"), "{s}");
    assert!(s.contains("depends on d1 Use egui or iced? (assumed egui)"), "{s}");
    assert!(s.find("▾ d1").unwrap() < s.find("▾ d2").unwrap(), "parent first");

    // Enter on an assumed decision starts from the agent's answer: Enter again keeps it.
    h.keys("j");
    assert_eq!(h.cursor(), Some(item("d1")));
    h.enter();
    assert_eq!(h.app.tabs[0].tab.drafts.get("d1").map(String::as_str), Some("egui"));
    h.enter();
    assert!(!h.state().decision("d1").unwrap().assumption_changed());
    h.app.tabs[0].tab.nav.set_open(Section::Done, true);
    h.frame();
    assert!(h.screen().contains("audit kept the agent's answer"), "{}", h.screen());

    // Changing d2's parent instead flags d2.
    h.log.append(Actor::Operator, |_| Ok(Kind::DecisionReopen { id: "d1".into() })).unwrap();
    h.log.append(Actor::Operator, |_| Ok(Kind::DecisionResolve { id: "d1".into(), text: "iced".into() })).unwrap();
    h.frame();
    assert!(h.screen().contains("may no longer apply: d1 changed from \"egui\" to \"iced\""), "{}", h.screen());
}
