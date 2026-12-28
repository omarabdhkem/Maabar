//! What a supervisor call means.
//!
//! The engine surfaces the exception instruction and answers nothing: the block
//! leaves with the guest register file as it stood, and the call's number is
//! whatever the guest put in `X8`. So the table of calls is the emulator's, and
//! this module is that table: a number, a name, and an answer.
//!
//! An answer is one of two things. A call that ends the process answers with a
//! status. A call that returns answers with a value for `X0` and expects the
//! guest to continue at the instruction after the `svc`, which is a place the
//! code map names because the loader splits a body at every exception
//! instruction. Locating that instruction is [`crate::exec`]'s job; what a call
//! means is this module's.

use translation_core::GuestMemory;

use crate::space::PAGE_SIZE;

/// Linux's `EBADF`: the descriptor is not open for this.
pub const EBADF: u64 = 9;
/// Linux's `EFAULT`: the buffer is not in the process's address space.
pub const EFAULT: u64 = 14;
/// Linux's `ENOMEM`: there is no room to map what was asked for.
pub const ENOMEM: u64 = 12;
/// Linux's `EINVAL`: the argument is not one this call takes.
pub const EINVAL: u64 = 22;
/// Linux's `ENOTTY`: the descriptor is not a terminal.
pub const ENOTTY: u64 = 25;

/// One call the emulator knows by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Call {
    /// The number the guest puts in `X8`.
    pub number: u64,
    /// What Linux calls it.
    pub name: &'static str,
}

/// The call a number names, when the emulator answers it.
#[must_use]
pub fn call(number: u64) -> Option<Call> {
    let name = match number {
        64 => "write",
        66 => "writev",
        93 => "exit",
        94 => "exit_group",
        132 => "sigaltstack",
        134 => "rt_sigaction",
        167 => "prctl",
        214 => "brk",
        218 => "set_tid_address",
        222 => "mmap",
        226 => "mprotect",
        278 => "getrandom",
        29 => "ioctl",
        _ => return None,
    };
    Some(Call { number, name })
}

/// A standard stream, which is what a descriptor can name for now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    /// Standard input. Nothing reads it yet, so writing to it is `EBADF`.
    Input,
    /// Standard output.
    Output,
    /// Standard error.
    Error,
}

/// The process's file descriptors.
///
/// A slot is either open on a stream or empty, and the difference is the point:
/// a descriptor the process never opened and one it closed are both `EBADF` to
/// `write`, and neither is the same as writing to a descriptor that is open on
/// something that cannot be written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDescriptors {
    slots: Vec<Option<Stream>>,
}

impl FileDescriptors {
    /// The three descriptors a process starts with.
    #[must_use]
    pub fn standard() -> Self {
        Self {
            slots: vec![
                Some(Stream::Input),
                Some(Stream::Output),
                Some(Stream::Error),
            ],
        }
    }

    /// The stream a descriptor is open on, or `None` when it is not open.
    #[must_use]
    pub fn stream(&self, descriptor: u64) -> Option<Stream> {
        usize::try_from(descriptor)
            .ok()
            .and_then(|index| self.slots.get(index).copied().flatten())
    }

    /// How many descriptor slots the table has.
    #[must_use]
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    /// Whether the table has no descriptors at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }
}

/// What the guest has written so far.
///
/// The emulator collects a guest's output rather than streaming it: a run is a
/// value, and what the guest wrote comes back with it. Nothing here is a terminal
/// or a file yet, which is why a run's output is bytes and not a live descriptor.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StandardIo {
    /// Bytes written to standard output.
    pub out: Vec<u8>,
    /// Bytes written to standard error.
    pub err: Vec<u8>,
}

impl StandardIo {
    fn push(&mut self, stream: Stream, bytes: &[u8]) {
        match stream {
            Stream::Output => self.out.extend_from_slice(bytes),
            Stream::Error => self.err.extend_from_slice(bytes),
            Stream::Input => {}
        }
    }
}

/// What answering a call produces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// The call ends the process with this status.
    Exit(u8),
    /// The call returns this value in `X0` and the guest continues.
    Return(u64),
}

/// A call the emulator does not answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unanswered {
    /// The number the guest asked for.
    pub number: u64,
}

