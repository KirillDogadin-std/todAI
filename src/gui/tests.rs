//! Headless keyboard-flow tests: drive the real board with synthetic events
//! and check what lands in the log.

use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, vec2};
use egui_commonmark::CommonMarkCache;

use super::nav::{Focus, Mode, MouseSelection, Section};
use todai_client::tab::Tab;
use super::draw_tab;
use crate::store::{Actor, DecisionStatus, Kind, Log, State};

struct Harness {
    ctx: egui::Context,
    tab: Tab,
    md: CommonMarkCache,
    log: Log,
    vim: bool,
    /// The window's size in points.
    screen: egui::Vec2,
    /// The last text put on the clipboard.
    copied: Option<String>,
    /// For [`Harness::remote`]: the server the tab talks to.
    _server: Option<todai_server::Handle>,
    _dir: tempfile::TempDir,
}

impl Harness {
    fn new() -> Harness {
        let dir = tempfile::tempdir().unwrap();
        let log = Log::new(dir.path().join("b.jsonl"));
        let agent = |k: Kind| log.append(Actor::Agent, |_| Ok(k)).unwrap();
        agent(Kind::DecisionAdd {
            id: "d1".into(),
            title: "Use egui or iced?".into(),
            context: None,
            options: vec!["egui".into(), "iced".into()],
        });
        agent(Kind::DecisionAdd { id: "d2".into(), title: "Name it?".into(), context: None, options: vec![] });
        agent(Kind::TodoAdd { id: "t1".into(), title: "Push repo".into(), context: None });
        let ctx = egui::Context::default();
        let tab = Tab::open(log.path().to_owned(), super::input::wake(&ctx));
        let mut h = Harness { ctx, tab, md: CommonMarkCache::default(), log, vim: true, screen: vec2(700.0, 900.0), copied: None, _server: None, _dir: dir };
        h.frame(vec![]);
        h.frame(vec![]);
        h
    }

    /// The same board, but the tab reaches it through a todai server.
    fn remote() -> Harness {
        let mut h = Harness::new();
        let cfg = todai_server::Config {
            listen: "127.0.0.1:0".into(),
            dir: h._dir.path().join("server"),
            boards: vec![h.log.path().into()],
        };
        let server = todai_server::Server::bind(&cfg).unwrap().spawn();
        let client = todai_client::remote::Client::new(&format!("http://{}", server.addr), &server.token);
        let loc = todai_client::tab::Location::Remote {
            server: client.base().into(),
            board: todai_core::api::board_id(h.log.path()),
            name: "b".into(),
        };
        h.tab = Tab::remote(loc, client, super::input::wake(&h.ctx));
        h._server = Some(server);
        h.until("the remote board loads", |h| h.tab.state.decisions.len() == 2);
        h
    }

    /// Runs idle frames until `done` holds; for remote tabs, which update
    /// from other threads.
    fn until(&mut self, what: &str, done: impl Fn(&Harness) -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !done(self) {
            assert!(std::time::Instant::now() < deadline, "timed out waiting for {what}; error: {:?}", self.tab.error);
            std::thread::sleep(std::time::Duration::from_millis(20));
            self.frame(vec![]);
        }
        self.frame(vec![]);
    }

    fn frame(&mut self, events: Vec<Event>) {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.screen)),
            events,
            ..Default::default()
        };
        let (tab, md, vim) = (&mut self.tab, &mut self.md, self.vim);
        let mut events_once = true;
        let out = self.ctx.run_ui(raw, |ui| {
            tab.reload_if_dirty();
            // Multi-pass frames re-run this closure; keys must apply once.
            let kinds = if std::mem::take(&mut events_once) {
                let o = super::input::handle(ui.ctx(), tab, vim);
                // As App::ui does: a trash request waits for confirmation.
                if o.trash.is_some() {
                    tab.confirm_trash = o.trash;
                }
                if let Some(text) = o.copy {
                    ui.ctx().copy_text(text);
                }
                o.kinds
            } else {
                Vec::new()
            };
            draw_tab(ui, tab, md, vim, kinds);
        });
        for c in out.platform_output.commands {
            if let egui::OutputCommand::CopyText(t) = c {
                self.copied = Some(t);
            }
        }
    }

    /// Each char is one frame, followed by an idle frame so focus settles.
    fn type_keys(&mut self, s: &str) {
        for c in s.chars() {
            self.frame(vec![Event::Text(c.to_string())]);
            self.frame(vec![]);
        }
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        let ev = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
        self.frame(vec![ev(true), ev(false)]);
        self.frame(vec![]);
        self.frame(vec![]);
    }

    fn text(&mut self, s: &str) {
        self.frame(vec![Event::Text(s.into())]);
        self.frame(vec![]);
    }

    fn state(&self) -> State {
        self.log.load_state().unwrap().1
    }

    fn cursor(&self) -> Option<Focus> {
        self.tab.nav.cursor.clone()
    }

    fn move_to(&mut self, f: Focus) {
        for _ in 0..20 {
            if self.cursor() == Some(f.clone()) {
                return;
            }
            self.type_keys("j");
        }
        panic!("never reached {f:?}, at {:?}", self.cursor());
    }
}

fn item(id: &str) -> Focus {
    Focus::Item(id.into())
}

#[test]
fn j_k_walk_sections_and_items() {
    let mut h = Harness::new();
    // The cursor starts on the first row.
    assert_eq!(h.cursor(), Some(Focus::Section(Section::Pending)));
    h.type_keys("j");
    assert_eq!(h.cursor(), Some(item("d1")));
    h.type_keys("jj");
    assert_eq!(h.cursor(), Some(item("t1")));
    h.type_keys("k");
    assert_eq!(h.cursor(), Some(item("d2")));
    h.type_keys("gg");
    assert_eq!(h.cursor(), Some(Focus::Section(Section::Pending)));
    h.type_keys("G");
    assert_eq!(h.cursor(), Some(Focus::Section(Section::Done)));
}

