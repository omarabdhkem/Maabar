//! The execution loop.
//!
//! One run is: hand the image's function loaded_bodies to the engine as a code map,
//! let the engine's runtime enter the unit at the requested symbol, and read
//! back what the chain left. The runtime translates a call target when it first
//! executes and caches it, so a body the chain never reaches is never translated
//! and a body the engine refuses costs only the call that reaches it.
//!
//! A block that leaves early leaves a fault code and no address, so a guest
//! fault is located by running the same unit again through the interpreter on a
//! fresh address space, and an exception instruction is located by matching its
//! encoding against the emulator's own loaded_bodies, or, when more than one body
//! carries the word, by replaying the chain with every candidate replaced by a
//! `brk` that carries its own index. The emulator reports what it located and
//! says so plainly when it could not locate it; it never guesses.
//!
//! A supervisor call the emulator answers with a value returns to the guest, so
//! the run is a loop: enter, stop on the call, answer it, enter again at the
//! instruction after it.

use std::fmt;
use std::sync::Arc;

use translation_core::arm64::ExceptionKind;
use translation_core::{
    CodeMap, GuestContext, InterpreterBackend, MAX_EXECUTION_STEPS, ReferenceInterpreter,
    TranslationError, TranslationRuntime, TranslationUnit, UnitBody,
};

use crate::elf::{FunctionBody, Image};
use crate::error::MaabarError;
use crate::report::{Exception, Refusal};
use crate::space::{AddressSpace, Region};
use crate::state::GuestState;
use crate::syscall::{self, Answer, ExecRequest, Unanswered};

/// Fault code the engine stores for `SVC #imm`.
///
/// The engine names these constants internally and exports only the memory and
/// step-budget ones, so the emulator mirrors the numbers here. The tests
/// `an_exit_status_comes_from_a_supervisor_call`, `a_breakpoint_is_reported`
/// and `a_halt_is_reported` measure them against a running block, which is what
/// keeps the mirror honest.
pub const EXCEPTION_FAULT: u64 = 4;
/// See [`EXCEPTION_FAULT`]: the code for `BRK #imm`.
pub const BREAKPOINT_FAULT: u64 = 5;
/// See [`EXCEPTION_FAULT`]: the code for `HLT #imm`.
pub const HALT_FAULT: u64 = 6;

/// How many supervisor calls one run may answer with a value.
///
/// A call that returns re-enters the engine, and a guest that loops on one
/// would loop forever, so the loop is bounded the way the engine bounds a chain:
/// by a count, and the run fails when it is reached rather than hanging.
pub const MAX_SYSCALLS: usize = 100_000;

/// How many loaded_bodies one run may discover at a refusal site.
///
/// A discovery costs a map rebuild: about 330 ms on the pinned busybox at forty thousand
/// loaded_bodies, measured with a timer around `code_map` and `TranslationRuntime::new` on
/// `busybox stat /` (26 rebuilds, 330-570 ms each; `TranslationRuntime::new` is 3.3 ms of
/// it). The cost is flat in how many loaded_bodies the discovery adds and only mildly tied to the
/// size of the map. The "39 ms mean per body" this comment used to carry was not
/// reproducible by any division of those numbers, and it steered a reader toward a fix
/// that would not have helped.
///
/// It was 32, and 32 was too small to be a property of the program: `busybox ls -l` on a
/// directory with two entries discovers more than that and stopped with the bound's own
/// message, which reads as a defect in the emulator rather than as the size of the
/// directory. 256 covers the directories a real program lists while still being a bound a
/// run reaches in seconds rather than in minutes if the guest walks into garbage.
///
/// `the_same_binary_gives_the_same_run_twice` asserts what the size of this bound must
/// not cost: the same image gives the same bytes, status, registers, syscall count and
/// step count on every run, so a run is a measurement and not a sample.
pub const MAX_DISCOVERIES: usize = 256;

#[cfg(test)]
thread_local! {
    /// Test-only override of [`MAX_DISCOVERIES`].
    ///
    /// The equivalence test has to run the same program twice with the bound at a value
    /// that binds and one that does not, and the shipped constant cannot express that. It
    /// is a thread local rather than a parameter so the run's public signatures stay as
    /// they are; nothing outside a test can reach it.
    static DISCOVERY_LIMIT: std::cell::Cell<usize> =
        const { std::cell::Cell::new(MAX_DISCOVERIES) };
}

/// The bound this run applies to discoveries.
fn discovery_limit() -> usize {
    #[cfg(test)]
    let limit = DISCOVERY_LIMIT.with(std::cell::Cell::get);
    #[cfg(not(test))]
    let limit = MAX_DISCOVERIES;
    limit
}

thread_local! {
    /// Wall-clock bound for a run.
    ///
    /// A run that never returns is invisible to a test that only checks pass and fail: the
    /// suite hangs, someone kills it by hand, and the result is called slow. With a bound
    /// set, the loop checks the clock between entries and stops with the block it was in
    /// and the step it had reached, which is the only evidence a hang leaves.
    static DEADLINE: std::cell::Cell<Option<std::time::Instant>> =
        const { std::cell::Cell::new(None) };
}

/// The wall-clock bound this run applies, if any.
fn deadline() -> Option<std::time::Instant> {
    DEADLINE.with(std::cell::Cell::get)
}

/// Bound the run this thread makes next: a run that is still going when the clock passes
/// `bound` stops with the block it was entering and the step it had reached.
///
/// A run that never returns leaves no stop reason, so a host has nothing to report and
/// nothing to bisect. The bound is the host's own - it is checked between entries, so it
/// cannot interrupt a run that is stuck inside one engine call, but it turns the ordinary
/// "still going after a minute" into a stop with an address.
pub fn set_deadline(bound: Option<std::time::Instant>) {
    DEADLINE.with(|deadline| deadline.set(bound));
}

/// How a run left the translated code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// The chain ran to its end.
    None,
    /// A guest memory access or branch target was outside the address space.
    GuestFault,
    /// The chain exhausted the step budget.
    StepBudget,
    /// The guest executed `SVC #imm` and the engine surfaced it.
    SupervisorCall,
    /// The guest executed `BRK #imm`.
    Breakpoint,
    /// The guest executed `HLT #imm`.
    Halt,
    /// A call target could not be translated: the engine refused it, or the
    /// address is outside every region the map holds.
    CallTarget,
    /// The engine stored a fault code this emulator does not know.
    Unknown(u64),
}

impl Fault {
    fn from_code(code: u64) -> Self {
        match code {
            0 => Self::None,
            translation_core::GUEST_MEMORY_FAULT => Self::GuestFault,
            translation_core::STEP_BUDGET_FAULT => Self::StepBudget,
            translation_core::CALL_TARGET_FAULT => Self::CallTarget,
            EXCEPTION_FAULT => Self::SupervisorCall,
            BREAKPOINT_FAULT => Self::Breakpoint,
            HALT_FAULT => Self::Halt,
            other => Self::Unknown(other),
        }
    }
}

/// One answered supervisor call: what it asked and what it got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyscallRecord {
    /// The call number the guest put in `X8`.
    pub number: u64,
    /// The arguments from `X0..=X5`.
    pub arguments: [u64; 6],
    /// The value the call returned, or the exit status.
    pub result: u64,
    /// The general registers the guest had when it made the call.
    pub before: [u64; 31],
    /// The general registers handed back to the guest when the run resumed.
    pub after: [u64; 31],
}

/// What a faulting access was doing.
///
/// The engine records the address and the instruction for a memory access that
/// failed inside a translated block. The kind is read from the instruction
/// itself rather than guessed from the address: the same address can be a legal
/// read and an illegal write, and a report that says "0x5daffe" without saying
/// which is what made one fault take a window to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Access {
    /// The instruction is not known, or the fault was not a memory access.
    #[default]
    Unknown,
    /// A read.
    Load,
    /// A write.
    Store,
}

/// A guest memory fault the emulator could put an address on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuestFault {
    /// Guest address of the access that faulted.
    pub address: u64,
    /// Width of the access in bytes, when the emulator could name it.
    pub width: usize,
    /// The guest instruction that made the access, when the engine named it.
    pub pc: Option<u64>,
    /// What kind of access it was.
    pub access: Access,
}

impl fmt::Display for GuestFault {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "guest fault at 0x{:x}", self.address)?;
        if self.width > 0 {
            write!(formatter, ", {} byte(s)", self.width)?;
        }
        if let Some(pc) = self.pc {
            write!(formatter, ", in the instruction at 0x{pc:x}")?;
            match self.access {
                Access::Load => write!(formatter, " (a load)")?,
                Access::Store => write!(formatter, " (a store)")?,
                Access::Unknown => {}
            }
        }
        Ok(())
    }
}

/// The result of one run.
/// How many single-branch loaded_bodies a divergence replay follows before it stops.
const DIVERGENCE_HOPS: usize = 8;

/// How far a divergence replay runs before it gives up.
const DIVERGENCE_INSTRUCTIONS: usize = 512;

/// The last body a run entered, and where the two paths first disagree in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DivergenceReport {
    /// The body's entry address.
    pub body: u64,
    /// The first instruction the translated path and the interpreter disagree on,
    /// or `None` when they agree for the whole replay.
    pub found: Option<DivergencePoint>,
}

/// One instruction where the two paths disagree, with the state each reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DivergencePoint {
    /// How many instructions ran before the one that differs.
    pub instruction: usize,
    /// The address of the instruction that differs.
    pub pc: u64,
    /// The word at that address.
    pub word: u32,
    /// The registers the translated path reached.
    pub translated: [u64; 31],
    /// The registers the interpreter reached.
    pub interpreted: [u64; 31],
    /// The stack pointer the translated path reached.
    pub translated_sp: u64,
    /// The stack pointer the interpreter reached.
    pub interpreted_sp: u64,
    /// The flags the translated path reached, in the low byte.
    pub translated_flags: u64,
    /// The flags the interpreter reached, in the low byte.
    pub interpreted_flags: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    /// Symbol the run was entered at.
    pub entry: String,
    /// Guest address of that symbol.
    pub entry_address: u64,
    /// Bodies the code map carried, by symbol.
    pub bodies: Vec<String>,
    /// Guest `X0` on exit.
    pub x0: u64,
    /// Guest state on exit.
    pub state: GuestState,
    /// How the run left.
    pub fault: Fault,
    /// Where a guest fault happened, when the interpreter reproduced it.
    pub guest_fault: Option<GuestFault>,
    /// The stack pointer before and after each entry into the engine. The emulator
    /// sees one entry per dispatcher turn, not per body: a unit chains its own loaded_bodies,
    /// so a run of sixteen loaded_bodies can be two entries.
    pub sp_by_entry: Vec<(u64, u64)>,
    /// Eight bytes read from the guest's memory at each address asked for after the
    /// run ended, in the order asked. `None` where the address is not mapped.
    pub peeks: Vec<(u64, Option<u64>)>,
    /// Every supervisor call the run answered, oldest first, with the arguments it
    /// was given and the value it returned. A memory call's request and its answer
    /// are what a reader needs to see whether an address came from the emulator.
    pub syscall_log: Vec<SyscallRecord>,
    /// The last writes to the watched guest register, oldest first, each with the
    /// guest `pc` that made it.
    pub register_history: Vec<(u64, u64)>,
    /// The same writes, split by the supervisor call that ended each window: entry
    /// `n` holds what the guest wrote between call `n-1` and call `n`.
    pub register_windows: Vec<Vec<(u64, u64)>>,
    /// The last stack-pointer writes the engine recorded, oldest first, each with
    /// the guest `pc` that made it. The newest entry is the instruction that left
    /// the pointer where the end of the run found it.
    pub sp_history: Vec<(u64, u64)>,
    /// The loaded_bodies the run entered, oldest first, when a trace was asked for. The
    /// engine records one entry per translated unit entered, which is not the same as
    /// one per guest call: a unit carries the callee and the return inside it, so a
    /// chain of three calls can be one entry.
    pub trace: Vec<translation_core::runtime::TraceEntry>,
    /// The address the engine reported with the guest fault.
    ///
    /// Two different events arrive here and the engine's fault code does not tell
    /// them apart: a branch to an address no body starts at (which is why it is not
    /// a [`GuestFault`]), and a memory access the guest could not make (which is,
    /// and carries that access's address). An address outside the image's loadable
    /// range can only be the second: a branch to an address outside every region is
    /// the call-target fault, which is a different code.
    pub chain_exit: Option<u64>,
    /// The step ceiling this run was given, if any.
    ///
    /// A run that stops here did not finish: it ran out of the budget the caller
    /// set, which is a diagnostic stop and not an answer about the guest. It is a
    /// separate field from `exit` and `fault` for exactly that reason - a run the
    /// ceiling ended must never read as a run that completed.
    pub step_ceiling: Option<usize>,
    /// Whether the ceiling is what ended this run.
    pub ceiling_reached: bool,
    /// The exception instruction the run stopped on, when it stopped on one.
    pub exception: Option<Exception>,
    /// The status a guest asked for with `exit` or `exit_group`.
    pub exit: Option<u8>,
    /// Bytes the guest wrote to standard output.
    pub stdout: Vec<u8>,
    /// Bytes the guest wrote to standard error.
    pub stderr: Vec<u8>,
    /// Lines the run has to say about itself: a capability it was not granted and a
    /// call refused because of it. Empty for a run that was refused nothing.
    pub notes: Vec<String>,
    /// How many supervisor calls the run answered.
    pub syscalls: usize,
    /// How many call targets the runtime translated, which is a cache miss
    /// count: a second run of the same image translates nothing new.
    pub translations: usize,
    /// How many guest instructions the run executed, summed over its entries.
    ///
    /// The engine counts down a step allowance per entry and resets it on every
    /// entry, so the total is what each entry used: the allowance minus what was
    /// left when it returned. A run that falls off the end of a body and a run that
    /// exhausts the allowance both end without an address, and this is what tells
    /// them apart.
    pub steps: usize,
    /// How many times the emulator entered the engine: once for the entry, and
    /// once for every supervisor call it answered and came back from. It is not
    /// the number of translated blocks entered - a unit chains its own blocks
    /// without returning to the emulator, and the engine reports no count for
    /// that - so it is the emulator's side of the traffic and nothing more.
    pub engine_entries: usize,
    /// The processes this run forked, in the order it forked them, each with the
    /// status it exited with when it did. A child that never exits has none, which is
    /// a fact about the run rather than a zero.
    pub children: Vec<(u64, Option<u8>)>,
    /// The last body the run entered and where the translated path and the
    /// reference interpreter first disagree in it, when divergence was asked for.
    pub divergence: Option<DivergenceReport>,
}

/// What one image's run did.
///
/// A run is one process, and a process can be more than one image: a guest that
/// execs keeps its descriptors, its root and its working directory and runs
/// something else. The two are kept apart here so the loop that runs a process
/// cannot forget the second case: an `exec` request that is dropped would be a run
/// that silently stopped where the guest asked it to continue.
enum Step {
    /// The image ran to its end.
    Ended(Box<Run>),
    /// The image asked to be replaced: what it did so far, and what it asked for.
    Exec(Box<Run>, ExecRequest),
}

impl Run {
    /// This run, with what an earlier image in the same process did added to it.
    ///
    /// A process that execs is one run to the person reading it: the steps, the
    /// translations and the calls of every image add up, and the calls stay in the
    /// order they happened. The output is the concatenation, because each image's
    /// bytes were taken from the process as it wrote them. Everything else - the
    /// entry, the final state, the exit - is the last image's, because that is the
    /// image the run ended in.
    fn preceded_by(mut self, earlier: Run) -> Run {
        let Run {
            steps,
            translations,
            syscalls,
            engine_entries,
            sp_by_entry,
            syscall_log,
            register_windows,
            stdout,
            stderr,
            mut children,
            ..
        } = earlier;
        self.steps += steps;
        self.translations += translations;
        self.syscalls += syscalls;
        self.engine_entries += engine_entries;
        let mut all_sp = sp_by_entry;
        all_sp.extend(self.sp_by_entry);
        self.sp_by_entry = all_sp;
        let mut all_calls = syscall_log;
        all_calls.extend(self.syscall_log);
        self.syscall_log = all_calls;
        let mut all_windows = register_windows;
        all_windows.extend(self.register_windows);
        self.register_windows = all_windows;
        children.extend(self.children);
        self.children = children;
        let mut all_out = stdout;
        all_out.extend(self.stdout);
        self.stdout = all_out;
        let mut all_err = stderr;
        all_err.extend(self.stderr);
        self.stderr = all_err;
        self
    }
}

/// Run an image, entered at `entry_symbol` or at the image's own entry point.
///
/// # Errors
///
/// Returns [`MaabarError`] when the image cannot be mapped, the entry symbol is
/// missing, a body cannot go into the code map, a call target is refused by the
/// engine, or the guest asks for a supervisor call the emulator does not answer.
pub fn run_image(
    image: &Image,
    entry_symbol: Option<&str>,
    arguments: [u64; 6],
) -> Result<Run, MaabarError> {
    run_image_with_slots(image, entry_symbol, arguments, &[])
}

