//! The ontology — a flat TSV of typed rules.
//!
//! The `req` / `forbid` / `enum` / `rel` / `rfrom` / `rto` vocabulary is
//! inherited from x-cmd's `ondb` module; `trans` is the one thing olog adds,
//! because it is the one thing that makes a log a state machine.

use std::collections::BTreeMap;

/// One concept.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TypeSpec {
    pub name: String,
    /// The declared state vocabulary (`enum <T> state …`).
    pub states: Vec<String>,
    /// Required properties, checked on the entity's merged props after the fold.
    pub req: Vec<String>,
    /// Forbidden properties, checked on every event.
    pub forbid: Vec<String>,
    /// Allowed values, checked whenever the property appears on an event.
    pub enums: BTreeMap<String, Vec<String>>,
    /// Legal transitions: `(from, to)`. `from` may be `*`.
    pub trans: Vec<(String, String)>,
    /// Derived: the states that are a `from` but never a `to`.
    pub initial: Vec<String>,
}

impl TypeSpec {
    /// A type has a state machine only if it has transitions.
    pub fn has_state_machine(&self) -> bool {
        !self.trans.is_empty()
    }
}

/// One relation.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RelSpec {
    pub name: String,
    /// Allowed subject types.
    pub from: Vec<String>,
    /// Allowed object types.
    pub to: Vec<String>,
}

/// The whole ontology.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ontology {
    pub types: BTreeMap<String, TypeSpec>,
    pub rels: BTreeMap<String, RelSpec>,
}

/// Fields are separated by tabs; runs of spaces are accepted too.
fn fields(line: &str) -> Vec<&str> {
    line.split_whitespace().collect()
}

/// Initial states are derived, not declared: the states that appear as a `from`
/// in some transition but never as a `to`. `*` is not a state.
pub fn derive_initial(t: &TypeSpec) -> Vec<String> {
    let tos: Vec<&String> = t.trans.iter().map(|(_, to)| to).collect();
    let mut froms: Vec<String> = Vec::new();
    for (f, _) in &t.trans {
        if f != "*" && !froms.contains(f) {
            froms.push(f.clone());
        }
    }
    let mut initial: Vec<String> = froms
        .into_iter()
        .filter(|f| !tos.contains(&f))
        .collect();
    initial.sort();
    initial
}

/// Parse an ontology.
///
/// Directives may appear in any order; a type referenced before it is declared
/// is created on the spot.
pub fn parse_ontology(text: &str) -> Ontology {
    let mut onto = Ontology::default();

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let f = fields(line);
        if f.is_empty() {
            continue;
        }

        match f[0] {
            "type" => {
                onto.types.entry(f[1].to_string()).or_insert_with(|| TypeSpec {
                    name: f[1].to_string(),
                    ..Default::default()
                });
            }
            "enum" => {
                let t = type_(&mut onto, f[1]);
                let prop = f[2];
                let values: Vec<String> = f
                    .get(3)
                    .map(|v| {
                        v.split(',')
                            .map(|x| x.trim().to_string())
                            .filter(|x| !x.is_empty())
                            .collect()
                    })
                    .unwrap_or_default();
                if prop == "state" {
                    t.states = values;
                } else {
                    t.enums.insert(prop.to_string(), values);
                }
            }
            "trans" => {
                let t = type_(&mut onto, f[1]);
                t.trans.push((f[2].to_string(), f[3].to_string()));
            }
            "req" => type_(&mut onto, f[1]).req.push(f[2].to_string()),
            "forbid" => type_(&mut onto, f[1]).forbid.push(f[2].to_string()),
            "rel" => {
                onto.rels.entry(f[1].to_string()).or_insert_with(|| RelSpec {
                    name: f[1].to_string(),
                    ..Default::default()
                });
            }
            "rfrom" => rel_(&mut onto, f[1]).from.push(f[2].to_string()),
            "rto" => rel_(&mut onto, f[1]).to.push(f[2].to_string()),
            // unknown directives are ignored, not fatal
            _ => {}
        }
    }

    let mut initials = BTreeMap::new();
    for (name, t) in &onto.types {
        initials.insert(name.clone(), derive_initial(t));
    }
    for (name, initial) in initials {
        if let Some(t) = onto.types.get_mut(&name) {
            t.initial = initial;
        }
    }
    onto
}

fn type_<'a>(onto: &'a mut Ontology, name: &str) -> &'a mut TypeSpec {
    onto.types.entry(name.to_string()).or_insert_with(|| TypeSpec {
        name: name.to_string(),
        ..Default::default()
    })
}

fn rel_<'a>(onto: &'a mut Ontology, name: &str) -> &'a mut RelSpec {
    onto.rels.entry(name.to_string()).or_insert_with(|| RelSpec {
        name: name.to_string(),
        ..Default::default()
    })
}

/// Check the ontology is coherent. Returns the problems found; empty means it
/// is fine.
pub fn validate_ontology(onto: &Ontology) -> Vec<String> {
    let mut problems: Vec<String> = Vec::new();

    for t in onto.types.values() {
        if t.trans.is_empty() && !t.states.is_empty() {
            problems.push(format!(
                "type {} declares a state vocabulary but no transition — it has no state machine",
                t.name
            ));
        }
        for (f, to) in &t.trans {
            if f != "*" && !t.states.is_empty() && !t.states.contains(f) {
                problems.push(format!(
                    "type {} has a transition from \"{}\", which is not in its state vocabulary",
                    t.name, f
                ));
            }
            if !t.states.is_empty() && !t.states.contains(to) {
                problems.push(format!(
                    "type {} has a transition to \"{}\", which is not in its state vocabulary",
                    t.name, to
                ));
            }
        }
        let mut seen = t.states.clone();
        seen.sort();
        seen.dedup();
        if seen.len() != t.states.len() {
            problems.push(format!(
                "type {} has duplicate states in its vocabulary",
                t.name
            ));
        }
        if !t.trans.is_empty() && t.initial.is_empty() {
            problems.push(format!(
                "type {} has transitions but no initial state — every entity would be an unknown_entity",
                t.name
            ));
        }
    }

    for r in onto.rels.values() {
        for t in &r.from {
            if !onto.types.contains_key(t) {
                problems.push(format!(
                    "relation {} allows subject type {}, which is not declared",
                    r.name, t
                ));
            }
        }
        for t in &r.to {
            if !onto.types.contains_key(t) {
                problems.push(format!(
                    "relation {} allows target type {}, which is not declared",
                    r.name, t
                ));
            }
        }
    }

    problems
}
