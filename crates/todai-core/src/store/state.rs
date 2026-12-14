use std::collections::BTreeSet;

use anyhow::{Result, bail};
use serde::Serialize;

use super::event::{Actor, Event, FlowStatus, Kind};

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum DecisionStatus {
    Pending,
    Resolved { text: String, seq: u64 },
    Withdrawn,
}

#[derive(Clone, Debug, Serialize)]
pub struct Decision {
    pub id: String,
    pub title: String,
    pub context: Option<String>,
    pub options: Vec<String>,
    #[serde(flatten)]
    pub status: DecisionStatus,
    /// The agent's answer while the operator was away, kept after the
    /// operator resolves it, so the audit shows what was kept or changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assumed: Option<Assumption>,
}

/// An answer the agent assumed while the operator was away.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Assumption {
    pub text: String,
    /// Decisions this one only makes sense given.
    pub after: Vec<String>,
    pub seq: u64,
}

impl Decision {
    /// Assumed while the operator was away and not yet audited.
    pub fn awaits_audit(&self) -> bool {
        self.assumed.is_some() && self.status == DecisionStatus::Pending
    }

    /// Audited with a different answer than the agent assumed.
    pub fn assumption_changed(&self) -> bool {
        match (&self.assumed, &self.status) {
            (Some(a), DecisionStatus::Resolved { text, .. }) => !same_answer(&a.text, text),
            _ => false,
        }
    }
}