#[test]
fn option_then_enter_resolves() {
    let mut h = Harness::new();
    h.move_to(item("d1"));
    h.type_keys("2");
    assert_eq!(h.tab.nav.mode, Mode::Insert);
    h.key(Key::Enter, Modifiers::NONE);
    let s = h.state();
    assert!(matches!(&s.decision("d1").unwrap().status, DecisionStatus::Resolved { text, .. } if text == "iced"));
    assert_eq!(h.tab.nav.mode, Mode::Normal);
}

#[test]
fn keys_on_a_remote_tab_answer_through_the_server() {
    let mut h = Harness::remote();
    h.move_to(item("d1"));
    h.type_keys("2");
    h.key(Key::Enter, Modifiers::NONE);
    h.until("the answer in the file", |h| h.state().decision("d1").is_some_and(|d| d.status != DecisionStatus::Pending));
    let s = h.state();
    assert!(matches!(&s.decision("d1").unwrap().status, DecisionStatus::Resolved { text, .. } if text == "iced"));
    h.until("the tab sees its own answer", |h| h.tab.state.decision("d1").is_some_and(|d| d.status != DecisionStatus::Pending));

    // An agent's post on the server's machine shows up in the tab.
    h.log.append(Actor::Agent, |_| Ok(Kind::TodoAdd { id: "t2".into(), title: "Later".into(), context: None })).unwrap();
    h.until("the agent's todo", |h| h.tab.state.todos.len() == 2);
}

#[test]
fn insert_typing_and_escape_keeps_draft() {
    let mut h = Harness::new();
    h.move_to(item("d2"));
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.tab.nav.mode, Mode::Insert);
    h.text("todai");
    h.key(Key::Escape, Modifiers::NONE);
    assert_eq!(h.tab.nav.mode, Mode::Normal);
    assert_eq!(h.tab.drafts.get("d2").map(String::as_str), Some("todai"));
    // Back in normal mode letters are commands again, not text.
    h.type_keys("k");
    assert_eq!(h.cursor(), Some(item("d1")));
    assert_eq!(h.tab.drafts.get("d2").map(String::as_str), Some("todai"));

    h.move_to(item("d2"));
    h.type_keys("i");
    h.key(Key::Enter, Modifiers::NONE);
    assert!(matches!(&h.state().decision("d2").unwrap().status, DecisionStatus::Resolved { text, .. } if text == "todai"));
}

#[test]
fn x_marks_todo_done_and_back() {
    let mut h = Harness::new();
    h.move_to(item("t1"));
    h.type_keys("x");
    assert!(h.state().todo("t1").unwrap().done.is_some());
    // The todo moved into the collapsed Done section; open it and undo there.
    h.type_keys("G");
    h.type_keys("l");
    h.move_to(item("t1"));
    h.type_keys("x");
    assert!(h.state().todo("t1").unwrap().done.is_none());
}

#[test]
fn visual_selection_elaborate_with_message() {
    let mut h = Harness::new();
    h.move_to(item("d1"));
    h.type_keys("w"); // not a normal-mode command: nothing happens
    h.type_keys("v");
    assert_eq!(h.tab.nav.mode, Mode::Visual);
    h.type_keys("w"); // caret to "egui"
    h.type_keys("v"); // anchor
    h.type_keys("e"); // end of "egui"
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.tab.nav.mode, Mode::Prompt);
    assert_eq!(h.tab.nav.prompt.as_ref().unwrap().selection, "egui");
    h.text("what is it?");
    h.key(Key::Enter, Modifiers::NONE);

    let s = h.state();
    let r = s.elab("r1").expect("request sent");
    assert_eq!((r.target.as_str(), r.selection.as_str(), r.note.as_deref()), ("d1", "egui", Some("what is it?")));
    assert_eq!(h.tab.nav.mode, Mode::Normal);
}

#[test]
fn y_copies_the_visual_selection() {
    let mut h = Harness::new();
    h.move_to(item("d1"));
    h.type_keys("vwvey");
    assert_eq!(h.copied.as_deref(), Some("egui"));
    assert_eq!(h.tab.nav.mode, Mode::Normal);

    // No selection: the whole text.
    h.type_keys("vy");
    let all = h.copied.clone().unwrap();
    assert!(all.starts_with("Use egui or iced?") && all.len() > "egui".len(), "{all}");
}

#[test]
fn card_markdown_is_selected_as_shown() {
    let mut h = Harness::new();
    let context = "Run:\n```sh\ncargo test\n```\nthen `git push`.".to_owned();
    h.log.append(Actor::Agent, |_| Ok(Kind::TodoAdd { id: "t2".into(), title: "Ship **it**".into(), context: Some(context) })).unwrap();
    h.tab.reload_if_dirty_now();
    h.frame(vec![]);
    h.frame(vec![]);
    h.move_to(item("t2"));
    h.type_keys("V");
    h.key(Key::Enter, Modifiers::NONE);
    let selection = &h.tab.nav.prompt.as_ref().expect("prompt open").selection;
    assert_eq!(selection, "Ship it\nRun:\ncargo test\nthen git push.");
}

#[test]
fn e_elaborates_whole_item_and_esc_cancels() {
    let mut h = Harness::new();
    h.move_to(item("d2"));
    h.type_keys("e");
    assert_eq!(h.tab.nav.prompt.as_ref().unwrap().selection, "Name it?");
    h.key(Key::Escape, Modifiers::NONE);
    assert!(h.tab.nav.prompt.is_none());
    assert!(h.state().elabs.is_empty());
}

#[test]
fn h_l_collapse_and_expand_sections() {
    let mut h = Harness::new();
    h.move_to(item("d1"));
    h.type_keys("h");
    assert_eq!(h.cursor(), Some(Focus::Section(Section::Pending)));
    h.type_keys("h");
    assert!(!h.tab.nav.is_open(Section::Pending));
    h.type_keys("j");
    assert_ne!(h.cursor(), Some(item("d1")), "collapsed items are skipped");
    h.type_keys("k");
    h.type_keys("l");
    assert!(h.tab.nav.is_open(Section::Pending));
}

