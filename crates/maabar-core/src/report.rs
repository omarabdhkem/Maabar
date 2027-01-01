//! What the emulator says when the engine refuses a function.
//!
//! The engine reports a refusal as the offending word and its offset inside
//! the body it came from. A body is the emulator's unit of work, so the
//! emulator is the side that can name the symbol, which is what a person
//! reading the report needs.

use std::fmt;

use translation_core::arm64::ExceptionKind;

/// One exception instruction the guest executed, named by symbol when the
/// emulator can attribute it.
///
/// The engine reports the kind and the immediate and leaves the register file
/// as it stood. It does not report the address of the instruction, so the
/// emulator matches the encoding back against its own bodies: exact when the
/// word appears once in the image, ambiguous when it appears more than once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exception {
    /// Which exception instruction was executed.
    pub kind: ExceptionKind,
    /// The 16-bit immediate the instruction carried.
    pub immediate: u16,
    /// Symbol of the body the emulator attributed the instruction to, when it
    /// could.
    pub symbol: Option<String>,
    /// Guest address of the instruction, when the attribution was unique.
    pub address: Option<u64>,
    /// Every body that carries the same word, when more than one does.
    pub candidates: Vec<String>,
}

impl Exception {
    /// Whether more than one body carries this exception word.
    #[must_use]
    pub fn is_ambiguous(&self) -> bool {
        self.candidates.len() > 1
    }

    /// The mnemonic of the instruction, as the architecture spells it.
    #[must_use]
    pub fn mnemonic(&self) -> &'static str {
        match self.kind {
            ExceptionKind::SupervisorCall => "svc",
            ExceptionKind::Breakpoint => "brk",
            ExceptionKind::Halt => "hlt",
            ExceptionKind::Undefined => "udf",
        }
    }

    /// The word this instruction is encoded as, immediate included.
    #[must_use]
    pub fn word(&self) -> u32 {
        let base = match self.kind {
            ExceptionKind::SupervisorCall => 0xd400_0001u32,
            ExceptionKind::Breakpoint => 0xd420_0000,
            ExceptionKind::Halt => 0xd440_0000,
            // `UDF` is the one exception whose immediate is not at bits [20:5]:
            // the word is zero above bit 15 and the immediate is the low half,
            // which is how translation-core decodes it (`word >> 16 == 0`).
            ExceptionKind::Undefined => return u32::from(self.immediate),
        };
        base | (u32::from(self.immediate) << 5)
    }
}

impl fmt::Display for Exception {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} #{}", self.mnemonic(), self.immediate)?;
        match (&self.symbol, self.address) {
            (Some(symbol), Some(address)) => write!(formatter, " in {symbol} at 0x{address:x}"),
            (Some(symbol), None) => write!(formatter, " in {symbol}, address not unique"),
            _ => write!(formatter, ", not attributed to a body"),
        }
    }
}

/// One refused instruction, named by symbol.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// Symbol of the body that contains the word.
    pub symbol: String,
    /// Guest address of the body.
    pub address: u64,
    /// The ARM64 word the engine would not lower.
    pub word: u32,
    /// The register the engine would not accept, when the refusal was about a
    /// register rather than the word. The engine reports the register number
    /// and the offset; the word above is the emulator's own read of the four
    /// bytes at that offset.
    pub register: Option<u8>,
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
        )?;
        match self.register {
            Some(register) => write!(formatter, ": register X{register}"),
            None => Ok(()),
        }
    }
}