/// Run an image with the code map's slots filled in.
///
/// A slot is an address whose contents the engine resolves statically: a
/// `ldr` through a page address computed by `adrp` and `add`, followed by a
/// branch through the register it loaded, is how a PLT stub calls a function it
/// does not name. The engine reads the target from the map rather than from
/// guest memory, so a loader that fills the slot in the map is what makes that
/// call resolve. Without it the call is refused, because a target that arrives
/// in a register at run time is not something the engine resolves.
///
/// # Errors
///
/// As [`run_image`].
pub fn run_image_with_slots(
    image: &Image,
    entry_symbol: Option<&str>,
    arguments: [u64; 6],
    slots: &[(u64, u64)],
) -> Result<Run, MaabarError> {
    run_image_traced(image, entry_symbol, arguments, slots, None)
}

/// Run an image, keeping the last `trace` body entries when one is asked for.
///
/// The engine records an entry into a translated unit, not a guest call, and costs
/// one null check per entry when it is off.
pub fn run_image_traced(
    image: &Image,
    entry_symbol: Option<&str>,
    arguments: [u64; 6],
    slots: &[(u64, u64)],
    trace: Option<usize>,
) -> Result<Run, MaabarError> {
    run_image_observed(image, entry_symbol, arguments, slots, trace, &[])
}

/// Run an image, and read eight bytes from each address in `peeks` when it ends.
pub fn run_image_observed(
    image: &Image,
    entry_symbol: Option<&str>,
    arguments: [u64; 6],
    slots: &[(u64, u64)],
    trace: Option<usize>,
    peeks: &[u64],
) -> Result<Run, MaabarError> {
    run_image_watching(
        image,
        entry_symbol,
        arguments,
        slots,
        trace,
        peeks,
        None,
        false,
        None,
        syscall::Permissions::none(),
    )
}

/// Run an image with a directory its guest paths resolve under.
///
/// Without a root the guest has no files: its three streams, `/dev/null`, and a
/// refusal by name for every other path. With one, an `openat` of a path under
/// that directory opens the host file, which is the whole of the file model.
///
/// # Errors
///
/// As [`run_image`].
pub fn run_image_with_root(
    image: &Image,
    entry_symbol: Option<&str>,
    arguments: [u64; 6],
    root: Option<&std::path::Path>,
) -> Result<Run, MaabarError> {
    run_image_watching(
        image,
        entry_symbol,
        arguments,
        &[],
        None,
        &[],
        None,
        false,
        root,
        syscall::Permissions::none(),
    )
}

/// Run an image with a root and with the capabilities the caller grants it.
///
/// A run that does not grant the network makes `socket` and `socketpair` answer
/// `EACCES` by name. The convenience entry points grant nothing, so a caller that
/// wants a socket says so here rather than inheriting it from a helper.
///
/// # Errors
///
/// As [`run_image`].
pub fn run_image_with_root_and_permissions(
    image: &Image,
    entry_symbol: Option<&str>,
    arguments: [u64; 6],
    root: Option<&std::path::Path>,
    permissions: syscall::Permissions,
) -> Result<Run, MaabarError> {
    run_image_watching(
        image,
        entry_symbol,
        arguments,
        &[],
        None,
        &[],
        None,
        false,
        root,
        permissions,
    )
}

/// Run an image with a watch on one guest register, with a process of its own.
///
/// The engine records every write to that register with the guest `pc` that made
/// it, which is the difference between a value the guest put somewhere and one
/// this emulator put there for it.
///
/// # Errors
///
/// As [`run_image`].
#[allow(clippy::too_many_arguments)]
pub fn run_image_watching(
    image: &Image,
    entry_symbol: Option<&str>,
    arguments: [u64; 6],
    slots: &[(u64, u64)],
    trace: Option<usize>,
    peeks: &[u64],
    watched_register: Option<u8>,
    diverge: bool,
    root: Option<&std::path::Path>,
    permissions: syscall::Permissions,
) -> Result<Run, MaabarError> {
    run_image_watching_with_argv(
        image,
        entry_symbol,
        arguments,
        slots,
        trace,
        peeks,
        watched_register,
        diverge,
        root,
        permissions,
        &[],
    )
}

/// The same, with the argument vector a kernel would have laid out.
///
/// A process the emulator starts is given its own name and nothing else, which
/// is a plausible entry and nothing more. A program that dispatches on its own
/// name - busybox being the obvious one - cannot be exercised at all until it
/// can be told what to call itself and what to run, so the caller may supply the
/// words here: `argv[0]` is the name, the rest are arguments.
#[allow(clippy::too_many_arguments)]
pub fn run_image_watching_with_argv(
    image: &Image,
    entry_symbol: Option<&str>,
    arguments: [u64; 6],
    slots: &[(u64, u64)],
    trace: Option<usize>,
    peeks: &[u64],
    watched_register: Option<u8>,
    diverge: bool,
    root: Option<&std::path::Path>,
    permissions: syscall::Permissions,
    argv: &[Vec<u8>],
) -> Result<Run, MaabarError> {
    run_image_watching_with_argv_and_ceiling(
        image,
        entry_symbol,
        arguments,
        slots,
        trace,
        peeks,
        watched_register,
        diverge,
        root,
        permissions,
        argv,
        None,
    )
}

/// The same run, with a step ceiling.
///
/// The ceiling is the emulator's own budget: the engine gives each block entry an
/// allowance, so a guest that keeps entering blocks can run for ever without ever
/// exhausting it. A run that reaches the ceiling stops with [`Run::ceiling_reached`]
/// set, which is a diagnostic stop and not a finished run - a guest loop shows in
/// the last trace entries before the stop, which is the only way to see a run that
/// would otherwise never end.
#[allow(clippy::too_many_arguments)]
pub fn run_image_with_step_ceiling(
    image: &Image,
    entry_symbol: Option<&str>,
    arguments: [u64; 6],
    slots: &[(u64, u64)],
    trace: Option<usize>,
    peeks: &[u64],
    root: Option<&std::path::Path>,
    permissions: syscall::Permissions,
    argv: &[Vec<u8>],
    diverge: bool,
    ceiling: usize,
) -> Result<Run, MaabarError> {
    // `diverge` used to be hardcoded `false` here, and that was the whole of why a run
    // stopped by `--max-steps` never produced a divergence report: the flag reached one of
    // the two ways of starting a run and not the other. Stopping just before a known point
    // is how a body of interest is made the last body entered, so the ceiling path is
    // exactly the one that needs the instrument.
    run_image_watching_with_argv_and_ceiling(
        image,
        entry_symbol,
        arguments,
        slots,
        trace,
        peeks,
        None,
        diverge,
        root,
        permissions,
        argv,
        Some(ceiling),
    )
}

#[allow(clippy::too_many_arguments)]
fn run_image_watching_with_argv_and_ceiling(
    image: &Image,
    entry_symbol: Option<&str>,
    arguments: [u64; 6],
    slots: &[(u64, u64)],
    trace: Option<usize>,
    peeks: &[u64],
    watched_register: Option<u8>,
    diverge: bool,
    root: Option<&std::path::Path>,
    permissions: syscall::Permissions,
    argv: &[Vec<u8>],
    ceiling: Option<usize>,
) -> Result<Run, MaabarError> {
    let mut process = syscall::Process::new(0, 0);
    process.set_root(root.map(std::path::Path::to_path_buf));
    process.set_permissions(permissions);
    // The image the process is running, which is a different one after an exec.
    // The first is the caller's; every later one is parsed from the request that
    // asked for it, so `held` owns what `current` borrows.
    let mut held: Option<Image>;
    let mut current = image;
    let mut so_far: Option<Run> = None;
    let mut exec_request: Option<ExecRequest> = None;
    loop {
        match run_one_image(
            current,
            entry_symbol,
            arguments,
            slots,
            argv,
            trace,
            peeks,
            watched_register,
            diverge,
            &mut process,
            exec_request.as_ref(),
            ceiling,
        )? {
            Step::Ended(run) => {
                return Ok(match so_far {
                    Some(earlier) => run.preceded_by(earlier),
                    None => *run,
                });
            }
            Step::Exec(run, request) => {
                // The header was checked when the call was answered; this is the
                // parse that reads the rest of the image, and its complaint is the
                // stop a malformed one gets.
                let next = Image::parse(&request.image)?;
                exec_request = Some(request);
                held = Some(next);
                current = held.as_ref().expect("the image just parsed");
                so_far = Some(match so_far {
                    Some(earlier) => run.preceded_by(earlier),
                    None => *run,
                });
            }
        }
    }
}

/// One image's run, with a process that outlives it.
///
/// This is the body of a run: the code map, the loop, and the report, for one
/// image. A run that execs calls it again with the next image and the same
/// process, which is why the process is a parameter and not something this
/// function builds, and why an `exec` comes back as a [`Step::Exec`] rather than
/// as a report: the run is not over, only this image is.
///
/// The engine records every write to a watched register with the guest `pc` that made it,
/// which is the difference between a value the guest put somewhere and one this
/// emulator put there for it.
///
/// # Errors
///
/// As [`run_image`].
#[allow(clippy::too_many_arguments)]
fn run_one_image(
    image: &Image,
    entry_symbol: Option<&str>,
    arguments: [u64; 6],
    slots: &[(u64, u64)],
    argv: &[Vec<u8>],
    trace: Option<usize>,
    peeks: &[u64],
    watched_register: Option<u8>,
    diverge: bool,
    process: &mut syscall::Process,
    exec: Option<&ExecRequest>,
    ceiling: Option<usize>,
) -> Result<Step, MaabarError> {
    // What the loader found in the image: symbol bodies, or the walk's bodies when there are
    // no symbols. It is *not* the record of what the run can enter - that is `segments`,
    // which follows the map through every insert and split. Discovery asks `segments`; this
    // list is read for attribution, the trace and the exception search, and it grows with
    // each discovery only so those keep working.
    let mut loaded_bodies = image.function_bodies()?;
    if loaded_bodies.is_empty() {
        return Err(MaabarError::NoFunctionBodies);
    }
    let entry_address = match entry_symbol {
        Some(name) => image
            .symbol_address(name)
            .ok_or_else(|| MaabarError::NoSuchSymbol {
                name: name.to_owned(),
            })?,
        None => image.entry,
    };
    let entry = loaded_bodies
        .iter()
        .find(|body| body.address == entry_address)
        .map(|body| body.name.clone())
        .unwrap_or_else(|| format!("0x{entry_address:x}"));

    // An exec'd image is entered the way a kernel enters one: the guest's own
    // vectors on the stack, and no argument registers. The registers are the
    // caller's for the first image, because a run entered at a symbol is the
    // emulator's own idea of a process rather than a kernel's.
    let mut space = match exec {
        Some(request) => AddressSpace::from_image_with_arguments(
            image,
            &request.argv,
            &request.envp,
            &request.guest_path,
        )?,
        None if argv.is_empty() => AddressSpace::from_image(image)?,
        None => AddressSpace::from_image_with_arguments(
            image,
            argv,
            &[],
            std::str::from_utf8(&argv[0]).unwrap_or("maabar"),
        )?,
    };
    let arguments = if exec.is_some() { [0u64; 6] } else { arguments };
    let (map, segments) = code_map(&loaded_bodies, slots)?;
    // What the map holds, and what this run has discovered, are one record and it belongs
    // to the runtime built from that map: a fork's child builds a map of its own, so it
    // builds a record of its own from it.
    let mut record = MapRecord::new(segments);
    let mut runtime = TranslationRuntime::new(map);
    if let Some(capacity) = trace {
        runtime.enable_trace(capacity);
    }
    runtime.watch_register(watched_register);
    if diverge {
        let range = std::env::var("MAABAR_DIVERGE_RANGE")
            .ok()
            .and_then(|value| {
                let (start, end) = value.split_once(':')?;
                Some((
                    u64::from_str_radix(start.trim_start_matches("0x"), 16).ok()?,
                    u64::from_str_radix(end.trim_start_matches("0x"), 16).ok()?,
                ))
            });
        match range {
            Some((start, end)) => runtime.arm_snapshots_in(start, end),
            None => runtime.arm_snapshots(),
        }
    }
    // Every store that lands in one address range, with the register file at the store. This is
    // the only instrument that sees inside a block translated whole, where the formatter builds
    // its line without the dispatcher ever entering a body for it.
    if let Ok(range) = std::env::var("MAABAR_STORE_WATCH")
        && let Some((start, end)) = range.split_once(':')
        && let (Ok(start), Ok(end)) = (
            u64::from_str_radix(start.trim_start_matches("0x"), 16),
            u64::from_str_radix(end.trim_start_matches("0x"), 16),
        )
    {
        translation_core::runtime::arm_store_watch(start, end, 4096);
    }
    // The every-body comparison: an entry state per body, which carries no memory, so it is
    // affordable for every entry where a `BodySnapshot` is not. Off unless asked for.
    if std::env::var_os("MAABAR_COMPARE_ENTRIES").is_some() {
        let capacity = std::env::var("MAABAR_ENTRY_CAPACITY")
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(4096);
        runtime.arm_entry_states(capacity);
    }
    let thread_pointer = space.layout().tls.map_or(0, |tls| tls.thread_pointer);
    let sp = space.stack_pointer();
    let mut registers = [0u64; 31];
    // The chain root's frame, named by the engine rather than spelled here. A run's
    // outermost `ret` returns to this address and the engine ends the chain on it; the
    // runner is what seeds the root, and a zero in `X30` is not "no return address", it
    // is a return to address zero, which the engine now refuses. The engine writes this
    // value itself inside `Engine::call`, but it restores whatever it found when the
    // chain ends - so a chain that ends, hands back, and is re-entered through a
    // discovered body would carry the restored zero into the guest's next `ret`. Seeding
    // it here makes the value survive that round trip, and it keeps one writer of the
    // fact: the constant is the engine's, the runner only starts from it.
    registers[30] = translation_core::HOST_FRAME;
    registers[..arguments.len()].copy_from_slice(&arguments);
    let layout = space.layout();
    let image_end = layout
        .regions
        .iter()
        .filter(|region| region.kind == crate::space::RegionKind::Image)
        .map(Region::end)
        .max()
        .unwrap_or(layout.stack_base);
    let mapping_top = layout.tls.map_or(layout.guard_base, |tls| tls.base);
    process.reset_for_image(image_end, mapping_top);
    run_loop(
        image,
        &mut loaded_bodies,
        entry,
        entry_address,
        arguments,
        &mut space,
        process,
        &mut runtime,
        registers,
        sp,
        0,
        thread_pointer,
        diverge,
        peeks,
        &mut record,
        slots,
        trace,
        watched_register,
        trace.is_some(),
        ceiling,
    )
}

/// The loop itself: enter the engine, answer what it stops on, and repeat until
/// the image ends or asks for another one.
///
/// It is a function of its own because more than one process runs through it: a
/// forked child's address space and process are not built from an image the way
/// the first one is, and they still run this loop. Everything here is the state the
/// loop carries - the entry point, the counters, the log, the last fault - and the
/// only things it needs from outside are the image it attributes calls against, the
/// code it names, and the memory and process it runs on.
///
/// # Errors
///
/// As [`run_image`].
#[allow(clippy::too_many_arguments)]
/// The address an engine refusal names as missing, when it names one.
///
/// These are the three ways the engine says "I cannot enter that": the address is outside
/// every region, inside a region where no body starts, or the target of a branch it could
/// not resolve against the map. All three name the address, which is what makes them a
/// refusal site rather than a wall.
fn discoverable_target(error: &TranslationError) -> Option<u64> {
    match error {
        TranslationError::CallTargetOutsideImage { target }
        | TranslationError::NoBodyAtAddress { target } => Some(*target),
        // This one carries a signed address, because a branch displacement can land
        // before zero. A negative target is not an address to discover.
        TranslationError::InvalidBranchTarget { target } => u64::try_from(*target).ok(),
        _ => None,
    }
}

