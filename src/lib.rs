//! olog — the log is the state machine.
//!
//! Ontology-organized logging: every log line is one typed state transition of
//! one entity, so the log replays into a state machine and the places where
//! the code broke its own contract become the debugging output.
//!
//! See <https://olog.cc> — and the SKILL at <https://olog.cc/SKILL.md>.
//!
//! ```no_run
//! use olog::{Olog, props};
//!
//! # fn main() -> Result<(), olog::OlogError> {
//! let mut log = Olog::open("./olog")?;
//! log.emit("Request", "req-7", "queued", Some(props(vec![("method", "GET")])), None)?;
//! log.emit("Request", "req-7", "running", None, None)?;
//! let result = log.replay();
//! # Ok(())
//! # }
//! ```

pub mod event;
pub mod log;
pub mod ontology;
pub mod replay;

pub use event::{Anomaly, AnomalyKind, EntityState, Links, OlogEvent, Props, ReplayResult};
pub use log::{props, Olog, OlogError};
pub use ontology::{
    derive_initial, parse_ontology, validate_ontology, Ontology, RelSpec, TypeSpec,
};
pub use replay::replay;

/// The short form: `olog::open(dir)`.
pub fn open(dir: impl AsRef<std::path::Path>) -> Result<Olog, OlogError> {
    Olog::open(dir)
}
