//! Errors the emulator reports.

use thiserror::Error;

use crate::elf::ElfError;

/// Everything that can stop a run before or during guest execution.
#[derive(Debug, Error)]
pub enum MaabarError {
    /// The guest image could not be read.
    #[error("guest image: {0}")]
    Elf(#[from] ElfError),

    /// The engine refused or failed the translation.
    #[error("engine: {0}")]
    Engine(#[from] translation_core::TranslationError),

    /// The requested entry symbol is not in the image.
    #[error("no symbol named `{name}` in the guest image")]
    NoSuchSymbol {
        /// Symbol the caller asked for.
        name: String,
    },

    /// The image contains no function bodies to translate.
    #[error("the guest image has no function bodies in an executable segment")]
    NoFunctionBodies,

    /// The engine returned a block the emulator cannot call.
    #[error("the engine produced a {kind} block where the emulator needed the other representation")]
    WrongRepresentation {
        /// Which representation was expected.
        kind: &'static str,
    },

    /// The host refused to seal the translated code as executable.
    #[error("executable memory: {0}")]
    ExecutableMemory(#[from] std::io::Error),
}