/// Discover the body at an address the run was handed and that no body covers.
///
/// # The invariant
///
/// The code map was read-only during a run until this existed; now the refusal path writes
/// it. The rules are deliberately narrow:
///
/// - **The run owns the map.** No other thread, no other process, no other part of this
///   crate may add a body. A forked child gets its own map when it is built, not one that
///   grows under it.
/// - **Only the refusal path adds a body.** A discovery happens where the run has stopped
///   and cannot continue: the address is one the run was about to execute and the map has
///   nothing there. Nothing discovers speculatively.
/// - **The addition happens between units, never inside a translation.** A refusal is
///   already the boundary where the engine has returned: there is no translation in flight
///   while the map changes, so a guest `svc` that comes back to an address the map lacks is
///   the ordinary case, not a reentrant one.
/// - **An address is discovered at most once.** The second stop at the same address is a
///   refusal that names it, not another discovery.
/// - **A discovery is one body.** The address the engine refused is the body's start and
///   the body is the straight run from there to its end, not every body a branch from
///   there can reach.
/// - **A run may discover [`MAX_DISCOVERIES`] loaded_bodies.** Past that the map is
///   order-dependent by construction, and the refusal says so.
///
/// A discovery inserts into the map the run is already using, through the runtime's own
/// `insert_body`, and the record is updated to say what the map now says. It used to
/// rebuild the whole map and construct a fresh runtime, which cost about 330 ms on the
/// pinned busybox and threw the translation cache away with it.
#[allow(clippy::too_many_arguments)]
fn discover_body(
    address: u64,
    image: &Image,
    loaded_bodies: &mut Vec<FunctionBody>,
    record: &mut MapRecord,
    slots: &[(u64, u64)],
    runtime: &mut TranslationRuntime,
    trace: Option<usize>,
    watched_register: Option<u8>,
    diverge: bool,
) -> Result<(), MaabarError> {
    // The map is the record of what the run can enter, so it answers both questions. A
    // second ask for an address the map already covers is not a repeat: it is a site the
    // run handed back that the map can already enter, which is what a body inserted by an
    // earlier discovery and then split by a later one looks like from here.
    if record.covered(address) {
        return Ok(());
    }
    if !record.discovered.insert(address) {
        return Err(MaabarError::DiscoveryRepeated { address });
    }
    if record.discovered.len() > discovery_limit() {
        return Err(MaabarError::DiscoveryBound {
            count: record.discovered.len(),
            address,
        });
    }
    // The body that starts at this address, and only that one. `entry_following_bodies`
    // answers a different question - every body reachable from a seed by following direct
    // branches - and at the resume point `0x496f78` in the pinned busybox it returned 4,736
    // bodies where one was asked for, each one inserted and cut. A refusal site already
    // knows the exact address the engine could not enter, so the walk here is one straight
    // run from that address to its end.
    let Some(found) = crate::discover::body_containing(&image.segments, address) else {
        return Err(MaabarError::CannotResume { address });
    };
    // The map, not `loaded_bodies`, decides whether this body is new: `loaded_bodies` is
    // what the loader found, and after an insert or a split it can disagree with the map - a
    // body in it whose bytes were never inserted is in one list and not the other, and the
    // discovery that should have inserted it was refused as a repeat.
    let mut added: Vec<FunctionBody> = Vec::new();
    if !record.covered(found.address) {
        loaded_bodies.push(found.clone());
        added.push(found);
    }
    loaded_bodies.sort_by_key(|body| body.address);
    if std::env::var_os("MAABAR_DISCOVERY_DEBUG").is_some() {
        eprintln!(
            "discovery: body at {address:#x}, {} bodies now, {} discovered",
            loaded_bodies.len(),
            record.discovered.len()
        );
    }
    // The loaded_bodies go into the map the run is already using. Rebuilding all of them cost
    // about 330 ms and threw the translation cache away with it, so every discovery
    // re-translated what the run had already executed.
    let _ = slots;
    for body in &added {
        record.insert_into_map(runtime, body)?;
    }
    // A branch in a discovered body can name an address inside another body the map already
    // holds - a cold path, or a shared epilogue. The rebuild cut that body at the address;
    // the dispatcher enters only at body starts, so the incremental path has to cut it too
    // or the target becomes a `NoBodyAtAddress` that the rebuild never produced.
    for body in &added {
        for (index, chunk) in body.bytes.as_chunks::<4>().0.iter().enumerate() {
            let pc = body.address + index as u64 * 4;
            let word = u32::from_le_bytes(*chunk);
            let end = body.address + body.bytes.len() as u64;
            // Two kinds of address the rebuild made into starts, and both are made here:
            // a direct branch target, and the address a call returns to when the call
            // leaves the body - the dispatcher can only enter a body start, and the word
            // after a call is where the run is handed back.
            let mut candidates: Vec<u64> = Vec::new();
            if let Some(target) = branch_target(word, pc) {
                candidates.push(target);
            }
            if resumes_after(word)
                && branch_target(word, pc)
                    .is_none_or(|target| target < body.address || target >= end)
            {
                candidates.push(pc + 4);
            }
            for target in candidates {
                record.cut_at(runtime, target)?;
            }
        }
    }
    if let Some(capacity) = trace {
        runtime.enable_trace(capacity);
    }
    runtime.watch_register(watched_register);
    if diverge && std::env::var_os("MAABAR_DIVERGE_RANGE").is_none() {
        // A range armed by the caller stays armed: arming again here clears the snapshot the
        // range is meant to keep, which is why a narrowed run reported 57 snapshots taken and
        // then compared nothing.
        runtime.arm_snapshots();
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn run_loop(
    image: &Image,
    loaded_bodies: &mut Vec<FunctionBody>,
    entry: String,
    entry_address: u64,
    arguments: [u64; 6],
    space: &mut AddressSpace,
    process: &mut syscall::Process,
    runtime: &mut TranslationRuntime,
    registers: [u64; 31],
    sp: u64,
    flags: u64,
    thread_pointer: u64,
    diverge: bool,
    peeks: &[u64],
    record: &mut MapRecord,
    slots: &[(u64, u64)],
    trace: Option<usize>,
    watched_register: Option<u8>,
    traced: bool,
    ceiling: Option<usize>,
) -> Result<Step, MaabarError> {
    // The engine's context names the address it was entered at, and `pc` is private
    // so every construction says which case it is: this one enters the block itself,
    // at the image's entry point.
    let mut context = GuestContext::entered_at(entry_address);
    context.registers = registers;
    context.sp = sp;
    context.flags = flags;
    context.memory = space.memory_mut();
    // The ceiling caps what this entry is allowed, so a guest that would
    // run for ever returns to this loop at the ceiling rather than a million
    // steps later. Without this the ceiling could only be checked between
    // entries, and one entry is allowed a million steps.
    context.steps = ceiling.map_or(MAX_EXECUTION_STEPS as u64, |limit| {
        (limit as u64).min(MAX_EXECUTION_STEPS as u64)
    });
    context.thread_pointer = thread_pointer;
    // Where the next entry happens: the image's entry point, then the
    // instruction after each supervisor call the emulator answers with a value.
    let mut entry_point = entry_address;
    let mut syscalls = 0usize;
    let mut steps = 0usize;
    let mut sp_by_entry: Vec<(u64, u64)> = Vec::new();
    let mut syscall_log: Vec<SyscallRecord> = Vec::new();
    let mut register_windows: Vec<Vec<(u64, u64)>> = Vec::new();
    let mut engine_entries = 0usize;
    let mut exit = None;
    let mut exception = None;
    let mut exec_request = None;
    let mut guest_fault = None;
    let mut stopped_by_ceiling = false;
    let mut chain_exit = None;
    let fault = loop {
        // The state the call is entered with, kept because the replay that
        // identifies which of several identical exception words ran has to start
        // here and not from the state the fault left: a body that has already
        // moved the stack pointer would read its arguments from the wrong place
        // on the second run and never reach the instruction that faulted.
        // The first entry is the process's own, so it is a chain root; every
        // later one continues a chain that stopped on a supervisor call, and it
        // must be resumed rather than called. A call zeroes `X30` to mark the
        // root, which for a continuation throws away the return address the
        // guest needs: a body that writes and then returns would return to zero
        // and the chain would end as if the process had finished.
        engine_entries += 1;
        if let Some(bound) = deadline()
            && std::time::Instant::now() >= bound
        {
            return Err(MaabarError::WallClock {
                entry: entry_point,
                steps,
            });
        }
        let sp_before = context.sp;
        // The first entry is the process's own and is a chain root; every later one
        // continues a chain, whether it continues after a supervisor call or after a
        // discovered body. Keying this on the syscall count was wrong the moment
        // discovery existed: a discovery before the first syscall re-entered as a root,
        // which zeroes `X30`, so the callee returned to zero and the chain ended with
        // whatever the last call left in `X0` - the musl fixture printed its line and
        // exited 1 instead of 42.
        if std::env::var_os("MAABAR_DISCOVERY_DEBUG").is_some() {
            eprintln!(
                "entry {engine_entries} at {entry_point:#x} (syscalls {syscalls}, sp {:#x}, x0 {:#x}, x30 {:#x})",
                context.sp, context.registers[0], context.registers[30]
            );
        }
        // The engine's own error is kept: a memory access that failed inside a
        // translated block names both the address and the instruction, and the
        // interpreter replay below is only the fallback for a fault the engine
        // could not put an address on.
        let engine_error = if engine_entries == 1 {
            runtime.call(entry_point, &mut context).err()
        } else {
            runtime.resume(entry_point, &mut context).err()
        };
        sp_by_entry.push((sp_before, context.sp));
        // Each entry is handed the whole allowance, so what this one used is the
        // difference between the allowance and what came back.
        steps += (MAX_EXECUTION_STEPS as u64).saturating_sub(context.steps) as usize;
        // The ceiling is the emulator's own budget, not the engine's: the engine
        // allows each entry a block's worth of steps, so a guest that keeps entering
        // blocks can run for ever without ever exhausting it. A run that reaches the
        // ceiling stops here, with `ceiling_reached` set, and the trace it carries is
        // the last entries before the stop rather than a run that finished.
        if ceiling.is_some_and(|limit| steps >= limit) {
            stopped_by_ceiling = true;
            break Fault::None;
        }
        let fault = Fault::from_code(context.fault);
        match fault {
            Fault::SupervisorCall => {
                syscalls += 1;
                let immediate = context.exception as u16;
                // The engine knows where the instruction was: `exception_pc` is
                // set beside the fault code, and zero means no fault rather than
                // address zero. A resume at the wrong `svc` runs plausible code in a
                // context it never had, which is the most expensive kind of wrong.
                let located = if context.exception_pc != 0 {
                    Some(context.exception_pc)
                } else {
                    None
                };
                let site = attribute_exception(
                    loaded_bodies,
                    ExceptionKind::SupervisorCall,
                    immediate,
                    located,
                );
                let arguments = arguments_of(&context);
                let registers_before = context.registers;
                // The watched register's writes since the last supervisor call, kept
                // per call: a window between two calls is small enough to hold the
                // write that matters, where one ring for the whole run is not.
                let window = {
                    // SAFETY: the runtime call above has returned, so no translation
                    // is holding the memory.
                    let memory = unsafe { &mut *context.memory };
                    let history = memory.register_history();
                    memory.clear_register_history();
                    history
                };
                register_windows.push(window);
                // The call's number is `X8` and its arguments are `X0..=X5`,
                // which is where Linux takes them from. The memory the guest
                // wrote is the memory the engine ran on, so a call reads what
                // the guest actually stored.
                let answer = {
                    // SAFETY: the pointer is the address space's own memory and
                    // the runtime call above has returned, so no translation is
                    // holding it.
                    let memory = unsafe { &mut *context.memory };
                    syscall::answer(context.registers[8], &arguments, memory, process)
                };
                match answer {
                    Ok(Answer::Exit(status)) => {
                        syscall_log.push(SyscallRecord {
                            number: context.registers[8],
                            arguments,
                            result: u64::from(status),
                            before: registers_before,
                            after: context.registers,
                        });
                        exit = Some(status);
                        exception = Some(site);
                        break fault;
                    }
                    Ok(Answer::Return(value)) => {
                        let Some(address) = located else {
                            return Err(MaabarError::UnlocatedSyscall {
                                number: context.registers[8],
                                site: site.to_string(),
                            });
                        };
                        let resume = address + 4;
                        // The map's entries, not the function list: the map is split at
                        // every address the run can be handed back to, and the two do not
                        // agree - a return address inside a function is a map entry and is
                        // not a body start. Asking the function list refused a resume the
                        // map could serve, which is how the musl fixture stopped at the
                        // instruction after the call at 0x1010888.
                        // The map holds an entry at every address the run can be handed
                        // back to - except one only the runtime knows, like the return
                        // address of a call the static walk never took. That is what
                        // discovery is for: the run names the address it is missing, so the
                        // loader finds that one body now instead of predicting it.
                        // Coverage is the right question at a resume address: it is the
                        // word after an `svc` or a call, a boundary by construction, and the
                        // engine enters the middle of a region. Asking for a body *start*
                        // here discovered a body over an address the map already held.
                        if !record.covered(resume) {
                            discover_body(
                                resume,
                                image,
                                loaded_bodies,
                                record,
                                slots,
                                runtime,
                                trace,
                                watched_register,
                                diverge,
                            )?;
                        }
                        if syscalls >= MAX_SYSCALLS {
                            return Err(MaabarError::TooManySyscalls { count: syscalls });
                        }
                        syscall_log.push(SyscallRecord {
                            number: context.registers[8],
                            arguments,
                            result: value,
                            before: registers_before,
                            after: context.registers,
                        });
                        context.registers[0] = value;
                        entry_point = resume;
                        continue;
                    }
                    Ok(Answer::Fork) => {
                        // A fork: the child gets a copy of the address space and of the
                        // process, the objects behind its descriptors shared with the
                        // parent's, and the same instruction to continue at with zero in
                        // `X0`. There is one thread, so the child runs here and now, to
                        // its exit; the parent then continues with the pid in `X0`.
                        let Some(address) = located else {
                            return Err(MaabarError::UnlocatedSyscall {
                                number: context.registers[8],
                                site: site.to_string(),
                            });
                        };
                        let resume = address + 4;
                        // The map's entries, not the function list: the map is split at
                        // every address the run can be handed back to, and the two do not
                        // agree - a return address inside a function is a map entry and is
                        // not a body start. Asking the function list refused a resume the
                        // map could serve, which is how the musl fixture stopped at the
                        // instruction after the call at 0x1010888.
                        // The map holds an entry at every address the run can be handed
                        // back to - except one only the runtime knows, like the return
                        // address of a call the static walk never took. That is what
                        // discovery is for: the run names the address it is missing, so the
                        // loader finds that one body now instead of predicting it.
                        // Coverage is the right question at a resume address: it is the
                        // word after an `svc` or a call, a boundary by construction, and the
                        // engine enters the middle of a region. Asking for a body *start*
                        // here discovered a body over an address the map already held.
                        if !record.covered(resume) {
                            discover_body(
                                resume,
                                image,
                                loaded_bodies,
                                record,
                                slots,
                                runtime,
                                trace,
                                watched_register,
                                diverge,
                            )?;
                        }
                        let pid = 2 + process.children().len() as u64;
                        let mut child_process = process.forked(pid);
                        let mut child_space = space.duplicate()?;
                        // The child's map is built from the bodies this run has loaded so
                        // far, and it is the child's: its record is the map it was built
                        // from, not the parent's record. A body the child discovers is then
                        // the child's to enter and the parent's to discover for itself.
                        let (child_map, child_segments) = code_map(loaded_bodies, slots)?;
                        let mut child_record = MapRecord::new(child_segments);
                        let mut child_runtime = TranslationRuntime::new(child_map);
                        if let Some(capacity) = trace {
                            child_runtime.enable_trace(capacity);
                        }
                        child_runtime.watch_register(watched_register);
                        if diverge {
                            child_runtime.arm_snapshots();
                        }
                        let mut child_registers = context.registers;
                        child_registers[0] = 0;
                        let mut child_step = run_loop(
                            image,
                            loaded_bodies,
                            entry.clone(),
                            resume,
                            arguments,
                            &mut child_space,
                            &mut child_process,
                            &mut child_runtime,
                            child_registers,
                            context.sp,
                            context.flags,
                            context.thread_pointer,
                            diverge,
                            peeks,
                            &mut child_record,
                            slots,
                            trace,
                            watched_register,
                            traced,
                            ceiling,
                        )?;
                        // A child that execs runs the new image the way the top of a
                        // run does, on its own process, until it exits.
                        let child_run = loop {
                            match child_step {
                                Step::Ended(run) => break run,
                                Step::Exec(_, request) => {
                                    let next = Image::parse(&request.image)?;
                                    child_step = run_one_image(
                                        &next,
                                        None,
                                        [0; 6],
                                        slots,
                                        &[],
                                        trace,
                                        peeks,
                                        watched_register,
                                        diverge,
                                        &mut child_process,
                                        Some(&request),
                                        ceiling,
                                    )?;
                                }
                            }
                        };

                        syscall_log.push(SyscallRecord {
                            number: context.registers[8],
                            arguments,
                            result: pid,
                            before: registers_before,
                            after: context.registers,
                        });
                        // The child's traffic is the run's traffic: a reader wants what
                        // the run did, not what one of its processes did. Translations
                        // are the exception, because they are the cache misses of one
                        // runtime and a child has its own.
                        steps += child_run.steps;
                        syscalls += child_run.syscalls;
                        engine_entries += child_run.engine_entries;
                        syscall_log.extend(child_run.syscall_log);
                        // The child is the process's, so `wait4` can find it and the
                        // report can say what it exited with.
                        process.add_child(pid);
                        process.set_child_status(pid, child_run.exit);

                        context.registers[0] = pid;
                        entry_point = resume;
                        continue;
                    }
                    Ok(Answer::Exec(request)) => {
                        // A successful exec does not return, so there is no value
                        // for `X0` and no instruction to resume at: the call ends
                        // this image, and the loop that runs the process continues
                        // with the next one. Logged like any other call, with the
                        // zero a kernel would have left in `X0` had it returned.
                        syscall_log.push(SyscallRecord {
                            number: context.registers[8],
                            arguments,
                            result: 0,
                            before: registers_before,
                            after: context.registers,
                        });
                        exec_request = Some(request);
                        exception = Some(site);
                        break fault;
                    }
                    Err(Unanswered { number, detail }) => {
                        // A run that stops here has already answered calls, and
                        // the last few of them are what says where the guest was
                        // and what it had just asked for. Reported by default: a
                        // stop is the normal end of a run at this stage, and a
                        // stop that hides its own history costs a second run to
                        // read.
                        {
                            const SHOWN: usize = 8;
                            let first = syscall_log.len().saturating_sub(SHOWN);
                            eprintln!(
                                "the last {} call(s) answered before the stop, oldest first:",
                                syscall_log.len() - first
                            );
                            for record in &syscall_log[first..] {
                                eprintln!(
                                    "  {}({:#x}, {:#x}, {:#x}, {:#x}, {:#x}, {:#x}) -> {:#x}",
                                    record.number,
                                    record.arguments[0],
                                    record.arguments[1],
                                    record.arguments[2],
                                    record.arguments[3],
                                    record.arguments[4],
                                    record.arguments[5],
                                    record.result
                                );
                            }
                        }
                        return Err(MaabarError::UnimplementedSyscall {
                            number,
                            detail,
                            site: site.to_string(),
                            stdout: process.io.out.clone(),
                            stderr: process.io.err.clone(),
                        });
                    }
                }
            }
            Fault::GuestFault => {
                // The engine knows where the chain left translated code; the
                // interpreter replay is only for a memory access, which the engine
                // does not put an address on.
                if context.fault_address_valid != 0 {
                    chain_exit = Some(context.fault_address);
                }
                // The engine names the address and the instruction; the replay
                // supplies the width when it lands on the same address, which is
                // the one thing the engine's fault record does not carry.
                let replay = localise(image, entry_address, arguments, MAX_EXECUTION_STEPS);
                if std::env::var_os("MAABAR_FAULT_MAP").is_some() {
                    // The question a fault address asks is whether the memory the
                    // engine reads holds it. Reading it back through the same
                    // `GuestMemory` the translated blocks consult answers that
                    // directly: a byte that reads here was mapped when the run
                    // stopped, whatever the block's own lookup decided.
                    let address = if context.fault_address_valid != 0 {
                        context.fault_address
                    } else {
                        replay.map_or(0, |fault| fault.address)
                    };
                    let byte = unsafe { &*context.memory }.read_width(address, 1);
                    eprintln!(
                        "fault address 0x{address:x} read back through the engine's memory: {byte:?}"
                    );
                    eprintln!(
                        "the last memory helper was asked for 0x{:x}, {} byte(s)",
                        unsafe { &*context.memory }.fault_access_address,
                        unsafe { &*context.memory }.fault_access_width
                    );
                    let memory = unsafe { &*context.memory };
                    for (at, width) in [
                        (0x5daff0u64, 1u64),
                        (0x5daffe, 1),
                        (0x5daffe, 2),
                        (0x5daffe, 4),
                        (0x5daffc, 4),
                        (0x5db000, 1),
                        (0x5db000, 4),
                        (0x5daff8, 8),
                        (0x5daff0, 16),
                    ] {
                        eprintln!(
                            "  read 0x{at:x} width {width}: {:?}",
                            memory.read_width(at, width)
                        );
                    }
                }
                guest_fault = match engine_error {
                    Some(translation_core::EngineError::GuestMemory {
                        address: Some(address),
                        pc: Some(pc),
                    }) => Some(GuestFault {
                        address,
                        width: replay
                            .filter(|fault| fault.address == address)
                            .map_or(0, |fault| fault.width),
                        pc: Some(pc),
                        access: access_at(loaded_bodies, pc),
                    }),
                    _ => replay,
                };
                break fault;
            }
            Fault::Breakpoint | Fault::Halt => {
                let kind = exception_kind(fault).expect("the two exception faults");
                exception = Some(attribute_exception(
                    loaded_bodies,
                    kind,
                    context.exception as u16,
                    None,
                ));
                break fault;
            }
            Fault::CallTarget => {
                let error = runtime
                    .refusal()
                    .unwrap_or(TranslationError::CallTargetOutsideImage { target: 0 });
                // The engine names the address it could not enter. That is the same
                // refusal site the two `CannotResume` checks are, one layer down: the run
                // is stopped, the address is known, and the body at it is one walk away.
                // Discovering it here and resuming is what turns a wall into a stop that
                // moves, and the guards are the same ones - an address once, a bound per
                // run - because the map this rebuilds is the map those checks read.
                if std::env::var_os("MAABAR_DISCOVERY_DEBUG").is_some() {
                    eprintln!(
                        "call-target refusal: {:?}, entry_point {entry_point:#x}, sp {:#x}, x30 {:#x}, x0 {:#x}",
                        error, context.sp, context.registers[30], context.registers[0]
                    );
                }
                if let Some(target) = discoverable_target(&error) {
                    match discover_body(
                        target,
                        image,
                        loaded_bodies,
                        record,
                        slots,
                        runtime,
                        trace,
                        watched_register,
                        diverge,
                    ) {
                        Ok(()) => {
                            // A step inside a chain may enter only an address a body
                            // starts at, and coverage is not that: a call target inside a
                            // region the map already holds - a cold path, a shared
                            // epilogue - is a start the map has to be given. Without the
                            // cut the run re-enters, the engine refuses the same address,
                            // and discovery answers "covered, nothing to do" for ever.
                            record.cut_at(runtime, target)?;
                            entry_point = target;
                            continue;
                        }
                        Err(
                            refusal @ (MaabarError::DiscoveryBound { .. }
                            | MaabarError::DiscoveryRepeated { .. }),
                        ) => return Err(refusal),
                        Err(_) => {}
                    }
                }
                return Err(match &error {
                    TranslationError::UnsupportedInstruction { .. }
                    | TranslationError::UnsupportedRegister { .. }
                    | TranslationError::IndirectCall { .. } => {
                        if std::env::var("MAABAR_REFUSAL_DEBUG").is_ok() {
                            eprintln!("refusal during the chain entered at 0x{entry_point:x}");
                        }
                        let refusal =
                            attribute(&record.segments, loaded_bodies, entry_point, &error);
                        MaabarError::Refused {
                            refusal: Box::new(refusal),
                            bodies: loaded_bodies.len(),
                            translations: runtime.translations(),
                            engine_entries,
                            syscalls,
                            // The accumulator above has already charged this
                            // entry's steps, so this is the run's whole cost and
                            // not the cost of the entries before it.
                            steps,
                            out_bytes: process.io.out.len(),
                            err_bytes: process.io.err.len(),
                            syscall_numbers: syscall_log
                                .iter()
                                .map(|call| call.number)
                                .collect::<Vec<u64>>()
                                .into_boxed_slice(),
                            trace: runtime.trace().into_boxed_slice(),
                            error: Box::new(error),
                        }
                    }
                    _ => MaabarError::Engine(error),
                });
            }
            Fault::None => {
                // What the chain looked like when it ended cleanly: the guest's
                // own return address, and the engine's last refusal, if any. A
                // chain may end cleanly only when its root returns to zero, so a
                // clean end with a non-zero X30 is the case this is looking for.
                if std::env::var_os("MAABAR_DISCOVERY_DEBUG").is_some() {
                    // What the map says about the address the chain returned to:
                    // a body start, the inside of a body, or neither. A body
                    // that appeared during this chain at an address the guest was
                    // merely returning to would be the map manufacturing an entry
                    // for a return, which is a different bug from a return that
                    // should have been refused.
                    let x30 = context.registers[30];
                    let starts = loaded_bodies.iter().any(|body| body.address == x30);
                    let inside = loaded_bodies
                        .iter()
                        .find(|body| {
                            x30 > body.address && x30 < body.address + body.bytes.len() as u64
                        })
                        .map(|body| body.address);
                    let segments = entry_segments(loaded_bodies);
                    let map_start = segments.iter().any(|(start, _)| *start == x30);
                    let map_covers = segments
                        .iter()
                        .any(|(start, bytes)| x30 >= *start && x30 < start + bytes.len() as u64);
                    for probe in [0x4048c0u64, 0x4048b0] {
                        let entry = segments.iter().any(|(start, _)| *start == probe);
                        let cover = segments.iter().any(|(start, bytes)| {
                            probe >= *start && probe < start + bytes.len() as u64
                        });
                        eprintln!("probe {probe:#x}: map entry {entry}, map covers {cover}");
                    }
                    if let Some((start, bytes)) = segments.iter().find(|(start, _)| *start == x30) {
                        let words: Vec<String> = bytes
                            .chunks(4)
                            .take(8)
                            .map(|word| {
                                format!("{:08x}", u32::from_le_bytes(word.try_into().unwrap()))
                            })
                            .collect();
                        eprintln!(
                            "unit at x30: {start:#x} {} bytes: {}",
                            bytes.len(),
                            words.join(" ")
                        );
                    }
                    eprintln!(
                        "chain returned: x30 {:#x}, body start {starts}, inside body {inside:?}, map entry at x30 {map_start}, map covers x30 {map_covers}, discovered this run {}, engine refusal {:?}",
                        x30,
                        record.discovered.contains(&x30),
                        runtime.refusal()
                    );
                }
                break fault;
            }
            Fault::StepBudget | Fault::Unknown(_) => break fault,
        }
    };
    // The guest's X0, not the runtime's return value: a chain that leaves on a
    // fault returns zero there, while the guest's own register still holds what
    // it had when the instruction stopped it.
    let x0 = context.registers[0];
    let state = GuestState {
        registers: context.registers,
        sp: context.sp,
        flags: context.flags,
        thread_pointer: context.thread_pointer,
    };
    if std::env::var_os("MAABAR_COMPARE_ENTRIES").is_some() {
        compare_entries(runtime, record, space.memory_mut());
    }
    // Which entry received a given pointer, and with what registers. The question it answers:
    // at the call that formats the garbled line, was the argument already wrong on the way in?
    if let Some(value) = std::env::var("MAABAR_FIND_FORMAT")
        .ok()
        .and_then(|v| u64::from_str_radix(v.trim_start_matches("0x"), 16).ok())
    {
        let states = runtime.entry_states();
        let low = value & !0xfff;
        let high = low + 0x2000;
        let hits: Vec<_> = states
            .iter()
            .filter(|state| {
                state
                    .registers
                    .iter()
                    .any(|register| *register >= low && *register < high)
            })
            .collect();
        let exact = states
            .iter()
            .filter(|state| state.registers.contains(&value))
            .count();
        eprintln!(
            "entry-states: {} held, capacity {} evicting={}",
            states.len(),
            std::env::var("MAABAR_ENTRY_CAPACITY").unwrap_or_else(|_| "4096".to_string()),
            std::env::var("MAABAR_ENTRY_CAPACITY")
                .ok()
                .and_then(|value| value.parse::<usize>().ok())
                .map(|capacity| states.len() >= capacity)
                .unwrap_or(false)
        );
        eprintln!("find-format: {exact} entry state(s) hold the exact pointer");
        if let Some(tail) = std::env::var("MAABAR_TAIL_ENTRIES")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
        {
            for state in states.iter().rev().take(tail).rev() {
                eprintln!(
                    "tail pc=0x{:x} x0=0x{:x} x1=0x{:x} x2=0x{:x} x3=0x{:x} x4=0x{:x} x5=0x{:x} x6=0x{:x}",
                    state.pc,
                    state.registers[0],
                    state.registers[1],
                    state.registers[2],
                    state.registers[3],
                    state.registers[4],
                    state.registers[5],
                    state.registers[6]
                );
            }
        }
        {
            // Which entry, if any, carries a pointer whose bytes start "Devi" - the stat format's
            // first four bytes. This finds the real address the guest uses, rather than the one
            // the file's layout suggests.
            let mut found = 0;
            for state in states.iter() {
                for (index, register) in state.registers.iter().enumerate() {
                    if (0x40_0000..0x60_0000).contains(register)
                        && let Ok(word) = space.memory().read_u64(*register)
                        && word.to_le_bytes().starts_with(b"Devi")
                    {
                        found += 1;
                        if found <= 8 {
                            eprintln!(
                                "format-carry entry 0x{:x} x{index}=0x{register:x}",
                                state.pc
                            );
                        }
                    }
                }
            }
            eprintln!("format-carry: {found} register value(s) point at a \"Devi\" string");
        }
        {
            // The format may travel on the stack rather than in a register, so look there too.
            // This is end-of-run memory: the words are real, but they are the words as they are
            // now, not as they were at the entry, so a hit is evidence of a push, not proof of one.
            let mut stack_hits = 0;
            let mut shown = 0;
            for state in states.iter().rev().take(400) {
                let mut offsets = Vec::new();
                for offset in (0..0x100u64).step_by(8) {
                    if space.memory().read_u64(state.sp.wrapping_add(offset)).ok() == Some(value) {
                        offsets.push(offset);
                    }
                }
                if !offsets.is_empty() {
                    stack_hits += 1;
                    if shown < 6 {
                        shown += 1;
                        eprintln!(
                            "stack-hit entry 0x{:x} sp=0x{:x} at offsets {:?}",
                            state.pc, state.sp, offsets
                        );
                    }
                }
            }
            eprintln!(
                "stack-hit: {stack_hits} of 400 entry states carry the pointer on their stack"
            );
        }
        // Entries whose FIRST argument is the pointer: a call that takes the string as x0.
        for state in states.iter().filter(|state| state.registers[0] == value) {
            eprintln!(
                "x0-hit entry 0x{:x} sp=0x{:x} x0=0x{:x} x1=0x{:x} x2=0x{:x} x3=0x{:x} x19=0x{:x} x20=0x{:x} x21=0x{:x} x30=0x{:x}",
                state.pc,
                state.sp,
                state.registers[0],
                state.registers[1],
                state.registers[2],
                state.registers[3],
                state.registers[19],
                state.registers[20],
                state.registers[21],
                state.registers[30]
            );
        }
        eprintln!(
            "find-format 0x{value:x}: {} of {} recorded entry state(s) hold it",
            hits.len(),
            states.len()
        );
        for state in hits.iter().rev().take(3) {
            let registers: Vec<String> = state
                .registers
                .iter()
                .enumerate()
                .map(|(index, register)| format!("x{index}=0x{register:x}"))
                .collect();
            let near: Vec<String> = state
                .registers
                .iter()
                .enumerate()
                .filter(|(_, register)| **register >= low && **register < high)
                .map(|(index, register)| format!("x{index}=0x{register:x}"))
                .collect();
            eprintln!(
                "entry 0x{:x} sp=0x{:x} flags=0x{:x} rodata-regs[{}] {}",
                state.pc,
                state.sp,
                state.flags,
                near.join(","),
                registers.join(" ")
            );
        }
    }
    if std::env::var_os("MAABAR_STORE_WATCH").is_some() {
        let (hits, total) = translation_core::runtime::store_watch_records();
        eprintln!(
            "store-watch: {total} store(s) landed in the range, {} held",
            hits.len()
        );
        for hit in hits.iter() {
            let bytes = hit.value.to_le_bytes();
            eprintln!(
                "store 0x{:x} w={} value=0x{:x} {:?} insn=0x{:x} block=0x{:x} x0=0x{:x} x1=0x{:x} x2=0x{:x} x3=0x{:x} x4=0x{:x} x5=0x{:x} x19=0x{:x} x20=0x{:x} x21=0x{:x}",
                hit.address,
                hit.width,
                hit.value,
                &bytes[..hit.width as usize],
                hit.instruction,
                hit.pc,
                hit.registers[0],
                hit.registers[1],
                hit.registers[2],
                hit.registers[3],
                hit.registers[4],
                hit.registers[5],
                hit.registers[19],
                hit.registers[20],
                hit.registers[21]
            );
        }
    }
    // The va_list question: at the call into a formatter, what did the caller put where. The
    // callee's sp is the base of the register save area on AArch64, so the eight words at sp are
    // the slots a va_arg walk reads after it exhausts the general registers.
    if let Some(address) = std::env::var("MAABAR_DUMP_ENTRY")
        .ok()
        .and_then(|value| u64::from_str_radix(value.trim_start_matches("0x"), 16).ok())
    {
        let states = runtime.entry_states();
        let matching: Vec<_> = states.iter().filter(|state| state.pc == address).collect();
        // The caller is the entry immediately before each match: the dispatcher chains a block's
        // call target, so the block that asked for this one ran just before it.
        for (index, state) in states.iter().enumerate() {
            if state.pc != address || index == 0 {
                continue;
            }
            let caller = &states[index - 1];
            eprintln!(
                "caller 0x{:x} -> 0x{:x} x0=0x{:x} x1=0x{:x} x2=0x{:x} x3=0x{:x}",
                caller.pc,
                state.pc,
                state.registers[0],
                state.registers[1],
                state.registers[2],
                state.registers[3]
            );
        }
        eprintln!(
            "dump-entry 0x{address:x}: {} entry state(s) of {} recorded",
            matching.len(),
            states.len()
        );
        for state in matching.iter() {
            eprintln!(
                "entry sp=0x{:x} flags=0x{:x} x0=0x{:x} x1=0x{:x} x2=0x{:x} x3=0x{:x} x4=0x{:x} x5=0x{:x} x6=0x{:x} x7=0x{:x} x19=0x{:x} x20=0x{:x} x21=0x{:x} x22=0x{:x} x23=0x{:x} x24=0x{:x}",
                state.sp,
                state.flags,
                state.registers[0],
                state.registers[1],
                state.registers[2],
                state.registers[3],
                state.registers[4],
                state.registers[5],
                state.registers[6],
                state.registers[7],
                state.registers[19],
                state.registers[20],
                state.registers[21],
                state.registers[22],
                state.registers[23],
                state.registers[24]
            );
            if !state
                .registers
                .iter()
                .any(|register| (0x597000..0x599000).contains(register))
            {
                continue;
            }
            for slot in 0..8u64 {
                let at = state.sp.wrapping_add(slot * 8);
                let value = space.memory().read_u64(at).ok();
                eprintln!(
                    "  save-area sp+0x{:x} = {}",
                    slot * 8,
                    match value {
                        Some(value) => format!("0x{value:x}"),
                        None => "not mapped".to_string(),
                    }
                );
            }
        }
    }
    if std::env::var_os("MAABAR_DIVERGE_RANGE").is_some() {
        eprintln!(
            "diverge: {} entry snapshot(s) taken in the range",
            runtime.snapshots_taken()
        );
    }
    let divergence = if diverge {
        runtime.snapshot().map(|snapshot| {
            // A body that is a single unconditional branch transfers control
            // without touching a register, so the callee is entered with exactly
            // the state the snapshot holds: following the branch and replaying the
            // callee's bytes is the same replay, one body further in. Without
            // this the replay stops at a four-byte tail call and reports
            // agreement that covers one instruction.
            let mut entry = snapshot.clone();
            let mut found = None;
            for _ in 0..DIVERGENCE_HOPS {
                let Some(code) = code_at(loaded_bodies, entry.pc) else {
                    break;
                };
                found = runtime
                    .first_divergence_against(&entry, &code, DIVERGENCE_INSTRUCTIONS)
                    .map(|found| DivergencePoint {
                        instruction: found.instruction,
                        pc: found.pc,
                        word: found.word,
                        translated: found.translated,
                        interpreted: found.interpreted,
                        translated_sp: found.translated_sp,
                        interpreted_sp: found.interpreted_sp,
                        translated_flags: found.translated_flags,
                        interpreted_flags: (u8::from(found.interpreted_flags.n) << 3)
                            | (u8::from(found.interpreted_flags.z) << 2)
                            | (u8::from(found.interpreted_flags.c) << 1)
                            | u8::from(found.interpreted_flags.v),
                    });
                if found.is_some() {
                    break;
                }
                // A single `b` is a tail call: the callee sees the state the
                // branch was taken with, so the replay continues there.
                let Some(word) = code.get(..4).and_then(|word| word.try_into().ok()) else {
                    break;
                };
                let word = u32::from_le_bytes(word);
                if code.len() != 4 || word & 0x7c00_0000 != 0x1400_0000 {
                    break;
                }
                let displacement = signed_words(word & 0x03ff_ffff, 26) * 4;
                let target = (entry.pc as i64 + displacement) as u64;
                entry = translation_core::runtime::BodySnapshot {
                    pc: target,
                    ..entry
                };
            }
            DivergenceReport {
                body: snapshot.pc,
                found,
            }
        })
    } else {
        None
    };
    if let Ok(spec) = std::env::var("MAABAR_STEP_PROBE")
        && let Ok(address) = u64::from_str_radix(spec.trim_start_matches("0x"), 16)
        && let Some(snapshot) = runtime.snapshot()
        && let Ok(word) = snapshot.memory.read_width(address, 4)
    {
        let mut map = CodeMap::new();
        let _ = map.insert(address, (word as u32).to_le_bytes().to_vec());
        let step = TranslationRuntime::new(map);
        let mut memory = snapshot.memory.clone();
        let mut registers = snapshot.registers;
        if let Ok(value) = std::env::var("MAABAR_STEP_X0")
            && let Ok(value) = u64::from_str_radix(value.trim_start_matches("0x"), 16)
        {
            registers[0] = value;
        }
        let mut context = GuestContext::entered_at(address);
        context.registers = registers;
        context.sp = sp;
        context.flags = flags;
        context.memory = &mut memory;
        // The ceiling caps what this entry is allowed, so a guest that would
        // run for ever returns to this loop at the ceiling rather than a million
        // steps later. Without this the ceiling could only be checked between
        // entries, and one entry is allowed a million steps.
        context.steps = ceiling.map_or(MAX_EXECUTION_STEPS as u64, |limit| {
            (limit.saturating_sub(steps) as u64).min(MAX_EXECUTION_STEPS as u64)
        });
        let next = step.call(address, &mut context);
        let next = match next {
            Ok(value) => format!("0x{value:x}"),
            Err(error) => format!("{error:?}"),
        };
        eprintln!(
            "step probe 0x{address:x} word 0x{:08x}: fault {} fault_address 0x{:x} valid {} next {next} sp 0x{:x} x0 0x{:x} x30 0x{:x}",
            word as u32,
            context.fault,
            context.fault_address,
            context.fault_address_valid,
            context.sp,
            context.registers[0],
            context.registers[30]
        );
    }
    let body_names: Vec<String> = loaded_bodies.iter().map(|body| body.name.clone()).collect();
    let translations = runtime.translations();
    let peeks: Vec<(u64, Option<u64>)> = peeks
        .iter()
        .map(|&address| (address, space.memory().read_u64(address).ok()))
        .collect();
    let trace = if traced {
        runtime.trace_entries()
    } else {
        Vec::new()
    };
    let sp_history = space.memory().stack_pointer_history();
    let register_history = space.memory().register_history();

    let run = Run {
        entry,
        entry_address,
        bodies: body_names,
        x0,
        state,
        fault,
        guest_fault,
        chain_exit,
        step_ceiling: ceiling,
        ceiling_reached: stopped_by_ceiling,
        exception,
        exit,
        stdout: std::mem::take(&mut process.io.out),
        stderr: std::mem::take(&mut process.io.err),
        notes: process.notes().to_vec(),
        syscalls,
        translations,
        steps,
        sp_by_entry,
        peeks,
        trace,
        sp_history,
        register_history,
        register_windows,
        syscall_log,
        engine_entries,
        children: process
            .children()
            .iter()
            .map(|child| (child.pid, child.status))
            .collect(),
        divergence,
    };
    Ok(match exec_request {
        Some(request) => Step::Exec(Box::new(run), request),
        None => Step::Ended(Box::new(run)),
    })
}

/// The code map a run is entered through: one body per address, and the slots
/// the caller bound.
fn code_map(
    loaded_bodies: &[FunctionBody],
    slots: &[(u64, u64)],
) -> Result<(CodeMap, Vec<Segment>), MaabarError> {
    let mut map = CodeMap::new();
    let segments = entry_segments(loaded_bodies);
    for (address, bytes) in segments.iter().cloned() {
        map.insert(address, bytes)
            .map_err(|error| MaabarError::CodeMap { address, error })?;
    }
    for (address, target) in slots {
        map.insert_slot(*address, *target);
    }
    Ok((map, segments))
}

/// A code map entry: the address it starts at and the bytes it covers.
type Segment = (u64, Vec<u8>);

/// The map's entries: every function body, split at every address a branch
/// inside it targets.
///
/// The dispatcher may enter only an address the map holds a body at, so a
/// branch to an instruction in the middle of a function needs an entry of its
/// own. The function list stays whole - symbol attribution, the trace names and
/// the exception search all read it, and none of them care where the map
/// splits. What is inserted here covers each function's bytes exactly once, in
/// address order, so the map never holds two regions over one address.
///
/// A target is taken only when it is on a four-byte boundary and strictly
/// inside the function the branch was found in. A target in the middle of an
/// instruction, or past the end of the function, is not mapped: the dispatcher
/// then refuses it, which is a wall the run reports, where a map entry at an
/// invented address would be a plausible wrong program.
/// Replace the one segment a discovered body falls inside with the pieces it leaves behind.
///
/// A discovery adds one body and it lands inside a region the map already covers, so that
/// region becomes the words before the body, the body's own entries, and the words after
/// it. Everything else stays where it is: the map is 80,000 segments on the pinned busybox
/// and a rebuild of all of them is about 330 ms, while this is one splice and a memmove.
///
/// Returns false when no segment covers the body's start. That is a discovery in a region
/// the map does not hold at all - a fresh append - and the caller has to insert it rather
/// than split something.
///
/// The entries inside the body are the same rule `entry_segments` applies, because they
/// come from it: a body is cut at every address a branch inside it names, and at the
/// address a call returns to, since the dispatcher can only enter an address the map holds
/// a body at.
pub fn resegment(segments: &mut Vec<Segment>, body: &FunctionBody) -> bool {
    let Some(index) = segments.iter().position(|(start, bytes)| {
        *start <= body.address && body.address < start + bytes.len() as u64
    }) else {
        return false;
    };
    let (start, bytes) = segments[index].clone();
    let end = start + bytes.len() as u64;
    let body_end = body.address + body.bytes.len() as u64;
    let mut pieces: Vec<Segment> = Vec::new();
    if start < body.address {
        let cut = (body.address - start) as usize;
        pieces.push((start, bytes[..cut].to_vec()));
    }
    // The body's own entries, clipped to the region being replaced: a body that runs past
    // the segment it was found in is the caller's problem, not something to invent bytes
    // for here.
    for (entry, entry_bytes) in entry_segments(std::slice::from_ref(body)) {
        let entry_end = entry + entry_bytes.len() as u64;
        if entry >= start && entry_end <= end {
            pieces.push((entry, entry_bytes));
        }
    }
    if body_end < end {
        let cut = (body_end - start) as usize;
        pieces.push((body_end, bytes[cut..].to_vec()));
    }
    pieces.sort_by_key(|(start, _)| *start);
    segments.splice(index..=index, pieces);
    true
}

/// The map's own record, one per runtime.
///
/// Two things are recorded here and they are one fact: the regions the map holds
/// (`segments`) and the addresses this run has discovered a body at (`discovered`). They
/// used to be a local vector and a local set handed around separately, and a fork handed
/// the child the parent's vector while building the child a map of its own. A body
/// inserted for the child was then recorded as done for the parent, whose runtime never
/// received it, and the parent asked for that address for ever while every guard said yes.
///
/// The type is what makes that unrepresentable: a run's record travels with the runtime it
/// dispatches from, and a child's record is built from the map the child's runtime was
/// built from. One run's segments cannot reach another run without its discovery set
/// arriving with them, which is the mistake made visible.
struct MapRecord {
    /// The map's regions: the address each one starts at and the bytes it covers.
    segments: Vec<Segment>,
    /// The addresses this run has discovered a body at.
    ///
    /// It lives with the map because the invariant is about the run: an address is
    /// discovered once, and a run that has discovered [`MAX_DISCOVERIES`] of them stops
    /// rather than paying another.
    discovered: std::collections::BTreeSet<u64>,
}

impl MapRecord {
    fn new(segments: Vec<Segment>) -> Self {
        Self {
            segments,
            discovered: std::collections::BTreeSet::new(),
        }
    }

    /// Whether the map can enter `address`: it falls inside a region.
    ///
    /// This is the record discovery asks, because it is the record the engine consults: a
    /// region is what the run can enter. `loaded_bodies` is not asked - it is what the
    /// loader found, and after an insert or a split the two can disagree.
    fn covered(&self, address: u64) -> bool {
        self.segments
            .iter()
            .any(|(start, bytes)| *start <= address && address < start + bytes.len() as u64)
    }

    /// Whether a region starts at `address`. The dispatcher may enter only such an
    /// address, which is a narrower question than [`MapRecord::covered`].
    fn starts_at(&self, address: u64) -> bool {
        self.segments.iter().any(|(start, _)| *start == address)
    }

    /// Put one discovered body into the map this record belongs to, and keep the record
    /// saying what the map says.
    ///
    /// Returns false when there is nothing to insert: the trim emptied the body, or the map
    /// already starts a region at that address. The caller reports those rather than
    /// treating them as failures - a body with no bytes past the next start is a body the
    /// map already covers, and one that is already a start needs nothing.
    fn insert_into_map(
        &mut self,
        runtime: &mut TranslationRuntime,
        body: &FunctionBody,
    ) -> Result<bool, MaabarError> {
        let mut bytes = body.bytes.clone();
        // A body that runs into the region after it is not a region of its own: the engine
        // refuses an overlap, and this is the same trim `insert_body` would make.
        if let Some(next) = self
            .segments
            .iter()
            .map(|(start, _)| *start)
            .filter(|start| *start > body.address)
            .min()
        {
            let limit = (next - body.address) as usize;
            if bytes.len() > limit {
                bytes.truncate(limit);
            }
        }
        if bytes.is_empty() || self.starts_at(body.address) {
            return Ok(false);
        }
        // Mirror what `insert_body` is about to do to the map: if the body lands inside a
        // region, that region becomes the head before it, the body, and the tail after it.
        // The segments list has to say the same thing the map says, or the next discovery
        // is clipped against a start that no longer exists.
        let covering = self.segments.iter().position(|(start, known)| {
            *start <= body.address && body.address < start + known.len() as u64
        });
        let mirror: Option<(usize, u64, Vec<u8>, Vec<u8>)> = covering.map(|index| {
            let (start, known) = self.segments[index].clone();
            let cut = (body.address - start) as usize;
            let head = known[..cut].to_vec();
            let tail_start = body.address + bytes.len() as u64;
            let tail = if tail_start < start + known.len() as u64 {
                known[(tail_start - start) as usize..].to_vec()
            } else {
                Vec::new()
            };
            (index, start, head, tail)
        });
        runtime
            .insert_body(body.address, bytes.clone())
            .map_err(|error| MaabarError::CodeMap {
                address: body.address,
                error,
            })?;
        match mirror {
            Some((index, start, head, tail)) => {
                let mut pieces: Vec<Segment> = Vec::new();
                if !head.is_empty() {
                    pieces.push((start, head));
                }
                pieces.push((body.address, bytes.clone()));
                if !tail.is_empty() {
                    pieces.push((body.address + bytes.len() as u64, tail));
                }
                self.segments.splice(index..=index, pieces);
            }
            None => {
                self.segments.push((body.address, bytes));
                self.segments.sort_by_key(|(start, _)| *start);
            }
        }
        Ok(true)
    }

    /// Cut the region that holds `address` so that a body starts there.
    ///
    /// A branch inside a discovered body can name an address inside another body the map
    /// already holds - a cold path, or a shared epilogue - and the engine's chain may enter
    /// only an address a body starts at. The rebuild this path replaced cut that body at
    /// the address; the incremental path has to cut it too, or the target becomes a
    /// `NoBodyAtAddress` the rebuild never produced.
    ///
    /// Returns false when there is nothing to cut: the address starts a region already, no
    /// region holds it, or the tail past it is empty.
    fn cut_at(
        &mut self,
        runtime: &mut TranslationRuntime,
        address: u64,
    ) -> Result<bool, MaabarError> {
        if self.starts_at(address) {
            return Ok(false);
        }
        let Some((start, bytes)) = self
            .segments
            .iter()
            .find(|(start, bytes)| *start < address && address < start + bytes.len() as u64)
            .cloned()
        else {
            return Ok(false);
        };
        let cut = (address - start) as usize;
        let mut tail = bytes[cut..].to_vec();
        if let Some(next) = self
            .segments
            .iter()
            .map(|(known, _)| *known)
            .filter(|known| *known > address)
            .min()
        {
            let limit = (next - address) as usize;
            if tail.len() > limit {
                tail.truncate(limit);
            }
        }
        if tail.is_empty() {
            return Ok(false);
        }
        runtime
            .insert_body(address, tail.clone())
            .map_err(|error| MaabarError::CodeMap { address, error })?;
        if let Some(position) = self.segments.iter().position(|(known, _)| *known == start) {
            self.segments.splice(
                position..=position,
                [(start, bytes[..cut].to_vec()), (address, tail)],
            );
        }
        Ok(true)
    }
}

/// Compare every body the run entered against the reference interpreter.
///
/// The report a defect needs: which body disagreed, at which instruction, and what each path
/// produced there. The count of entries actually compared is printed too, because a
/// comparison that compared nothing must not read as agreement - the harness that calls this
/// fails when the number is zero, and the number is also what goes in the record beside the
/// corpus figure.
///
/// It cannot see past a store: `divergence_before_store` stops at the first instruction that
/// writes memory, and this counts those bodies separately so the report says how much of the
/// run was compared and how much was skipped for that reason.
fn compare_entries(
    runtime: &TranslationRuntime,
    record: &MapRecord,
    memory: &mut translation_core::memory::GuestMemory,
) {
    let entries = runtime.entry_states();
    let mut compared = 0usize;
    let mut skipped_at_a_store = 0usize;
    let mut first: Option<(u64, usize, u64, u32, usize, u64, u64)> = None;
    for entry in &entries {
        let Some((start, bytes)) = record
            .segments
            .iter()
            .find(|(start, bytes)| *start <= entry.pc && entry.pc < start + bytes.len() as u64)
        else {
            continue;
        };
        let offset = (entry.pc - start) as usize;
        let code = &bytes[offset..];
        let replay = runtime.divergence_before_store(entry, code, memory, 512);
        if replay.store_at.is_some() {
            skipped_at_a_store += 1;
        }
        compared += replay.compared;
        if let Some(found) = replay.divergence
            && first.is_none()
        {
            // The register that differs, not x0: a divergence is in whichever register
            // the instruction wrote, and printing a register that agrees says nothing.
            let register =
                (0..31).find(|index| found.translated[*index] != found.interpreted[*index]);
            let (index, translated, interpreted) = match register {
                Some(index) => (index, found.translated[index], found.interpreted[index]),
                None if found.translated_sp != found.interpreted_sp => {
                    (30, found.translated_sp, found.interpreted_sp)
                }
                None => (
                    31,
                    found.translated_flags,
                    u64::from(found.interpreted_flags.n) << 3
                        | u64::from(found.interpreted_flags.z) << 2
                        | u64::from(found.interpreted_flags.c) << 1
                        | u64::from(found.interpreted_flags.v),
                ),
            };
            first = Some((
                entry.pc,
                found.instruction,
                found.pc,
                found.word,
                index,
                translated,
                interpreted,
            ));
        }
    }
    let tail: Vec<String> = entries
        .iter()
        .rev()
        .take(300)
        .map(|entry| format!("{:#x}", entry.pc))
        .collect();
    eprintln!("last entries, newest first: {}", tail.join(" "));
    eprintln!(
        "entries compared: {} bodies, {} instructions, {} skipped at a store",
        entries.len(),
        compared,
        skipped_at_a_store
    );
    match first {
        Some((body, instruction, pc, word, index, translated, interpreted)) => eprintln!(
            "first divergence: body {body:#x} instruction {instruction} pc {pc:#x} word {word:#08x} x{index} translated {translated:#x} interpreted {interpreted:#x}"
        ),
        None if entries.is_empty() => {
            eprintln!("COMPARED NOTHING: no entry was recorded, so nothing was compared")
        }
        None => eprintln!("no divergence in any entry compared"),
    }
}

fn entry_segments(loaded_bodies: &[FunctionBody]) -> Vec<Segment> {
    // One index, built once. Every question below - "does this address fall inside some
    // body", "which body holds it" - used to be a linear scan of the whole body list, and
    // on the pinned busybox that made one map rebuild cost 8.8 seconds: 23,518 loaded_bodies
    // times 23,518 starts. The map rebuild is on the path of every discovery, so the scan
    // is a binary search over loaded_bodies sorted by address instead.
    let mut ordered: Vec<&FunctionBody> = loaded_bodies.iter().collect();
    ordered.sort_by_key(|body| body.address);
    let holder = |address: u64| -> Option<&FunctionBody> {
        let index = ordered.partition_point(|body| body.address <= address);
        let body = *ordered.get(index.checked_sub(1)?)?;
        (address < body.address + body.bytes.len() as u64).then_some(body)
    };

    let mut starts: Vec<u64> = loaded_bodies.iter().map(|body| body.address).collect();
    for body in &ordered {
        let end = body.address + body.bytes.len() as u64;
        for (index, chunk) in body.bytes.as_chunks::<4>().0.iter().enumerate() {
            let pc = body.address + index as u64 * 4;
            let word = u32::from_le_bytes(*chunk);
            // The fall-through check comes first, because a register call names no
            // target at all and `continue` below would skip it: `blr`'s return address is
            // an entry, and the encoding cannot say where the callee is.
            if resumes_after(word) && holder(pc + 4).is_some() {
                let leaves = branch_target(word, pc)
                    .is_none_or(|target| target < body.address || target >= end);
                if leaves {
                    starts.push(pc + 4);
                }
            }
            let Some(target) = branch_target(word, pc) else {
                continue;
            };
            // The target is taken when it lands inside *some* body, not only the body the
            // branch sits in: a function's tail branching into the middle of another
            // function is how a cold path or a shared epilogue is written. Where it lands
            // decides which body is split, and no address is ever claimed twice, because
            // the loaded_bodies the map was given do not overlap - `CodeMap::insert` refuses a
            // region that does. A target on no body's bytes is in a gap or past the end of
            // a function and is not mapped; the dispatcher refuses it.
            if target % 4 == 0 && holder(target).is_some() {
                starts.push(target);
            }
        }
    }
    starts.sort_unstable();
    starts.dedup();

    let mut segments = Vec::with_capacity(starts.len());
    for (index, start) in starts.iter().copied().enumerate() {
        let Some(body) = holder(start) else { continue };
        let end = body.address + body.bytes.len() as u64;
        let next = starts
            .get(index + 1)
            .copied()
            .filter(|next| *next < end)
            .unwrap_or(end);
        let offset = (start - body.address) as usize;
        segments.push((
            start,
            body.bytes[offset..(next - body.address) as usize].to_vec(),
        ));
    }
    segments
}

/// Whether control comes back to the word after this one, so that word is an entry.
///
/// `b` leaves and never comes back. A conditional branch resumes at its fall-through, and
/// so does a call, once its callee returns. Whether that matters is decided by the caller
/// of this function: a branch whose target stays inside the body is a block edge the unit
/// carries, and only a branch that leaves the body makes the engine end the unit there and
/// hand the run back at the fall-through. A `ret` or a register branch names no
/// fall-through at all: the address it returns to is not in the code.
fn resumes_after(word: u32) -> bool {
    word & 0xff00_0010 == 0x5400_0000       // b.cond
        || word & 0x7e00_0000 == 0x3400_0000 // cbz / cbnz
        || word & 0x7e00_0000 == 0x3600_0000 // tbz / tbnz
        || word & 0xfc00_0000 == 0x9400_0000 // bl
        // `blr`: a call through a register, whose return address is the next word. Its
        // target is not in the encoding, so the walk cannot name the callee - but the
        // return address is where the chain comes back to, and the engine hands the run
        // back there when the callee's body is the last thing it can enter. Without this
        // the hand-back loses the callee's return value: `run_chain` writes
        // `outcome.result` into X0 only when the chain ends (runtime.rs:830), so a
        // hand-back at a return address that is not a body start drops it. That is how
        // the musl fixture printed its line and exited 1 instead of 42 - the `blr x21`
        // that calls `main` returns to 0x1010a34, which was not an entry.
        || word & 0xffff_fc1f == 0xd63f_0000
}

/// The guest address a branch at `pc` targets, when the word is a branch this
/// emulator can read the target of.
fn branch_target(word: u32, pc: u64) -> Option<u64> {
    let displacement = if word & 0x7c00_0000 == 0x1400_0000 {
        // `b` and `bl`: a signed 26-bit word offset.
        signed_words(word & 0x03ff_ffff, 26) * 4
    } else if word & 0xff00_0010 == 0x5400_0000 {
        // `b.cond`: a signed 19-bit word offset.
        signed_words((word >> 5) & 0x7ffff, 19) * 4
    } else if word & 0x7e00_0000 == 0x3400_0000 {
        // `cbz`/`cbnz`: a signed 19-bit word offset.
        signed_words((word >> 5) & 0x7ffff, 19) * 4
    } else if word & 0x7e00_0000 == 0x3600_0000 {
        // `tbz`/`tbnz`: a signed 14-bit word offset.
        signed_words((word >> 5) & 0x3fff, 14) * 4
    } else {
        return None;
    };
    Some((pc as i64 + displacement) as u64)
}

/// A branch displacement, sign-extended from `bits`.
fn signed_words(immediate: u32, bits: u32) -> i64 {
    let shift = 64 - bits;
    ((u64::from(immediate) << shift) as i64) >> shift
}

/// The code from `address` to the end of the body that holds it.
fn code_at(loaded_bodies: &[FunctionBody], address: u64) -> Option<Vec<u8>> {
    let body = loaded_bodies
        .iter()
        .find(|body| address >= body.address && address < body.address + body.bytes.len() as u64)?;
    let offset = (address - body.address) as usize;
    Some(body.bytes[offset..].to_vec())
}

/// The name of the function that holds `address`. The offset, where a caller
/// needs one, is carried beside this rather than in it.
fn name_of(loaded_bodies: &[FunctionBody], address: u64) -> String {
    match loaded_bodies
        .iter()
        .find(|body| address >= body.address && address < body.address + body.bytes.len() as u64)
    {
        Some(body) => body.name.clone(),
        None => format!("0x{address:x}"),
    }
}

/// The body an address falls in, with the offset the address sits at inside it.
///
/// `name+0x4` is the difference between "it is in one of these loaded_bodies" and "it
/// is at +0x4 in this one", and the second is what makes a refusal diagnosable
/// without opening the library. `name_of` stays name-only for the fields that
/// already carry the offset beside them.
fn name_and_offset(loaded_bodies: &[FunctionBody], address: u64) -> String {
    match loaded_bodies
        .iter()
        .find(|body| address >= body.address && address < body.address + body.bytes.len() as u64)
    {
        Some(body) => format!("{}+0x{:x}", body.name, address - body.address),
        None => format!("0x{address:x}"),
    }
}

/// `X0..=X5`, which is where a call's arguments are.
fn arguments_of(context: &GuestContext) -> [u64; 6] {
    let mut arguments = [0u64; 6];
    arguments.copy_from_slice(&context.registers[..6]);
    arguments
}

/// Find the address of the exception instruction a chain just stopped on.
///
/// The engine reports the kind and the immediate and no address, so the emulator
/// finds it in its own loaded_bodies. One body carrying the word is the answer. Several
/// loaded_bodies carrying it is the common case, because an image's supervisor calls are
/// all `svc #0`, and then the address is measured rather than guessed: the chain
/// is replayed from the same entry and the same state over a map in which every
/// candidate carries a `brk` whose immediate is its index. The guest cannot tell
/// the difference until it reaches the instruction that stopped it, so the first
/// exception the replay meets is that instruction, and it says which one it is.
///
/// `None` means the emulator could not locate it, and the caller refuses rather
/// than continuing at an address it invented.
/// The exception kind a fault code names, if it names one.
fn exception_kind(fault: Fault) -> Option<ExceptionKind> {
    match fault {
        Fault::SupervisorCall => Some(ExceptionKind::SupervisorCall),
        Fault::Breakpoint => Some(ExceptionKind::Breakpoint),
        Fault::Halt => Some(ExceptionKind::Halt),
        _ => None,
    }
}

/// Attribute an exception instruction to a body by matching its encoding.
///
/// The engine reports the kind and the immediate but not the address, so the
/// emulator builds the word the instruction must be and looks for it in its own
/// loaded_bodies. One match is the answer; several are reported as candidates, because
/// picking the first would be a guess. A caller that has already measured the
/// address passes it in, and then the report names the body it falls in.
fn attribute_exception(
    loaded_bodies: &[FunctionBody],
    kind: ExceptionKind,
    immediate: u16,
    located: Option<u64>,
) -> Exception {
    if let Some(address) = located {
        let body = loaded_bodies.iter().find(|body| {
            address >= body.address && address < body.address + body.bytes.len() as u64
        });
        return Exception {
            kind,
            immediate,
            symbol: body.map(|body| body.name.clone()),
            address: Some(address),
            candidates: body.map(|body| vec![body.name.clone()]).unwrap_or_default(),
        };
    }
    let word = Exception {
        kind,
        immediate,
        symbol: None,
        address: None,
        candidates: Vec::new(),
    }
    .word();
    let matches: Vec<(&FunctionBody, usize)> = loaded_bodies
        .iter()
        .flat_map(|body| {
            body.bytes
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .filter(|(_, chunk)| u32::from_le_bytes(**chunk) == word)
                .map(move |(index, _)| (body, index * 4))
        })
        .collect();
    let (symbol, address) = match matches.as_slice() {
        [(body, offset)] => (Some(body.name.clone()), Some(body.address + *offset as u64)),
        _ => (matches.first().map(|(body, _)| body.name.clone()), None),
    };
    Exception {
        kind,
        immediate,
        symbol,
        address,
        candidates: matches
            .iter()
            .map(|(body, offset)| format!("{}+0x{offset:x}", body.name))
            .collect(),
    }
}

/// Name the body a refused word, register or indirect call belongs to.
///
/// The engine's refusal carries a body-relative offset and no body identity, so
/// the emulator matches it back against its own loaded_bodies: by word and offset for
/// an unsupported instruction, by offset alone for a register or a call through
/// one. One match is the answer; several are reported as candidates rather than
/// resolved by picking the first.
fn attribute(
    segments: &[Segment],
    loaded_bodies: &[FunctionBody],
    entered: u64,
    error: &TranslationError,
) -> Refusal {
    let (word, offset, register) = match error {
        TranslationError::UnsupportedInstruction { word, offset } => (Some(*word), *offset, None),
        TranslationError::UnsupportedRegister { register, offset } => {
            (None, *offset, Some(*register))
        }
        TranslationError::IndirectCall {
            register, offset, ..
        } => (None, *offset, Some(*register)),
        _ => (None, 0, None),
    };
    // A word identifies its loaded_bodies; an offset on its own does not. Without a word
    // every body long enough to hold four bytes at that offset would match, and the
    // first of them is not an attribution but the order the loaded_bodies happen to be in.
    let Some(word) = word else {
        return Refusal {
            symbol: None,
            address: None,
            word: None,
            register,
            offset,
            candidates: Vec::new(),
        };
    };
    // The engine's body is an entry of the code map, not a function: a function
    // is cut at every branch target the dispatcher has to enter, so a refused
    // word can sit at offset 0 of a map entry that begins inside a function. The
    // match is made against the map's entries for that reason, and each match is
    // named by the function it falls in plus its offset.
    let matches: Vec<u64> = segments
        .iter()
        .filter(|(_, bytes)| {
            let Some(bytes) = bytes.get(offset..offset + 4) else {
                return false;
            };
            u32::from_le_bytes(bytes.try_into().expect("4 bytes")) == word
        })
        .map(|(address, _)| *address)
        .collect();
    // The body the run entered is the one being translated, so a word that sits
    // at the reported offset in more than one entry is attributed to that one
    // first. Naming the first match instead sends a reader to the wrong function,
    // which is exactly what happened with 0xeb4183ff: it is at offset 0 of both
    // `__libc_sigaction` and a demangler body, and the run was in the former.
    let entered_match = matches.iter().copied().find(|address| *address == entered);
    if let Some(address) = entered_match.or_else(|| matches.first().copied()) {
        return Refusal {
            symbol: Some(name_of(loaded_bodies, address)),
            address: Some(address),
            word: Some(word),
            register,
            offset,
            candidates: matches
                .iter()
                .map(|entry| name_and_offset(loaded_bodies, *entry))
                .collect(),
        };
    }
    // The engine's offset is relative to a body it does not name, so a word that
    // sits further into its body than that offset never matches above. Search the
    // loaded_bodies for the word at any aligned offset instead of reporting an
    // unattributable refusal: one occurrence names the body and the address, and
    // several are reported as candidates rather than resolved by picking one.
    let mut found: Vec<u64> = Vec::new();
    for (address, bytes) in segments {
        for (index, chunk) in bytes.as_chunks::<4>().0.iter().enumerate() {
            if u32::from_le_bytes(*chunk) == word {
                found.push(address + (index as u64) * 4);
            }
        }
    }
    match found.first() {
        Some(address) => {
            // The entry the word sits in, and the offset from that entry to the
            // word: `Refusal::guest_address` adds the offset to the address, so
            // storing the word's own address here would count it twice.
            let entry = segments
                .iter()
                .filter(|(start, bytes)| {
                    *start <= *address && *address < start + bytes.len() as u64
                })
                .map(|(start, _)| *start)
                .next()
                .unwrap_or(*address);
            Refusal {
                symbol: Some(name_of(loaded_bodies, *address)),
                address: Some(entry),
                word: Some(word),
                register,
                offset: (address - entry) as usize,
                candidates: found
                    .iter()
                    .map(|entry| name_and_offset(loaded_bodies, *entry))
                    .collect(),
            }
        }
        None => Refusal {
            symbol: None,
            address: None,
            word: Some(word),
            register,
            offset,
            candidates: Vec::new(),
        },
    }
}

/// Find the guest address of a fault the translated block reported without one.
///
/// The engine's guest-fault code carries no address, so the emulator runs the
/// same unit through the reference interpreter on a fresh address space and
/// takes the address from the interpreter's own error. `None` means the
/// interpreter did not reproduce a memory fault, and the emulator reports the
/// fault without an address rather than inventing one.
/// What kind of access the instruction at `pc` makes.
///
/// The instruction is read from the loaded body that holds it and decoded, so the
/// answer comes from the guest's own code rather than from the fault's shape. An
/// address the bodies do not hold, or a word the decoder refuses, is `Unknown`
/// rather than a guess.
fn access_at(loaded_bodies: &[FunctionBody], pc: u64) -> Access {
    let Some(body) = loaded_bodies
        .iter()
        .find(|body| pc >= body.address && pc + 4 <= body.address + body.bytes.len() as u64)
    else {
        return Access::Unknown;
    };
    let at = (pc - body.address) as usize;
    let Ok(word) = body.bytes[at..at + 4].try_into() else {
        return Access::Unknown;
    };
    let word = u32::from_le_bytes(word);
    match translation_core::arm64::decode(word, 0) {
        Ok(_) if translation_core::instruction_writes_memory(word) => Access::Store,
        Ok(translation_core::arm64::Arm64Instruction::Load { .. })
        | Ok(translation_core::arm64::Arm64Instruction::LoadSized { .. })
        | Ok(translation_core::arm64::Arm64Instruction::LoadStoreRegisterOffset {
            load: true,
            ..
        })
        | Ok(translation_core::arm64::Arm64Instruction::LoadStoreIndexed { load: true, .. })
        | Ok(translation_core::arm64::Arm64Instruction::LoadStorePair { load: true, .. })
        | Ok(translation_core::arm64::Arm64Instruction::VectorLoadStore { load: true, .. })
        | Ok(translation_core::arm64::Arm64Instruction::VectorLoadStoreRegisterOffset {
            load: true,
            ..
        })
        | Ok(translation_core::arm64::Arm64Instruction::VectorLoadStorePair {
            load: true, ..
        }) => Access::Load,
        _ => Access::Unknown,
    }
}

fn localise(
    image: &Image,
    entry_address: u64,
    arguments: [u64; 6],
    step_budget: usize,
) -> Option<GuestFault> {
    let loaded_bodies = image.function_bodies().ok()?;
    let unit_bodies: Vec<UnitBody<'_>> = loaded_bodies
        .iter()
        .map(|body| UnitBody {
            address: body.address,
            code: body.bytes.as_slice(),
        })
        .collect();
    let unit = TranslationUnit::new(&unit_bodies, entry_address);
    let interpreted = InterpreterBackend::new().translate_unit(&unit).ok()?;
    let plan: Arc<ReferenceInterpreter> = Arc::clone(interpreted.execution_plan()?);
    let mut space = AddressSpace::from_image(image).ok()?;
    match plan.execute_with_state(arguments, space.memory_mut(), step_budget) {
        Err(TranslationError::MemoryOutOfBounds { address, width }) => Some(GuestFault {
            address,
            width,
            pc: None,
            access: Access::Unknown,
        }),
        _ => None,
    }
}

#[cfg(test)]
mod map_tests {
    use super::*;

    fn body(address: u64, words: &[u32]) -> FunctionBody {
        FunctionBody {
            name: format!("body-{address:x}"),
            address,
            bytes: words.iter().flat_map(|word| word.to_le_bytes()).collect(),
        }
    }

    /// A candidate names the body it sits in and where inside it the word
    /// matched. A name alone cannot tell two occurrences apart: the report lists
    /// the candidates so a reader can look at each one, and two entries that both
    /// read `memset` send them to whichever one the name finder reached first.
    #[test]
    fn a_candidate_names_its_body_and_its_offset() {
        let loaded_bodies = vec![body(0x1000, &[NOP, NOP, NOP, NOP])];
        assert_eq!(name_and_offset(&loaded_bodies, 0x1000), "body-1000+0x0");
        assert_eq!(name_and_offset(&loaded_bodies, 0x1008), "body-1000+0x8");
        assert_eq!(
            name_and_offset(&loaded_bodies, 0x2000),
            "0x2000",
            "an address in no body is named by its address, not by a body"
        );
    }

    const NOP: u32 = 0xd503_201f;
    const RET: u32 = 0xd65f_03c0;

    /// `b` from `pc` to `target`.
    fn b(pc: u64, target: u64) -> u32 {
        let displacement = (target as i64 - pc as i64) / 4;
        0x1400_0000 | (displacement as u32 & 0x03ff_ffff)
    }

    /// `b.eq` from `pc` to `target`.
    fn b_eq(pc: u64, target: u64) -> u32 {
        let displacement = (target as i64 - pc as i64) / 4;
        0x5400_0000 | ((displacement as u32 & 0x7ffff) << 5)
    }

    #[test]
    fn a_branch_target_after_a_return_becomes_an_entry_of_its_own() {
        let loaded_bodies = [body(0x1000, &[b(0x1000, 0x1010), NOP, NOP, RET, NOP, RET])];
        let segments = entry_segments(&loaded_bodies);
        assert_eq!(
            segments
                .iter()
                .map(|(address, _)| *address)
                .collect::<Vec<_>>(),
            vec![0x1000, 0x1010],
            "the branch names 0x1010, and the return at 0x100c ends the block before it"
        );
        assert_eq!(segments[0].1.len(), 16, "0x1000 up to the new entry");
        assert_eq!(segments[1].1.len(), 8, "0x1010 to the end of the body");
    }

    /// The fixture in `guest/bin` with its section headers removed.
    ///
    /// `fork_child.elf` carries a symbol table, and an image with symbols takes its loaded_bodies
    /// from that table and never refuses a call. The same program with the section headers
    /// zeroed has no symbols, so its loaded_bodies come from the code map and the walk, and its
    /// child stops where the map has nothing - which is the only way to reach a discovery
    /// inside a child's run. `e_shoff`, `e_shnum` and `e_shstrndx` are the three fields that
    /// name the section headers; nothing else in the file changes.
    fn bin_without_sections(name: &str) -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../guest/bin")
            .join(format!("{name}.elf"));
        // A missing fixture is not a broken engine, and the panic should say so:
        // `guest/bin` is generated and gitignored, so a fresh clone has none of
        // these until `scripts/build-guest.sh` has run. Saying that here is the
        // difference between a reader who runs the script and one who goes looking
        // for a bug in the loader.
        let mut bytes = std::fs::read(&path).unwrap_or_else(|error| {
            panic!(
                "{}: {error}. The guest fixtures are generated, not committed: run \
                 `scripts/build-guest.sh` (it needs `rustup target add aarch64-unknown-none`).",
                path.display()
            )
        });
        bytes[0x28..0x30].fill(0);
        bytes[0x3c..0x40].fill(0);
        bytes
    }

    fn corpus(name: &str) -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../guest/corpus")
            .join(name);
        std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
    }

    /// The bound decides when a run gives up, not what it computes.
    ///
    /// A run that hits the bound stops; a run that does not must end in the same state as
    /// one that never came close. The counts may differ - a discovery rebuilds the map and
    /// the fresh runtime starts with an empty translation cache, so more discoveries means
    /// more translations - but the program's own result may not. Asserting the counts would
    /// turn this into a test of how many rebuilds happened, which is exactly what it must
    /// not be.
    ///
    /// The tight bound here is four, and four is the number to keep: once the walk starts
    /// from the entry point and the pointers the image carries, this fixture enters four
    /// loaded_bodies the map does not already hold. It needed six before the pointer seeds were in
    /// the walk, and six was not enough to reach the program's own end - the run exited 1
    /// instead of 42. The bound below the fixture's number must still stop the run; that
    /// assertion is what keeps this test able to fail, and it is checked first.
    /// The same binary gives the same run, twice.
    ///
    /// A discovery rebuilds the map and hands the run a fresh runtime, so the run is
    /// a function of what was discovered and when. If that function is not
    /// deterministic, every number taken from a run is a sample rather than a
    /// measurement, and nothing downstream can be compared with anything.
    #[test]
    fn the_same_binary_gives_the_same_run_twice() {
        let bytes = corpus("hello-nosym");
        let image = Image::parse(&bytes).expect("the fixture parses");
        let first = run_image(&image, None, [0; 6]).expect("the first run ends");
        let second = run_image(&image, None, [0; 6]).expect("the second run ends");
        assert_eq!(first.stdout, second.stdout, "the same bytes come out");
        assert_eq!(first.exit, second.exit, "and the same status");
        assert_eq!(
            first.state.registers, second.state.registers,
            "and the same registers"
        );
        assert_eq!(
            first.syscalls, second.syscalls,
            "and the same syscall count"
        );
        assert_eq!(first.steps, second.steps, "and the same step count");
    }

    /// The map is the record discovery asks, and it still covers a body a later insert
    /// split.
    ///
    /// This is the divergence that made `DiscoveryRepeated` reachable: a body can be in
    /// `loaded_bodies` and not in the map - skipped because the trim emptied it, or split away by a
    /// later insert - and a discovery that answered from the body list refused the next ask
    /// for that address as a repeat. The question is whether the map covers the address, and
    /// after a split the pieces around it do.
    #[test]
    fn a_body_inserted_and_then_split_is_still_covered_by_the_map() {
        let nop = [0x1f, 0x20, 0x03, 0xd5];
        let mut map = CodeMap::new();
        let mut record = MapRecord::new(vec![(0x1000, nop.repeat(8))]);
        map.insert(0x1000, nop.repeat(8)).expect("one region");
        let mut runtime = TranslationRuntime::new(map);

        let first = FunctionBody {
            name: "0x1010".to_owned(),
            address: 0x1010,
            bytes: nop.repeat(4),
        };
        assert!(
            record
                .insert_into_map(&mut runtime, &first)
                .expect("the first body"),
            "the first body goes in"
        );
        assert!(record.covered(0x1010), "the map holds it after the insert");

        let second = FunctionBody {
            name: "0x1014".to_owned(),
            address: 0x1014,
            bytes: nop.repeat(2),
        };
        assert!(
            record
                .insert_into_map(&mut runtime, &second)
                .expect("the second body"),
            "the second body goes in"
        );
        assert!(
            record.covered(0x1010),
            "still covered after the later insert split it"
        );
        assert!(record.covered(0x1014), "and the split address is covered");
        let total: usize = record.segments.iter().map(|(_, bytes)| bytes.len()).sum();
        assert_eq!(total, 32, "no byte is lost or doubled by the split");
        let mut starts: Vec<u64> = record.segments.iter().map(|(start, _)| *start).collect();
        starts.sort_unstable();
        assert_eq!(
            starts,
            vec![0x1000, 0x1010, 0x1014, 0x101c],
            "four regions, in order"
        );
    }

    /// The engine translates from the middle of a region, not only from its start: the
    /// entry is resolved with `region_of` and the body is the region from that offset.
    ///
    /// This is the case that decides the shape of the discovery path. If it holds, a
    /// discovered body can go into the map whole and an address inside it is still
    /// enterable, so the split-at-every-branch-target rule has nothing left to do. If it
    /// fails, that rule is load-bearing and the incremental path has to reproduce it.
    #[test]
    fn the_engine_enters_the_middle_of_a_region() {
        let mut map = translation_core::CodeMap::new();
        // `mov x0, #7`, `ret`: the second word is a body the map does not start at.
        let words = [0xd280_00e0u32, 0xd65f_03c0];
        map.insert(
            0x1000,
            words.iter().flat_map(|word| word.to_le_bytes()).collect(),
        )
        .expect("one region");
        let runtime = translation_core::TranslationRuntime::new(map);
        assert!(
            runtime.entry(0x1004).is_ok(),
            "the middle of the region is an entry of its own"
        );
        // And the boundary half, which is what makes a coverage check safe: a branch into
        // the middle of a four-byte instruction is refused by the engine, not by the map
        // being cut at instruction starts.
        assert!(
            runtime.entry(0x1002).is_err(),
            "an entry that is not on an instruction boundary is refused"
        );
    }

    /// A discovered body that lands inside a segment replaces it with the words around it.
    /// This is the shape a discovery actually has - a body in the middle of a region the
    /// map already covers - and an off-by-one here puts a byte of the old body in front of
    /// the new one, which the dispatcher would then enter at the wrong address.
    #[test]
    fn a_body_that_splits_a_segment_leaves_the_pieces_around_it() {
        let mut segments: Vec<Segment> = vec![(0x1000, [0x1f, 0x20, 0x03, 0xd5].repeat(4))];
        let body = FunctionBody {
            name: "0x1008".to_owned(),
            address: 0x1008,
            bytes: vec![0x1f, 0x20, 0x03, 0xd5],
        };
        assert!(
            resegment(&mut segments, &body),
            "the body lands inside the segment"
        );
        let starts: Vec<u64> = segments.iter().map(|(start, _)| *start).collect();
        let lengths: Vec<usize> = segments.iter().map(|(_, bytes)| bytes.len()).collect();
        assert_eq!(
            starts,
            vec![0x1000, 0x1008, 0x100c],
            "the pieces around the body"
        );
        assert_eq!(
            lengths,
            vec![8, 4, 4],
            "eight bytes before it, the body, four after"
        );
    }

    /// A body whose own branch names a target inside itself is cut at that target, so the
    /// map gains an entry it did not have - the dispatcher can only enter an address the
    /// map holds a body at.
    #[test]
    fn a_body_that_names_a_target_inside_itself_is_cut_at_the_target() {
        // 0x1000 `cbz x0, .+8`, then five nops: the target at 0x1008 is inside the body.
        let mut segments: Vec<Segment> = vec![(
            0x1000,
            [
                0xb400_0040u32,
                0xd503_201f,
                0xd503_201f,
                0xd503_201f,
                0xd503_201f,
                0xd503_201f,
            ]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect(),
        )];
        let body = FunctionBody {
            name: "0x1000".to_owned(),
            address: 0x1000,
            bytes: segments[0].1.clone(),
        };
        assert!(
            resegment(&mut segments, &body),
            "the body covers the segment"
        );
        let starts: Vec<u64> = segments.iter().map(|(start, _)| *start).collect();
        assert_eq!(starts, vec![0x1000, 0x1008], "cut at the target it names");
        let total: usize = segments.iter().map(|(_, bytes)| bytes.len()).sum();
        assert_eq!(total, 24, "and no byte is lost or doubled");
    }

    /// A discovery the map does not cover is not a split: the caller has to insert it.
    #[test]
    fn a_body_outside_every_segment_is_not_a_split() {
        let mut segments: Vec<Segment> = vec![(0x1000, vec![0; 4])];
        let before = segments.clone();
        let body = FunctionBody {
            name: "0x2000".to_owned(),
            address: 0x2000,
            bytes: vec![0; 4],
        };
        assert!(!resegment(&mut segments, &body), "nothing covers it");
        assert_eq!(segments, before, "and nothing is replaced");
    }

    /// A guest that never ends stops on the bound, and the stop says where: the block it
    /// was entering and the step it had reached. The fixture loops in guest code, so the
    /// engine comes back to the check between entries - a bound proven only by a deadline
    /// that has already passed has never stopped a run.
    #[test]
    fn a_guest_loop_stops_on_the_wall_clock_bound_and_names_the_block() {
        let image =
            Image::parse(&bin_without_sections("loop_forever")).expect("the fixture parses");
        DEADLINE.with(|bound| {
            bound.set(Some(
                std::time::Instant::now() + std::time::Duration::from_millis(20),
            ))
        });
        let run = run_image(&image, None, [0; 6]);
        DEADLINE.with(|bound| bound.set(None));
        let error = run.expect_err("a loop that never ends stops on the bound");
        match error {
            MaabarError::WallClock { entry, steps } => {
                // The loop's own body, not the image's entry word by word: a turn through
                // `svc` resumes at the instruction after it, so the block the run was
                // entering when the clock ran out is the resume point inside the same
                // function.
                assert!(
                    (image.entry..image.entry + 16).contains(&entry),
                    "the block is inside the loop: {entry:#x} against the entry {:#x}",
                    image.entry
                );
                assert!(steps > 0, "and the step it had reached: {steps}");
            }
            other => panic!("the stop names the bound rather than finishing: {other:?}"),
        }
    }

    /// A run that never returns is the one failure a pass/fail test cannot see: it hangs
    /// the suite. The bound turns it into a stop that names the block and the step.
    #[test]
    fn a_run_that_passes_its_wall_clock_bound_stops_with_the_block_it_was_in() {
        let bytes = corpus("hello-nosym");
        let image = Image::parse(&bytes).expect("the fixture parses");
        DEADLINE.with(|bound| bound.set(Some(std::time::Instant::now())));
        let run = run_image(&image, None, [0; 6]);
        DEADLINE.with(|bound| bound.set(None));
        let error = run.expect_err("a bound already passed stops the run");
        assert!(
            matches!(error, MaabarError::WallClock { .. }),
            "the stop names the bound rather than finishing or hanging: {error:?}"
        );
    }

    #[test]
    fn the_discovery_bound_does_not_change_what_the_program_does() {
        let bytes = corpus("hello-nosym");
        let image = Image::parse(&bytes).expect("the fixture parses");

        // The bound has to be live, or the comparison below proves nothing: one below
        // what this fixture needs must stop the run and name the bound.
        //
        // This fixture needs seventeen discoveries now, and it needed four when a discovery
        // was the closure `entry_following_bodies` found: the closure covered a dozen
        // bodies at once from the first address, and one body per discovery pays for each
        // of them separately. The count is the fixture's, not a property of the bound, so
        // it is written out here with the command that measures it (`MAABAR_DISCOVERY_DEBUG=1`
        // over `guest/corpus/hello-nosym`) rather than derived from the run it is guarding.
        DISCOVERY_LIMIT.with(|limit| limit.set(16));
        let below = run_image(&image, None, [0; 6]);
        DISCOVERY_LIMIT.with(|limit| limit.set(MAX_DISCOVERIES));
        assert!(
            matches!(below, Err(MaabarError::DiscoveryBound { .. })),
            "a bound below what the fixture needs stops the run: {below:?}"
        );

        DISCOVERY_LIMIT.with(|limit| limit.set(17));
        let tight = run_image(&image, None, [0; 6]);
        DISCOVERY_LIMIT.with(|limit| limit.set(MAX_DISCOVERIES));
        let loose = run_image(&image, None, [0; 6]);

        let tight = tight.expect("the tight run ends");
        let loose = loose.expect("the loose run ends");
        assert_eq!(
            tight.stdout, loose.stdout,
            "the same program prints the same bytes"
        );
        assert_eq!(tight.exit, loose.exit, "and leaves the same status");
        assert_eq!(
            tight.state.registers, loose.state.registers,
            "and the same registers"
        );
        let numbers = |run: &Run| {
            run.syscall_log
                .iter()
                .map(|call| call.number)
                .collect::<Vec<u64>>()
        };
        assert_eq!(
            numbers(&tight),
            numbers(&loose),
            "and asks for the same calls"
        );
    }

    /// A discovery inside a forked child writes the parent's body list while the parent is
    /// suspended in its own run, and the parent still finishes as it would alone.
    ///
    /// The fork path runs the child with `run_loop` inside the parent's `run_loop`, handing
    /// it the same `loaded_bodies` and `segments`. So a refusal in the child discovers a body into
    /// the parent's vector, under a parent whose runtime keeps the map it was built with.
    /// That is the reentrancy the map's invariant has to survive, and this test forces it
    /// rather than hoping it does not happen: the fixture is `fork_child` without its
    /// section headers, so its loaded_bodies come from the map and the walk, and the child's first
    /// call is one the map does not hold.
    ///
    /// What must hold: the parent's own result does not move. It exits 9 - the status it
    /// uses for "I read the child's bytes and my memory is my own" - and prints `child`.
    /// What the test also records: the body the child discovered at `0x21029c` is in the
    /// body list the run reports, which is the proof that the write crossed the boundary.
    #[test]
    fn a_discovery_in_a_forked_child_leaves_the_parent_its_own_run() {
        let bytes = bin_without_sections("fork_child");
        let image = Image::parse(&bytes).expect("the fixture parses without its sections");
        let run = run_image(&image, None, [0; 6]).expect("the run ends");
        assert_eq!(
            String::from_utf8_lossy(&run.stdout),
            "child\n",
            "the parent reads what the child wrote"
        );
        assert_eq!(
            run.exit,
            Some(9),
            "and keeps its own memory: 6 would mean the child's store reached it"
        );
        assert!(
            run.bodies.iter().any(|body| body.as_str() == "0x21029c"),
            "the child discovered 0x21029c into the parent's list: {:?}",
            run.bodies
        );
        // And the discoveries are load-bearing for this fixture, so the test above is not
        // passing on a run that never refused anything: a bound of zero stops it.
        DISCOVERY_LIMIT.with(|limit| limit.set(0));
        let stopped = run_image(&image, None, [0; 6]);
        DISCOVERY_LIMIT.with(|limit| limit.set(MAX_DISCOVERIES));
        assert!(
            matches!(stopped, Err(MaabarError::DiscoveryBound { .. })),
            "a run that may discover nothing stops on this fixture: {stopped:?}"
        );
    }

    /// Two runs of the same image discover the same loaded_bodies in the same order, so a refusal
    /// that names an address reproduces tomorrow. Nothing in the walk or the discovery
    /// queue iterates a hash map or a hash set.
    #[test]
    fn discovery_is_deterministic() {
        let bytes = corpus("hello-nosym");
        let image = Image::parse(&bytes).expect("the fixture parses");
        let first = run_image(&image, None, [0; 6]).expect("the first run ends");
        let second = run_image(&image, None, [0; 6]).expect("the second run ends");
        assert_eq!(first.translations, second.translations);
        assert_eq!(first.stdout, second.stdout);
        assert_eq!(first.exit, second.exit);
        assert_eq!(first.state.registers, second.state.registers);
    }

    /// What one map rebuild costs on a real image, so the price of a discovery is a
    /// number rather than an assumption. Run with `--nocapture`; the real-image path is
    /// skipped when the pinned busybox is not on the machine.
    /// The three engine refusals that name an address are refusal sites; everything else
    /// is a wall. This is the list the discovery path is allowed to act on.
    #[test]
    fn only_a_refusal_that_names_an_address_is_a_discovery_site() {
        assert_eq!(
            discoverable_target(&TranslationError::CallTargetOutsideImage { target: 0x1000 }),
            Some(0x1000)
        );
        assert_eq!(
            discoverable_target(&TranslationError::NoBodyAtAddress { target: 0x2000 }),
            Some(0x2000)
        );
        assert_eq!(
            discoverable_target(&TranslationError::InvalidBranchTarget { target: 0x3000 }),
            Some(0x3000)
        );
        assert_eq!(
            discoverable_target(&TranslationError::InvalidBranchTarget { target: -4 }),
            None,
            "a branch before zero is not an address to discover"
        );
        assert_eq!(
            discoverable_target(&TranslationError::UnsupportedInstruction { word: 0, offset: 0 }),
            None,
            "an unsupported word is a refusal about the code, not about where it is"
        );
    }

    #[test]
    fn a_map_rebuild_on_a_real_image_costs_what_it_costs() {
        let Ok(bytes) = std::fs::read("/tmp/busybox-arm64") else {
            eprintln!("skipped: /tmp/busybox-arm64 is not here");
            return;
        };
        let image = Image::parse(&bytes).expect("parse");
        let loaded_bodies = image.function_bodies().expect("loaded_bodies");
        let mut best = std::time::Duration::MAX;
        for _ in 0..5 {
            let started = std::time::Instant::now();
            let (map, segments) = code_map(&loaded_bodies, &[]).expect("map");
            let elapsed = started.elapsed();
            assert_eq!(segments.len(), segments.len(), "keeps the map alive");
            assert!(std::hint::black_box(&map).region_of(0x400580).is_some() || true);
            best = best.min(elapsed);
        }
        eprintln!(
            "busybox: {} loaded_bodies, one map rebuild {:.3} ms (best of 5)",
            loaded_bodies.len(),
            best.as_secs_f64() * 1000.0
        );
    }

    /// A `blr`'s return address is an entry even though the encoding does not name the
    /// callee: the chain comes back there, and the engine hands the run back there when
    /// the callee is the last body it can enter - dropping the return value unless the
    /// map holds an entry at it.
    #[test]
    fn a_register_call_makes_its_return_address_an_entry() {
        // `blr x21` at 0x1000, `ret` at 0x1004, `ret` at 0x1008.
        let loaded_bodies = [body(0x1000, &[0xd63f_02a0, NOP, RET])];
        let segments = entry_segments(&loaded_bodies);
        let starts: Vec<u64> = segments.iter().map(|(address, _)| *address).collect();
        assert_eq!(
            starts,
            vec![0x1000, 0x1004],
            "the return address is an entry"
        );
    }

    #[test]
    fn a_conditional_branch_that_leaves_the_body_makes_its_fall_through_an_entry() {
        // The musl fixture's shape: a `cbz` whose target is the body's last word, so the
        // branch leaves the region and the engine hands the run back at the fall-through.
        let loaded_bodies = [body(0x10104b0, &[0xb400_0082, NOP, NOP, RET])];
        let segments = entry_segments(&loaded_bodies);
        let starts: Vec<u64> = segments.iter().map(|(address, _)| *address).collect();
        assert_eq!(
            starts,
            vec![0x10104b0, 0x10104b4],
            "the branch's target is past the body, so the fall-through is where the run resumes"
        );
    }

    #[test]
    fn a_target_in_the_middle_of_straight_line_code_is_an_entry_too() {
        // Both ends of a conditional branch are entries. The target is one because a
        // branch names it; the word after it is one because the engine ends a unit at
        // the branch and resumes the run at the fall-through, so the map has to hold a
        // body there - `NoBodyAtAddress` on an address the run was about to execute is
        // how the musl fixture stopped at 0x10104b4 before this rule.
        let loaded_bodies = [body(0x1000, &[b_eq(0x1000, 0x1008), NOP, NOP, RET])];
        let segments = entry_segments(&loaded_bodies);
        assert_eq!(
            segments
                .iter()
                .map(|(address, _)| *address)
                .collect::<Vec<_>>(),
            vec![0x1000, 0x1008],
            "the target is inside the body, so the unit carries the fall-through itself"
        );
        assert_eq!(segments[0].1.len(), 8, "0x1000 up to the new entry");
        assert_eq!(segments[1].1.len(), 8, "0x1008 to the end of the body");
    }

    #[test]
    fn a_target_outside_every_body_is_not_mapped() {
        let loaded_bodies = [body(0x1000, &[b(0x1000, 0x2000), RET])];
        let segments = entry_segments(&loaded_bodies);
        assert_eq!(
            segments
                .iter()
                .map(|(address, _)| *address)
                .collect::<Vec<_>>(),
            vec![0x1000],
            "an address past the end of the function is refused, not invented"
        );
    }

    #[test]
    fn a_target_in_another_body_splits_that_body() {
        let loaded_bodies = [
            body(0x1000, &[b(0x1000, 0x2008), RET]),
            body(0x2000, &[NOP, RET, NOP, RET]),
        ];
        let segments = entry_segments(&loaded_bodies);
        assert_eq!(
            segments
                .iter()
                .map(|(address, _)| *address)
                .collect::<Vec<_>>(),
            vec![0x1000, 0x2000, 0x2008],
            "a tail branch into another function names an entry in that function"
        );
    }
}

