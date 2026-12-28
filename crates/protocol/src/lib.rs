//! What the collector and the app tell each other.
//!
//! Both programs also share the definition of a pipeline, so the diagram, the expected time and the run itself cannot
//! disagree.

mod catalog;
mod check;
mod message;
mod numbers;
mod pipeline;
mod quarter;
mod run;
mod text;

pub use catalog::*;
pub use check::*;
pub use message::*;
pub use numbers::*;
pub use pipeline::*;
pub use quarter::*;
pub use run::*;
pub use text::*;

use serde::{Deserialize, Serialize};

/// A text in the two languages of the interface.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Localized {
    /// The text in English.
    pub en: String,
    /// The text in Spanish.
    pub es: String,
}
