//! Renders unprocessed operator events as short lines an agent can act on.
//! Shared by `todai inbox`, `todai wait`, and the Claude Code hooks.

use std::path::Path;

use crate::store::{Event, FlowStatus, Kind, same_answer};

/// `log` is the whole board; titles come from its add events, so items the
/// operator already trashed still read properly.
pub fn summarize(file: &Path, log: &[Event], events: &[&Event]) -> String {
    let f = file.display();
    let title = |id: &str| {
        log.iter()
            .find_map(|e| match &e.kind {
                Kind::DecisionAdd { id: i, title, .. }
                | Kind::TodoAdd { id: i, title, .. }
                | Kind::FlowAdd { id: i, title, .. }
                    if i == id =>
                {
                    Some(title.as_str())
                }
                _ => None,
            })
            .unwrap_or("?")
    };
    let answer = |rid: &str| {
        log.iter().rev().find_map(|e| match &e.kind {
            Kind::ElabAdd { rid: r, text_md } if r == rid => Some(text_md.as_str()),
            _ => None,
        })
    };
    let parent = |rid: &str| {
        log.iter().find_map(|e| match &e.kind {
            Kind::ElabRequest { rid: r, parent, .. } if r == rid => Some(parent.clone()),
            _ => None,
        })?
    };
    let root = |rid: &str| {
        let mut cur = rid.to_owned();
        while let Some(p) = parent(&cur) {
            cur = p;
        }
        cur
    };
    // The agent's assumption for `id` in force at `seq`, and the decisions
    // assumed on top of `id` (directly or not), as of `seq`.
    let assumed = |id: &str, seq: u64| {
        log.iter().rev().filter(|e| e.seq < seq).find_map(|e| match &e.kind {
            Kind::DecisionAssume { id: i, text, .. } if i == id => Some(text.as_str()),
            _ => None,
        })
    };
    let dependents = |id: &str, seq: u64| {
        let mut out: Vec<String> = Vec::new();
        let mut frontier = vec![id.to_owned()];
        while let Some(cur) = frontier.pop() {
            for e in log.iter().filter(|e| e.seq < seq) {
                if let Kind::DecisionAssume { id: d, after, .. } = &e.kind
                    && after.contains(&cur)
                    && d != id
                    && !out.contains(d)
                {
                    out.push(d.clone());
                    frontier.push(d.clone());
                }
            }
        }
        out
    };
    let away_open = |seq: u64| {
        let mut open: Vec<String> = Vec::new();
        for e in log.iter().filter(|e| e.seq <= seq) {
            match &e.kind {
                Kind::DecisionAssume { id, .. } if !open.contains(id) => open.push(id.clone()),
                Kind::DecisionResolve { id, .. } | Kind::DecisionWithdraw { id } => open.retain(|o| o != id),
                _ => {}
            }
        }
        open
    };
    let mut out = format!("todai: operator updates in {f}\n");
    for e in events {
        let line = match &e.kind {
            Kind::DecisionResolve { id, text } => match assumed(id, e.seq) {
                None => format!("- {id} \"{}\" resolved: {text}", title(id)),
                Some(a) if same_answer(a, text) => {
                    format!("- {id} \"{}\" audited: the operator KEPT your assumption: {text}", title(id))
                }
                Some(a) => {
                    let mut l = format!(
                        "- {id} \"{}\" audited: the operator CHANGED your assumption \"{a}\" to: {text}\n  \
                         Rework what you built on \"{a}\".",
                        title(id)
                    );
                    let deps = dependents(id, e.seq);
                    if !deps.is_empty() {
                        let list: Vec<String> = deps.iter().map(|d| format!("{d} \"{}\"", title(d))).collect();
                        l.push_str(&format!(
                            " Assumed on top of it: {}. Check whether each still makes sense: \
                             withdraw the ones that don't (and undo their work), re-ask the rest.",
                            list.join(", ")
                        ));
                    }
                    l
                }
            },
            Kind::Away { on: true } => format!(
                "- the operator is AWAY now: don't wait for answers. For each open decision you need, \
                 pick what you would recommend and record it: `todai assume {f} dN \"<answer>\" [--after dM]` \
                 (`--after`: the decisions whose answer led to this one). New questions: \
                 `todai add-decision {f} ... --assume \"<answer>\" [--after dM]`. Keep each choice easy to change: \
                 the operator audits them when back."
            ),
            Kind::Away { on: false } => {
                let open = away_open(e.seq);
                if open.is_empty() {
                    "- the operator is BACK: ask and wait for answers again".to_owned()
                } else {
                    format!(
                        "- the operator is BACK: ask and wait for answers again. They will audit the {} decision(s) \
                         you assumed ({}); each resolution arrives as kept or changed.",
                        open.len(),
                        open.join(", ")
                    )
                }
            }
            Kind::DecisionReopen { id } => {
                format!("- {id} \"{}\" reopened; treat its previous resolution as void", title(id))
            }
            Kind::TodoDone { id, note } => match note {
                Some(n) => format!("- {id} \"{}\" done; note: {n}", title(id)),
                None => format!("- {id} \"{}\" done", title(id)),
            },
            Kind::TodoUndone { id } => format!("- {id} \"{}\" marked NOT done again", title(id)),
            Kind::ElabRequest { rid, target, selection, note, parent: Some(p) } => {
                let root = root(p);
                // Replying to the thread's first answer needs no extra pointer.
                let to = if root == *p { String::new() } else { format!(", replying to {p}") };
                let mut l = format!(
                    "- {rid}: operator follows up in thread {root} on {target} \"{}\"{to}; {}",
                    title(target),
                    quote(selection, answer(p), p)
                );
                if let Some(n) = note {
                    l.push_str(&format!("; note: {n}"));
                }
                l.push_str(&format!("\n  answer with: todai elaborate {f} {rid} - <<'EOF' ... EOF"));
                l
            }
            Kind::ElabRequest { rid, target, selection, note, parent: None } => {
                let mut l = format!(
                    "- {rid}: operator asks to elaborate on {target} \"{}\"; selected text: \"{selection}\"",
                    title(target)
                );
                if let Some(n) = note {
                    l.push_str(&format!("; note: {n}"));
                }
                l.push_str(&format!("\n  answer with: todai elaborate {f} {rid} - <<'EOF' ... EOF"));
                l
            }
            Kind::FlowStatus { id, status, note } => {
                let mut l = format!("- flow {id} \"{}\" set to {} by the operator", title(id), status.as_str());
                if let Some(n) = note {
                    l.push_str(&format!("; note: {n}"));
                }
                if *status == FlowStatus::Active {
                    l.push_str("; switch to it");
                }
                l
            }
            _ => continue,
        };
        out.push_str(&line);
        out.push('\n');
    }
    out
}

