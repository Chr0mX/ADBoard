//! Flow macros (schema v2): an OCR-anchored state machine for one phone.
//!
//! `schema` is the one definition of a flow, `validate` checks it, `convert`
//! turns an original macro into one, `matching` and `coords` are the pure math,
//! `engine` runs one against the `ports`.

pub mod convert;
pub mod coords;
pub mod engine;
pub mod matching;
pub mod ports;
pub mod schema;
pub mod validate;

#[cfg(test)]
mod tests;
