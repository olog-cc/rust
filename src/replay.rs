//! Replay — fold the log into a state machine.
//!
//! The fold never skips: every event is applied, and anomalies are reported
//! alongside. A log that breaks the contract is still a log worth folding.

use std::collections::BTreeMap;

use crate::event::{Anomaly, AnomalyKind, EntityState, OlogEvent, ReplayResult};
use crate::ontology::{Ontology, TypeSpec};

type States = BTreeMap<String, BTreeMap<String, EntityState>>;

fn anomaly(e: &OlogEvent, kind: AnomalyKind, detail: String) -> Anomaly {
    Anomaly {
        seq: e.seq,
        kind,
        entity_type: e.entity_type.clone(),
        id: e.id.clone(),
        op: e.op.clone(),
        rel: String::new(),
        target: String::new(),
        detail,
    }
}

fn apply(
    states: &mut States,
    id_index: &mut BTreeMap<String, usize>,
    last_seq: &mut BTreeMap<(String, String), u64>,
    e: &OlogEvent,
) {
    let bucket = states.entry(e.entity_type.clone()).or_default();
    if !bucket.contains_key(&e.id) {
        *id_index.entry(e.id.clone()).or_insert(0) += 1;
        bucket.insert(
            e.id.clone(),
            EntityState {
                state: e.op.clone(),
                props: Default::default(),
            },
        );
    }
    let st = bucket.get_mut(&e.id).expect("just inserted");
    st.state = e.op.clone();
    for (k, v) in &e.props {
        st.props.insert(k.clone(), v.clone());
    }
    last_seq.insert((e.entity_type.clone(), e.id.clone()), e.seq);
}

/// Is the link target an entity that exists already?
fn resolves(
    states: &States,
    id_index: &BTreeMap<String, usize>,
    rel_to: &[String],
    target: &str,
) -> bool {
    if rel_to.len() == 1 {
        return states
            .get(&rel_to[0])
            .map(|b| b.contains_key(target))
            .unwrap_or(false);
    }
    id_index.get(target).copied().unwrap_or(0) > 0
}

fn check_state(anomalies: &mut Vec<Anomaly>, states: &States, e: &OlogEvent, t: &TypeSpec) {
    if !t.has_state_machine() {
        return; // no state machine — `op` is free-form
    }

    if !t.states.is_empty() && !t.states.contains(&e.op) {
        anomalies.push(anomaly(
            e,
            AnomalyKind::InvalidProp,
            format!(
                "{} {}: op \"{}\" is not in the state vocabulary ({})",
                e.entity_type,
                e.id,
                e.op,
                t.states.join(", ")
            ),
        ));
        return; // do not also report a transition problem for the same event
    }

    let current = states
        .get(&e.entity_type)
        .and_then(|b| b.get(&e.id))
        .map(|st| st.state.clone());

    let Some(current_state) = current else {
        if !t.initial.contains(&e.op) {
            anomalies.push(anomaly(
                e,
                AnomalyKind::UnknownEntity,
                format!(
                    "{} {} appeared with op \"{}\"; \"{}\" is not an initial state ({})",
                    e.entity_type,
                    e.id,
                    e.op,
                    e.op,
                    t.initial.join(", ")
                ),
            ));
        }
        return;
    };

    // A self-transition is always legal: it records facts or links without
    // moving the entity. That is how `link` records a relationship.
    let legal = e.op == current_state
        || t.trans
            .iter()
            .any(|(f, to)| to == &e.op && (f == &current_state || f == "*"));
    if !legal {
        anomalies.push(anomaly(
            e,
            AnomalyKind::IllegalTransition,
            format!(
                "{} {} cannot go from \"{}\" to \"{}\"",
                e.entity_type, e.id, current_state, e.op
            ),
        ));
    }
}

