use super::*;

fn tmp_log() -> (tempfile::TempDir, Log) {
    let dir = tempfile::tempdir().unwrap();
    let log = Log::new(dir.path().join("x.jsonl"));
    (dir, log)
}

fn add_decision(log: &Log, title: &str) -> String {
    let e = log
        .append(Actor::Agent, |s| {
            Ok(Kind::DecisionAdd {
                id: s.next_decision_id(),
                title: title.into(),
                context: None,
                options: vec![],
            })
        })
        .unwrap();
    match e.kind {
        Kind::DecisionAdd { id, .. } => id,
        _ => unreachable!(),
    }
}

#[test]
fn missing_file_is_empty() {
    let (_d, log) = tmp_log();
    assert!(log.load().unwrap().is_empty());
}

#[test]
fn resolve_flow_and_ids() {
    let (_d, log) = tmp_log();
    assert_eq!(add_decision(&log, "a?"), "d1");
    assert_eq!(add_decision(&log, "b?"), "d2");
    log.append(Actor::Operator, |_| Ok(Kind::DecisionResolve { id: "d2".into(), text: "yes".into() }))
        .unwrap();

    let (_, s) = log.load_state().unwrap();
    assert_eq!(s.decision("d1").unwrap().status, DecisionStatus::Pending);
    assert!(matches!(&s.decision("d2").unwrap().status, DecisionStatus::Resolved { text, .. } if text == "yes"));
    assert_eq!(s.last_seq, 3);
}

#[test]
fn actor_and_target_validation() {
    let (_d, log) = tmp_log();
    add_decision(&log, "a?");
    let agent_resolves =
        log.append(Actor::Agent, |_| Ok(Kind::DecisionResolve { id: "d1".into(), text: "x".into() }));
    assert!(agent_resolves.is_err());
    let unknown =
        log.append(Actor::Operator, |_| Ok(Kind::DecisionResolve { id: "d9".into(), text: "x".into() }));
    assert!(unknown.is_err());
    let reopen_pending = log.append(Actor::Operator, |_| Ok(Kind::DecisionReopen { id: "d1".into() }));
    assert!(reopen_pending.is_err());
    // Rejected appends leave the log untouched.
    assert_eq!(log.load().unwrap().len(), 1);
}

#[test]
fn unprocessed_until_acked() {
    let (_d, log) = tmp_log();
    add_decision(&log, "a?");
    log.append(Actor::Operator, |_| Ok(Kind::DecisionResolve { id: "d1".into(), text: "x".into() }))
        .unwrap();
    let (ev, s) = log.load_state().unwrap();
    assert_eq!(unprocessed(&ev, &s).len(), 1);

    log.append(Actor::Agent, |s| Ok(Kind::Ack { upto_seq: s.last_seq })).unwrap();
    let (ev, s) = log.load_state().unwrap();
    assert!(unprocessed(&ev, &s).is_empty());
}

#[test]
fn elaboration_roundtrip() {
    let (_d, log) = tmp_log();
    add_decision(&log, "Use X or Y?");
    log.append(Actor::Operator, |s| {
        Ok(Kind::ElabRequest {
            rid: s.next_elab_id(),
            target: "d1".into(),
            selection: "X".into(),
            note: Some("what is X".into()),
            parent: None,
        })
    })
    .unwrap();
    log.append(Actor::Agent, |_| Ok(Kind::ElabAdd { rid: "r1".into(), text_md: "X is **fast**".into() }))
        .unwrap();
    let (_, s) = log.load_state().unwrap();
    assert_eq!(s.elab("r1").unwrap().answer.as_deref(), Some("X is **fast**"));
}

