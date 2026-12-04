//! The shared consistency vector — the same expectations as every implementation.

use std::fs;
use std::path::PathBuf;

use olog::{parse_ontology, replay, Olog, OlogEvent, Props};

const ONTOLOGY: &str = include_str!("../testdata/ontology.tsv");
const LOG: &str = include_str!("../testdata/log.jsonl");
const EXPECTED: &str = include_str!("../testdata/expected.json");

const SIMPLE: &str = "type\tRequest\n\
                      enum\tRequest\tstate\tqueued,running,completed\n\
                      trans\tRequest\tqueued\trunning\n\
                      trans\tRequest\trunning\tcompleted\n";

fn parse_events(text: &str) -> Vec<OlogEvent> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("valid event"))
        .collect()
}

fn tempdir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("olog-rust-{}-{}", name, std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn write_ontology(dir: &PathBuf, text: &str) {
    fs::write(dir.join("ontology.tsv"), text).expect("write ontology");
}

fn props_of(pairs: &[(&str, serde_json::Value)]) -> Props {
    let mut map = Props::new();
    for (k, v) in pairs {
        map.insert((*k).to_string(), v.clone());
    }
    map
}

#[test]
fn the_consistency_vector() {
    let onto = parse_ontology(ONTOLOGY);
    let events = parse_events(LOG);
    let expected: serde_json::Value = serde_json::from_str(EXPECTED).expect("expected json");

    let result = replay(&events, &onto);

    let states = serde_json::to_value(&result.states).expect("states");
    assert_eq!(states, expected["states"]);

    let anomalies: Vec<serde_json::Value> = result
        .anomalies
        .iter()
        .map(|a| serde_json::to_value(a).expect("anomaly"))
        .collect();
    let expected_anomalies = expected["anomalies"].as_array().expect("anomalies");

    assert_eq!(anomalies.len(), expected_anomalies.len());
    for (a, e) in anomalies.iter().zip(expected_anomalies) {
        assert_eq!(a["seq"], e["seq"], "seq");
        assert_eq!(a["kind"], e["kind"], "kind");
        assert_eq!(a["type"], e["type"], "type");
        assert_eq!(a["id"], e["id"], "id");
        assert_eq!(a["op"], e["op"], "op");
        assert_eq!(a["rel"], e["rel"], "rel");
        assert_eq!(a["target"], e["target"], "target");
    }
}

#[test]
fn the_ontology_validates() {
    let dir = tempdir("validate");
    write_ontology(&dir, ONTOLOGY);
    let log = Olog::open(&dir).expect("open");
    assert_eq!(log.validate(), Vec::<String>::new());
}

#[test]
fn replay_is_deterministic() {
    let onto = parse_ontology(ONTOLOGY);
    let events = parse_events(LOG);
    let a = replay(&events, &onto);
    let b = replay(&events, &onto);
    assert_eq!(a.anomalies, b.anomalies);
    assert_eq!(a.states, b.states);
}

#[test]
fn emit_then_replay() {
    let dir = tempdir("emit");
    write_ontology(&dir, SIMPLE);

    let mut log = Olog::open(&dir).expect("open");
    log.emit(
        "Request",
        "a",
        "queued",
        Some(props_of(&[("path", "/".into())])),
        None,
    )
    .expect("emit");
    log.emit("Request", "a", "running", None, None).expect("emit");
    log.emit(
        "Request",
        "a",
        "completed",
        Some(props_of(&[("code", 200.into())])),
        None,
    )
    .expect("emit");

    let result = log.replay();
    assert!(result.anomalies.is_empty());
    let st = &result.states["Request"]["a"];
    assert_eq!(st.state, "completed");
    assert_eq!(st.props["code"], 200);
}

#[test]
fn an_illegal_transition_is_reported_and_the_fold_continues() {
    let dir = tempdir("illegal");
    write_ontology(&dir, SIMPLE);

    let mut log = Olog::open(&dir).expect("open");
    log.emit("Request", "a", "queued", None, None).expect("emit");
    log.emit("Request", "a", "completed", None, None).expect("emit"); // queued -> completed

    let result = log.replay();
    assert_eq!(result.anomalies.len(), 1);
    assert_eq!(result.anomalies[0].kind, olog::AnomalyKind::IllegalTransition);
    assert_eq!(result.anomalies[0].seq, 1);
    // the fold does not skip — the state is still applied
    assert_eq!(result.states["Request"]["a"].state, "completed");
}

#[test]
fn a_self_transition_is_legal() {
    let dir = tempdir("self");
    write_ontology(
        &dir,
        &format!(
            "{}\nrel\tcaused_by\nrfrom\tcaused_by\tRequest\nrto\tcaused_by\tRequest\n",
            SIMPLE
        ),
    );

    let mut log = Olog::open(&dir).expect("open");
    log.emit("Request", "a", "queued", None, None).expect("emit");
    log.emit("Request", "b", "queued", None, None).expect("emit");
    log.emit("Request", "a", "running", None, None).expect("emit");
    log.link("a", "caused_by", "b").expect("link");

    let result = log.replay();
    assert!(result.anomalies.is_empty());
}

#[test]
fn a_dangling_link_is_reported() {
    let dir = tempdir("dangling");
    write_ontology(
        &dir,
        &format!(
            "{}\nrel\tcaused_by\nrfrom\tcaused_by\tRequest\nrto\tcaused_by\tRequest\n",
            SIMPLE
        ),
    );

    let mut log = Olog::open(&dir).expect("open");
    log.emit("Request", "a", "queued", None, None).expect("emit");
    log.link("a", "caused_by", "ghost").expect("link");

    let result = log.replay();
    assert_eq!(result.anomalies.len(), 1);
    assert_eq!(result.anomalies[0].kind, olog::AnomalyKind::DanglingLink);
    assert_eq!(result.anomalies[0].target, "ghost");
}

#[test]
fn an_empty_ontology_is_casual() {
    let dir = tempdir("casual");
    // no ontology.tsv at all — and the log file does not exist yet
    let mut log = Olog::open(&dir).expect("open");
    log.emit("Request", "a", "queued", None, None).expect("emit");
    log.emit("Request", "a", "running", None, None).expect("emit");

    let result = log.replay();
    assert!(result.anomalies.is_empty());
    assert_eq!(result.states["Request"]["a"].state, "running");
}