/// The process a run belongs to: its descriptors, what it wrote, and the memory
/// it asked for beyond the image.
///
/// The heap grows up from the first page after the image, which is where a kernel
/// puts it, and an anonymous mapping grows down from the page below the thread
/// block, which is where a kernel puts those too. Neither can take memory the
/// other holds, because they grow towards each other from two ends.
#[derive(Debug)]
pub struct Process {
    /// The process's descriptors.
    pub descriptors: FileDescriptors,
    /// What the guest has written so far.
    pub io: StandardIo,
    /// First address of the heap.
    heap_start: u64,
    /// The current program break: the first byte past the heap.
    heap_end: u64,
    /// The next address an anonymous mapping may take, growing down.
    mapping_top: u64,
}

impl Process {
    /// A process for an address space whose image ends at `image_end`.
    #[must_use]
    pub fn new(image_end: u64, mapping_top: u64) -> Self {
        let heap_start = image_end.div_ceil(PAGE_SIZE) * PAGE_SIZE;
        Self {
            descriptors: FileDescriptors::standard(),
            io: StandardIo::default(),
            heap_start,
            heap_end: heap_start,
            mapping_top: mapping_top / PAGE_SIZE * PAGE_SIZE,
        }
    }

    /// First address of the heap.
    #[must_use]
    pub fn heap_start(&self) -> u64 {
        self.heap_start
    }

    /// The current program break.
    #[must_use]
    pub fn heap_end(&self) -> u64 {
        self.heap_end
    }
}

/// Answer one supervisor call.
///
/// `arguments` is `X0..=X5` as the guest left them, which is where Linux takes a
/// call's arguments from; `X8` carries the number and is not one of them.
///
/// A call is answered only when the answer is true. The calls below fall into
/// three groups: the ones that really do the thing (`write`, `writev`, `brk`,
/// `mmap`, `getrandom`), the ones that report a fact about this process
/// (`set_tid_address`, `ioctl` on a descriptor that is not a terminal), and the
/// ones this emulator accepts and does nothing about because there is nothing
/// here to do (`mprotect`, `sigaltstack`, `rt_sigaction`, `prctl`). The last group
/// is listed in `docs/MILESTONE-10.md` with what "nothing" means for each; a call
/// whose answer would be a guess is refused by number instead.
///
/// # Errors
///
/// Returns [`Unanswered`] when the number is not in the table, or when it is in
/// the table but this emulator cannot do what it asks. The emulator refuses those
/// rather than returning a success the guest would act on.
pub fn answer(
    number: u64,
    arguments: &[u64; 6],
    memory: &mut GuestMemory,
    process: &mut Process,
) -> Result<Answer, Unanswered> {
    let unanswered = Err(Unanswered { number });
    match number {
        93 | 94 => Ok(Answer::Exit((arguments[0] & 0xff) as u8)),
        64 => Ok(Answer::Return(write(arguments, memory, process))),
        66 => Ok(Answer::Return(writev(arguments, memory, process))),
        29 => Ok(Answer::Return(ioctl(arguments, process))),
        167 => Ok(Answer::Return(prctl(arguments))),
        214 => Ok(Answer::Return(brk(arguments, memory, process))),
        218 => Ok(Answer::Return(1)),
        222 => Ok(Answer::Return(mmap(arguments, memory, process))),
        226 => Ok(Answer::Return(0)),
        132 | 134 => Ok(Answer::Return(0)),
        278 => Ok(Answer::Return(getrandom(arguments, memory))),
        _ => unanswered,
    }
}

/// The stream a descriptor writes to, or a negative errno.
fn stream_for(descriptor: u64, process: &Process) -> Result<Stream, u64> {
    match process.descriptors.stream(descriptor) {
        Some(Stream::Input) | None => Err(negated(EBADF)),
        Some(stream) => Ok(stream),
    }
}

/// `write(fd, buffer, count)`: the count, or a negative errno.
fn write(arguments: &[u64; 6], memory: &GuestMemory, process: &mut Process) -> u64 {
    let (descriptor, buffer, count) = (arguments[0], arguments[1], arguments[2]);
    let stream = match stream_for(descriptor, process) {
        Ok(stream) => stream,
        Err(errno) => return errno,
    };
    if count == 0 {
        return 0;
    }
    let Some(bytes) = guest_bytes(memory, buffer, count) else {
        return negated(EFAULT);
    };
    let bytes = bytes.to_vec();
    process.io.push(stream, &bytes);
    count
}