#[cfg(test)]
mod attribution_tests {
    use super::*;

    fn body(address: u64, name: &str, words: &[u32]) -> FunctionBody {
        FunctionBody {
            name: name.to_string(),
            address,
            bytes: words.iter().flat_map(|word| word.to_le_bytes()).collect(),
        }
    }

    #[test]
    fn a_word_past_the_reported_offset_still_names_its_body() {
        // The engine's offset is relative to a body it does not name, so a word at
        // offset 0 of that body arrives here as an offset that matches no body's
        // first word. The body is named by finding the word, not by giving up.
        let loaded_bodies = [
            body(0x1000, "first", &[0xd503_201f, 0xd503_201f]),
            body(0x2000, "second", &[0xd503_201f, 0xd503_201f, 0xf27e_001f]),
        ];
        let segments = entry_segments(&loaded_bodies);
        let refusal = attribute(
            &segments,
            &loaded_bodies,
            0x2000,
            &TranslationError::UnsupportedInstruction {
                word: 0xf27e_001f,
                offset: 0,
            },
        );
        assert_eq!(
            refusal.symbol.as_deref(),
            Some("second"),
            "named by the body the word sits in"
        );
        assert_eq!(refusal.address, Some(0x2000), "the entry the word is in");
        assert_eq!(refusal.offset, 8);
        assert_eq!(refusal.guest_address(), Some(0x2008));
        assert_eq!(refusal.candidates.len(), 1);
    }

