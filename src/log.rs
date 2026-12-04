//! The log — a directory with an ontology and a JSONL file.
//!
//! ```text
//! <dir>/ontology.tsv        the ontology
//! <dir>/olog.log.jsonl      the events, one per line, append-only
//! ```

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::event::{Links, OlogEvent, Props, ReplayResult};
use crate::ontology::{parse_ontology, validate_ontology, Ontology};
use crate::replay::replay;

/// What went wrong.
#[derive(Debug)]
pub enum OlogError {
    Io(std::io::Error),
    Json(serde_json::Error),
    /// `link` was asked about an entity that does not exist.
    NoSuchEntity(String),
}

impl fmt::Display for OlogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OlogError::Io(e) => write!(f, "io: {}", e),
            OlogError::Json(e) => write!(f, "json: {}", e),
            OlogError::NoSuchEntity(id) => write!(f, "no entity with id \"{}\"", id),
        }
    }
}

impl std::error::Error for OlogError {}

impl From<std::io::Error> for OlogError {
    fn from(e: std::io::Error) -> Self {
        OlogError::Io(e)
    }
}

impl From<serde_json::Error> for OlogError {
    fn from(e: serde_json::Error) -> Self {
        OlogError::Json(e)
    }
}

/// An olog log directory.
pub struct Olog {
    pub dir: PathBuf,
    pub ontology_path: PathBuf,
    pub log_path: PathBuf,
    /// The replay unit.
    pub run: String,
    pub ontology: Ontology,
    events: Vec<OlogEvent>,
    next_seq: u64,
}

impl Olog {
    /// Open a log directory. The ontology may be empty — `validate()` will say so.
    pub fn open(dir: impl AsRef<Path>) -> Result<Self, OlogError> {
        let dir = dir.as_ref().to_path_buf();
        Ok(Self {
            ontology_path: dir.join("ontology.tsv"),
            log_path: dir.join("olog.log.jsonl"),
            dir,
            run: "run".to_string(),
            ontology: Ontology::default(),
            events: Vec::new(),
            next_seq: 0,
        })
        .and_then(|mut log| {
            log.reload()?;
            Ok(log)
        })
    }

    /// Open with explicit paths and a replay unit.
    pub fn with_options(
        dir: impl AsRef<Path>,
        ontology_path: impl AsRef<Path>,
        log_path: impl AsRef<Path>,
        run: &str,
    ) -> Result<Self, OlogError> {
        let mut log = Olog {
            dir: dir.as_ref().to_path_buf(),
            ontology_path: ontology_path.as_ref().to_path_buf(),
            log_path: log_path.as_ref().to_path_buf(),
            run: run.to_string(),
            ontology: Ontology::default(),
            events: Vec::new(),
            next_seq: 0,
        };
        log.reload()?;
        Ok(log)
    }

    /// Read the ontology and the events from disk.
    pub fn reload(&mut self) -> Result<(), OlogError> {
        let text = if self.ontology_path.exists() {
            fs::read_to_string(&self.ontology_path)?
        } else {
            String::new()
        };
        self.ontology = parse_ontology(&text);

        self.events.clear();
        self.next_seq = 0;
        if !self.log_path.exists() {
            return Ok(());
        }
        let file = File::open(&self.log_path)?;
        for line in BufReader::new(file).lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            let e: OlogEvent = serde_json::from_str(&line)?;
            if e.seq >= self.next_seq {
                self.next_seq = e.seq + 1;
            }
            self.events.push(e);
        }
        Ok(())
    }

    /// The events, in file order.
    pub fn events(&self) -> &[OlogEvent] {
        &self.events
    }

    /// Append one event.
    ///
    /// `props` are the facts; `links` are the relationships to other entities.
    /// There is no level, no message, no context — the event names a state.
    pub fn emit(
        &mut self,
        entity_type: &str,
        id: &str,
        op: &str,
        props: Option<Props>,
        links: Option<Links>,
    ) -> Result<OlogEvent, OlogError> {
        let e = OlogEvent {
            seq: self.next_seq,
            ts: now_ms(),
            run: self.run.clone(),
            entity_type: entity_type.to_string(),
            id: id.to_string(),
            op: op.to_string(),
            props: props.unwrap_or_default(),
            links: links.unwrap_or_default(),
        };
        self.next_seq += 1;
        self.append(&e)?;
        Ok(e)
    }

    /// Record a relationship between two entities.
    ///
    /// The subject's state does not change: the event's `op` is the state it is
    /// already in, which is always a legal self-transition.
    pub fn link(&mut self, from: &str, rel: &str, to: &str) -> Result<OlogEvent, OlogError> {
        let subject = self
            .find(from)
            .ok_or_else(|| OlogError::NoSuchEntity(from.to_string()))?;
        let mut links = Links::new();
        links.insert(rel.to_string(), vec![to.to_string()]);
        self.emit(&subject.0, &subject.1, &subject.2, None, Some(links))
    }

    /// Fold the log into a state machine.
    pub fn replay(&self) -> ReplayResult {
        replay(&self.events, &self.ontology)
    }

    /// The problems in the ontology itself. Empty means it is coherent.
    pub fn validate(&self) -> Vec<String> {
        validate_ontology(&self.ontology)
    }

    /// The entity with this id, in any type — its current state.
    pub fn find(&self, id: &str) -> Option<(String, String, String)> {
        let mut found = None;
        for e in &self.events {
            if e.id == id {
                found = Some((e.entity_type.clone(), e.id.clone(), e.op.clone()));
            }
        }
        found
    }

    fn append(&mut self, e: &OlogEvent) -> Result<(), OlogError> {
        if let Some(parent) = self.log_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = OpenOptions::new().create(true).append(true).open(&self.log_path)?;
        let line = serde_json::to_string(e)?;
        writeln!(file, "{}", line)?;
        file.flush()?;
        self.events.push(e.clone());
        Ok(())
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Build a `Props` map from key/value pairs.
pub fn props<K: Into<String>, V: Into<Value>>(pairs: Vec<(K, V)>) -> Props {
    let mut map = Props::new();
    for (k, v) in pairs {
        map.insert(k.into(), v.into());
    }
    map
}