/// `writev(fd, iovec, count)`: the bytes written, or a negative errno.
///
/// Each `iovec` is two 64-bit words, a guest address and a length. The whole
/// vector is assembled before anything is written, so a bad buffer in the middle
/// writes nothing rather than half a message.
fn writev(arguments: &[u64; 6], memory: &GuestMemory, process: &mut Process) -> u64 {
    let (descriptor, vectors, count) = (arguments[0], arguments[1], arguments[2]);
    let stream = match stream_for(descriptor, process) {
        Ok(stream) => stream,
        Err(errno) => return errno,
    };
    if count == 0 {
        return 0;
    }
    if count > 1024 {
        return negated(EINVAL);
    }
    let mut assembled = Vec::new();
    for index in 0..count {
        let Some(header) = guest_bytes(memory, vectors + index * 16, 16) else {
            return negated(EFAULT);
        };
        let (base, length) = (
            u64::from_le_bytes(header[0..8].try_into().expect("8 bytes")),
            u64::from_le_bytes(header[8..16].try_into().expect("8 bytes")),
        );
        if length == 0 {
            continue;
        }
        let Some(bytes) = guest_bytes(memory, base, length) else {
            return negated(EFAULT);
        };
        assembled.extend_from_slice(bytes);
    }
    let written = assembled.len() as u64;
    process.io.push(stream, &assembled);
    written
}

/// `ioctl(fd, request, argument)`: this process has no terminal.
///
/// A descriptor here is a stream the emulator collects, so every request that
/// asks about the device behind it is answered with `ENOTTY`, which is what Linux
/// answers for a pipe, and that is a fact about this process rather than a
/// placeholder.
fn ioctl(arguments: &[u64; 6], process: &mut Process) -> u64 {
    match stream_for(arguments[0], process) {
        Ok(_) => negated(ENOTTY),
        Err(errno) => errno,
    }
}

/// `prctl(option, ...)`: the options this process can honour, and no others.
///
/// Setting the process name, its dumpable flag or a parent-death signal are all
/// things this emulator has no notion of, so they succeed and change nothing.
/// Any other option is `EINVAL`, because answering it with a success would tell
/// the guest something about itself that is not true.
fn prctl(arguments: &[u64; 6]) -> u64 {
    const PR_SET_PDEATHSIG: u64 = 1;
    const PR_SET_DUMPABLE: u64 = 4;
    const PR_SET_NAME: u64 = 15;
    match arguments[0] {
        PR_SET_PDEATHSIG | PR_SET_DUMPABLE | PR_SET_NAME => 0,
        _ => negated(EINVAL),
    }
}

/// `brk(address)`: the program break, moved if it can be.
///
/// A request for zero, or for less than the heap starts at, changes nothing and
/// returns the current break, which is what a kernel does when it cannot move it.
/// Growing maps the pages the new break needs; shrinking moves the break back and
/// keeps the pages, because the emulator cannot unmap a region.
fn brk(arguments: &[u64; 6], memory: &mut GuestMemory, process: &mut Process) -> u64 {
    let requested = arguments[0];
    if requested == 0 || requested < process.heap_start {
        return process.heap_end;
    }
    if requested > process.heap_end {
        let from = process.heap_end.div_ceil(PAGE_SIZE) * PAGE_SIZE;
        let to = requested.div_ceil(PAGE_SIZE) * PAGE_SIZE;
        if to > from {
            let pages = vec![0u8; (to - from) as usize];
            if memory.map_region(from, pages).is_err() {
                return process.heap_end;
            }
        }
    }
    process.heap_end = requested;
    process.heap_end
}