#[test]
fn torn_trailing_line_ignored() {
    let (_d, log) = tmp_log();
    add_decision(&log, "a?");
    let mut f = OpenOptions::new().append(true).open(log.path()).unwrap();
    f.write_all(br#"{"seq":2,"ts":0,"by":"ag"#).unwrap();
    assert_eq!(log.load().unwrap().len(), 1);
}

#[test]
fn concurrent_appends_stay_consistent() {
    let (_d, log) = tmp_log();
    let threads: Vec<_> = (0..4)
        .map(|_| {
            let log = log.clone();
            std::thread::spawn(move || {
                for _ in 0..250 {
                    log.append(Actor::Agent, |s| {
                        Ok(Kind::TodoAdd { id: s.next_todo_id(), title: "t".into(), context: None })
                    })
                    .unwrap();
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    let (ev, s) = log.load_state().unwrap();
    assert_eq!(ev.len(), 1000);
    assert!(ev.windows(2).all(|w| w[1].seq == w[0].seq + 1));
    assert_eq!(s.todos.last().unwrap().id, "t1000");
}

#[test]
fn trash_removes_finished_items_and_keeps_ids_unique() {
    let (_d, log) = tmp_log();
    add_decision(&log, "a?");
    add_decision(&log, "b?");
    let op = |k: Kind| log.append(Actor::Operator, |_| Ok(k));
    op(Kind::DecisionResolve { id: "d1".into(), text: "x".into() }).unwrap();
    op(Kind::ElabRequest { rid: "r1".into(), target: "d1".into(), selection: "a".into(), note: None, parent: None }).unwrap();

    assert!(op(Kind::Trash { ids: vec!["d2".into()] }).is_err(), "pending items can't be trashed");
    assert!(op(Kind::Trash { ids: vec![] }).is_err());
    op(Kind::Trash { ids: vec!["d1".into()] }).unwrap();

    let (ev, s) = log.load_state().unwrap();
    assert!(s.decision("d1").is_none() && s.elab("r1").is_none(), "item and its elaborations are gone");
    assert_eq!(add_decision(&log, "c?"), "d3", "ids are not reused");
    // Late agent events about trashed things are accepted, and ignored.
    log.append(Actor::Agent, |_| Ok(Kind::ElabAdd { rid: "r1".into(), text_md: "late".into() })).unwrap();
    assert!(op(Kind::DecisionReopen { id: "d1".into() }).is_err());
    // Elaborations can be trashed on their own, answered or not.
    op(Kind::ElabRequest { rid: "r2".into(), target: "d2".into(), selection: "b".into(), note: None, parent: None }).unwrap();
    op(Kind::Trash { ids: vec!["r2".into()] }).unwrap();
    let (_, s2) = log.load_state().unwrap();
    assert!(s2.elab("r2").is_none() && s2.decision("d2").is_some());
    log.append(Actor::Agent, |_| Ok(Kind::ElabAdd { rid: "r2".into(), text_md: "late".into() })).unwrap();
    // The agent is never told about trashing.
    assert!(unprocessed(&ev, &s).iter().all(|e| !matches!(e.kind, Kind::Trash { .. })));
}

#[test]
fn todo_json_distinguishes_done_without_note() {
    let (_d, log) = tmp_log();
    log.append(Actor::Agent, |s| Ok(Kind::TodoAdd { id: s.next_todo_id(), title: "a".into(), context: None })).unwrap();
    let v = |log: &Log| serde_json::to_value(&log.load_state().unwrap().1.todos[0]).unwrap();
    assert_eq!(v(&log)["done"], false);
    log.append(Actor::Operator, |_| Ok(Kind::TodoDone { id: "t1".into(), note: None })).unwrap();
    assert_eq!((v(&log)["done"].clone(), v(&log)["note"].clone()), (serde_json::json!(true), serde_json::Value::Null));
}

#[test]
fn follow_ups_form_threads() {
    let (_d, log) = tmp_log();
    add_decision(&log, "a?");
    add_decision(&log, "b?");
    let op = |k: Kind| log.append(Actor::Operator, |_| Ok(k));
    let agent = |rid: &str| log.append(Actor::Agent, |_| Ok(Kind::ElabAdd { rid: rid.into(), text_md: "ok".into() }));
    let ask = |rid: &str, target: &str, parent: Option<&str>| Kind::ElabRequest {
        rid: rid.into(),
        target: target.into(),
        selection: "s".into(),
        note: None,
        parent: parent.map(Into::into),
    };
    op(ask("r1", "d1", None)).unwrap();
    agent("r1").unwrap();
    op(ask("r2", "d1", None)).unwrap();
    op(ask("r3", "d1", Some("r1"))).unwrap();
    assert!(op(ask("r9", "d1", Some("r8"))).is_err(), "unknown parent");
    assert!(op(ask("r9", "d2", Some("r1"))).is_err(), "parent about another item");
    agent("r3").unwrap();
    op(ask("r4", "d1", Some("r3"))).unwrap();

    let (_, s) = log.load_state().unwrap();
    assert_eq!(s.thread_root("r4"), "r1");
    let threads: Vec<Vec<&str>> = s.threads().iter().map(|t| t.iter().map(|r| r.rid.as_str()).collect()).collect();
    assert_eq!(threads, [vec!["r1", "r3", "r4"], vec!["r2"]], "oldest first inside, newest activity first outside");

    // Trashing any turn takes the whole thread.
    op(Kind::Trash { ids: vec!["r3".into()] }).unwrap();
    let (_, s) = log.load_state().unwrap();
    assert!(s.elab("r1").is_none() && s.elab("r4").is_none() && s.elab("r2").is_some());
    agent("r4").unwrap(); // late answer to a trashed follow-up is ignored
}

#[test]
fn requests_without_parent_still_parse() {
    let line = r#"{"seq":1,"ts":0,"by":"operator","type":"elab.request","rid":"r1","target":"d1","selection":"x"}"#;
    let e: Event = serde_json::from_str(line).unwrap();
    assert!(matches!(e.kind, Kind::ElabRequest { parent: None, .. }));
}

fn add_flow(log: &Log, title: &str, parent: Option<&str>, status: FlowStatus) -> String {
    let e = log
        .append(Actor::Agent, |s| {
            Ok(Kind::FlowAdd {
                id: s.next_flow_id(),
                title: title.into(),
                parent: parent.map(Into::into),
                summary: None,
                links: vec![],
                pointers: vec![],
                status,
            })
        })
        .unwrap();
    match e.kind {
        Kind::FlowAdd { id, .. } => id,
        _ => unreachable!(),
    }
}

#[test]
fn flow_nodes_validate_and_keep_one_active_path() {
    let (_d, log) = tmp_log();
    add_decision(&log, "a?");
    assert_eq!(add_flow(&log, "root", None, FlowStatus::Active), "f1");
    assert_eq!(add_flow(&log, "bug", Some("f1"), FlowStatus::Active), "f2");
    assert_eq!(add_flow(&log, "cascade", Some("f1"), FlowStatus::Parked), "f3");

    // Unknown parent or link, empty title, and operators adding nodes are refused.
    let bad = |by, kind| log.append(by, |_| Ok(kind)).is_err();
    let node = |parent: &str, links: Vec<String>, title: &str| Kind::FlowAdd {
        id: "f9".into(),
        title: title.into(),
        parent: Some(parent.into()),
        summary: None,
        links,
        pointers: vec![],
        status: FlowStatus::Active,
    };
    assert!(bad(Actor::Agent, node("f7", vec![], "x")));
    assert!(bad(Actor::Agent, node("f1", vec!["d5".into()], "x")));
    assert!(bad(Actor::Agent, node("f1", vec![], " ")));
    assert!(bad(Actor::Operator, node("f1", vec!["d1".into()], "x")));
    assert!(bad(Actor::Operator, Kind::FlowUpdate { id: "f1".into(), summary: None, links: vec![], pointers: vec![] }));

    let (_, s) = log.load_state().unwrap();
    assert_eq!(s.flow("f1").unwrap().status, FlowStatus::Active, "an ancestor of the focus stays active");
    assert_eq!(s.flow("f2").unwrap().status, FlowStatus::Active);

    // The operator switches to the parked branch: the old focus is parked, the root stays.
    log.append(Actor::Operator, |_| {
        Ok(Kind::FlowStatus { id: "f3".into(), status: FlowStatus::Active, note: Some("now".into()) })
    })
    .unwrap();
    let (events, s) = log.load_state().unwrap();
    assert_eq!(s.flow("f1").unwrap().status, FlowStatus::Active);
    assert_eq!(s.flow("f2").unwrap().status, FlowStatus::Parked);
    assert_eq!(s.flow("f3").unwrap().status, FlowStatus::Active);
    assert_eq!(s.flow("f3").unwrap().status_by, Actor::Operator);

    // The agent hears about it.
    let pending = unprocessed(&events, &s);
    let text = crate::inbox::summarize(std::path::Path::new("b"), &events, &pending);
    assert!(text.contains("flow f3 \"cascade\" set to active by the operator; note: now; switch to it"), "{text}");

    // Updates replace the summary and add links once.
    for _ in 0..2 {
        log.append(Actor::Agent, |_| {
            Ok(Kind::FlowUpdate { id: "f3".into(), summary: Some("s".into()), links: vec!["d1".into()], pointers: vec![] })
        })
        .unwrap();
    }
    let (_, s) = log.load_state().unwrap();
    assert_eq!(s.flow("f3").unwrap().links, ["d1"]);
    assert_eq!(s.flow("f3").unwrap().summary.as_deref(), Some("s"));
}

#[test]
fn assumptions_only_while_away_and_their_dependents() {
    let (_d, log) = tmp_log();
    let eat = add_decision(&log, "What to eat?");
    let rarity = add_decision(&log, "Steak rarity?");
    let sauce = add_decision(&log, "Sauce?");
    let other = add_decision(&log, "Tabs or spaces?");
    let assume = |id: &str, text: &str, after: &[&str]| {
        log.append(Actor::Agent, |_| {
            Ok(Kind::DecisionAssume { id: id.into(), text: text.into(), after: after.iter().map(|a| a.to_string()).collect() })
        })
    };
    assert!(format!("{:#}", assume(&eat, "steak", &[]).unwrap_err()).contains("the operator is here"));
    assert!(log.append(Actor::Agent, |_| Ok(Kind::Away { on: true })).is_err(), "only the operator goes away");

    log.append(Actor::Operator, |_| Ok(Kind::Away { on: true })).unwrap();
    assert!(log.append(Actor::Operator, |_| Ok(Kind::Away { on: true })).is_err(), "already away");
    assume(&eat, "steak", &[]).unwrap();
    assume(&rarity, "medium-rare", &[&eat]).unwrap();
    assume(&sauce, "pepper", &[&rarity]).unwrap();
    assert!(assume(&eat, "x", &[&sauce]).is_err(), "no cycles");
    assert!(assume(&other, "x", &["d9"]).is_err(), "no such decision");
    assert!(assume(&other, " ", &[]).is_err(), "empty");

    let (_, s) = log.load_state().unwrap();
    assert!(s.away.is_some());
    let ids = |v: Vec<&Decision>| v.into_iter().map(|d| d.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(s.dependents(&eat)), [rarity.clone(), sauce.clone()], "transitive, in board order");
    assert_eq!(ids(s.depends_on(&sauce)), [rarity.clone(), eat.clone()], "nearest first");
    assert!(s.dependents(&other).is_empty());
    assert!(s.decision(&eat).unwrap().awaits_audit());

    // Back: the audit changes the root; what was built on it is flagged.
    log.append(Actor::Operator, |_| Ok(Kind::Away { on: false })).unwrap();
    assert!(assume(&other, "tabs", &[]).is_err(), "back: no more assuming");
    log.append(Actor::Operator, |_| Ok(Kind::DecisionResolve { id: eat.clone(), text: "ice-cream".into() })).unwrap();
    log.append(Actor::Operator, |_| Ok(Kind::DecisionResolve { id: rarity.clone(), text: "Medium-Rare ".into() })).unwrap();
    let (_, s) = log.load_state().unwrap();
    assert!(s.away.is_none());
    assert!(s.decision(&eat).unwrap().assumption_changed());
    assert!(!s.decision(&rarity).unwrap().assumption_changed(), "same answer, case and space aside");
    assert_eq!(ids(s.changed_under(&sauce)), [eat.clone()]);
    assert_eq!(ids(s.changed_under(&rarity)), [eat]);
}
