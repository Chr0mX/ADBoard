//! Flow macros (schema v2): an OCR-anchored state machine for one phone.
//!
//! `schema` is the one definition of a flow, `validate` checks it, `convert`
//! turns an original macro into one, `matching` (texts), `template` (pictures),
//! `nodes` (the app's own elements) and `coords` are the pure math,
//! `engine` runs one against the `ports`; `adapters` are the real ones and
//! `runner` makes it one of the agent's macro runs.

pub mod adapters;
pub mod convert;
pub mod coords;
pub mod engine;
pub mod matching;
pub mod nodes;
pub mod ports;
pub mod runner;
pub mod schema;
pub mod shots;
pub mod snapshots;
pub mod template;
pub mod validate;

#[cfg(test)]
mod tests;