/// `mmap(address, length, protection, flags, fd, offset)`: an anonymous mapping,
/// or a refusal.
///
/// Only `MAP_PRIVATE | MAP_ANONYMOUS` is answered, and it is answered by mapping
/// zeroed pages below the thread block. A file-backed mapping is refused rather
/// than faked, because a guest that maps a file expects its contents.
fn mmap(arguments: &[u64; 6], memory: &mut GuestMemory, process: &mut Process) -> u64 {
    const MAP_ANONYMOUS: u64 = 0x20;
    let (hint, length, _protection, flags, _fd, offset) = (
        arguments[0],
        arguments[1],
        arguments[2],
        arguments[3],
        arguments[4],
        arguments[5],
    );
    if flags & MAP_ANONYMOUS == 0 || offset != 0 || length == 0 {
        return negated(EINVAL);
    }
    let length = length.div_ceil(PAGE_SIZE) * PAGE_SIZE;
    let address = if hint != 0 && hint % PAGE_SIZE == 0 && hint + length <= process.mapping_top {
        hint
    } else {
        let Some(address) = process.mapping_top.checked_sub(length) else {
            return negated(ENOMEM);
        };
        if address < process.heap_start {
            return negated(ENOMEM);
        }
        address
    };
    let pages = vec![0u8; length as usize];
    if memory.map_region(address, pages).is_err() {
        return negated(ENOMEM);
    }
    if address == process.mapping_top.saturating_sub(length) {
        process.mapping_top = address;
    }
    address
}

/// `getrandom(buffer, length, flags)`: bytes from the host's random source.
///
/// Eight bytes come from `/dev/urandom` and the rest are a counter-based mix of
/// them, because a guest that asks for a few bytes at a time should not pay for a
/// file read on every call. It is not a cryptographic source and does not claim to
/// be; what it has to be is unpredictable to the guest and different on each run.
fn getrandom(arguments: &[u64; 6], memory: &mut GuestMemory) -> u64 {
    use std::io::Read;

    let (buffer, length) = (arguments[0], arguments[1]);
    if length == 0 {
        return 0;
    }
    if length > 0x10_0000 {
        return negated(EINVAL);
    }
    let mut seed = [0u8; 8];
    let seeded = std::fs::File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut seed))
        .is_ok();
    if !seeded {
        return negated(EINVAL);
    }
    let mut state = u64::from_le_bytes(seed) | 1;
    let mut bytes = vec![0u8; length as usize];
    for byte in &mut bytes {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        *byte = (state & 0xff) as u8;
    }
    if !write_guest(memory, buffer, &bytes) {
        return negated(EFAULT);
    }
    length
}

/// Write bytes into guest memory, when they all land in one mapped region.
fn write_guest(memory: &mut GuestMemory, address: u64, bytes: &[u8]) -> bool {
    let mapped = memory.regions().any(|(base, region)| {
        address >= base && address + bytes.len() as u64 <= base + region.len() as u64
    });
    if !mapped {
        return false;
    }
    for (index, byte) in bytes.iter().enumerate() {
        if memory
            .write_width(address + index as u64, 1, u64::from(*byte))
            .is_err()
        {
            return false;
        }
    }
    true
}

/// A negative errno as the guest's `X0` holds it.
#[must_use]
pub fn negated(errno: u64) -> u64 {
    (errno as i64).wrapping_neg() as u64
}