fn check_links(
    anomalies: &mut Vec<Anomaly>,
    states: &States,
    id_index: &BTreeMap<String, usize>,
    e: &OlogEvent,
    onto: &Ontology,
) {
    for (rel, targets) in &e.links {
        let Some(spec) = onto.rels.get(rel) else {
            let mut a = anomaly(
                e,
                AnomalyKind::BadRelation,
                format!("relation \"{}\" is not declared in the ontology", rel),
            );
            a.rel = rel.clone();
            anomalies.push(a);
            continue;
        };
        if !spec.from.is_empty() && !spec.from.contains(&e.entity_type) {
            let mut a = anomaly(
                e,
                AnomalyKind::BadRelation,
                format!("{} may not be the subject of {}", e.entity_type, rel),
            );
            a.rel = rel.clone();
            anomalies.push(a);
            continue;
        }
        for target in targets {
            if !resolves(states, id_index, &spec.to, target) {
                let mut a = anomaly(
                    e,
                    AnomalyKind::DanglingLink,
                    format!(
                        "{} {} -> {} -> {} does not exist",
                        e.entity_type, e.id, rel, target
                    ),
                );
                a.rel = rel.clone();
                a.target = target.clone();
                anomalies.push(a);
            }
        }
    }
}

/// Fold the events into a state machine.
pub fn replay(events: &[OlogEvent], onto: &Ontology) -> ReplayResult {
    let mut states: States = BTreeMap::new();
    let mut id_index: BTreeMap<String, usize> = BTreeMap::new();
    let mut last_seq: BTreeMap<(String, String), u64> = BTreeMap::new();
    let mut anomalies: Vec<Anomaly> = Vec::new();

    let mut ordered: Vec<&OlogEvent> = events.iter().collect();
    ordered.sort_by_key(|e| e.seq); // stable

    // An ontology that declares no types at all is no contract — the log is then
    // folded in "casual" mode: states are still computed, but nothing is checked.
    // The moment you declare a type, the checks light up.
    let strict = !onto.types.is_empty();

    for e in &ordered {
        let Some(t) = onto.types.get(&e.entity_type) else {
            if strict {
                anomalies.push(anomaly(
                    e,
                    AnomalyKind::InvalidProp,
                    format!("type \"{}\" is not declared in the ontology", e.entity_type),
                ));
            }
            apply(&mut states, &mut id_index, &mut last_seq, e);
            continue;
        };

        for prop in &t.forbid {
            if e.props.contains_key(prop) {
                anomalies.push(anomaly(
                    e,
                    AnomalyKind::InvalidProp,
                    format!(
                        "{} {} must not have property \"{}\"",
                        e.entity_type, e.id, prop
                    ),
                ));
            }
        }
        for (prop, values) in &t.enums {
            if let Some(value) = e.props.get(prop) {
                let text = match value {
                    serde_json::Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                if !values.contains(&text) {
                    anomalies.push(anomaly(
                        e,
                        AnomalyKind::InvalidProp,
                        format!(
                            "{} {} has property \"{}\" with disallowed value \"{}\"",
                            e.entity_type, e.id, prop, text
                        ),
                    ));
                }
            }
        }

        check_state(&mut anomalies, &states, e, t);
        apply(&mut states, &mut id_index, &mut last_seq, e);
        check_links(&mut anomalies, &states, &id_index, e, onto);
    }

    // Required properties are checked on the merged props, after the fold.
    for (type_name, bucket) in &states {
        let Some(t) = onto.types.get(type_name) else {
            continue;
        };
        for (id, st) in bucket {
            for prop in &t.req {
                if !st.props.contains_key(prop) {
                    let seq = last_seq
                        .get(&(type_name.clone(), id.clone()))
                        .copied()
                        .unwrap_or(0);
                    let mut a = anomaly(
                        &OlogEvent {
                            seq,
                            ts: 0,
                            run: String::new(),
                            entity_type: type_name.clone(),
                            id: id.clone(),
                            op: st.state.clone(),
                            props: Default::default(),
                            links: Default::default(),
                        },
                        AnomalyKind::InvalidProp,
                        format!(
                            "{} {} is missing required property \"{}\"",
                            type_name, id, prop
                        ),
                    );
                    a.seq = seq;
                    anomalies.push(a);
                }
            }
        }
    }

    // Stable sort by seq: fold-time anomalies keep their order within a seq.
    anomalies.sort_by_key(|a| a.seq);

    ReplayResult {
        states,
        anomalies,
        timeline: ordered.into_iter().cloned().collect(),
    }
}
