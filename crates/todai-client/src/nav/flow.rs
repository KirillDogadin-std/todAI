//! The flow overlay: the session's activities as a tree. It owns the
//! keyboard while open (the zoom overlay, opened from it on a linked item,
//! stacks on top and returns here when closed).

use std::collections::BTreeSet;

use todai_core::flow::{self, Row};

use super::{Input, Key, Nav, Outcome};
use crate::store::{FlowStatus, Kind, State};

#[derive(Default)]
pub struct FlowNav {
    pub open: bool,
    /// The selected node; its details show next to the tree.
    pub cursor: Option<String>,
    /// Nodes whose children are hidden. Kept while the overlay is closed.
    pub collapsed: BTreeSet<String>,
    /// Scroll the tree to the cursor on the next frame.
    pub scroll_to_cursor: bool,
    prefix: Option<char>,
}

impl FlowNav {
    pub fn rows<'a>(&self, state: &'a State) -> Vec<Row<'a>> {
        flow::rows(state, |id| self.collapsed.contains(id))
    }

    /// Selects `id`, unfolding its ancestors so it is visible.
    pub fn select(&mut self, state: &State, id: &str) {
        for f in state.flow_path(id).into_iter().skip(1) {
            self.collapsed.remove(&f.id);
        }
        self.cursor = Some(id.to_owned());
        self.scroll_to_cursor = true;
    }

    pub fn toggle_fold(&mut self, id: &str) {
        if !self.collapsed.remove(id) {
            self.collapsed.insert(id.to_owned());
        }
    }

    fn step(&mut self, state: &State, d: isize) {
        let rows = self.rows(state);
        if rows.is_empty() {
            return;
        }
        let i = self.cursor.as_deref().and_then(|c| rows.iter().position(|r| r.flow.id == c));
        let j = match i {
            Some(i) => (i as isize + d).clamp(0, rows.len() as isize - 1) as usize,
            None => 0,
        };
        let id = rows[j].flow.id.clone();
        self.select(state, &id);
    }

    fn edge(&mut self, state: &State, end: bool) {
        let rows = self.rows(state);
        let r = if end { rows.last() } else { rows.first() };
        if let Some(id) = r.map(|r| r.flow.id.clone()) {
            self.select(state, &id);
        }
    }

    /// `h`: fold an unfolded node with children, else go to the parent.
    fn left(&mut self, state: &State) {
        let Some(f) = self.cursor.as_deref().and_then(|c| state.flow(c)) else { return };
        if !state.flow_children(Some(&f.id)).is_empty() && !self.collapsed.contains(&f.id) {
            self.collapsed.insert(f.id.clone());
        } else if let Some(p) = f.parent.clone() {
            self.select(state, &p);
        }
    }

    /// `l`: unfold a folded node, else go to its first child.
    fn right(&mut self, state: &State) {
        let Some(id) = self.cursor.clone() else { return };
        if self.collapsed.remove(&id) {
            return;
        }
        if let Some(k) = state.flow_children(Some(&id)).first().map(|k| k.id.clone()) {
            self.select(state, &k);
        }
    }

    /// The node under the cursor, if it still exists.
    pub fn selected<'a>(&self, state: &'a State) -> Option<&'a todai_core::store::Flow> {
        self.cursor.as_deref().and_then(|c| state.flow(c))
    }
}

/// The operator moves `id` to `status`; no-op if it is there already.
pub fn set_status(state: &State, id: &str, status: FlowStatus) -> Option<Kind> {
    let f = state.flow(id)?;
    (f.status != status).then(|| Kind::FlowStatus { id: id.to_owned(), status, note: None })
}

impl Nav {
    /// Opens the flow overlay on the current focus (or where it was left),
    /// or closes it.
    pub fn toggle_flow(&mut self, state: &State) {
        if self.flow.open {
            self.flow.open = false;
            return;
        }
        self.flow.open = true;
        self.flow.prefix = None;
        let keep = self.flow.selected(state).map(|f| f.id.clone());
        let target = keep.or_else(|| flow::current(state).map(|f| f.id.clone()));
        match target {
            Some(id) => self.flow.select(state, &id),
            None => self.flow.edge(state, false),
        }
    }

    /// Opens linked item `id` in the zoom overlay over the tree; the board's
    /// cursor moves there too, so closing both lands on it.
    pub fn flow_open_link(&mut self, state: &State, id: &str) {
        if state.decision(id).is_some() || state.todo(id).is_some() {
            self.open_zoom(id);
        }
    }

    /// Keys while the tree is open. Every key is used, except the app's
    /// Cmd/Ctrl shortcuts.
    pub(super) fn on_flow_event(&mut self, ev: &Input, state: &State, vim: bool, out: &mut Outcome) -> bool {
        match ev {
            Input::Key { key, pressed: true, mods } => {
                if mods.command && !mods.ctrl {
                    return false;
                }
                match key {
                    Key::Escape => self.flow.open = false,
                    Key::Down => self.flow.step(state, 1),
                    Key::Up => self.flow.step(state, -1),
                    Key::Left => self.flow.left(state),
                    Key::Right => self.flow.right(state),
                    Key::Home => self.flow.edge(state, false),
                    Key::End => self.flow.edge(state, true),
                    Key::PageDown => self.flow.step(state, 10),
                    Key::PageUp => self.flow.step(state, -10),
                    Key::Letter('d') if mods.ctrl => self.flow.step(state, 5),
                    Key::Letter('u') if mods.ctrl => self.flow.step(state, -5),
                    Key::Enter => {
                        if let Some(id) = self.flow.cursor.clone() {
                            self.flow.toggle_fold(&id);
                        }
                    }
                    _ if mods.ctrl => return false,
                    _ => {}
                }
                true
            }
            Input::Key { mods, .. } => !mods.ctrl,
            Input::Text(t) if vim => {
                for c in t.chars() {
                    self.flow_char(c, state, out);
                }
                true
            }
            Input::Text(_) => true,
        }
    }

    fn flow_char(&mut self, c: char, state: &State, out: &mut Outcome) {
        let fl = &mut self.flow;
        match (fl.prefix.take(), c) {
            (Some('g'), 'g') => fl.edge(state, false),
            (_, 'g') => fl.prefix = Some('g'),
            (_, 'G') => fl.edge(state, true),
            (_, 'j') => fl.step(state, 1),
            (_, 'k') => fl.step(state, -1),
            (_, 'h') => fl.left(state),
            (_, 'l') => fl.right(state),
            (_, 'o' | ' ') => {
                if let Some(id) = fl.cursor.clone() {
                    fl.toggle_fold(&id);
                }
            }
            (_, 'c') => {
                if let Some(id) = flow::current(state).map(|f| f.id.clone()) {
                    fl.select(state, &id);
                }
            }
            (_, 'f' | 'q') => fl.open = false,
            (_, '?') => out.toggle_cheatsheet = true,
            (_, 'a' | 'p' | 'x' | 'X') => {
                let status = match c {
                    'a' => FlowStatus::Active,
                    'p' => FlowStatus::Parked,
                    'x' => FlowStatus::Done,
                    _ => FlowStatus::Dropped,
                };
                if let Some(k) = fl.cursor.as_deref().and_then(|id| set_status(state, id, status)) {
                    out.kinds.push(k);
                }
            }
            (_, '1'..='9') => {
                let n = c as usize - '1' as usize;
                let link = fl.selected(state).and_then(|f| f.links.get(n).cloned());
                if let Some(id) = link {
                    self.flow_open_link(state, &id);
                }
            }
            _ => {}
        }
    }
}
