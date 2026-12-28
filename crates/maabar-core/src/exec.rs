//! The execution loop.
//!
//! One run is: hand the image's function bodies to the engine as a code map,
//! let the engine's runtime enter the unit at the requested symbol, and read
//! back what the chain left. The runtime translates a call target when it first
//! executes and caches it, so a body the chain never reaches is never translated
//! and a body the engine refuses costs only the call that reaches it.
//!
//! A block that leaves early leaves a fault code and no address, so a guest
//! fault is located by running the same unit again through the interpreter on a
//! fresh address space, and an exception instruction is located by matching its
//! encoding against the emulator's own bodies, or, when more than one body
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
use crate::syscall::{self, Answer, Unanswered};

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

/// A guest memory fault the emulator could put an address on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuestFault {
    /// Guest address of the access that faulted.
    pub address: u64,
    /// Width of the access in bytes.
    pub width: usize,
}

impl fmt::Display for GuestFault {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "guest fault at 0x{:x}, {} byte(s)",
            self.address, self.width
        )
    }
}

/// The result of one run.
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
    /// sees one entry per dispatcher turn, not per body: a unit chains its own bodies,
    /// so a run of sixteen bodies can be two entries.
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
    /// The bodies the run entered, oldest first, when a trace was asked for. The
    /// engine records one entry per translated unit entered, which is not the same as
    /// one per guest call: a unit carries the callee and the return inside it, so a
    /// chain of three calls can be one entry.
    pub trace: Vec<translation_core::runtime::TraceEntry>,
    /// The address the engine reported when the chain left translated code: the
    /// address the guest branched to that no body starts at, or the end of the body
    /// a block ran past. It is not a memory address and carries no width, which is
    /// why it is not a [`GuestFault`].
    pub chain_exit: Option<u64>,
    /// The exception instruction the run stopped on, when it stopped on one.
    pub exception: Option<Exception>,
    /// The status a guest asked for with `exit` or `exit_group`.
    pub exit: Option<u8>,
    /// Bytes the guest wrote to standard output.
    pub stdout: Vec<u8>,
    /// Bytes the guest wrote to standard error.
    pub stderr: Vec<u8>,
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
    run_image_watching(image, entry_symbol, arguments, slots, trace, peeks, None)
}

