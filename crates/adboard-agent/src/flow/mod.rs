//! Flow macros (schema v2): an OCR-anchored state machine for one phone.
//!
//! `schema` is the one definition of a flow, `validate` checks it, `convert`
//! turns an original macro into one, `matching` and `coords` are the pure math.

pub mod convert;
pub mod coords;
pub mod matching;
pub mod schema;
pub mod validate;