/// How a follow-up's selection is shown: the agent wrote the parent answer, so
/// quoting all of it back is noise.
pub fn quote(selection: &str, parent_answer: Option<&str>, parent: &str) -> String {
    const MAX: usize = 120;
    if parent_answer.is_some_and(|a| a.trim() == selection.trim()) {
        return format!("about the whole of {parent}'s answer");
    }
    let short: String = selection.chars().take(MAX).collect();
    let more = if selection.chars().count() > MAX { "…" } else { "" };
    format!("selected text: \"{short}{more}\"")
}

#[cfg(test)]
mod tests {
    use crate::store::{Actor, Kind, Log, unprocessed};

    #[test]
    fn away_back_and_audit_lines() {
        let dir = tempfile::tempdir().unwrap();
        let log = Log::new(dir.path().join("b.jsonl"));
        let a = |k: Kind| log.append(Actor::Agent, |_| Ok(k)).unwrap();
        let o = |k: Kind| log.append(Actor::Operator, |_| Ok(k)).unwrap();
        let add = |id: &str, t: &str| Kind::DecisionAdd { id: id.into(), title: t.into(), context: None, options: vec![] };
        a(add("d1", "What to eat?"));
        a(add("d2", "Steak rarity?"));
        a(add("d3", "Drink?"));
        o(Kind::Away { on: true });
        a(Kind::DecisionAssume { id: "d1".into(), text: "steak".into(), after: vec![] });
        a(Kind::DecisionAssume { id: "d2".into(), text: "rare".into(), after: vec!["d1".into()] });
        a(Kind::DecisionAssume { id: "d3".into(), text: "water".into(), after: vec![] });
        o(Kind::Away { on: false });
        o(Kind::DecisionResolve { id: "d1".into(), text: "ice-cream".into() });
        o(Kind::DecisionResolve { id: "d3".into(), text: "Water".into() });
        let (events, state) = log.load_state().unwrap();
        let text = super::summarize(log.path(), &events, &unprocessed(&events, &state));
        assert!(text.contains("operator is AWAY now"), "{text}");
        assert!(text.contains("is BACK") && text.contains("(d1, d2, d3)"), "{text}");
        assert!(text.contains("CHANGED your assumption \"steak\" to: ice-cream") && text.contains("d2 \"Steak rarity?\""), "{text}");
        assert!(text.contains("d3 \"Drink?\" audited: the operator KEPT your assumption: Water"), "{text}");
    }
}