/// `count` bytes of guest memory starting at `address`, when they are all in one
/// region the process has mapped.
///
/// A read that starts inside a region and runs past its end is not served, and
/// that is deliberate: the emulator has no page table to walk, so a buffer that
/// spans two regions would have to be stitched together, and stitching it would
/// hide the day the regions become pages.
fn guest_bytes(memory: &GuestMemory, address: u64, count: u64) -> Option<&[u8]> {
    let end = address.checked_add(count)?;
    memory
        .regions()
        .find(|(base, bytes)| address >= *base && end <= base + bytes.len() as u64)
        .and_then(|(base, bytes)| {
            let start = usize::try_from(address - base).ok()?;
            let length = usize::try_from(count).ok()?;
            bytes.get(start..start + length)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A memory with one region at `0x1000`, and a process whose image ends at
    /// `0x2000` so the heap starts at `0x2000`.
    fn setup(bytes: &[u8]) -> (GuestMemory, Process) {
        let mut memory = GuestMemory::new().expect("memory");
        let mut region = bytes.to_vec();
        region.resize(0x40, 0);
        memory.map_region(0x1000, region).expect("region");
        // The image ends one byte into the region, so the heap starts at the
        // next page, and an anonymous mapping grows down from 0x8000.
        (memory, Process::new(0x1001, 0x8000))
    }

    #[test]
    fn the_table_names_the_calls_it_answers() {
        assert_eq!(call(64).map(|call| call.name), Some("write"));
        assert_eq!(call(93).map(|call| call.name), Some("exit"));
        assert_eq!(call(94).map(|call| call.name), Some("exit_group"));
        assert_eq!(call(222).map(|call| call.name), Some("mmap"));
        assert_eq!(call(214).map(|call| call.name), Some("brk"));
        assert_eq!(call(63), None, "read is not answered yet");
    }

    #[test]
    fn write_puts_the_guests_bytes_in_the_stream_the_descriptor_names() {
        let (mut memory, mut process) = setup(b"hello\n");
        let result = answer(64, &[1, 0x1000, 6, 0, 0, 0], &mut memory, &mut process);
        assert_eq!(
            result,
            Ok(Answer::Return(6)),
            "the count, as write returns it"
        );
        assert_eq!(process.io.out, b"hello\n");
        assert!(process.io.err.is_empty());

        let result = answer(64, &[2, 0x1002, 3, 0, 0, 0], &mut memory, &mut process);
        assert_eq!(result, Ok(Answer::Return(3)));
        assert_eq!(process.io.err, b"llo");
        assert_eq!(process.io.out, b"hello\n", "the streams are separate");
    }

    #[test]
    fn a_descriptor_the_process_does_not_have_is_badf() {
        let (mut memory, mut process) = setup(b"hello\n");
        for descriptor in [0, 3, 9, u64::MAX] {
            let result = answer(
                64,
                &[descriptor, 0x1000, 6, 0, 0, 0],
                &mut memory,
                &mut process,
            );
            assert_eq!(
                result,
                Ok(Answer::Return(negated(EBADF))),
                "descriptor {descriptor} is not open for writing"
            );
        }
        assert!(process.io.out.is_empty() && process.io.err.is_empty());
    }

    #[test]
    fn a_buffer_outside_the_address_space_is_efault() {
        let (mut memory, mut process) = setup(b"hello\n");
        for (buffer, count) in [(0x103e, 4), (0x2000, 1), (0x1000, 0)] {
            let result = answer(64, &[1, buffer, count, 0, 0, 0], &mut memory, &mut process);
            if count == 0 {
                assert_eq!(
                    result,
                    Ok(Answer::Return(0)),
                    "a zero-length write is not a fault"
                );
            } else {
                assert_eq!(
                    result,
                    Ok(Answer::Return(negated(EFAULT))),
                    "0x{buffer:x} +{count}"
                );
            }
        }
        assert!(process.io.out.is_empty(), "a refused write writes nothing");
    }

    #[test]
    fn writev_assembles_the_whole_vector_or_writes_nothing() {
        // Two vectors: "hello" at 0x1000 and "\n" at 0x1005, described by an
        // iovec array at 0x1008.
        let mut bytes = b"hello\n".to_vec();
        bytes.resize(0x28, 0);
        bytes[0x08..0x10].copy_from_slice(&0x1000u64.to_le_bytes());
        bytes[0x10..0x18].copy_from_slice(&5u64.to_le_bytes());
        bytes[0x18..0x20].copy_from_slice(&0x1005u64.to_le_bytes());
        bytes[0x20..0x28].copy_from_slice(&1u64.to_le_bytes());
        let (mut memory, mut process) = setup(&bytes);
        let result = answer(66, &[1, 0x1008, 2, 0, 0, 0], &mut memory, &mut process);
        assert_eq!(result, Ok(Answer::Return(6)));
        assert_eq!(process.io.out, b"hello\n");

        // A vector whose third buffer is outside the address space writes
        // nothing at all, rather than the first two.
        process.io.out.clear();
        let mut with_bad = bytes.clone();
        with_bad.resize(0x38, 0);
        with_bad[0x28..0x30].copy_from_slice(&0x9000u64.to_le_bytes());
        with_bad[0x30..0x38].copy_from_slice(&4u64.to_le_bytes());
        let (mut memory, _) = setup(&with_bad);
        let result = answer(66, &[1, 0x1008, 3, 0, 0, 0], &mut memory, &mut process);
        assert_eq!(result, Ok(Answer::Return(negated(EFAULT))));
        assert!(process.io.out.is_empty(), "a bad vector writes nothing");
    }

    #[test]
    fn brk_moves_the_break_and_maps_what_it_promises() {
        let (mut memory, mut process) = setup(b"x");
        assert_eq!(
            process.heap_start(),
            0x2000,
            "the first page after the image"
        );
        assert_eq!(
            answer(214, &[0, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0x2000)),
            "brk(0) reports the break"
        );
        assert_eq!(
            answer(214, &[0x3000, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0x3000)),
            "the break moves"
        );
        assert!(
            write_guest(&mut memory, 0x2000, b"heap"),
            "the heap the break promised is mapped"
        );
        assert_eq!(
            answer(214, &[0x2001, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0x2001)),
            "a break inside the mapped pages is accepted as it is"
        );
        assert_eq!(
            answer(214, &[0x1000, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0x2001)),
            "a break below the heap changes nothing"
        );
    }

    #[test]
    fn mmap_answers_an_anonymous_mapping_and_refuses_a_file_one() {
        let (mut memory, mut process) = setup(b"x");
        let result = answer(
            222,
            &[0, 0x1000, 3, 0x22, u64::MAX, 0],
            &mut memory,
            &mut process,
        );
        let Ok(Answer::Return(address)) = result else {
            panic!("an anonymous mapping is answered: {result:?}");
        };
        assert_eq!(address % PAGE_SIZE, 0, "page aligned");
        assert!(write_guest(&mut memory, address, b"mapped"), "and mapped");

        // No MAP_ANONYMOUS: a file mapping, which this emulator cannot do.
        let result = answer(222, &[0, 0x1000, 3, 0x02, 1, 0], &mut memory, &mut process);
        assert_eq!(result, Ok(Answer::Return(negated(EINVAL))));
    }

    #[test]
    fn getrandom_fills_the_buffer_and_says_how_much() {
        let (mut memory, mut process) = setup(b"x");
        let result = answer(278, &[0x1010, 8, 0, 0, 0, 0], &mut memory, &mut process);
        assert_eq!(result, Ok(Answer::Return(8)));
        let filled = guest_bytes(&memory, 0x1010, 8).expect("mapped");
        assert_ne!(filled, &[0u8; 8], "the buffer was written");
    }

    #[test]
    fn the_calls_this_process_answers_honestly() {
        let (mut memory, mut process) = setup(b"x");
        // A descriptor that is open is not a terminal.
        assert_eq!(
            answer(29, &[1, 0x5401, 0x1000, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(negated(ENOTTY)))
        );
        // A descriptor that is not open is a bad descriptor, not a bad terminal.
        assert_eq!(
            answer(29, &[9, 0x5401, 0x1000, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(negated(EBADF)))
        );
        // The thread id, and the no-ops.
        assert_eq!(
            answer(218, &[0; 6], &mut memory, &mut process),
            Ok(Answer::Return(1))
        );
        for number in [132, 134, 226] {
            assert_eq!(
                answer(number, &[0; 6], &mut memory, &mut process),
                Ok(Answer::Return(0)),
                "call {number}"
            );
        }
    }

    #[test]
    fn prctl_answers_the_options_it_can_and_refuses_the_rest() {
        let (mut memory, mut process) = setup(b"x");
        for option in [1, 4, 15] {
            assert_eq!(
                answer(167, &[option, 0, 0, 0, 0, 0], &mut memory, &mut process),
                Ok(Answer::Return(0))
            );
        }
        assert_eq!(
            answer(167, &[0x1234, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(negated(EINVAL))),
            "an option this emulator cannot honour is refused, not accepted"
        );
    }

    #[test]
    fn exit_takes_its_status_from_the_low_byte_of_x0() {
        let (mut memory, mut process) = setup(b"");
        assert_eq!(
            answer(93, &[42, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Exit(42))
        );
        assert_eq!(
            answer(94, &[0x1_0100, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Exit(0)),
            "exit_group truncates to the status a process can carry"
        );
    }

    #[test]
    fn a_call_the_table_does_not_hold_is_unanswered_by_number() {
        let (mut memory, mut process) = setup(b"");
        assert_eq!(
            answer(63, &[0; 6], &mut memory, &mut process),
            Err(Unanswered { number: 63 })
        );
    }
}
