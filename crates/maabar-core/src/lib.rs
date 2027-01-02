//! The guest side of the Barzek seam.
//!
//! Maabar owns everything that is a machine rather than a translator: the guest
//! ELF loader and address space, the execution loop, the guest state handed to
//! and taken back from the engine at every boundary, the refusal report, and,
//! later, syscalls, the device and file model and threading.
//!
//! Barzek owns decode, lowering, the code cache, executable memory, the
//! interpreter fallback and the refusal vocabulary. Nothing here decodes an
//! instruction: the engine is asked what a body means, and this crate decides
//! which bodies make up a unit, where they live, and what to do when the engine
//! refuses one.

pub mod abi;
pub mod discover;
mod elf;
pub mod error;
pub mod exec;
pub mod host;
pub mod layout;
pub mod report;
pub mod space;
pub mod state;
pub mod syscall;

pub use elf::{ElfError, FunctionBody, Image, Segment, Symbol, ThreadLocalStorage};
pub use error::MaabarError;
pub use exec::{
    Access, Fault, GuestFault, InterpretRun, Run, interpret_image, run_image, run_image_observed,
    run_image_traced, run_image_watching, run_image_watching_with_argv, run_image_with_root,
    run_image_with_root_and_permissions, run_image_with_slots, run_image_with_step_ceiling,
};
pub use exec::{BREAKPOINT_FAULT, EXCEPTION_FAULT, HALT_FAULT};
pub use layout::{
    Field, IOVEC, IOVEC_SIZE, STAT, STAT_SIZE, TIMESPEC, TIMESPEC_SIZE, UTSNAME, UTSNAME_SIZE,
};
pub use report::{Exception, Refusal};
pub use space::{
    AddressSpace, ENGINE_REGION_LIMIT, Layout, PAGE_SIZE, Region, RegionKind, STACK_SIZE, TlsBlock,
};
pub use state::GuestState;
pub use syscall::{
    Answer, Call, FileDescriptors, Inaccessible, OpenFile, Permissions, StandardIo, Stream,
};