#[test]
fn mouse_mode_ignores_letters() {
    let mut h = Harness::new();
    h.vim = false;
    h.type_keys("jjx");
    assert_eq!(h.cursor(), Some(Focus::Section(Section::Pending)));
    assert!(h.state().todo("t1").unwrap().done.is_none());
}

#[test]
fn enter_on_mouse_selection_opens_prompt() {
    for vim in [true, false] {
        let mut h = Harness::new();
        h.vim = vim;
        h.tab.nav.mouse_selection =
            Some(MouseSelection { focus: item("d1"), text: "iced".into(), range: (13, 17) });
        h.key(Key::Enter, Modifiers::NONE);
        let p = h.tab.nav.prompt.as_ref().expect("prompt opened");
        assert_eq!((p.target.as_str(), p.selection.as_str()), ("d1", "iced"));
        assert_eq!(h.tab.nav.mode, Mode::Prompt);
        h.text("why?");
        h.key(Key::Enter, Modifiers::NONE);
        let r = h.state().elab("r1").cloned().expect("request sent");
        assert_eq!((r.selection.as_str(), r.note.as_deref()), ("iced", Some("why?")));
    }
}

#[test]
fn mouse_drag_select_then_enter() {
    for vim in [true, false] {
        let mut h = Harness::new();
        h.vim = vim;
        let rect = super::input::text_rects::get(&h.ctx, &item("d1")).unwrap();
        let start = rect.left_center() + vec2(1.0, 0.0);
        let end = rect.left_center() + vec2(25.0, 0.0);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        h.frame(vec![Event::PointerMoved(start)]);
        h.frame(vec![button(start, true)]);
        for i in 1..=5 {
            h.frame(vec![Event::PointerMoved(start + (end - start) * (i as f32 / 5.0))]);
        }
        h.frame(vec![button(end, false)]);
        h.frame(vec![]);
        let sel = h.tab.nav.mouse_selection.clone();
        assert!(matches!(&sel, Some(m) if m.focus == item("d1") && "Use egui or iced?".starts_with(m.text.as_str()) && !m.text.is_empty()),
            "vim={vim}: selection {sel:?}");

        // Right-click on the selection must not clear it.
        let secondary = |pressed| Event::PointerButton { pos: start, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
        h.frame(vec![Event::PointerMoved(start)]);
        h.frame(vec![secondary(true)]);
        h.frame(vec![secondary(false)]);
        h.frame(vec![]);
        let after = h.tab.nav.mouse_selection.clone().map(|m| m.text);
        assert_eq!(after, sel.map(|m| m.text), "vim={vim}: right-click kept selection");
        h.key(Key::Escape, Modifiers::NONE); // close the context menu

        h.key(Key::Enter, Modifiers::NONE);
        assert_eq!(h.tab.nav.mode, Mode::Prompt, "vim={vim}");
        h.text("why?");
        h.key(Key::Enter, Modifiers::NONE);
        assert!(h.state().elab("r1").is_some(), "vim={vim}");
    }
}

#[test]
fn withdrawn_decision_shows_in_done_without_reopen() {
    let mut h = Harness::new();
    h.log.append(Actor::Agent, |_| Ok(Kind::DecisionWithdraw { id: "d2".into() })).unwrap();
    h.tab.reload_if_dirty_now();
    h.frame(vec![]);
    h.frame(vec![]);
    h.type_keys("G"); // Done header
    h.type_keys("l"); // expand
    h.move_to(item("d2")); // reachable in Done
    h.type_keys("x"); // reopen is not allowed for withdrawn: no event
    assert_eq!(h.state().decision("d2").unwrap().status, DecisionStatus::Withdrawn);
    assert!(super::nav::item_parts(&h.tab.state, &item("d2")).iter().all(|p| p.weight == super::nav::Weight::Struck));
}

#[test]
fn notifications_only_for_new_agent_posts() {
    let mut h = Harness::new();
    assert!(h.tab.new_posts.is_empty(), "existing items on open never notify");
    h.log
        .append(Actor::Agent, |s| {
            Ok(Kind::DecisionAdd { id: s.next_decision_id(), title: "New?".into(), context: None, options: vec![] })
        })
        .unwrap();
    h.log.append(Actor::Operator, |_| Ok(Kind::TodoDone { id: "t1".into(), note: None })).unwrap();
    h.tab.reload_if_dirty_now();
    assert_eq!(h.tab.new_posts, ["Decision d3: New?"], "operator events never notify");
}

/// Resolves d1 and finishes t1 so the Done section has two items, opened.
fn harness_with_done() -> Harness {
    let mut h = Harness::new();
    let op = |k: Kind| h.log.append(Actor::Operator, |_| Ok(k)).unwrap();
    op(Kind::DecisionResolve { id: "d1".into(), text: "egui".into() });
    op(Kind::TodoDone { id: "t1".into(), note: None });
    h.tab.reload_if_dirty_now();
    h.frame(vec![]);
    h.type_keys("G"); // Done header
    h.type_keys("l"); // expand
    h
}

#[test]
fn space_marks_and_d_trashes_after_confirm() {
    let mut h = harness_with_done();
    h.move_to(item("d1"));
    h.type_keys(" ");
    h.move_to(item("t1"));
    h.type_keys(" ");
    assert_eq!(h.tab.nav.marked.len(), 2);
    h.type_keys("d");
    assert_eq!(h.tab.confirm_trash.as_deref(), Some(&["d1".to_owned(), "t1".to_owned()][..]));
    // Board::frame doesn't run the app's dialog; confirm the way it does.
    let ids = h.tab.confirm_trash.take().unwrap();
    assert!(h.tab.send(Kind::Trash { ids }));
    let s = h.state();
    assert!(s.decision("d1").is_none() && s.todo("t1").is_none());
    assert!(s.decision("d2").is_some(), "pending items untouched");
}

#[test]
fn d_without_marks_trashes_cursor_item_only_if_finished() {
    let mut h = harness_with_done();
    h.move_to(item("t1"));
    h.type_keys("d");
    assert_eq!(h.tab.confirm_trash.as_deref(), Some(&["t1".to_owned()][..]));

    // A pending item can be selected (to fold it), but `d` never removes it.
    let mut h = Harness::new();
    h.move_to(item("d1")); // pending
    h.type_keys(" ");
    assert_eq!(h.tab.nav.marked.iter().collect::<Vec<_>>(), ["d1"]);
    h.type_keys("d");
    assert!(h.tab.confirm_trash.is_none(), "pending items can't be removed");
    h.tab.nav.marked.clear();
    h.type_keys("d");
    assert!(h.tab.confirm_trash.is_none());
}

/// d1 resolved with an answered elaboration r1 (old), plus an answered r2
/// on pending d2 and an unanswered r3 on pending d2.
fn harness_with_elabs() -> Harness {
    let mut h = Harness::new();
    let op = |k: Kind| h.log.append(Actor::Operator, |_| Ok(k)).unwrap();
    let agent = |k: Kind| h.log.append(Actor::Agent, |_| Ok(k)).unwrap();
    let ask = |rid: &str, target: &str| Kind::ElabRequest { rid: rid.into(), target: target.into(), selection: "x".into(), note: None, parent: None };
    op(ask("r1", "d1"));
    agent(Kind::ElabAdd { rid: "r1".into(), text_md: "**old** answer".into() });
    op(Kind::DecisionResolve { id: "d1".into(), text: "egui".into() });
    op(ask("r2", "d2"));
    agent(Kind::ElabAdd { rid: "r2".into(), text_md: "newer".into() });
    op(ask("r3", "d2"));
    h.tab.reload_if_dirty_now();
    h.frame(vec![]);
    h.frame(vec![]);
    h
}

#[test]
fn elaborations_auto_collapse_only_old_answers() {
    let h = harness_with_elabs();
    let open = |rid| super::nav::elab_auto_open(&h.tab.state, rid);
    assert!(!open("r1"), "answered, item resolved, not newest: collapsed");
    assert!(open("r2"), "newest answer stays open");
    assert!(open("r3"), "unanswered stays open");
}

#[test]
fn o_and_za_fold_an_elaboration_and_v_unfolds() {
    let mut h = harness_with_elabs();
    h.move_to(Focus::Elab("r1".into()));
    assert!(!h.tab.nav.elab_is_open(&h.tab.state, "r1"));
    h.type_keys("o");
    assert!(h.tab.nav.elab_is_open(&h.tab.state, "r1"));
    h.type_keys("za");
    assert!(!h.tab.nav.elab_is_open(&h.tab.state, "r1"), "za folds the elaboration, not the section");
    assert!(h.tab.nav.is_open(Section::Elabs));
    h.type_keys("v");
    assert!(h.tab.nav.elab_is_open(&h.tab.state, "r1"), "selecting text unfolds it");
}

#[test]
fn elaborations_can_be_marked_and_trashed() {
    let mut h = harness_with_elabs();
    h.move_to(Focus::Elab("r3".into())); // unanswered: trashing cancels it
    h.type_keys(" ");
    h.move_to(Focus::Elab("r1".into()));
    h.type_keys(" ");
    h.type_keys("d");
    let ids = h.tab.confirm_trash.take().expect("asks to confirm");
    assert_eq!(ids, ["r1", "r3"]);
    assert!(h.tab.send(Kind::Trash { ids }));
    let s = h.state();
    assert!(s.elab("r1").is_none() && s.elab("r3").is_none() && s.elab("r2").is_some());
}

#[test]
fn shift_click_marks_a_range_within_one_group() {
    let mut h = harness_with_done(); // Done: d1, then t1
    h.log.append(Actor::Operator, |_| Ok(Kind::DecisionResolve { id: "d2".into(), text: "x".into() })).unwrap();
    h.tab.reload_if_dirty_now();
    h.frame(vec![]); // Done order is now d1, d2, t1
    assert!(h.tab.nav.mark_groups.iter().any(|g| g == &["d1", "d2", "t1"]), "{:?}", h.tab.nav.mark_groups);

    h.tab.nav.click_mark("d1", false);
    h.tab.nav.click_mark("t1", true);
    h.frame(vec![]);
    assert_eq!(h.tab.nav.marked.iter().collect::<Vec<_>>(), ["d1", "d2", "t1"]);

    // Shift-click into another group only toggles that item.
    h.tab.nav.marked.clear();
    h.tab.nav.click_mark("t1", false);
    h.tab.nav.click_mark("r9", true);
    h.frame(vec![]);
    assert_eq!(h.tab.nav.marked.iter().collect::<Vec<_>>(), ["r9", "t1"]);
}

#[test]
fn zr_zm_fold_selected_or_all_and_esc_clears_selection() {
    let mut h = harness_with_elabs();
    let open = |h: &Harness, rid: &str| h.tab.nav.elab_is_open(&h.tab.state, rid);
    h.type_keys("zM");
    assert!(!open(&h, "r1") && !open(&h, "r2") && !open(&h, "r3"), "nothing selected: all collapse");
    h.move_to(Focus::Elab("r2".into()));
    h.type_keys(" ");
    h.type_keys("zR");
    assert!(open(&h, "r2") && !open(&h, "r1"), "with a selection, only it expands");
    h.key(Key::Escape, Modifiers::NONE);
    assert!(h.tab.nav.marked.is_empty());
}

#[test]
fn zoom_overlay_keyboard_flow() {
    let mut h = harness_with_elabs(); // display order: r3, r2, r1
    h.move_to(Focus::Elab("r3".into()));
    h.type_keys("K");
    assert_eq!(h.tab.nav.zoom.as_deref(), Some("r3"));

    let cursor = h.cursor();
    h.type_keys("j"); // scrolls the overlay, not the board
    assert_eq!(h.cursor(), cursor, "board keys don't leak through");

    h.type_keys("n");
    assert_eq!(h.tab.nav.zoom.as_deref(), Some("r2"), "n goes to the next (older) one");
    h.type_keys("n");
    h.type_keys("n");
    assert_eq!(h.tab.nav.zoom.as_deref(), Some("r1"), "stops at the last");
    h.type_keys("p");
    assert_eq!(h.tab.nav.zoom.as_deref(), Some("r2"));

    h.type_keys("e");
    assert!(h.tab.nav.zoom.is_none(), "follow-up closes the overlay");
    assert_eq!(h.tab.nav.prompt.as_ref().map(|p| p.selection.as_str()), Some("newer"));
    h.key(Key::Escape, Modifiers::NONE); // cancel the prompt

    h.move_to(Focus::Elab("r1".into()));
    h.type_keys("K");
    assert!(h.tab.nav.zoom.is_some());
    h.key(Key::Escape, Modifiers::NONE);
    assert!(h.tab.nav.zoom.is_none());
}

#[test]
fn zoom_closes_when_its_elaboration_is_trashed() {
    let mut h = harness_with_elabs();
    h.tab.nav.open_zoom("r2");
    h.frame(vec![]);
    assert!(h.tab.send(Kind::Trash { ids: vec!["r2".into()] }));
    h.frame(vec![]);
    h.frame(vec![]);
    assert!(h.tab.nav.zoom.is_none());
}

#[test]
fn zoom_panel_size_does_not_depend_on_content() {
    let mut h = harness_with_elabs(); // r1 "**old** answer", r2 "newer": both short
    let long = (0..200).map(|i| format!("line {i}\n\n")).collect::<String>();
    h.log.append(Actor::Operator, |_| Ok(Kind::ElabRequest { rid: "r4".into(), target: "d2".into(), selection: "y".into(), note: None, parent: None })).unwrap();
    h.log.append(Actor::Agent, |_| Ok(Kind::ElabAdd { rid: "r4".into(), text_md: long })).unwrap();
    h.tab.reload_if_dirty_now();
    let size = |h: &mut Harness, rid: &str| {
        h.tab.nav.open_zoom(rid);
        for _ in 0..3 {
            h.frame(vec![]);
        }
        h.ctx.memory(|m| m.area_rect(egui::Id::new("zoom"))).expect("zoom panel shown").size()
    };
    let short = size(&mut h, "r2");
    let tall = size(&mut h, "r4");
    assert_eq!(short, tall);
    assert!(tall.y > 900.0 * 0.7, "fills most of the window height, got {tall:?}");
}

#[test]
fn closing_tabs_keeps_active_index_valid() {
    use super::active_after_close as after;
    assert_eq!(after(2, 0, 2), 1, "closing a tab left of the active one shifts it");
    assert_eq!(after(2, 2, 2), 1, "closing the last, active tab selects the new last");
    assert_eq!(after(0, 0, 2), 0, "closing the first, active tab selects the next");
    assert_eq!(after(0, 2, 2), 0, "closing a tab right of the active one keeps it");
    assert_eq!(after(0, 0, 0), 0, "closing the only tab");
}

#[test]
fn default_fonts_have_glyphs_we_use() {
    let ctx = egui::Context::default();
    let _ = ctx.run_ui(RawInput::default(), |_| {});
    let font = egui::FontId::proportional(14.0);
    // Every symbol drawn outside plain text. Many arrows and checkmarks
    // (→ ✓ ✔ ▶) are NOT in egui's default fonts and render as boxes.
    let src = [include_str!("mod.rs"), include_str!("board.rs"), include_str!("../../crates/todai-client/src/cardtext.rs")].concat();
    // 💀 is only in the window title and notifications, which the compositor
    // and notification daemon draw with system fonts; egui can't draw it.
    let used: String = src.chars().filter(|c| !c.is_ascii() && *c != '💀').collect();
    let missing: String = used.chars().filter(|c| !ctx.fonts_mut(|f| f.has_glyph(&font, *c))).collect();
    assert!(missing.is_empty(), "default fonts lack: {missing}");
}

#[test]
fn follow_up_joins_the_thread_and_renders_as_one_card() {
    let mut h = harness_with_elabs();
    h.move_to(Focus::Elab("r2".into()));
    h.type_keys("e");
    let p = h.tab.nav.prompt.as_ref().expect("prompt open");
    assert_eq!((p.parent.as_deref(), p.selection.as_str()), (Some("r2"), "newer"));
    h.text("go on");
    h.key(Key::Enter, Modifiers::NONE);
    let s = h.state();
    let r4 = s.elab("r4").expect("follow-up sent");
    assert_eq!((r4.target.as_str(), r4.parent.as_deref()), ("d2", Some("r2")));

    h.log.append(Actor::Agent, |_| Ok(Kind::ElabAdd { rid: "r4".into(), text_md: "zebra stripes".into() })).unwrap();
    h.tab.reload_if_dirty_now();
    h.frame(vec![]);
    h.frame(vec![]);
    let elab_cards: Vec<_> = h.tab.nav.right.iter().chain(&h.tab.nav.left).filter(|f| matches!(f, Focus::Elab(_))).cloned().collect();
    assert!(elab_cards.contains(&Focus::Elab("r2".into())) && !elab_cards.contains(&Focus::Elab("r4".into())));
    assert_eq!(elab_cards.len(), 3, "r1, r2 (with r4), r3");

    // Selecting a word in a later turn replies to that turn.
    h.move_to(Focus::Elab("r2".into()));
    h.type_keys("v");
    h.type_keys("w"); // "newer" -> "zebra"
    h.key(Key::Enter, Modifiers::NONE);
    let p = h.tab.nav.prompt.as_ref().expect("prompt open");
    assert_eq!((p.parent.as_deref(), p.selection.as_str()), (Some("r4"), "zebra"));
}

#[test]
fn zoom_on_items_steps_through_the_left_column() {
    let mut h = harness_with_elabs(); // left column: d2, t1 pending; d1 done (collapsed)
    h.move_to(item("d2"));
    h.type_keys("K");
    assert_eq!(h.tab.nav.zoom.as_deref(), Some("d2"), "K on an item zooms the item");
    h.frame(vec![]);
    assert!(h.ctx.memory(|m| m.area_rect(egui::Id::new("zoom"))).is_some(), "overlay shown");
    h.type_keys("n");
    assert_eq!(h.tab.nav.zoom.as_deref(), Some("t1"), "n goes to the next item");
    h.type_keys("p");
    assert_eq!(h.tab.nav.zoom.as_deref(), Some("d2"));
    h.type_keys("e");
    assert!(h.tab.nav.zoom.is_none(), "e closes the overlay");
    let p = h.tab.nav.prompt.as_ref().expect("elaborates on the whole item");
    assert_eq!((p.target.as_str(), p.parent.as_deref()), ("d2", None));
}

#[test]
fn hack_backs_up_body_text_after_the_system_font() {
    let ctx = egui::Context::default();
    ctx.set_fonts(super::font_definitions(None, None));
    let _ = ctx.run_ui(RawInput::default(), |_| {});
    let font = egui::FontId::proportional(14.0);
    let missing: String = "→←⇒►─".chars().filter(|c| !ctx.fonts_mut(|f| f.has_glyph(&font, *c))).collect();
    assert!(missing.is_empty(), "body text lacks: {missing}");

    let defs = super::font_definitions(Some(b"a".to_vec()), Some(b"b".to_vec()));
    let prop = &defs.families[&egui::FontFamily::Proportional];
    let hack = prop.iter().position(|f| f == "Hack");
    assert_eq!((prop.first().map(String::as_str), prop.last().map(String::as_str)), (Some("system"), Some("symbols")));
    assert_eq!(hack, Some(prop.len() - 2), "Hack just before the symbol font");
    assert!(super::load_font("/nonexistent".into()).is_none());
    assert!(super::load_font(file!().into()).is_none(), "a file that isn't a font is skipped");
}

/// The board list overlay on its own: keys through `input::handle_boards`
/// (as `App::ui` feeds it) and what it draws.
mod boards {
    use super::*;
    use todai_client::boardlist::{Action, BoardList, Source};
    use todai_client::tab::Location;

    struct ListHarness {
        ctx: egui::Context,
        list: BoardList,
        vim: bool,
        _dir: tempfile::TempDir,
        paths: Vec<std::path::PathBuf>,
    }

    impl ListHarness {
        fn new() -> ListHarness {
            let dir = tempfile::tempdir().unwrap();
            let paths: Vec<_> = ["alpha/main", "alpha/docs", "beta/release"]
                .iter()
                .map(|p| {
                    let (proj, name) = p.split_once('/').unwrap();
                    let path = dir.path().join(proj).join(".agents/todai").join(format!("{name}.jsonl"));
                    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                    Log::new(path.clone())
                        .append(Actor::Agent, |_| Ok(Kind::TodoAdd { id: "t1".into(), title: "x".into(), context: None }))
                        .unwrap();
                    path
                })
                .collect();
            let list = BoardList::new(&paths, &[], todai_client::boardlist::now_ms());
            ListHarness { ctx: egui::Context::default(), list, vim: true, _dir: dir, paths }
        }

        /// One frame: input as the window handles it, then the overlay drawn.
        fn frame(&mut self, events: Vec<Event>) -> Option<Action> {
            let raw = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0))),
                events,
                ..Default::default()
            };
            let (list, vim) = (&mut self.list, self.vim);
            let mut action = None;
            let mut once = true;
            let _ = self.ctx.run_ui(raw, |ui| {
                if std::mem::take(&mut once) {
                    action = super::super::input::handle_boards(ui.ctx(), list, vim);
                }
                if let Some(a) = super::super::boards::show(ui.ctx(), list, vim) {
                    action = Some(a);
                }
            });
            action
        }

        fn text(&mut self, s: &str) -> Option<Action> {
            self.frame(vec![Event::Text(s.into())])
        }

        fn key(&mut self, key: Key) -> Option<Action> {
            let ev = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
            self.frame(vec![ev(true), ev(false)])
        }
    }

    #[test]
    fn keys_move_filter_and_open() {
        let mut h = ListHarness::new();
        assert_eq!(h.frame(vec![]), None, "draws without acting");
        // Sorted by project, then name: alpha/docs, alpha/main, beta/release.
        h.text("j");
        assert_eq!(h.key(Key::Enter), Some(Action::Open(Location::File(h.paths[0].clone()))));
        h.text("/");
        h.text("rel");
        h.key(Key::Backspace);
        assert_eq!(h.list.filter, "re");
        h.key(Key::Enter);
        assert_eq!(h.key(Key::Enter), Some(Action::Open(Location::File(h.paths[2].clone()))));
        assert_eq!(h.key(Key::Escape), None, "first Esc clears the filter");
        assert_eq!(h.key(Key::Escape), Some(Action::Close));
    }

    #[test]
    fn marks_archive_delete_and_new() {
        let mut h = ListHarness::new();
        h.text(" ");
        h.text("j");
        h.text(" ");
        let sources = |rows: &Vec<todai_client::boardlist::Row>| rows.iter().map(|r| r.source.clone()).collect::<Vec<_>>();
        let want = vec![Source::Local(h.paths[1].clone()), Source::Local(h.paths[0].clone())];
        assert!(matches!(h.text("d"), Some(Action::Delete(r)) if sources(&r) == want));
        assert!(matches!(h.text("a"), Some(Action::ToggleArchive(r)) if sources(&r) == want));
        h.text("n");
        h.text("notes");
        let Some(Action::Create { next_to, name }) = h.key(Key::Enter) else { panic!("no create") };
        assert_eq!((next_to.source, name.as_str()), (Source::Local(h.paths[0].clone()), "notes"), "the cursor's board: alpha/main");
    }

    #[test]
    fn mouse_mode_types_into_the_filter() {
        let mut h = ListHarness::new();
        h.vim = false;
        assert_eq!(h.text("d"), None, "a letter filters instead of deleting");
        assert_eq!(h.list.filter, "d");
        assert_eq!(h.list.visible().len(), 1, "alpha/docs");
    }
}

