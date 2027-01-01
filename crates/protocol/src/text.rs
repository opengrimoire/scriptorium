//! The whole text of a report that is too long for a table, for example a note.

use serde::{Deserialize, Serialize};

/// A text, without the design of the company.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Text {
    /// Its parts, in their order.
    pub blocks: Vec<Block>,
    /// Tells whether the text was too long, so that its end is only in the original.
    pub cut: bool,
}

/// A part of a text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "block", rename_all = "snake_case")]
pub enum Block {
    /// A paragraph. It can have more than one line.
    Paragraph {
        /// The words.
        text: String,
        /// Tells whether all of it is bold, as a title is.
        strong: bool,
    },
    /// An item of a list.
    Item {
        /// Its number, if the list has numbers.
        number: Option<u32>,
        /// The words.
        text: String,
    },
    /// A table.
    Table {
        /// The rows. The cells of each one fill all the columns.
        rows: Vec<Vec<TextCell>>,
    },
    /// A picture, which is only in the original.
    Picture,
}

/// A cell of a table inside a text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextCell {
    /// The words, or nothing.
    pub text: String,
    /// Tells whether all of it is bold.
    pub strong: bool,
    /// How many columns it fills.
    pub columns: usize,
}
