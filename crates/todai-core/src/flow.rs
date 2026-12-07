//! The session's flow as rows of an indented tree: what every frontend draws
//! (the window with painted lines, the TUI and `todai show` with box
//! characters).

use crate::store::{Flow, FlowStatus, State};

/// One visible node, in display order (depth first, children oldest first).
#[derive(Clone, Debug)]
pub struct Row<'a> {
    pub flow: &'a Flow,
    pub depth: usize,
    /// For each ancestor level below the root (`depth - 1` entries): whether
    /// that ancestor has later siblings, so its vertical line continues.
    pub rails: Vec<bool>,
    /// The last child of its parent (its branch line ends here).
    pub last: bool,
    /// Direct children, shown or not.
    pub kids: usize,
    /// Nodes under this one, at any depth, that are parked: work set aside
    /// and not picked up again, which a collapsed node should not hide.
    pub parked_below: usize,
}

impl Row<'_> {
    /// The text in front of the title: `│  ├─ ` and so on.
    pub fn prefix(&self) -> String {
        if self.depth == 0 {
            return String::new();
        }
        let mut s: String = self.rails.iter().map(|&r| if r { "│  " } else { "   " }).collect();
        s.push_str(if self.last { "└─ " } else { "├─ " });
        s
    }
}

/// The visible rows. Children of nodes for which `collapsed` is true are
/// left out.
pub fn rows<'a>(state: &'a State, collapsed: impl Fn(&str) -> bool) -> Vec<Row<'a>> {
    let mut out = Vec::new();
    let roots = state.flow_children(None);
    let n = roots.len();
    for (i, f) in roots.into_iter().enumerate() {
        walk(state, f, 0, Vec::new(), i + 1 == n, &collapsed, &mut out);
    }
    out
}

fn walk<'a>(
    state: &'a State,
    flow: &'a Flow,
    depth: usize,
    rails: Vec<bool>,
    last: bool,
    collapsed: &impl Fn(&str) -> bool,
    out: &mut Vec<Row<'a>>,
) {
    let kids = state.flow_children(Some(&flow.id));
    out.push(Row {
        flow,
        depth,
        rails: rails.clone(),
        last,
        kids: kids.len(),
        parked_below: parked_below(state, &flow.id),
    });
    if collapsed(&flow.id) {
        return;
    }
    let mut child_rails = rails;
    if depth > 0 {
        child_rails.push(!last);
    }
    let n = kids.len();
    for (i, k) in kids.into_iter().enumerate() {
        walk(state, k, depth + 1, child_rails.clone(), i + 1 == n, collapsed, out);
    }
}

fn parked_below(state: &State, id: &str) -> usize {
    state
        .flow_children(Some(id))
        .into_iter()
        .map(|k| usize::from(k.status == FlowStatus::Parked) + parked_below(state, &k.id))
        .sum()
}

/// What the session is doing right now: the deepest active node.
pub fn current(state: &State) -> Option<&Flow> {
    state
        .flows
        .iter()
        .filter(|f| f.status == FlowStatus::Active)
        .max_by_key(|f| state.flow_path(&f.id).len())
}

/// The whole tree as text, one node per line: `f1  [active] Title`.
pub fn render(state: &State) -> String {
    rows(state, |_| false)
        .iter()
        .map(|r| format!("{}{}  [{}] {}\n", r.prefix(), r.flow.id, r.flow.status.as_str(), r.flow.title))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Actor, Event, Kind};

    fn add(seq: u64, id: &str, parent: Option<&str>, status: FlowStatus) -> Event {
        Event {
            seq,
            ts: 0,
            by: Actor::Agent,
            kind: Kind::FlowAdd {
                id: id.into(),
                title: format!("T{id}"),
                parent: parent.map(Into::into),
                summary: None,
                links: vec![],
                pointers: vec![],
                status,
            },
        }
    }

    #[test]
    fn tree_prefixes_and_parked_counts() {
        use FlowStatus::*;
        let events = [
            add(1, "f1", None, Active),
            add(2, "f2", Some("f1"), Active),
            add(3, "f3", Some("f1"), Parked),
            add(4, "f4", Some("f2"), Active),
            add(5, "f5", None, Parked),
        ];
        let s = State::fold(&events).unwrap();
        assert_eq!(
            render(&s),
            "f1  [active] Tf1\n├─ f2  [active] Tf2\n│  └─ f4  [active] Tf4\n└─ f3  [parked] Tf3\nf5  [parked] Tf5\n"
        );
        let rows = rows(&s, |id| id == "f1");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].parked_below, 1, "f3; f2 is on the active path");
        assert_eq!(current(&s).unwrap().id, "f4");
    }
}