    #[test]
    fn a_word_in_two_bodies_reports_both_rather_than_picking_one() {
        let loaded_bodies = [
            body(0x1000, "first", &[0xd503_201f, 0xf27e_001f]),
            body(0x2000, "second", &[0xd503_201f, 0xf27e_001f]),
        ];
        let segments = entry_segments(&loaded_bodies);
        let refusal = attribute(
            &segments,
            &loaded_bodies,
            0,
            &TranslationError::UnsupportedInstruction {
                word: 0xf27e_001f,
                offset: 0,
            },
        );
        assert_eq!(
            refusal.candidates,
            vec!["first+0x4", "second+0x4"],
            "each candidate says where in its body the word matched"
        );
    }

    #[test]
    fn a_register_refusal_names_no_body() {
        // A register error carries an offset and no word, so no body can be
        // named: every body long enough to hold four bytes at that offset would
        // match, and the first of them is not an attribution.
        let loaded_bodies = [body(0x1000, "first", &[0xd503_201f, 0xd503_201f])];
        let segments = entry_segments(&loaded_bodies);
        let refusal = attribute(
            &segments,
            &loaded_bodies,
            0x1000,
            &TranslationError::UnsupportedRegister {
                register: 31,
                offset: 8,
            },
        );
        assert_eq!(refusal.register, Some(31));
        assert_eq!(refusal.symbol, None);
        assert_eq!(refusal.address, None);
        assert!(refusal.candidates.is_empty());
    }
}

