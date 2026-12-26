//! What the emulator says when the engine refuses a function.
//!
//! The engine reports a refusal as the offending word and its offset inside
//! the body it came from. A body is the emulator's unit of work, so the
//! emulator is the side that can name the symbol, which is what a person
//! reading the report needs.

use std::fmt;

/// One refused instruction, named by symbol.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// Symbol of the body that contains the word.
    pub symbol: String,
    /// Guest address of the body.
    pub address: u64,
    /// The ARM64 word the engine would not lower.
    pub word: u32,
    /// Byte offset of the word inside the body.
    pub offset: usize,
    /// Every body that carries the same word at the same offset, when more
    /// than one does. The engine reports no body identity, so this is the
    /// emulator's own attribution and it can be ambiguous.
    pub candidates: Vec<String>,
}

impl Refusal {
    /// Guest address of the offending word.
    #[must_use]
    pub fn guest_address(&self) -> u64 {
        self.address + self.offset as u64
    }

    /// Whether more than one body carries this word at this offset.
    #[must_use]
    pub fn is_ambiguous(&self) -> bool {
        self.candidates.len() > 1
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} refused word 0x{:08x} at +{} (guest 0x{:x})",
            self.symbol,
            self.word,
            self.offset,
            self.guest_address()
        )
    }
}