/// Answers compare without case or surrounding space.
pub fn same_answer(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

#[derive(Clone, Debug)]
pub struct Todo {
    pub id: String,
    pub title: String,
    pub context: Option<String>,
    /// `Some(note)` once done; the inner option is the operator's optional note.
    pub done: Option<Option<String>>,
}

// As `{.., "done": bool, "note": ..}`: a derived `Option<Option<_>>` would
// print `null` for both "not done" and "done without a note".
impl Serialize for Todo {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut t = s.serialize_struct("Todo", 5)?;
        t.serialize_field("id", &self.id)?;
        t.serialize_field("title", &self.title)?;
        t.serialize_field("context", &self.context)?;
        t.serialize_field("done", &self.done.is_some())?;
        t.serialize_field("note", &self.done.clone().flatten())?;
        t.end()
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Elab {
    pub rid: String,
    pub target: String,
    pub selection: String,
    pub note: Option<String>,
    pub answer: Option<String>,
    pub parent: Option<String>,
    /// Seq of the request, or of its answer once there is one.
    #[serde(skip)]
    pub activity: u64,
}

/// One node of the session's flow tree.
#[derive(Clone, Debug, Serialize)]
pub struct Flow {
    pub id: String,
    pub title: String,
    pub parent: Option<String>,
    pub summary: Option<String>,
    pub links: Vec<String>,
    pub pointers: Vec<String>,
    pub status: FlowStatus,
    /// Who set the status last, and their note.
    pub status_by: Actor,
    pub status_note: Option<String>,
    /// Unix ms of the add event.
    pub ts: u64,
}

/// Current view of a log, produced by folding its events in order.
#[derive(Clone, Debug, Default, Serialize)]
pub struct State {
    pub decisions: Vec<Decision>,
    pub todos: Vec<Todo>,
    pub elabs: Vec<Elab>,
    /// Flow nodes in the order they were added; parents come before children.
    pub flows: Vec<Flow>,
    pub last_seq: u64,
    pub acked_seq: u64,
    /// Ids of items (and elaborations) the operator trashed.
    pub trashed: BTreeSet<String>,
    /// Since when (Unix ms) the operator is away; `None` while present.
    pub away: Option<u64>,
    // Counters, so ids are never reused after a trash.
    #[serde(skip)]
    counts: [usize; 4],
}

impl State {
    pub fn fold<'a>(events: impl IntoIterator<Item = &'a Event>) -> Result<State> {
        let mut s = State::default();
        for e in events {
            s.apply(e)?;
        }
        Ok(s)
    }

    pub fn decision(&self, id: &str) -> Option<&Decision> {
        self.decisions.iter().find(|d| d.id == id)
    }

    pub fn todo(&self, id: &str) -> Option<&Todo> {
        self.todos.iter().find(|t| t.id == id)
    }

    pub fn elab(&self, rid: &str) -> Option<&Elab> {
        self.elabs.iter().find(|r| r.rid == rid)
    }

    pub fn flow(&self, id: &str) -> Option<&Flow> {
        self.flows.iter().find(|f| f.id == id)
    }

    /// Direct children of `id` (roots for `None`), oldest first.
    pub fn flow_children(&self, id: Option<&str>) -> Vec<&Flow> {
        self.flows.iter().filter(|f| f.parent.as_deref() == id).collect()
    }

    /// The first elaboration of `rid`'s thread.
    pub fn thread_root(&self, rid: &str) -> String {
        match self.elab(rid) {
            Some(r) => self.root_of(r),
            None => rid.to_owned(),
        }
    }

    fn root_of(&self, r: &Elab) -> String {
        let mut cur = r;
        // Parents always precede their follow-ups, so this terminates.
        while let Some(p) = cur.parent.as_deref().and_then(|p| self.elab(p)) {
            cur = p;
        }
        cur.rid.clone()
    }

    /// Elaboration threads, each oldest first; the thread with the newest
    /// request or answer comes first.
    pub fn threads(&self) -> Vec<Vec<&Elab>> {
        let mut threads: Vec<(String, Vec<&Elab>)> = Vec::new();
        for r in &self.elabs {
            let root = self.root_of(r);
            match threads.iter_mut().find(|(id, _)| *id == root) {
                Some((_, t)) => t.push(r),
                None => threads.push((root, vec![r])),
            }
        }
        let mut threads: Vec<Vec<&Elab>> = threads.into_iter().map(|(_, t)| t).collect();
        threads.sort_by_key(|t| std::cmp::Reverse(t.iter().map(|r| r.activity).max()));
        threads
    }

    /// The thread whose first elaboration is `root`, oldest first.
    pub fn thread(&self, root: &str) -> Vec<&Elab> {
        self.elabs.iter().filter(|r| self.root_of(r) == root).collect()
    }

    pub fn next_decision_id(&self) -> String {
        format!("d{}", self.counts[0] + 1)
    }

    pub fn next_todo_id(&self) -> String {
        format!("t{}", self.counts[1] + 1)
    }

    pub fn next_elab_id(&self) -> String {
        format!("r{}", self.counts[2] + 1)
    }

    pub fn next_flow_id(&self) -> String {
        format!("f{}", self.counts[3] + 1)
    }

    /// A decision or todo that is on the board or was trashed.
    fn item_known(&self, id: &str) -> bool {
        self.decision(id).is_some() || self.todo(id).is_some() || self.trashed.contains(id)
    }

    fn check_links(&self, links: &[String]) -> Result<()> {
        match links.iter().find(|l| !self.item_known(l)) {
            Some(l) => bail!("no item {l} to link"),
            None => Ok(()),
        }
    }

    /// A resolved or withdrawn decision, or a done todo.
    pub fn is_finished(&self, id: &str) -> bool {
        self.decision(id).is_some_and(|d| d.status != DecisionStatus::Pending)
            || self.todo(id).is_some_and(|t| t.done.is_some())
    }

    /// Any item or elaboration can be selected (to fold it, or trash it
    /// when [`can_trash`](Self::can_trash) allows).
    pub fn can_mark(&self, id: &str) -> bool {
        self.decision(id).is_some() || self.todo(id).is_some() || self.elab(id).is_some()
    }

    /// Finished items and any elaboration can be trashed. Trashing an
    /// unanswered elaboration cancels it.
    pub fn can_trash(&self, id: &str) -> bool {
        self.is_finished(id) || self.elab(id).is_some()
    }

    /// Decisions assumed on top of `id`, directly or through others, in
    /// the order they were added: what an audit that changes `id` affects.
    pub fn dependents(&self, id: &str) -> Vec<&Decision> {
        let mut out: Vec<&Decision> = Vec::new();
        let mut frontier = vec![id.to_owned()];
        while let Some(cur) = frontier.pop() {
            for d in &self.decisions {
                let on_cur = d.assumed.as_ref().is_some_and(|a| a.after.contains(&cur));
                if on_cur && d.id != id && !out.iter().any(|o| o.id == d.id) {
                    out.push(d);
                    frontier.push(d.id.clone());
                }
            }
        }
        out.sort_by_key(|d| self.decisions.iter().position(|x| x.id == d.id));
        out
    }

    /// The decisions `id` was assumed on top of, directly or not, nearest first.
    pub fn depends_on(&self, id: &str) -> Vec<&Decision> {
        let mut out: Vec<&Decision> = Vec::new();
        let mut frontier = vec![id.to_owned()];
        while let Some(cur) = frontier.pop() {
            let Some(a) = self.decision(&cur).and_then(|d| d.assumed.as_ref()) else { continue };
            for p in &a.after {
                if p != id && !out.iter().any(|o| &o.id == p)
                    && let Some(d) = self.decision(p)
                {
                    out.push(d);
                    frontier.push(p.clone());
                }
            }
        }
        out
    }

    /// The decisions under `id` whose audit changed the agent's answer: `id`
    /// was assumed given an answer that no longer holds.
    pub fn changed_under(&self, id: &str) -> Vec<&Decision> {
        self.depends_on(id).into_iter().filter(|d| d.assumption_changed()).collect()
    }

    /// Late agent events about trashed things are accepted and ignored, so an
    /// agent never errors because the operator tidied up.
    fn ignored_after_trash(&self, kind: &Kind) -> bool {
        match kind {
            Kind::DecisionWithdraw { id } => self.trashed.contains(id),
            Kind::ElabAdd { rid, .. } => self.trashed.contains(rid),
            _ => false,
        }
    }

    /// Checks that `kind` is a legal next event from `by`, without applying it.
    pub fn validate(&self, by: Actor, kind: &Kind) -> Result<()> {
        if let Some(allowed) = kind.allowed_actor()
            && allowed != by
        {
            bail!("{:?} may not emit this event", by);
        }
        if self.ignored_after_trash(kind) {
            return Ok(());
        }
        match kind {
            Kind::DecisionAdd { id, .. } if self.decision(id).is_some() => {
                bail!("decision {id} already exists")
            }
            Kind::DecisionResolve { id, .. } => match self.decision(id).map(|d| &d.status) {
                None => bail!("no decision {id}"),
                Some(DecisionStatus::Withdrawn) => bail!("decision {id} was withdrawn"),
                Some(_) => {}
            },
            Kind::DecisionReopen { id } => match self.decision(id).map(|d| &d.status) {
                None => bail!("no decision {id}"),
                Some(DecisionStatus::Resolved { .. }) => {}
                Some(_) => bail!("decision {id} is not resolved"),
            },
            Kind::DecisionWithdraw { id } if self.decision(id).is_none() => {
                bail!("no decision {id}")
            }
            Kind::DecisionAssume { id, text, after } => {
                if self.away.is_none() {
                    bail!("the operator is here: ask and wait for their answer instead of assuming one");
                }
                match self.decision(id).map(|d| &d.status) {
                    None => bail!("no decision {id}"),
                    Some(DecisionStatus::Pending) => {}
                    Some(_) => bail!("decision {id} is not pending"),
                }
                if text.trim().is_empty() {
                    bail!("assume what? the answer is empty");
                }
                for p in after {
                    if p == id {
                        bail!("{id} can't depend on itself");
                    }
                    if self.decision(p).is_none() {
                        bail!("no decision {p}");
                    }
                    if self.depends_on(p).iter().any(|d| &d.id == id) {
                        bail!("{p} already depends on {id}");
                    }
                }
            }
            Kind::Away { on } if *on == self.away.is_some() => {
                bail!("the operator is already {}", if *on { "away" } else { "here" })
            }
            Kind::TodoAdd { id, .. } if self.todo(id).is_some() => {
                bail!("todo {id} already exists")
            }
            Kind::TodoDone { id, .. } | Kind::TodoUndone { id } if self.todo(id).is_none() => {
                bail!("no todo {id}")
            }
            Kind::ElabRequest { rid, target, parent, .. } => {
                if self.elab(rid).is_some() {
                    bail!("elaboration {rid} already exists");
                }
                if self.decision(target).is_none() && self.todo(target).is_none() {
                    bail!("no item {target}");
                }
                if let Some(p) = parent {
                    match self.elab(p) {
                        None => bail!("no elaboration {p}"),
                        Some(r) if &r.target != target => bail!("{p} is about {}, not {target}", r.target),
                        Some(_) => {}
                    }
                }
            }
            Kind::ElabAdd { rid, .. } if self.elab(rid).is_none() => {
                bail!("no elaboration request {rid}")
            }
            Kind::FlowAdd { id, title, parent, links, .. } => {
                if self.flow(id).is_some() {
                    bail!("flow node {id} already exists");
                }
                if title.trim().is_empty() {
                    bail!("flow node needs a title");
                }
                if let Some(p) = parent
                    && self.flow(p).is_none()
                {
                    bail!("no flow node {p}");
                }
                self.check_links(links)?;
            }
            Kind::FlowUpdate { id, links, .. } => {
                if self.flow(id).is_none() {
                    bail!("no flow node {id}");
                }
                self.check_links(links)?;
            }
            Kind::FlowStatus { id, .. } if self.flow(id).is_none() => bail!("no flow node {id}"),
            Kind::Ack { upto_seq } if *upto_seq > self.last_seq => {
                bail!("cannot ack seq {upto_seq} beyond last seq {}", self.last_seq)
            }
            Kind::Trash { ids } => {
                if ids.is_empty() {
                    bail!("nothing to trash");
                }
                if let Some(id) = ids.iter().find(|id| !self.can_trash(id)) {
                    bail!("{id} is not a finished item or an elaboration");
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub fn apply(&mut self, e: &Event) -> Result<()> {
        if e.seq <= self.last_seq {
            bail!("seq {} not after {}", e.seq, self.last_seq);
        }
        self.validate(e.by, &e.kind)?;
        self.last_seq = e.seq;
        if self.ignored_after_trash(&e.kind) {
            return Ok(());
        }
        match &e.kind {
            Kind::DecisionAdd { id, title, context, options } => {
                self.counts[0] += 1;
                self.decisions.push(Decision {
                id: id.clone(),
                title: title.clone(),
                context: context.clone(),
                options: options.clone(),
                status: DecisionStatus::Pending,
                assumed: None,
                })
            }
            Kind::DecisionResolve { id, text } => {
                self.decision_mut(id).status =
                    DecisionStatus::Resolved { text: text.clone(), seq: e.seq }
            }
            Kind::DecisionReopen { id } => self.decision_mut(id).status = DecisionStatus::Pending,
            Kind::DecisionAssume { id, text, after } => {
                self.decision_mut(id).assumed = Some(Assumption { text: text.clone(), after: after.clone(), seq: e.seq })
            }
            Kind::Away { on } => self.away = on.then_some(e.ts),
            Kind::DecisionWithdraw { id } => {
                self.decision_mut(id).status = DecisionStatus::Withdrawn
            }
            Kind::TodoAdd { id, title, context } => {
                self.counts[1] += 1;
                self.todos.push(Todo { id: id.clone(), title: title.clone(), context: context.clone(), done: None })
            }
            Kind::TodoDone { id, note } => self.todo_mut(id).done = Some(note.clone()),
            Kind::TodoUndone { id } => self.todo_mut(id).done = None,
            Kind::ElabRequest { rid, target, selection, note, parent } => {
                self.counts[2] += 1;
                self.elabs.push(Elab {
                    rid: rid.clone(),
                    target: target.clone(),
                    selection: selection.clone(),
                    note: note.clone(),
                    answer: None,
                    parent: parent.clone(),
                    activity: e.seq,
                })
            }
            Kind::ElabAdd { rid, text_md } => {
                let r = self.elabs.iter_mut().find(|r| &r.rid == rid).unwrap();
                r.answer = Some(text_md.clone());
                r.activity = e.seq;
            }
            Kind::Ack { upto_seq } => self.acked_seq = self.acked_seq.max(*upto_seq),
            Kind::FlowAdd { id, title, parent, summary, links, pointers, status } => {
                self.counts[3] += 1;
                if *status == FlowStatus::Active {
                    self.park_off_path(parent.as_deref());
                }
                self.flows.push(Flow {
                    id: id.clone(),
                    title: title.clone(),
                    parent: parent.clone(),
                    summary: summary.clone(),
                    links: links.clone(),
                    pointers: pointers.clone(),
                    status: *status,
                    status_by: e.by,
                    status_note: None,
                    ts: e.ts,
                })
            }
            Kind::FlowUpdate { id, summary, links, pointers } => {
                let f = self.flow_mut(id);
                if summary.is_some() {
                    f.summary = summary.clone();
                }
                for l in links {
                    if !f.links.contains(l) {
                        f.links.push(l.clone());
                    }
                }
                for p in pointers {
                    if !f.pointers.contains(p) {
                        f.pointers.push(p.clone());
                    }
                }
            }
            Kind::FlowStatus { id, status, note } => {
                if *status == FlowStatus::Active {
                    self.park_off_path(Some(id));
                }
                let f = self.flow_mut(id);
                f.status = *status;
                f.status_by = e.by;
                f.status_note = note.clone();
            }
            Kind::Trash { ids } => {
                self.decisions.retain(|d| !ids.contains(&d.id));
                self.todos.retain(|t| !ids.contains(&t.id));
                // A thread goes as a whole: trashing any of its elaborations
                // takes the rest with it.
                let roots: Vec<String> = ids.iter().filter(|id| self.elab(id).is_some()).map(|id| self.thread_root(id)).collect();
                let in_trashed_thread: BTreeSet<String> =
                    self.elabs.iter().filter(|r| roots.contains(&self.root_of(r))).map(|r| r.rid.clone()).collect();
                let (gone, kept) = std::mem::take(&mut self.elabs).into_iter().partition(|r| {
                    ids.contains(&r.target) || ids.contains(&r.rid) || in_trashed_thread.contains(&r.rid)
                });
                self.elabs = kept;
                let gone: Vec<Elab> = gone;
                self.trashed.extend(ids.iter().cloned());
                self.trashed.extend(gone.into_iter().map(|r| r.rid));
            }
        }
        Ok(())
    }

    // Callers have already validated that the id exists.
    fn decision_mut(&mut self, id: &str) -> &mut Decision {
        self.decisions.iter_mut().find(|d| d.id == id).unwrap()
    }

    fn flow_mut(&mut self, id: &str) -> &mut Flow {
        self.flows.iter_mut().find(|f| f.id == id).unwrap()
    }

    /// `id` and its ancestors.
    pub fn flow_path(&self, id: &str) -> Vec<&Flow> {
        let mut path = Vec::new();
        let mut cur = self.flow(id);
        while let Some(f) = cur {
            path.push(f);
            cur = f.parent.as_deref().and_then(|p| self.flow(p));
        }
        path
    }

    /// The active nodes form one path from a root: the work in progress,
    /// down to what is being done right now. A node becoming active under
    /// `at` parks the active nodes off that path: the session moved on.
    fn park_off_path(&mut self, at: Option<&str>) {
        let keep: Vec<String> = at.map(|a| self.flow_path(a).iter().map(|f| f.id.clone()).collect()).unwrap_or_default();
        for f in self.flows.iter_mut().filter(|f| f.status == FlowStatus::Active && !keep.contains(&f.id)) {
            f.status = FlowStatus::Parked;
            f.status_note = None;
        }
    }

    fn todo_mut(&mut self, id: &str) -> &mut Todo {
        self.todos.iter_mut().find(|t| t.id == id).unwrap()
    }
}

/// Operator events the agent has not acked yet. Trashing is housekeeping
/// the agent never needs to hear about.
pub fn unprocessed<'a>(events: &'a [Event], state: &State) -> Vec<&'a Event> {
    events
        .iter()
        .filter(|e| e.by == Actor::Operator && e.seq > state.acked_seq)
        .filter(|e| !matches!(e.kind, Kind::Trash { .. }))
        .collect()
}