/// What an interpreter-only run did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterpretRun {
    /// The address the run was entered at.
    pub entry: u64,
    /// Guest `X0..=X30` when it stopped.
    pub registers: [u64; 31],
    /// The guest stack pointer when it stopped.
    pub sp: u64,
    /// The exception the interpreter stopped on, if it stopped on one.
    pub exception: Option<(String, u16)>,
    /// The reason it stopped, when it was not an exception.
    pub stopped: String,
}

/// Run the image through the reference interpreter alone.
///
/// The interpreter has no supervisor-call layer: it surfaces the exception rather
/// than answering it, so this stops at the image's first `svc` by construction. It
/// exists to show how far the interpreter gets on its own and where it stops, which
/// is a different question from how far the translated path gets.
///
/// # Errors
///
/// As [`run_image`].
pub fn interpret_image(
    image: &Image,
    entry_symbol: Option<&str>,
    arguments: [u64; 6],
) -> Result<InterpretRun, MaabarError> {
    let loaded_bodies = image.function_bodies()?;
    if loaded_bodies.is_empty() {
        return Err(MaabarError::NoFunctionBodies);
    }
    let entry_address = match entry_symbol {
        Some(name) => image
            .symbol_address(name)
            .ok_or_else(|| MaabarError::NoSuchSymbol {
                name: name.to_owned(),
            })?,
        None => image.entry,
    };
    let unit_bodies: Vec<UnitBody<'_>> = loaded_bodies
        .iter()
        .map(|body| UnitBody {
            address: body.address,
            code: body.bytes.as_slice(),
        })
        .collect();
    let unit = TranslationUnit::new(&unit_bodies, entry_address);
    let translated = match InterpreterBackend::new().translate_unit(&unit) {
        Ok(translated) => translated,
        Err(error) => {
            // Which body holds the word is not in the error, and finding it by
            // hand means guessing: compile each body alone and say which one
            // fails, with the words around the offset it names.
            if std::env::var("MAABAR_UNIT_DEBUG").is_ok() {
                for body in &unit_bodies {
                    let single = TranslationUnit::new(std::slice::from_ref(body), body.address);
                    if let Err(inner) = InterpreterBackend::new().translate_unit(&single)
                        && format!("{inner}").contains("unsupported ARM64 instruction")
                    {
                        eprintln!(
                            "the first body that fails alone is 0x{:x} ({} bytes): {inner}",
                            body.address,
                            body.code.len()
                        );
                        let words: Vec<String> = (0..body.code.len() / 4)
                            .take(16)
                            .map(|index| {
                                let at = index * 4;
                                let word = u32::from_le_bytes([
                                    body.code[at],
                                    body.code[at + 1],
                                    body.code[at + 2],
                                    body.code[at + 3],
                                ]);
                                format!("+{at:#04x} 0x{word:08x}")
                            })
                            .collect();
                        eprintln!("  {}", words.join("  "));
                        break;
                    }
                }
            }
            return Err(MaabarError::Engine(error));
        }
    };
    let Some(plan) = translated.execution_plan() else {
        return Ok(InterpretRun {
            entry: entry_address,
            registers: [0u64; 31],
            sp: 0,
            exception: None,
            stopped: "no execution plan".to_string(),
        });
    };
    let plan: Arc<ReferenceInterpreter> = Arc::clone(plan);
    let mut space = AddressSpace::from_image(image)?;
    match plan.execute_with_state(arguments, space.memory_mut(), MAX_EXECUTION_STEPS) {
        Ok(state) => Ok(InterpretRun {
            entry: entry_address,
            registers: state.registers,
            sp: state.sp,
            exception: None,
            stopped: "returned".to_string(),
        }),
        Err(TranslationError::GuestException { kind, immediate }) => Ok(InterpretRun {
            entry: entry_address,
            registers: [0u64; 31],
            sp: 0,
            exception: Some((format!("{kind:?}"), immediate)),
            stopped: "exception".to_string(),
        }),
        Err(error) => Ok(InterpretRun {
            entry: entry_address,
            registers: [0u64; 31],
            sp: 0,
            exception: None,
            stopped: error.to_string(),
        }),
    }
}
