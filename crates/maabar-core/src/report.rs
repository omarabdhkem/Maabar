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
            // `UDF #imm`: the permanently-undefined encoding, which the engine surfaces
            // as an exception rather than refusing the word. A body whose extent carries
            // alignment padding ends in these, and the trap belongs to execution.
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
            // Bits [31:16] zero is the undefined space and nothing else, so the base
            // is zero and the immediate sits in [20:5] like every other exception.
            ExceptionKind::Undefined => 0x0000_0000,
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

/// One refused instruction.
///
/// The engine's error carries a byte offset into the body it was lowering and
/// nothing else, so the emulator can name a body only when the error also names
/// the word it refused: an unsupported instruction does, and a register does
/// not. A register refusal is therefore reported with the offset and the
/// register and no body, because an offset alone matches every body long enough
/// to hold it - in this image that is thousands of bodies, and naming the first
/// of them would be a guess printed as a fact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// Symbol of the body that contains the word, when the engine named the
    /// word it refused.
    pub symbol: Option<String>,
    /// Guest address of that body.
    pub address: Option<u64>,
    /// The ARM64 word the engine would not lower, when the error names one.
    pub word: Option<u32>,
    /// The register the engine would not accept, when the refusal was about a
    /// register rather than the word.
    pub register: Option<u8>,
    /// Byte offset of the word inside the body.
    pub offset: usize,
    /// Every body that carries the same word at the same offset, when more
    /// than one does. The engine reports no body identity, so this is the
    /// emulator's own attribution and it can be ambiguous.
    pub candidates: Vec<String>,
}

impl Refusal {
    /// Guest address of the offending word, when the body it belongs to is known.
    #[must_use]
    pub fn guest_address(&self) -> Option<u64> {
        self.address.map(|address| address + self.offset as u64)
    }

    /// Whether more than one body carries this word at this offset.
    #[must_use]
    pub fn is_ambiguous(&self) -> bool {
        self.candidates.len() > 1
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The engine's own error names the word or the register and the reason, so
        // this prints only what the error does not: which body, when the emulator
        // can tell, and otherwise that it cannot.
        match (&self.symbol, self.word, self.guest_address()) {
            (Some(symbol), Some(word), Some(address)) => write!(
                formatter,
                "{symbol} refused word 0x{word:08x} at +{} (guest 0x{address:x})",
                self.offset
            ),
            _ => write!(
                formatter,
                "an instruction at offset {} in a body the engine did not name",
                self.offset
            ),
        }
    }
}
