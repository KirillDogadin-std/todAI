use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Actor {
    Agent,
    Operator,
}

/// One line of the log. `seq` is strictly increasing and assigned under the file lock.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Event {
    pub seq: u64,
    /// Unix time in milliseconds.
    pub ts: u64,
    pub by: Actor,
    #[serde(flatten)]
    pub kind: Kind,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "type")]
pub enum Kind {
    #[serde(rename = "decision.add")]
    DecisionAdd {
        id: String,
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        context: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        options: Vec<String>,
    },
    #[serde(rename = "decision.resolve")]
    DecisionResolve { id: String, text: String },
    #[serde(rename = "decision.reopen")]
    DecisionReopen { id: String },
    #[serde(rename = "decision.withdraw")]
    DecisionWithdraw { id: String },
    /// While the operator is away, the agent's own provisional answer to a
    /// pending decision, so it can keep working. The operator audits it on
    /// return: resolving the decision keeps or changes it. `after` names
    /// the decisions this one only makes sense given (their answers, as
    /// assumed or resolved, led to this question).
    #[serde(rename = "decision.assume")]
    DecisionAssume {
        id: String,
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        after: Vec<String>,
    },

    #[serde(rename = "todo.add")]
    TodoAdd {
        id: String,
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        context: Option<String>,
    },
    #[serde(rename = "todo.done")]
    TodoDone {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    },
    #[serde(rename = "todo.undone")]
    TodoUndone { id: String },

    #[serde(rename = "elab.request")]
    ElabRequest {
        rid: String,
        target: String,
        selection: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
        /// The elaboration this one follows up on; they form a thread.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent: Option<String>,
    },
    #[serde(rename = "elab.add")]
    ElabAdd { rid: String, text_md: String },

    /// The operator removed finished items (and their elaborations) from the board.
    #[serde(rename = "item.trash")]
    Trash { ids: Vec<String> },

    /// The operator stepped away (`on`) or came back. While away, agents
    /// don't wait for answers: they assume them (`decision.assume`).
    #[serde(rename = "away")]
    Away { on: bool },

    /// The agent has consumed operator events up to and including `upto_seq`.
    #[serde(rename = "ack")]
    Ack { upto_seq: u64 },

    /// A node of the session's flow: an activity the operator chose to
    /// pursue, under the activity it branched from.
    #[serde(rename = "flow.add")]
    FlowAdd {
        id: String,
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        summary: Option<String>,
        /// Board items (`dN`, `tN`) this activity came from or produced.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        links: Vec<String>,
        /// Free-form pointers: files, branches, commits.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pointers: Vec<String>,
        #[serde(default, skip_serializing_if = "is_active")]
        status: FlowStatus,
    },
    /// New summary (replaces the old one) and more links or pointers.
    #[serde(rename = "flow.update")]
    FlowUpdate {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        summary: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        links: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pointers: Vec<String>,
    },
    /// Either side moves a node between active, parked, done and dropped.
    #[serde(rename = "flow.status")]
    FlowStatus {
        id: String,
        status: FlowStatus,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    },
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum FlowStatus {
    /// In progress. Active nodes form one path from a root; the deepest is
    /// what the session is doing now. Making a node active parks the active
    /// nodes that are not its ancestors.
    #[default]
    Active,
    /// Set aside, meant to be picked up later.
    Parked,
    Done,
    Dropped,
}

impl FlowStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            FlowStatus::Active => "active",
            FlowStatus::Parked => "parked",
            FlowStatus::Done => "done",
            FlowStatus::Dropped => "dropped",
        }
    }

    pub fn parse(s: &str) -> Option<FlowStatus> {
        [FlowStatus::Active, FlowStatus::Parked, FlowStatus::Done, FlowStatus::Dropped]
            .into_iter()
            .find(|f| f.as_str() == s)
    }
}

fn is_active(s: &FlowStatus) -> bool {
    *s == FlowStatus::Active
}

impl Kind {
    /// Which actor may emit this kind. `None` means either.
    pub fn allowed_actor(&self) -> Option<Actor> {
        match self {
            Kind::DecisionAdd { .. }
            | Kind::DecisionWithdraw { .. }
            | Kind::DecisionAssume { .. }
            | Kind::TodoAdd { .. }
            | Kind::ElabAdd { .. }
            | Kind::Ack { .. }
            | Kind::FlowAdd { .. }
            | Kind::FlowUpdate { .. } => Some(Actor::Agent),
            Kind::FlowStatus { .. } => None,
            Kind::DecisionResolve { .. }
            | Kind::DecisionReopen { .. }
            | Kind::TodoDone { .. }
            | Kind::TodoUndone { .. }
            | Kind::ElabRequest { .. }
            | Kind::Away { .. }
            | Kind::Trash { .. } => Some(Actor::Operator),
        }
    }
}