#[test]
fn the_link_marks_have_glyphs() {
    // Tab titles carry Link::mark(); a missing glyph would draw as a box.
    let h = Harness::new();
    h.ctx.set_fonts(super::font_definitions(None, None));
    let _ = h.ctx.run_ui(RawInput::default(), |_| {});
    use todai_client::tab::Link;
    for link in [Link::Connecting, Link::Offline, Link::Unavailable] {
        let mark = link.mark().unwrap();
        assert!(h.ctx.fonts_mut(|f| f.has_glyphs(&egui::FontId::proportional(14.0), mark)), "no glyph for {mark}");
    }
}

fn harness_with_flow() -> Harness {
    use crate::store::FlowStatus;
    let h = Harness::new();
    let node = |id: &str, parent: Option<&str>, links: Vec<String>, status| {
        h.log
            .append(Actor::Agent, |_| {
                Ok(Kind::FlowAdd {
                    id: id.into(),
                    title: format!("Activity {id}"),
                    parent: parent.map(Into::into),
                    summary: Some(format!("**{id}** summary")),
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
    let mut h = h;
    h.tab.reload_if_dirty_now();
    h.frame(vec![]);
    h
}

#[test]
fn flow_overlay_keyboard_flow() {
    use crate::store::FlowStatus;
    let mut h = harness_with_flow();
    let board_cursor = h.cursor();
    h.type_keys("f");
    assert!(h.tab.nav.flow.open);
    assert_eq!(h.tab.nav.flow.cursor.as_deref(), Some("f2"), "opens on what is being done now");

    h.type_keys("j");
    assert_eq!(h.tab.nav.flow.cursor.as_deref(), Some("f3"));
    assert_eq!(h.cursor(), board_cursor, "board keys don't leak through");

    // Switch to the parked branch: the old focus is parked, by the operator.
    h.type_keys("a");
    let s = h.state();
    assert_eq!(s.flow("f3").unwrap().status, FlowStatus::Active);
    assert_eq!(s.flow("f2").unwrap().status, FlowStatus::Parked);
    assert_eq!(s.flow("f3").unwrap().status_by, Actor::Operator);

    // h goes to the parent, h again folds it, l unfolds.
    h.type_keys("h");
    assert_eq!(h.tab.nav.flow.cursor.as_deref(), Some("f1"));
    h.type_keys("h");
    assert!(h.tab.nav.flow.collapsed.contains("f1"));
    h.type_keys("l");
    assert!(!h.tab.nav.flow.collapsed.contains("f1"));

    // 2 opens f3's second link over the tree; Esc comes back to the tree.
    h.type_keys("jj2");
    assert_eq!(h.tab.nav.zoom.as_deref(), Some("d2"));
    h.key(Key::Escape, Modifiers::NONE);
    assert!(h.tab.nav.zoom.is_none());
    assert!(h.tab.nav.flow.open, "closing the item returns to the tree");
    h.key(Key::Escape, Modifiers::NONE);
    assert!(!h.tab.nav.flow.open);
    assert_eq!(h.cursor(), Some(item("d2")), "the board is left on the linked item");

    // Reopening keeps the selection.
    h.type_keys("f");
    assert_eq!(h.tab.nav.flow.cursor.as_deref(), Some("f3"));
    h.type_keys("q");
    assert!(!h.tab.nav.flow.open);
}

#[test]
fn flow_overlay_in_mouse_mode_and_empty() {
    let mut h = Harness::new();
    h.tab.nav.toggle_flow(&h.tab.state);
    h.frame(vec![]);
    h.frame(vec![]);
    assert!(h.tab.nav.flow.open, "an empty flow still opens, with a hint");
    h.key(Key::Escape, Modifiers::NONE);
    assert!(!h.tab.nav.flow.open);

    let mut h = harness_with_flow();
    h.vim = false;
    h.type_keys("f");
    assert!(!h.tab.nav.flow.open, "mouse mode: letters do nothing");
    h.tab.nav.toggle_flow(&h.tab.state); // the button or Ctrl+Shift+F
    h.frame(vec![]);
    h.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(h.tab.nav.flow.cursor.as_deref(), Some("f3"), "arrows still move");
    h.type_keys("x");
    assert_eq!(h.state().flow("f3").unwrap().status, crate::store::FlowStatus::Parked, "letters don't act");
}

#[test]
fn flow_window_glyphs() {
    let h = Harness::new();
    h.ctx.set_fonts(super::font_definitions(None, None));
    let _ = h.ctx.run_ui(RawInput::default(), |_| {});
    for g in ["›", "●", "…", "→"] {
        assert!(h.ctx.fonts_mut(|f| f.has_glyphs(&egui::FontId::proportional(14.0), g)), "no glyph for {g}");
    }
}

#[test]
fn flow_panel_fits_the_screen_side_by_side_and_stacked() {
    // A wide window lays the tree and details side by side; neither layout
    // may grow the panel past its size (it once grew past the real screen
    // and the window went blank).
    for screen in [vec2(1400.0, 950.0), vec2(700.0, 900.0), vec2(2400.0, 1400.0)] {
        let mut h = harness_with_flow();
        h.screen = screen;
        h.type_keys("f");
        for _ in 0..3 {
            h.frame(vec![]);
        }
        let panel = h.ctx.memory(|m| m.area_rect(egui::Id::new("flow"))).expect("flow panel shown");
        let shown = Rect::from_min_size(Pos2::ZERO, screen);
        assert!(shown.contains_rect(panel), "{panel:?} leaves the {screen:?} screen");
        // 85% of the screen (at most 1200 wide), plus the frame.
        let max_w = (screen.x * 0.85).min(1200.0) + 40.0;
        assert!(panel.width() <= max_w && panel.height() <= screen.y * 0.85 + 40.0, "{panel:?} grew on {screen:?}");
    }
}

#[test]
fn item_cards_fold_with_o_and_z() {
    let mut h = Harness::new();
    h.move_to(item("d1"));
    let text = |h: &Harness| super::input::text_rects::get(&h.ctx, &item("d1"));
    assert!(text(&h).is_some(), "expanded by default");
    h.type_keys("zc");
    h.frame(vec![]);
    assert!(!h.tab.nav.item_is_open("d1"));
    assert!(text(&h).is_none(), "collapsed: only the title, no selectable text");
    assert!(h.tab.nav.is_open(Section::Pending), "zc on an item folds the item, not its section");
    h.type_keys("o");
    h.frame(vec![]);
    assert!(h.tab.nav.item_is_open("d1") && text(&h).is_some());
    h.type_keys("za");
    assert!(!h.tab.nav.item_is_open("d1"));
    h.type_keys("v");
    assert!(h.tab.nav.item_is_open("d1"), "visual mode unfolds: hidden text can't be selected");
}

#[test]
fn selected_items_and_elaborations_expand_and_collapse_together() {
    let mut h = harness_with_elabs(); // d1 resolved, d2 pending; r1 collapsed, r2 and r3 open
    let open = |h: &Harness, id: &str| h.tab.nav.is_folded_open(&h.tab.state, id);
    h.tab.nav.set_open(Section::Done, true);
    h.frame(vec![]);
    // In screen order (move_to only goes down): Pending, Elaborations, Done.
    for f in [item("d2"), Focus::Elab("r2".into()), Focus::Elab("r1".into()), item("d1")] {
        h.move_to(f);
        h.type_keys(" ");
    }
    assert_eq!(h.tab.nav.marked.len(), 4, "pending items are selectable too");

    h.type_keys("zM");
    assert!(["d1", "d2", "r1", "r2"].iter().all(|id| !open(&h, id)), "all collapsed, r1 already was");
    assert!(open(&h, "r3") && open(&h, "t1"), "unselected ones untouched");

    h.tab.nav.item_open.insert("d2".into(), true); // one of them expanded by hand first
    h.tab.nav.fold_marked(&h.tab.state, true); // the action bar's Expand
    assert!(["d1", "d2", "r1", "r2"].iter().all(|id| open(&h, id)), "all expanded, d2 stays expanded");
    h.tab.nav.fold_marked(&h.tab.state, true);
    assert!(open(&h, "d2"), "expanding again changes nothing");

    // Delete takes only what can go: d1 (finished) and the elaborations.
    h.type_keys("d");
    assert_eq!(h.tab.confirm_trash.as_deref(), Some(&["d1".to_owned(), "r1".to_owned(), "r2".to_owned()][..]));

    // Nothing selected: zM folds everything.
    h.tab.confirm_trash = None;
    h.tab.nav.marked.clear();
    h.type_keys("zM");
    assert!(["d1", "d2", "t1", "r1", "r2", "r3"].iter().all(|id| !open(&h, id)));
}

#[test]
fn assumed_decisions_come_first_as_a_tree_and_keep_resolves() {
    let mut h = Harness::new(); // d1, d2 pending, t1
    let op = |k: Kind| h.log.append(Actor::Operator, |_| Ok(k)).unwrap();
    let agent = |k: Kind| h.log.append(Actor::Agent, |_| Ok(k)).unwrap();
    let add = |id: &str, t: &str| Kind::DecisionAdd { id: id.into(), title: t.into(), context: None, options: vec![] };
    let assume = |id: &str, text: &str, after: &[&str]| Kind::DecisionAssume {
        id: id.into(),
        text: text.into(),
        after: after.iter().map(|a| a.to_string()).collect(),
    };
    agent(add("d3", "Steak rarity?"));
    agent(add("d4", "Sauce?"));
    op(Kind::Away { on: true });
    agent(assume("d4", "pepper", &["d3"]));
    agent(assume("d3", "rare", &["d2"]));
    agent(assume("d2", "steak", &[]));
    h.tab.reload_if_dirty_now();
    h.frame(vec![]);
    h.frame(vec![]);
    let items: Vec<String> =
        h.tab.nav.left.iter().filter_map(|f| if let Focus::Item(id) = f { Some(id.clone()) } else { None }).collect();
    assert_eq!(items[..5], ["d2", "d3", "d4", "d1", "t1"], "audit first, parents before what depends on them");
    let pending_group = h.tab.nav.mark_groups.iter().find(|g| g.contains(&"d1".to_owned())).unwrap();
    assert_eq!(pending_group[..4], ["d2", "d3", "d4", "d1"], "shift-click ranges follow the screen");

    // Keep = resolve with the agent's answer (the Keep button's action).
    assert!(h.tab.send(Kind::DecisionResolve { id: "d2".into(), text: "steak".into() }));
    h.tab.reload_if_dirty_now();
    let s = h.state();
    assert!(!s.decision("d2").unwrap().assumption_changed() && s.decision("d3").unwrap().awaits_audit());
}

#[test]
fn away_toggle_targets_every_open_board() {
    use todai_client::tab::{away_since, away_target};
    let state = |away: Option<u64>| {
        let mut s = todai_core::store::State::default();
        s.away = away;
        s
    };
    let (here, away, later) = (state(None), state(Some(5)), state(Some(9)));
    assert!(away_target([&here, &away]), "anyone here: mark all away");
    assert!(!away_target([&away, &later]), "all away: back");
    assert!(away_target([]), "no boards: away (a no-op)");
    assert_eq!(away_since([&away, &later]), Some(5));
    assert_eq!(away_since([&here, &away]), None);

    let mut h = Harness::new();
    let mut out = None;
    h.type_keys("g");
    let raw = RawInput { events: vec![Event::Text("A".into())], ..Default::default() };
    let _ = h.ctx.run_ui(raw, |ui| out = Some(super::input::handle(ui.ctx(), &mut h.tab, true)));
    assert!(out.unwrap().toggle_away, "gA asks the window to toggle away");
}