/// Run an image with a watch on one guest register.
///
/// The engine records every write to that register with the guest `pc` that made it,
/// which is the difference between a value the guest put somewhere and one this
/// emulator put there for it.
///
/// # Errors
///
/// As [`run_image`].
pub fn run_image_watching(
    image: &Image,
    entry_symbol: Option<&str>,
    arguments: [u64; 6],
    slots: &[(u64, u64)],
    trace: Option<usize>,
    peeks: &[u64],
    watched_register: Option<u8>,
) -> Result<Run, MaabarError> {
    let bodies = image.function_bodies()?;
    if bodies.is_empty() {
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
    let entry = bodies
        .iter()
        .find(|body| body.address == entry_address)
        .map(|body| body.name.clone())
        .unwrap_or_else(|| format!("0x{entry_address:x}"));

    let mut space = AddressSpace::from_image(image)?;
    let map = code_map(&bodies, slots)?;
    let mut runtime = TranslationRuntime::new(map);
    if let Some(capacity) = trace {
        runtime.enable_trace(capacity);
    }
    runtime.watch_register(watched_register);
    let thread_pointer = space.layout().tls.map_or(0, |tls| tls.thread_pointer);
    let mut registers = [0u64; 31];
    registers[..arguments.len()].copy_from_slice(&arguments);
    let mut context = GuestContext {
        registers,
        sp: space.stack_pointer(),
        flags: 0,
        fault: 0,
        memory: space.memory_mut(),
        steps: MAX_EXECUTION_STEPS as u64,
        thread_pointer,
        exception: 0,
        fault_address: 0,
        fault_address_valid: 0,
    };
    let layout = space.layout();
    let image_end = layout
        .regions
        .iter()
        .filter(|region| region.kind == crate::space::RegionKind::Image)
        .map(Region::end)
        .max()
        .unwrap_or(layout.stack_base);
    let mapping_top = layout.tls.map_or(layout.guard_base, |tls| tls.base);
    let mut process = syscall::Process::new(image_end, mapping_top);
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
    let mut guest_fault = None;
    let mut chain_exit = None;
    let fault = loop {
        // The state the call is entered with, kept because the replay that
        // identifies which of several identical exception words ran has to start
        // here and not from the state the fault left: a body that has already
        // moved the stack pointer would read its arguments from the wrong place
        // on the second run and never reach the instruction that faulted.
        let entry_state = GuestContext {
            registers: context.registers,
            sp: context.sp,
            flags: context.flags,
            fault: 0,
            memory: context.memory,
            steps: context.steps,
            thread_pointer: context.thread_pointer,
            exception: 0,
            fault_address: 0,
            fault_address_valid: 0,
        };
        // The first entry is the process's own, so it is a chain root; every
        // later one continues a chain that stopped on a supervisor call, and it
        // must be resumed rather than called. A call zeroes `X30` to mark the
        // root, which for a continuation throws away the return address the
        // guest needs: a body that writes and then returns would return to zero
        // and the chain would end as if the process had finished.
        engine_entries += 1;
        let sp_before = context.sp;
        if syscalls == 0 {
            runtime.call(entry_point, &mut context);
        } else {
            runtime.resume(entry_point, &mut context);
        }
        sp_by_entry.push((sp_before, context.sp));
        // Each entry is handed the whole allowance, so what this one used is the
        // difference between the allowance and what came back.
        steps += (MAX_EXECUTION_STEPS as u64).saturating_sub(context.steps) as usize;
        let fault = Fault::from_code(context.fault);
        match fault {
            Fault::SupervisorCall => {
                syscalls += 1;
                let immediate = context.exception as u16;
                let located = locate(
                    &bodies,
                    ExceptionKind::SupervisorCall,
                    immediate,
                    slots,
                    entry_point,
                    &entry_state,
                );
                let site =
                    attribute_exception(&bodies, ExceptionKind::SupervisorCall, immediate, located);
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
                    syscall::answer(context.registers[8], &arguments, memory, &mut process)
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
                        if !bodies.iter().any(|body| body.address == resume) {
                            return Err(MaabarError::CannotResume { address });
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
                    Err(Unanswered { number, detail }) => {
                        return Err(MaabarError::UnimplementedSyscall {
                            number,
                            detail,
                            site: site.to_string(),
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
                guest_fault = localise(image, entry_address, arguments, MAX_EXECUTION_STEPS);
                break fault;
            }
            Fault::Breakpoint | Fault::Halt => {
                let kind = exception_kind(fault).expect("the two exception faults");
                exception = Some(attribute_exception(
                    &bodies,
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
                return Err(match &error {
                    TranslationError::UnsupportedInstruction { .. }
                    | TranslationError::UnsupportedRegister { .. }
                    | TranslationError::IndirectCall { .. } => {
                        let refusal = attribute(&bodies, &error);
                        MaabarError::Refused {
                            refusal: Box::new(refusal),
                            bodies: bodies.len(),
                            translations: runtime.translations(),
                            engine_entries,
                            syscalls,
                            error,
                        }
                    }
                    _ => MaabarError::Engine(error),
                });
            }
            Fault::None | Fault::StepBudget | Fault::Unknown(_) => break fault,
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
    let body_names: Vec<String> = bodies.iter().map(|body| body.name.clone()).collect();
    let translations = runtime.translations();
    let peeks: Vec<(u64, Option<u64>)> = peeks
        .iter()
        .map(|&address| (address, space.memory().read_u64(address).ok()))
        .collect();
    let trace = if trace.is_some() {
        runtime.trace_entries()
    } else {
        Vec::new()
    };
    let sp_history = space.memory().stack_pointer_history();
    let register_history = space.memory().register_history();

    Ok(Run {
        entry,
        entry_address,
        bodies: body_names,
        x0,
        state,
        fault,
        guest_fault,
        chain_exit,
        exception,
        exit,
        stdout: process.io.out,
        stderr: process.io.err,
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
    })
}

/// The code map a run is entered through: one body per address, and the slots
/// the caller bound.
fn code_map(bodies: &[FunctionBody], slots: &[(u64, u64)]) -> Result<CodeMap, MaabarError> {
    let mut map = CodeMap::new();
    for body in bodies {
        map.insert(body.address, body.bytes.clone())
            .map_err(|error| MaabarError::CodeMap {
                address: body.address,
                error,
            })?;
    }
    for (address, target) in slots {
        map.insert_slot(*address, *target);
    }
    Ok(map)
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
/// finds it in its own bodies. One body carrying the word is the answer. Several
/// bodies carrying it is the common case, because an image's supervisor calls are
/// all `svc #0`, and then the address is measured rather than guessed: the chain
/// is replayed from the same entry and the same state over a map in which every
/// candidate carries a `brk` whose immediate is its index. The guest cannot tell
/// the difference until it reaches the instruction that stopped it, so the first
/// exception the replay meets is that instruction, and it says which one it is.
///
/// `None` means the emulator could not locate it, and the caller refuses rather
/// than continuing at an address it invented.
fn locate(
    bodies: &[FunctionBody],
    kind: ExceptionKind,
    immediate: u16,
    slots: &[(u64, u64)],
    entry: u64,
    context: &GuestContext,
) -> Option<u64> {
    let word = Exception {
        kind,
        immediate,
        symbol: None,
        address: None,
        candidates: Vec::new(),
    }
    .word();
    let candidates: Vec<(usize, usize)> = bodies
        .iter()
        .enumerate()
        .flat_map(|(index, body)| {
            body.bytes
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .filter(|(_, chunk)| u32::from_le_bytes(**chunk) == word)
                .map(move |(position, _)| (index, position * 4))
        })
        .collect();
    match candidates.as_slice() {
        [] => None,
        [(body, offset)] => Some(bodies[*body].address + *offset as u64),
        _ => replay_to_identify(bodies, &candidates, slots, entry, context),
    }
}

/// The replay half of [`locate`]: every candidate becomes a `brk` carrying its
/// own index, and the first exception the chain meets says which one ran.
fn replay_to_identify(
    bodies: &[FunctionBody],
    candidates: &[(usize, usize)],
    slots: &[(u64, u64)],
    entry: u64,
    context: &GuestContext,
) -> Option<u64> {
    // A `brk` immediate is 16 bits, so the markers run out before the indices do.
    if candidates.len() > 0xffff {
        return None;
    }
    let mut map = CodeMap::new();
    for (index, body) in bodies.iter().enumerate() {
        let mut bytes = body.bytes.clone();
        for (position, (candidate_body, offset)) in candidates.iter().enumerate() {
            if *candidate_body != index {
                continue;
            }
            let marker = 0xd420_0000u32 | ((position as u32 + 1) << 5);
            bytes[*offset..*offset + 4].copy_from_slice(&marker.to_le_bytes());
        }
        map.insert(body.address, bytes).ok()?;
    }
    for (address, target) in slots {
        map.insert_slot(*address, *target);
    }
    let runtime = TranslationRuntime::new(map);
    let mut replay = GuestContext {
        registers: context.registers,
        sp: context.sp,
        flags: context.flags,
        fault: 0,
        memory: context.memory,
        steps: MAX_EXECUTION_STEPS as u64,
        thread_pointer: context.thread_pointer,
        exception: 0,
        fault_address: 0,
        fault_address_valid: 0,
    };
    // A resume, not a call: the replay continues a chain that stopped on a
    // supervisor call, and a call would zero `X30` and send the `ret` after the
    // call to zero instead of back to its caller.
    runtime.resume(entry, &mut replay);
    if replay.fault != BREAKPOINT_FAULT {
        return None;
    }
    let position = replay.exception as usize;
    if position == 0 || position > candidates.len() {
        return None;
    }
    let (body, offset) = candidates[position - 1];
    Some(bodies[body].address + offset as u64)
}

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
/// bodies. One match is the answer; several are reported as candidates, because
/// picking the first would be a guess. A caller that has already measured the
/// address passes it in, and then the report names the body it falls in.
fn attribute_exception(
    bodies: &[FunctionBody],
    kind: ExceptionKind,
    immediate: u16,
    located: Option<u64>,
) -> Exception {
    if let Some(address) = located {
        let body = bodies.iter().find(|body| {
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
    let matches: Vec<(&FunctionBody, usize)> = bodies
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
        candidates: matches.iter().map(|(body, _)| body.name.clone()).collect(),
    }
}

/// Name the body a refused word, register or indirect call belongs to.
///
/// The engine's refusal carries a body-relative offset and no body identity, so
/// the emulator matches it back against its own bodies: by word and offset for
/// an unsupported instruction, by offset alone for a register or a call through
/// one. One match is the answer; several are reported as candidates rather than
/// resolved by picking the first.
fn attribute(bodies: &[FunctionBody], error: &TranslationError) -> Refusal {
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
    // A word identifies its bodies; an offset on its own does not. Without a word
    // every body long enough to hold four bytes at that offset would match, and the
    // first of them is not an attribution but the order the bodies happen to be in.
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
    let matches: Vec<&FunctionBody> = bodies
        .iter()
        .filter(|body| {
            let Some(bytes) = body.bytes.get(offset..offset + 4) else {
                return false;
            };
            u32::from_le_bytes(bytes.try_into().expect("4 bytes")) == word
        })
        .collect();
    match matches.first() {
        Some(body) => Refusal {
            symbol: Some(body.name.clone()),
            address: Some(body.address),
            word: Some(word),
            register,
            offset,
            candidates: matches.iter().map(|body| body.name.clone()).collect(),
        },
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
fn localise(
    image: &Image,
    entry_address: u64,
    arguments: [u64; 6],
    step_budget: usize,
) -> Option<GuestFault> {
    let bodies = image.function_bodies().ok()?;
    let unit_bodies: Vec<UnitBody<'_>> = bodies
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
        Err(TranslationError::MemoryOutOfBounds { address, width }) => {
            Some(GuestFault { address, width })
        }
        _ => None,
    }
}
