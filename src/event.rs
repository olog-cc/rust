//! The event — one line of JSONL.
//!
//! There is no level, no logger name, no MDC, no message. An event names an
//! entity, the transition it made, the facts about it, and the entities it is
//! related to.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The properties of an event. Free-form facts; they never drive a replay
/// decision, except through the ontology's `req` / `forbid` / `enum` rules.
pub type Props = serde_json::Map<String, serde_json::Value>;

/// The relationships of an event: relation name → entity ids. The emitting
/// entity is the subject.
pub type Links = BTreeMap<String, Vec<String>>;

/// One event. `seq` is the replay order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OlogEvent {
    /// Monotonic within the log file. This is the replay order.
    pub seq: u64,
    /// Epoch milliseconds.
    pub ts: i64,
    /// The replay unit — one request, one build, one session.
    pub run: String,
    /// A type declared in the ontology.
    #[serde(rename = "type")]
    pub entity_type: String,
    /// Entity id. Unique within `type`.
    pub id: String,
    /// The transition. The entity's new state is `op`.
    pub op: String,
    /// Properties. Merged into the entity on replay.
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub props: Props,
    /// Outgoing edges.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub links: Links,
}

/// What kind of contract was broken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnomalyKind {
    /// The code moved an entity somewhere the ontology forbids.
    IllegalTransition,
    /// An entity appeared without ever being created.
    UnknownEntity,
    /// Something referenced an entity that does not exist yet.
    DanglingLink,
    /// The event does not match the ontology's shape.
    InvalidProp,
    /// The link does not fit the ontology.
    BadRelation,
}

/// A contract violation found while folding.
///
/// `detail` is human-readable and is **not** normative; the fields around it
/// are.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Anomaly {
    /// The event's seq. For the "missing required property" case, the entity's
    /// last event.
    pub seq: u64,
    pub kind: AnomalyKind,
    /// The subject entity.
    #[serde(rename = "type")]
    pub entity_type: String,
    pub id: String,
    pub op: String,
    /// The relation, when the anomaly is about a link. Empty otherwise.
    #[serde(rename = "rel", default)]
    pub rel: String,
    /// The link target, when the anomaly is about a link. Empty otherwise.
    #[serde(rename = "target", default)]
    pub target: String,
    /// Human-readable. Not normative — the fields above are.
    #[serde(default)]
    pub detail: String,
}

/// The last `op` seen for an entity, and its merged properties.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EntityState {
    pub state: String,
    pub props: Props,
}

/// The state machine, the anomalies, and the order it all happened in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReplayResult {
    /// type → id → state
    pub states: BTreeMap<String, BTreeMap<String, EntityState>>,
    /// Sorted by `seq`, ascending, stable within a `seq`.
    pub anomalies: Vec<Anomaly>,
    /// The events, in the order they were folded.
    pub timeline: Vec<OlogEvent>,
}
