//! Errors the emulator reports.

use thiserror::Error;

use translation_core::CodeMapError;

use crate::elf::ElfError;

/// Everything that can stop a run before or during guest execution.
#[derive(Debug, Error)]
pub enum MaabarError {
    /// A body could not go into the code map the runtime reads.
    #[error("guest code at 0x{address:x} does not fit the code map: {error}")]
    CodeMap {
        /// Guest address of the body.
        address: u64,
        /// The map's own reason.
        error: CodeMapError,
    },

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
    ///
    /// The message names both sources, because since the seam landed this is not a
    /// report about a symbol table: the loader asked the engine's code map for the FDE
    /// starts in `.eh_frame` and the symbol table for names, and neither named a body in
    /// an executable segment. An image that gets here is broken rather than unusual.
    #[error(
        "neither the engine's code map nor the symbol table named a function body in an \
         executable segment: this image has no unwind tables and no symbols"
    )]
    NoFunctionBodies,

    /// The engine returned a block the emulator cannot call.
    #[error(
        "the engine produced a {kind} block where the emulator needed the other representation"
    )]
    WrongRepresentation {
        /// Which representation was expected.
        kind: &'static str,
    },

    /// A loadable segment is larger than one engine region may be.
    #[error(
        "loadable segment at 0x{address:x} is {size} byte(s), over the engine's {limit}-byte region limit"
    )]
    SegmentTooLarge {
        /// Segment virtual address.
        address: u64,
        /// Segment size in bytes.
        size: usize,
        /// The engine's per-region limit.
        limit: usize,
    },

    /// A loadable segment reaches the guest stack or the guard page below it.
    #[error(
        "loadable segment at 0x{address:x} reaches the guest stack at 0x{stack_base:x} or its guard page"
    )]
    SegmentOverlapsStack {
        /// Segment virtual address.
        address: u64,
        /// First address of the guest stack.
        stack_base: u64,
    },

    /// The argument block does not fit in the page it sits in: the vectors a guest
    /// passed to `execve` are longer than a kernel's stack block has room for.
    #[error("the argument block needs {needed} bytes and the page holds {available}")]
    EntryBlockTooLarge {
        /// Bytes the block needs, strings included.
        needed: u64,
        /// Bytes the block's page holds.
        available: u64,
    },

    /// The interpreter reported a guest memory access outside every mapped
    /// region. The interpreter cannot leave a guest state behind when it stops
    /// this way, so the fault is reported as an error carrying the address and
    /// the width the engine measured.
    #[error("guest fault at 0x{address:x}, {width} byte(s)")]
    GuestMemoryFault {
        /// Guest address of the access that faulted.
        address: u64,
        /// Width of the access in bytes.
        width: usize,
    },

    /// The guest asked for a supervisor call the emulator has no answer for.
    ///
    /// The table is explicit: a number it does not hold is refused by number
    /// rather than guessed at.
    #[error(
        "unimplemented supervisor call {number} at {site} engine={}{}",
        translation_core::ENGINE_COMMIT,
        .detail.as_ref().map_or_else(String::new, |detail| format!(": {detail}"))
    )]
    UnimplementedSyscall {
        /// The call number the guest put in `X8`.
        number: u64,
        /// What the call asked for, when the number alone is not enough: a refused
        /// `openat` names its path.
        detail: Option<String>,
        /// Where the call was, as a person reads it: a symbol and an address
        /// when the emulator attributed it, and a plain statement when it could
        /// not.
        site: String,
        /// What the guest had written to standard output when the run stopped.
        ///
        /// A run that ends here ends without a report, so the bytes ride on the
        /// error: a stop that drops them reports a program that printed as one
        /// that did not.
        stdout: Vec<u8>,
        /// The same for standard error.
        stderr: Vec<u8>,
    },

    /// The emulator could not find the instruction a supervisor call came from,
    /// so it cannot tell the guest where to continue.
    #[error("supervisor call {number} at {site}: the emulator could not locate the instruction")]
    UnlocatedSyscall {
        /// The call number the guest put in `X8`.
        number: u64,
        /// Where the emulator attributed it, as a person reads it.
        site: String,
    },

    /// The instruction after a supervisor call is not an address the code map
    /// names, so the guest cannot be entered there.
    #[error(
        "the instruction after the call at 0x{address:x} is not a body in the code map, so the guest cannot continue there"
    )]
    CannotResume {
        /// Guest address of the call.
        address: u64,
    },

    /// A run asked for more discovered bodies than the emulator allows.
    #[error(
        "the guest stopped at {count} addresses that no body covers, which is the emulator's \
         limit on discovery: past this many the map is order-dependent, so a later run may \
         discover a different set and stop somewhere else"
    )]
    DiscoveryBound {
        /// How many discoveries the run asked for.
        count: usize,
        /// The address of the last one.
        address: u64,
    },

    /// A run passed the wall-clock bound a test set for it.
    #[error(
        "the run passed its wall-clock bound entering the block at {entry:#x} after {steps} \
         steps: a run that never returns leaves no stop reason, so the block and the step \
         are what say where it was"
    )]
    WallClock {
        /// The block the run was entering when the bound passed.
        entry: u64,
        /// The steps it had taken.
        steps: usize,
    },

    /// A run asked twice for the same discovered body.
    #[error(
        "the guest stopped again at 0x{address:x}, which this run has already discovered a \
         body at: the address is a refusal, not a gap, and discovering it again would loop"
    )]
    DiscoveryRepeated {
        /// Guest address of the refusal.
        address: u64,
    },

    /// A run answered more supervisor calls than the emulator allows.
    #[error("the guest made more than {count} supervisor calls, which is the emulator's limit")]
    TooManySyscalls {
        /// The limit that was reached.
        count: usize,
    },

    /// The thread-local block the image asks for does not fit below the stack.
    #[error("thread-local storage of {size} byte(s) at alignment 0x{align:x} cannot be placed")]
    ThreadLocalUnplaceable {
        /// Block size in bytes.
        size: u64,
        /// Required alignment.
        align: u64,
    },

    /// The thread-local block would land on top of a mapped region.
    #[error("thread-local block at 0x{address:x} overlaps the region at 0x{region:x}")]
    ThreadLocalOverlaps {
        /// First address of the block.
        address: u64,
        /// First address of the region it collides with.
        region: u64,
    },

    /// Neither engine backend accepts a body, so the emulator can name the body
    /// but cannot run it.
    #[error("{refusal}: {error}")]
    Refused {
        /// Where the refusal was attributed, and what it was about.
        refusal: Box<crate::report::Refusal>,
        /// How many bodies the code map carried when the refusal stopped the run.
        bodies: usize,
        /// How many call targets the runtime had translated by then.
        translations: usize,
        /// How many times the emulator entered the engine by then.
        engine_entries: usize,
        /// How many supervisor calls the run had answered by then.
        syscalls: usize,
        /// How many bytes the guest had written to standard output by then.
        ///
        /// A refusal exits before the run state is built, and without this the
        /// one fact worth having on a refused run - whether anything was printed
        /// before it stopped - is lost.
        out_bytes: usize,
        /// How many guest instructions the run had executed when the refusal
        /// stopped it.
        ///
        /// A refusal is not a run that did nothing: a chain can execute several
        /// bodies before it reaches a word the engine will not translate, and the
        /// count is what separates that from a refusal at the entry point. It is
        /// carried rather than left to the reader because a line that says
        /// `steps=unknown` beside a known count is the kind of unknown that reads
        /// as a defect.
        steps: usize,
        /// How many bytes the guest had written to standard error by then, on the
        /// same reasoning as `out_bytes`.
        err_bytes: usize,
        /// The supervisor calls the run had answered, by number, in order.
        ///
        /// A refusal exits before the run state is built, and the calls a run made
        /// before it stopped are what tells two runs apart when their counts
        /// differ: fewer translations with a different set of calls is a different
        /// path, not a shorter one.
        syscall_numbers: Box<[u64]>,
        /// The bodies the run entered, oldest first, when a trace was asked for.
        trace: Box<[u64]>,
        /// The engine's own refusal, boxed so the error stays small enough to
        /// pass through every `Result` in the crate without clippy's
        /// `result_large_err` firing on all of them.
        error: Box<translation_core::TranslationError>,
    },

    /// The host supplied no bytes for `AT_RANDOM`, and inventing them would give
    /// the guest a canary that is not random.
    #[error("AT_RANDOM: the host supplied no random bytes: {0}")]
    NoRandomBytes(std::io::Error),

    /// The host refused to seal the translated code as executable.
    #[error("executable memory: {0}")]
    ExecutableMemory(#[from] std::io::Error),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stop(detail: Option<&str>) -> MaabarError {
        MaabarError::UnimplementedSyscall {
            number: 56,
            detail: detail.map(str::to_owned),
            site: "svc #0 in _start at 0x2101d8".to_owned(),
            stdout: Vec::new(),
            stderr: Vec::new(),
        }
    }

    #[test]
    fn a_stop_says_what_the_call_asked_for_when_the_emulator_knows() {
        // The detail was collected and then dropped for a while: a refusal that
        // named the path and the reason reached nobody who ran the CLI. A message
        // that carries the reason is the whole point of collecting it.
        let with = stop(Some(
            "openat refused for the path `/hello.txt`: no root was given",
        ))
        .to_string();
        assert!(
            with.contains("unimplemented supervisor call 56"),
            "the number is still named: {with}"
        );
        assert!(
            with.contains("no root was given"),
            "and so is the reason: {with}"
        );
        assert!(
            with.contains(&format!("engine={}", translation_core::ENGINE_COMMIT)),
            "and the engine that answered it: {with}"
        );
        let without = stop(None).to_string();
        assert!(
            !without.ends_with(':') && !without.contains(": "),
            "a stop with no detail does not trail a colon: {without}"
        );
    }
}
