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

/// Linux's `EBADF`: the descriptor is not open for this.
pub const EBADF: u64 = 9;
/// Linux's `EFAULT`: the buffer is not in the process's address space.
pub const EFAULT: u64 = 14;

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
        93 => "exit",
        94 => "exit_group",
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

/// Answer one supervisor call.
///
/// `arguments` is `X0..=X5` as the guest left them, which is where Linux takes a
/// call's arguments from; `X8` carries the number and is not one of them.
///
/// # Errors
///
/// Returns [`Unanswered`] when the number is not in the table. The emulator
/// refuses those by number rather than guessing where the guest would continue.
pub fn answer(
    number: u64,
    arguments: &[u64; 6],
    memory: &GuestMemory,
    descriptors: &FileDescriptors,
    io: &mut StandardIo,
) -> Result<Answer, Unanswered> {
    match number {
        93 | 94 => Ok(Answer::Exit((arguments[0] & 0xff) as u8)),
        64 => Ok(Answer::Return(write(arguments, memory, descriptors, io))),
        other => Err(Unanswered { number: other }),
    }
}

/// `write(fd, buffer, count)`: the count, or a negative errno.
fn write(
    arguments: &[u64; 6],
    memory: &GuestMemory,
    descriptors: &FileDescriptors,
    io: &mut StandardIo,
) -> u64 {
    let (descriptor, buffer, count) = (arguments[0], arguments[1], arguments[2]);
    let Some(stream) = descriptors.stream(descriptor) else {
        return negated(EBADF);
    };
    if stream == Stream::Input {
        return negated(EBADF);
    }
    if count == 0 {
        return 0;
    }
    let Some(bytes) = guest_bytes(memory, buffer, count) else {
        return negated(EFAULT);
    };
    io.push(stream, bytes);
    count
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

    fn memory_with(bytes: &[u8]) -> GuestMemory {
        let mut memory = GuestMemory::new().expect("memory");
        let mut region = bytes.to_vec();
        if region.is_empty() {
            region.push(0);
        }
        memory.map_region(0x1000, region).expect("region");
        memory
    }

    #[test]
    fn the_table_names_the_calls_it_answers() {
        assert_eq!(call(64).map(|call| call.name), Some("write"));
        assert_eq!(call(93).map(|call| call.name), Some("exit"));
        assert_eq!(call(94).map(|call| call.name), Some("exit_group"));
        assert_eq!(call(63), None, "read is not answered yet");
    }

    #[test]
    fn write_puts_the_guests_bytes_in_the_stream_the_descriptor_names() {
        let memory = memory_with(b"hello\n");
        let mut io = StandardIo::default();
        let descriptors = FileDescriptors::standard();
        let result = answer(64, &[1, 0x1000, 6, 0, 0, 0], &memory, &descriptors, &mut io);
        assert_eq!(
            result,
            Ok(Answer::Return(6)),
            "the count, as write returns it"
        );
        assert_eq!(io.out, b"hello\n");
        assert!(io.err.is_empty());

        let result = answer(64, &[2, 0x1002, 3, 0, 0, 0], &memory, &descriptors, &mut io);
        assert_eq!(result, Ok(Answer::Return(3)));
        assert_eq!(io.err, b"llo");
        assert_eq!(io.out, b"hello\n", "the streams are separate");
    }

    #[test]
    fn a_descriptor_the_process_does_not_have_is_badf() {
        let memory = memory_with(b"hello\n");
        let mut io = StandardIo::default();
        let descriptors = FileDescriptors::standard();
        for descriptor in [0, 3, 9, u64::MAX] {
            let result = answer(
                64,
                &[descriptor, 0x1000, 6, 0, 0, 0],
                &memory,
                &descriptors,
                &mut io,
            );
            assert_eq!(
                result,
                Ok(Answer::Return(negated(EBADF))),
                "descriptor {descriptor} is not open for writing"
            );
        }
        assert!(
            io.out.is_empty() && io.err.is_empty(),
            "nothing was written"
        );
    }

    #[test]
    fn a_buffer_outside_the_address_space_is_efault() {
        let memory = memory_with(b"hello\n");
        let mut io = StandardIo::default();
        let descriptors = FileDescriptors::standard();
        // Two bytes from the region, four past its end: not served, and not
        // stitched together from the next region either.
        for (buffer, count) in [(0x1004, 4), (0x2000, 1), (0x1000, 0)] {
            let result = answer(
                64,
                &[1, buffer, count, 0, 0, 0],
                &memory,
                &descriptors,
                &mut io,
            );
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
        assert!(io.out.is_empty(), "a refused write writes nothing");
    }

    #[test]
    fn exit_takes_its_status_from_the_low_byte_of_x0() {
        let memory = memory_with(b"");
        let mut io = StandardIo::default();
        let descriptors = FileDescriptors::standard();
        assert_eq!(
            answer(93, &[42, 0, 0, 0, 0, 0], &memory, &descriptors, &mut io),
            Ok(Answer::Exit(42))
        );
        assert_eq!(
            answer(
                94,
                &[0x1_0100, 0, 0, 0, 0, 0],
                &memory,
                &descriptors,
                &mut io
            ),
            Ok(Answer::Exit(0)),
            "exit_group truncates to the status a process can carry"
        );
    }

    #[test]
    fn a_call_the_table_does_not_hold_is_unanswered_by_number() {
        let memory = memory_with(b"");
        let mut io = StandardIo::default();
        let descriptors = FileDescriptors::standard();
        assert_eq!(
            answer(63, &[0; 6], &memory, &descriptors, &mut io),
            Err(Unanswered { number: 63 })
        );
    }
}
