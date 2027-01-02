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

use std::cell::{Ref, RefCell, RefMut};
use std::rc::Rc;

use translation_core::GuestMemory;

use crate::abi::syscall::*;
use crate::space::{PAGE_SIZE, STACK_SIZE};

pub use crate::abi::errno::*;

/// `AT_FDCWD`, the working directory as a descriptor.
pub const AT_FDCWD: u64 = (-100i64) as u64;

/// The protection bits `mmap` and `mprotect` take.
pub const PROT_NONE: u64 = 0;
pub const PROT_READ: u64 = 1;
pub const PROT_WRITE: u64 = 2;
pub const PROT_EXEC: u64 = 4;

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
        SYS_GETCWD => "getcwd",
        SYS_MKDIRAT => "mkdirat",
        SYS_UNLINKAT => "unlinkat",
        SYS_LINKAT => "linkat",
        SYS_FACCESSAT => "faccessat",
        SYS_RENAMEAT => "renameat",
        SYS_CHDIR => "chdir",
        SYS_PIPE2 => "pipe2",
        SYS_SOCKET => "socket",
        SYS_SOCKETPAIR => "socketpair",
        SYS_BIND => "bind",
        SYS_LISTEN => "listen",
        SYS_ACCEPT => "accept",
        SYS_CONNECT => "connect",
        SYS_GETSOCKNAME => "getsockname",
        SYS_GETPEERNAME => "getpeername",
        SYS_SETSOCKOPT => "setsockopt",
        SYS_GETSOCKOPT => "getsockopt",
        SYS_SHUTDOWN => "shutdown",
        SYS_SENDMSG => "sendmsg",
        SYS_RECVMSG => "recvmsg",
        SYS_ACCEPT4 => "accept4",
        SYS_OPENAT => "openat",
        SYS_GETDENTS64 => "getdents64",
        SYS_LSEEK => "lseek",
        SYS_PPOLL => "ppoll",
        SYS_READLINKAT => "readlinkat",
        SYS_SET_ROBUST_LIST => "set_robust_list",
        // `rseq` is answered, not refused: the answer is the `ENOSYS` a kernel built
        // without `CONFIG_RSEQ` gives, which is a value the guest acts on rather than
        // a call this emulator does not know. It belongs in this table, and listing
        // it in both is what the test beside it exists to catch.
        SYS_RSEQ => "rseq",
        SYS_UNAME => "uname",
        SYS_GETRLIMIT => "getrlimit",
        SYS_GETTIMEOFDAY => "gettimeofday",
        SYS_SYSINFO => "sysinfo",
        SYS_PRLIMIT64 => "prlimit64",
        SYS_DUP => "dup",
        SYS_DUP3 => "dup3",
        SYS_FCNTL => "fcntl",
        SYS_CLOSE => "close",
        SYS_READ => "read",
        SYS_NEWFSTATAT => "newfstatat",
        SYS_FSTAT => "fstat",
        SYS_STATFS => "statfs",
        SYS_FSTATFS => "fstatfs",
        SYS_CLOCK_GETTIME => "clock_gettime",
        SYS_RT_SIGPROCMASK => "rt_sigprocmask",
        SYS_WRITE => "write",
        SYS_WRITEV => "writev",
        SYS_SENDFILE => "sendfile",
        SYS_EXIT => "exit",
        SYS_EXIT_GROUP => "exit_group",
        SYS_SIGALTSTACK => "sigaltstack",
        SYS_RT_SIGACTION => "rt_sigaction",
        SYS_PRCTL => "prctl",
        SYS_GETPID => "getpid",
        SYS_GETPPID => "getppid",
        SYS_GETUID => "getuid",
        SYS_GETEUID => "geteuid",
        SYS_GETGID => "getgid",
        SYS_GETEGID => "getegid",
        SYS_SETREGID => "setregid",
        SYS_SETGID => "setgid",
        SYS_SETREUID => "setreuid",
        SYS_SETUID => "setuid",
        SYS_SETRESUID => "setresuid",
        SYS_SETRESGID => "setresgid",
        SYS_BRK => "brk",
        SYS_CLONE => "clone",
        SYS_EXECVE => "execve",
        SYS_WAIT4 => "wait4",
        // 96, not 218: this ABI is the asm-generic table, where 96 is
        // set_tid_address and 218 is request_key. 218 is the x86_64 number, and the
        // fixture carried it too, so the two agreed with each other and not with the
        // guest. The image's __init_tp is what settled it: it calls 96.
        SYS_SET_TID_ADDRESS => "set_tid_address",
        SYS_MUNMAP => "munmap",
        SYS_MMAP => "mmap",
        SYS_MPROTECT => "mprotect",
        SYS_GETRANDOM => "getrandom",
        SYS_IOCTL => "ioctl",
        _ => return None,
    };
    Some(Call { number, name })
}

/// What a run is allowed to do.
///
/// Deny by default, on every field. A construction site that omits a capability does
/// not get it, and the permissive case is named at the site that wants it - a default
/// that allows would make omission a grant, which is the hole every sandbox flag is
/// remembered for.
///
/// A field is named for the capability and not for the switch that takes it away, so
/// `filesystem` and `host` can sit beside `network` without renaming anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Permissions {
    /// Whether the guest may open a socket, which is what reaches the host.
    network: bool,
}

impl Permissions {
    /// Nothing beyond what a process already has: its three streams, `/dev/null`,
    /// and the files under the root it was given.
    #[must_use]
    pub const fn none() -> Self {
        Self { network: false }
    }

    /// A run that may open a socket.
    #[must_use]
    pub const fn network() -> Self {
        Self { network: true }
    }

    /// Everything this engine can grant.
    ///
    /// Today that is the network and nothing else, so this is `network()`. It is a
    /// separate name because the day a second capability arrives, "everything" has to
    /// grow with it - and a call site that says `all()` should get the new one without
    /// being found.
    #[must_use]
    pub const fn all() -> Self {
        Self { network: true }
    }

    /// Whether this run may reach the host, which is what a socket on a host
    /// address family is for.
    ///
    /// Not "may open a socket": a socket pair never leaves the run, and refusing it
    /// would deny a capability the run already has. A self-pipe made of a socket pair
    /// is how a program wakes a poll loop from a signal handler, and a guest that
    /// cannot do it hangs rather than fails.
    #[must_use]
    pub const fn may_reach_the_host(&self) -> bool {
        self.network
    }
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
    /// A descriptor on nothing: reads are end of file, writes are discarded.
    ///
    /// This is what `/dev/null` is.
    Null,
    /// A descriptor on an open host file, by index into the process's open files.
    ///
    /// The index rather than the handle keeps this type `Copy`, so the descriptor
    /// table stays a table of small values and the file it names lives in one
    /// place, where closing it is the only thing that removes it.
    File(usize),
    /// A descriptor on an open directory, by index into the process's open
    /// directories.
    Dir(usize),
    /// One end of a pipe, by index into the process's pipes.
    ///
    /// The end is part of the descriptor and not of the pipe, which is the point:
    /// one pipe is one buffer with two descriptors on it, and which end a
    /// descriptor is decides what `read` and `write` do to it.
    Pipe { index: usize, end: PipeEnd },
    /// A socket, by index into the process's sockets.
    ///
    /// The descriptor names one end, and each end is an object of its own: a pair
    /// is two ends pointing at each other, which is what makes a write at one end a
    /// read at the other without either end knowing where the other is.
    Socket(usize),
}

/// Which end of a pipe a descriptor is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PipeEnd {
    /// The end that reads.
    Read,
    /// The end that writes.
    Write,
}

/// One pipe: a buffer and the two descriptors that may name it.
///
/// A pipe is the first object in this emulator that is not a host handle and that
/// more than one descriptor can name, so it is where the descriptor model shows
/// what it assumed. What it assumes is that a descriptor is a tag and the object
/// lives in a table the process owns: the tag is `Stream`, the table is this
/// vector, and a pipe being one object with two tags costs nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pipe {
    /// The bytes written and not yet read.
    pub buffer: Vec<u8>,
    /// How many read ends are open. Zero means nobody can read: a write is EPIPE.
    pub readers: usize,
    /// How many write ends are open. Zero means end of file to a reader.
    pub writers: usize,
}

/// The largest a pipe's buffer grows before a write has to wait.
///
/// A kernel's default pipe holds 64 KiB, and a write that would go past it waits
/// for a reader. This emulator has one thread, so it cannot wait; it answers
/// EAGAIN instead, and says so.
pub const PIPE_CAPACITY: usize = 64 * 1024;

/// One end of a socket.
///
/// What this end holds is what was written *at* it, waiting for the other end to
/// read it: a write here appends to this queue, and a read here drains the peer's.
/// That is the whole of the pair's plumbing, and it is why neither end needs to
/// know what the other one is.
#[derive(Debug)]
pub struct Socket {
    /// What this end is: one end of a pair in this run, or a handle the host owns.
    pub kind: SocketKind,
    /// Bytes written at this end and not yet read at the other. Only a pair uses
    /// it: a host socket's bytes sit in the host's buffer and this engine keeps no
    /// copy of them.
    pub outbound: Vec<u8>,
    /// Whether this end is still open. A closed end is what its peer reads as end
    /// of file once the bytes already sent are gone.
    pub open: bool,
}

/// What kind of socket an end is.
#[derive(Debug)]
pub enum SocketKind {
    /// One end of a pair whose other end is in this run, by index into the table.
    Pair { peer: usize },
    /// A stream socket whose peer is the host.
    Host(HostStream),
}

/// A socket the host holds.
///
/// `std` has no unbound socket, so a descriptor made by `socket()` owns only its
/// declaration and the host handle appears when there is something to point it at.
/// That is the one place this model differs from the file model, where `open` is
/// what creates the object.
#[derive(Debug)]
pub enum HostStream {
    /// Declared by `socket()` and not yet connected: it owns its family and
    /// nothing else.
    Declared {
        /// The address family the guest asked for.
        family: u16,
    },
    /// Connected to the host, and non-blocking from the moment it exists.
    Connected(std::net::TcpStream),
    /// A connect that answered `EINPROGRESS`: the handshake is running, and
    /// `getsockopt(SO_ERROR)` is what says how it ended.
    Connecting(std::net::TcpStream),
    /// Bound and listening, non-blocking from the moment it exists.
    ///
    /// A kernel's `bind` does not listen; this one does, because `std` has no way to
    /// bind without listening. `listen` afterwards is answered as the no-op it is
    /// here, and the backlog is the host's.
    Listener(std::net::TcpListener),
}

/// The largest a socket's queue grows before a write has to wait.
///
/// The same number as a pipe's, for the same reason: a host socket buffer has a
/// size, a write past it waits for a reader, and this emulator cannot wait.
pub const SOCKET_CAPACITY: usize = 64 * 1024;

/// One entry of a directory, as the listing had it when the directory was opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    /// The name, without a path and without a trailing slash.
    pub name: String,
    /// The inode the host reports for it.
    pub ino: u64,
    /// The `d_type` a `getdents64` record carries: a file, a directory, or
    /// "unknown" when the host would not say.
    pub kind: u8,
}

/// An open directory: where it is, and how far the guest has read into it.
///
/// The listing is live. Every `getdents64` reads the host directory again and
/// starts after the last name this descriptor handed out, so a file created after
/// the open appears and one removed stops appearing - which is what a kernel does
/// and what a program that lists a directory it is writing to expects. The cost is
/// a host call per read, and the position is a name rather than an index so that
/// an entry appearing or disappearing does not make the guest skip one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenDir {
    /// The guest path it was opened on.
    pub path: String,
    /// The host directory it names, for the listing each call takes.
    pub host: std::path::PathBuf,
    /// How far into the sorted listing this descriptor has read, in bytes: the
    /// offset of the next record, which is the number `getdents64` reports as
    /// `d_off`. The listing is read from the host on every call, so this is a
    /// position in the listing as it is now rather than a cookie from the past - a
    /// directory that changed under the guest can move the entry a saved position
    /// lands on, and that is the price of a live listing.
    pub position: u64,
}

/// What kind of thing a `stat` describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatKind {
    /// A stream this process collects, which a kernel would call a character
    /// device.
    Char,
    /// A regular file.
    File,
    /// A directory.
    Dir,
    /// A socket.
    Socket,
}

/// The `d_type` values a `getdents64` record carries.
pub const DT_UNKNOWN: u8 = 0;
pub const DT_FIFO: u8 = 1;
pub const DT_CHR: u8 = 2;
pub const DT_DIR: u8 = 4;
pub const DT_BLK: u8 = 6;
pub const DT_REG: u8 = 8;
pub const DT_LNK: u8 = 10;
pub const DT_SOCK: u8 = 12;

/// The fixed part of a `linux_dirent64` record: `d_ino`, `d_off`, `d_reclen`,
/// `d_type`, and then the name, NUL-terminated and padded so the record's length
/// is a multiple of eight.
pub const DIRENT64_INO: u64 = 0;
pub const DIRENT64_OFF: u64 = 8;
pub const DIRENT64_RECLEN: u64 = 16;
pub const DIRENT64_TYPE: u64 = 18;
pub const DIRENT64_NAME: u64 = 19;

/// One file the guest has open.
///
/// The offset is the guest's, not the host's: a guest that seeks is answered from
/// here, and a read or a write moves it. The path is the guest's own spelling of
/// the name it opened, kept for the report and for `fstat`, which is all this
/// emulator has to say about where a descriptor came from.
#[derive(Debug)]
pub struct OpenFile {
    /// The host file behind the descriptor.
    pub file: std::fs::File,
    /// The guest path it was opened on.
    pub path: String,
    /// Whether the guest asked for it to be writable.
    pub writable: bool,
    /// Whether every write goes to the end.
    pub append: bool,
    /// The guest's offset in the file.
    pub offset: u64,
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
    /// Descriptors opened with `O_CLOEXEC`, or marked with `fcntl(F_SETFD)`.
    ///
    /// Kept beside the table rather than in it because it is not part of what a
    /// descriptor names: it is a rule about the next exec, and an exec is the only
    /// thing that reads it.
    close_on_exec: Vec<u64>,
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
            close_on_exec: Vec::new(),
        }
    }

    /// The stream a descriptor is open on, or `None` when it is not open.
    #[must_use]
    pub fn stream(&self, descriptor: u64) -> Option<Stream> {
        usize::try_from(descriptor)
            .ok()
            .and_then(|index| self.slots.get(index).copied().flatten())
    }

    /// Every stream a descriptor names, in descriptor order.
    ///
    /// A fork copies the table and a `dup` copies an entry, and both add a holder of
    /// whatever the stream is; this is what lets the copy count itself.
    pub fn streams(&self) -> impl Iterator<Item = Stream> + '_ {
        self.slots.iter().flatten().copied()
    }

    /// Close a descriptor. `true` when a slot was open there.
    pub fn close(&mut self, descriptor: u64) -> bool {
        self.close_on_exec.retain(|marked| *marked != descriptor);
        let Some(slot) = usize::try_from(descriptor)
            .ok()
            .and_then(|index| self.slots.get_mut(index))
        else {
            return false;
        };
        slot.take().is_some()
    }

    /// Mark a descriptor to be closed by the next exec.
    pub fn mark_close_on_exec(&mut self, descriptor: u64) {
        if !self.close_on_exec.contains(&descriptor) {
            self.close_on_exec.push(descriptor);
        }
    }

    /// Take the mark off a descriptor, which is `fcntl(F_SETFD)` with no flag.
    pub fn clear_close_on_exec(&mut self, descriptor: u64) {
        self.close_on_exec.retain(|marked| *marked != descriptor);
    }

    /// Whether the descriptor would be closed by an exec.
    #[must_use]
    pub fn is_close_on_exec(&self, descriptor: u64) -> bool {
        self.close_on_exec.contains(&descriptor)
    }

    /// Put `stream` in the lowest free slot at or above `minimum`.
    pub fn insert(&mut self, stream: Stream, minimum: u64) -> Option<u64> {
        let start = usize::try_from(minimum).ok()?;
        while self.slots.len() < start + 1 {
            self.slots.push(None);
        }
        // A table with no free slot at or above `minimum` grows by one, which is
        // what the kernel does: the new descriptor is the old length.
        let index = self
            .slots
            .iter()
            .skip(start)
            .position(Option::is_none)
            .map_or(self.slots.len(), |free| free + start);
        while self.slots.len() <= index {
            self.slots.push(None);
        }
        self.slots[index] = Some(stream);
        Some(index as u64)
    }

    /// Put `stream` in exactly this slot, closing whatever was there.
    pub fn install(&mut self, descriptor: u64, stream: Stream) -> bool {
        let Ok(index) = usize::try_from(descriptor) else {
            return false;
        };
        while self.slots.len() <= index {
            self.slots.push(None);
        }
        self.slots[index] = Some(stream);
        true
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
            // Nothing reads a null descriptor and nothing is kept from one.
            // A file's bytes went to the file, not here.
            Stream::Input | Stream::Null | Stream::File(_) | Stream::Dir(_) => {}
            // A pipe's bytes went into the pipe, and a socket's into its queue.
            Stream::Pipe { .. } | Stream::Socket(_) => {}
        }
    }
}

/// What answering a call produces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// The call ends the process with this status.
    Exit(u8),
    /// The call returns this value in `X0` and the guest continues.
    Return(u64),
    /// The call asks for a second process: the child the run has to make.
    ///
    /// `fork` returns twice in a kernel and once here. The emulator makes the child,
    /// runs it, and answers the parent with the pid it chose; the child's own copy of
    /// the registers starts with zero in `X0`, which is how a program tells which
    /// side it is.
    Fork,
    /// The call asks for another image to run in this process's place.
    ///
    /// A successful `execve` does not return, so there is no value to put in
    /// `X0`: what it does is replace what is running. The emulator cannot replace
    /// it from inside the table that answers calls, so the call comes back as a
    /// request and [`crate::exec`] makes the exchange. What the process keeps
    /// across an exec - its descriptors, its root, its working directory, what it
    /// has written - is not in the request, because the process is the thing that
    /// keeps it.
    Exec(ExecRequest),
}

/// What an `execve` asked for, once the emulator has checked it can be run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecRequest {
    /// The path as the guest wrote it.
    pub guest_path: String,
    /// Where that path is under the guest's root.
    pub host_path: std::path::PathBuf,
    /// The image's bytes, with an AArch64 ELF header checked for.
    pub image: Vec<u8>,
    /// The guest's `argv`, each string without its terminating NUL.
    pub argv: Vec<Vec<u8>>,
    /// The guest's `envp`, the same way.
    pub envp: Vec<Vec<u8>>,
}

/// A call the emulator does not answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unanswered {
    /// The number the guest asked for.
    pub number: u64,
    /// What the call asked for, when the number alone would send the next reader
    /// back for another run: an `openat` refused for its path says which path.
    pub detail: Option<String>,
}

/// The process a run belongs to: its descriptors, what it wrote, and the memory
/// it asked for beyond the image.
///
/// The heap grows up from the first page after the image, which is where a kernel
/// puts it, and an anonymous mapping grows down from the page below the thread
/// block, which is where a kernel puts those too. Neither can take memory the
/// other holds, because they grow towards each other from two ends.
/// A process this one forked.
///
/// A child that has exited but has not been waited for is a zombie: its status is
/// here and `wait4` is the only thing that takes it away. A second wait for the same
/// pid is `ECHILD`, which is the difference between a zombie and a child that never
/// died.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Child {
    /// The pid the parent was given.
    pub pid: u64,
    /// The status it exited with, or `None` when its run did not end in an exit.
    pub status: Option<u8>,
    /// Whether a `wait4` has taken the status away.
    pub reaped: bool,
}

/// What the descriptors point at: the files, directories and pipes a process holds.
///
/// One of these can be shared by more than one process after a fork, which is why
/// it lives behind an `Rc<RefCell<..>>` rather than in the process.
#[derive(Debug, Default)]
struct Objects {
    files: Vec<Option<OpenFile>>,
    dirs: Vec<Option<OpenDir>>,
    pipes: Vec<Option<Pipe>>,
    sockets: Vec<Option<Socket>>,
}

#[derive(Debug)]
pub struct Process {
    /// The process's descriptors.
    pub descriptors: FileDescriptors,
    /// What the guest has written so far.
    pub io: StandardIo,
    /// Pages the guest made inaccessible, and the bytes they held.
    pub inaccessible: Inaccessible,
    /// The objects the descriptors name, indexed by the tag in the stream.
    ///
    /// Shared with a forked child rather than copied, which is what a kernel does
    /// with the file descriptions behind a descriptor table: a parent and child
    /// writing to one pipe write to one pipe, and a read in one of them moves the
    /// offset the other sees. The table itself is copied, so a descriptor one
    /// process closes is still open in the other.
    objects: Rc<RefCell<Objects>>,
    /// The directory the guest's paths resolve under, canonical, when one was given.
    root: Option<std::path::PathBuf>,
    /// The guest's working directory, as a path inside the root. It starts at
    /// `/`, which is the root itself.
    cwd: String,
    /// First address of the heap.
    heap_start: u64,
    /// The current program break: the first byte past the heap.
    heap_end: u64,
    /// The next address an anonymous mapping may take, growing down.
    mapping_top: u64,
    /// The pid `getpid` answers with.
    ///
    /// The emulator runs one guest process and numbers it 1, because the fork path
    /// already numbers its children from 2 upwards; a guest that prints its pid
    /// therefore sees a number that is consistent with the pids its own forks are
    /// given, which a host pid would not be.
    pub pid: u64,
    /// The pid `getppid` answers with: the process that forked this one, or 0 for
    /// the one the emulator started, which has no parent inside the guest.
    pub parent_pid: u64,
    /// The blocked-signal mask, as the guest set it. Nothing is ever delivered,
    /// so this is bookkeeping and says so.
    sigprocmask: u64,
    /// The name `prctl(PR_SET_NAME)` gave this process, which
    /// `prctl(PR_GET_NAME)` reads back.
    ///
    /// Stored because a setter that answers 0 and keeps nothing leaves the
    /// getter with nothing to say, and `EINVAL` for a getter the emulator could
    /// answer reads as correct behaviour rather than as a gap. Sixteen bytes,
    /// NUL padded: the kernel's limit for this call.
    name: [u8; 16],
    /// The processes this one forked, in the order it forked them.
    children: Vec<Child>,
    /// Things the run should say out loud when it ends: a capability it was not
    /// granted and a call that was refused because of it.
    ///
    /// A refusal that only reaches the guest as an errno leaves the next person
    /// deciding whether the engine is broken. This is where the engine says what it
    /// did and why, once per capability rather than once per call.
    notes: Vec<String>,
    /// What this process is allowed to do.
    ///
    /// Deny by default: a run that wants the network says so where it starts. A
    /// socket is the first capability here that leaves the directory the run was
    /// given, and `socket` and `socketpair` answer `EACCES` by name when it is not
    /// granted.
    permissions: Permissions,
}

impl Process {
    /// A process for an address space whose image ends at `image_end`.
    #[must_use]
    pub fn new(image_end: u64, mapping_top: u64) -> Self {
        let pid = 1;
        let parent_pid = 0;
        let heap_start = image_end.div_ceil(PAGE_SIZE) * PAGE_SIZE;
        Self {
            descriptors: FileDescriptors::standard(),
            io: StandardIo::default(),
            inaccessible: Inaccessible::default(),
            objects: Rc::new(RefCell::new(Objects::default())),
            root: None,
            cwd: "/".to_owned(),
            heap_start,
            heap_end: heap_start,
            mapping_top: mapping_top / PAGE_SIZE * PAGE_SIZE,
            sigprocmask: 0,
            pid,
            parent_pid,
            name: *b"maabar\0\0\0\0\0\0\0\0\0\0",
            children: Vec::new(),
            notes: Vec::new(),
            permissions: Permissions::default(),
        }
    }

    /// Record a line the run should print when it ends, once.
    pub fn note_once(&mut self, line: &str) {
        if !self.notes.iter().any(|note| note == line) {
            self.notes.push(line.to_owned());
        }
    }

    /// The lines this run should print when it ends.
    #[must_use]
    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    /// Say what this process is allowed to do.
    pub fn set_permissions(&mut self, permissions: Permissions) {
        self.permissions = permissions;
    }

    /// What this process is allowed to do.
    #[must_use]
    pub fn permissions(&self) -> Permissions {
        self.permissions
    }

    /// Close every descriptor marked close-on-exec, the way an exec does.
    ///
    /// Returns the descriptors that were open and are now closed. A mark on a
    /// descriptor that was already closed is dropped without a word, because a
    /// descriptor number carries nothing once it is closed.
    pub fn close_on_exec(&mut self) -> Vec<u64> {
        let marked = std::mem::take(&mut self.descriptors.close_on_exec);
        let mut closed = Vec::new();
        for descriptor in marked {
            let Some(stream) = self.descriptors.stream(descriptor) else {
                continue;
            };
            self.descriptors.close(descriptor);
            self.release(stream);
            closed.push(descriptor);
        }
        closed
    }

    /// Point the process at a new image: the heap starts after its last byte and
    /// the mappings grow down from below its thread block.
    ///
    /// Everything a process keeps across an `exec` - the descriptors, the root,
    /// the working directory and what it has written - is left alone. That is the
    /// whole difference between a new process and a new image.
    pub fn reset_for_image(&mut self, image_end: u64, mapping_top: u64) {
        self.heap_start = image_end.div_ceil(PAGE_SIZE) * PAGE_SIZE;
        self.heap_end = self.heap_start;
        self.mapping_top = mapping_top / PAGE_SIZE * PAGE_SIZE;
    }

    /// Give the process a directory its guest paths resolve under.
    ///
    /// The root is canonicalised once, here, because every later check compares a
    /// path against it and a root that moves under those comparisons is not a
    /// root. No root means no files: the guest keeps its three streams and
    /// `/dev/null`, and every other path is refused by name.
    pub fn set_root(&mut self, root: Option<std::path::PathBuf>) {
        self.root = root.and_then(|root| root.canonicalize().ok());
    }

    /// The root the guest's paths resolve under.
    #[must_use]
    pub fn root(&self) -> Option<&std::path::Path> {
        self.root.as_deref()
    }

    /// The guest's working directory, as a path inside the root.
    #[must_use]
    pub fn working_directory(&self) -> &str {
        &self.cwd
    }

    /// Set the working directory, already resolved and checked.
    fn set_working_directory(&mut self, directory: String) {
        self.cwd = directory;
    }

    /// Put an open file in a descriptor slot, and answer with the descriptor.
    fn open_file(&mut self, file: OpenFile) -> Option<u64> {
        let index = {
            let mut objects = self.objects.borrow_mut();
            match objects.files.iter().position(Option::is_none) {
                Some(index) => {
                    objects.files[index] = Some(file);
                    index
                }
                None => {
                    objects.files.push(Some(file));
                    objects.files.len() - 1
                }
            }
        };
        self.descriptors.insert(Stream::File(index), 3)
    }

    /// Put an open directory in a descriptor slot, and answer with the descriptor.
    fn open_dir(&mut self, dir: OpenDir) -> Option<u64> {
        let index = {
            let mut objects = self.objects.borrow_mut();
            match objects.dirs.iter().position(Option::is_none) {
                Some(index) => {
                    objects.dirs[index] = Some(dir);
                    index
                }
                None => {
                    objects.dirs.push(Some(dir));
                    objects.dirs.len() - 1
                }
            }
        };
        self.descriptors.insert(Stream::Dir(index), 3)
    }

    /// Make a pipe, and answer with its read end and its write end, in that
    /// order, in the lowest free slots.
    fn make_pipe(&mut self) -> Option<(u64, u64)> {
        let pipe = Pipe {
            buffer: Vec::new(),
            readers: 1,
            writers: 1,
        };
        let index = {
            let mut objects = self.objects.borrow_mut();
            match objects.pipes.iter().position(Option::is_none) {
                Some(index) => {
                    objects.pipes[index] = Some(pipe);
                    index
                }
                None => {
                    objects.pipes.push(Some(pipe));
                    objects.pipes.len() - 1
                }
            }
        };
        let read = self.descriptors.insert(
            Stream::Pipe {
                index,
                end: PipeEnd::Read,
            },
            3,
        )?;
        let write = self.descriptors.insert(
            Stream::Pipe {
                index,
                end: PipeEnd::Write,
            },
            3,
        )?;
        Some((read, write))
    }

    /// Declare a stream socket whose peer will be the host, and answer with the
    /// descriptor.
    ///
    /// The descriptor owns its declaration and nothing else until something gives
    /// it a host handle, which is what `connect` does for a stream.
    fn make_host_socket(&mut self, family: u16) -> Option<u64> {
        let index = {
            let mut objects = self.objects.borrow_mut();
            let index = match objects.sockets.iter().position(Option::is_none) {
                Some(index) => index,
                None => {
                    objects.sockets.push(None);
                    objects.sockets.len() - 1
                }
            };
            objects.sockets[index] = Some(Socket {
                kind: SocketKind::Host(HostStream::Declared { family }),
                outbound: Vec::new(),
                open: true,
            });
            index
        };
        self.descriptors.insert(Stream::Socket(index), 3)
    }

    /// Put a connected host stream in a descriptor slot, and answer with it.
    fn add_host_stream(&mut self, stream: std::net::TcpStream) -> Option<u64> {
        let index = {
            let mut objects = self.objects.borrow_mut();
            let index = match objects.sockets.iter().position(Option::is_none) {
                Some(index) => index,
                None => {
                    objects.sockets.push(None);
                    objects.sockets.len() - 1
                }
            };
            objects.sockets[index] = Some(Socket {
                kind: SocketKind::Host(HostStream::Connected(stream)),
                outbound: Vec::new(),
                open: true,
            });
            index
        };
        self.descriptors.insert(Stream::Socket(index), 3)
    }

    /// Make a pair of connected sockets, and answer with the two descriptors in
    /// the lowest free slots.
    ///
    /// Both ends are in this run, so the engine owns the bytes and there is no host
    /// handle anywhere: the queue one end writes into is the one the other end
    /// reads from. That is what makes an `AF_UNIX` pair the step that proves the
    /// descriptor model before a socket points at anything outside the run.
    fn make_socket_pair(&mut self) -> Option<(u64, u64)> {
        let (first, second) = {
            let mut objects = self.objects.borrow_mut();
            let mut slot = || {
                let index = match objects.sockets.iter().position(Option::is_none) {
                    Some(index) => index,
                    None => {
                        objects.sockets.push(None);
                        objects.sockets.len() - 1
                    }
                };
                objects.sockets[index] = Some(Socket {
                    kind: SocketKind::Pair { peer: 0 },
                    outbound: Vec::new(),
                    open: true,
                });
                index
            };
            let first = slot();
            let second = slot();
            for (index, peer) in [(first, second), (second, first)] {
                objects.sockets[index].as_mut().expect("just made").kind =
                    SocketKind::Pair { peer };
            }
            (first, second)
        };
        let first_descriptor = self.descriptors.insert(Stream::Socket(first), 3)?;
        let second_descriptor = self.descriptors.insert(Stream::Socket(second), 3)?;
        Some((first_descriptor, second_descriptor))
    }

    /// The socket a descriptor names, if it is still open.
    fn socket(&self, index: usize) -> Option<Ref<'_, Socket>> {
        let objects = self.objects.borrow();
        if objects.sockets.get(index).is_none_or(Option::is_none) {
            return None;
        }
        Some(Ref::map(objects, |objects| {
            objects.sockets[index].as_ref().expect("checked above")
        }))
    }

    /// Write at one end of a socket: the count, or a negative errno.
    ///
    /// A socket whose peer has closed is `EPIPE`, which is what a kernel answers
    /// once SIGPIPE is ignored - and this emulator delivers no signals, so the
    /// errno is the whole answer.
    fn socket_write(&mut self, index: usize, bytes: &[u8]) -> u64 {
        let mut objects = self.objects.borrow_mut();
        let Some(Some(end)) = objects.sockets.get(index) else {
            return negated(EBADF);
        };
        if !end.open {
            return negated(EBADF);
        }
        let peer = match end.kind {
            SocketKind::Pair { peer } => peer,
            SocketKind::Host(_) => {
                let Some(Socket {
                    kind: SocketKind::Host(HostStream::Connected(stream)),
                    ..
                }) = objects.sockets[index].as_mut()
                else {
                    // A connect still running has nowhere to write yet, and a
                    // declared socket has nothing at all: both answer the way a
                    // non-blocking socket does rather than inventing an error.
                    return negated(EAGAIN);
                };
                return match std::io::Write::write(stream, bytes) {
                    Ok(written) => written as u64,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => negated(EAGAIN),
                    Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => negated(EPIPE),
                    Err(error) => errno_of(&error),
                };
            }
        };
        let peer_open = objects
            .sockets
            .get(peer)
            .and_then(Option::as_ref)
            .is_some_and(|socket| socket.open);
        if !peer_open {
            return negated(EPIPE);
        }
        let Some(end) = objects.sockets[index].as_mut() else {
            return negated(EBADF);
        };
        if end.outbound.len() + bytes.len() > SOCKET_CAPACITY {
            // A kernel waits for the reader. There is no other thread here to be
            // the reader, so waiting would hang the run.
            return negated(EAGAIN);
        }
        end.outbound.extend_from_slice(bytes);
        bytes.len() as u64
    }

    /// Read at one end of a socket: the bytes, `Ok(None)` at end of file, or the
    /// errno a call answers with.
    fn socket_read(&mut self, index: usize, count: usize) -> Result<Option<Vec<u8>>, u64> {
        let mut objects = self.objects.borrow_mut();
        let Some(Some(end)) = objects.sockets.get(index) else {
            return Err(negated(EBADF));
        };
        if !end.open {
            return Err(negated(EBADF));
        }
        let peer = match end.kind {
            SocketKind::Pair { peer } => peer,
            SocketKind::Host(_) => {
                let Some(Socket {
                    kind: SocketKind::Host(HostStream::Connected(stream)),
                    ..
                }) = objects
                    .sockets
                    .get_mut(index)
                    .and_then(|slot| slot.as_mut())
                else {
                    // A connect still running has nothing to read yet.
                    return Err(negated(EAGAIN));
                };
                let mut chunk = vec![0u8; count];
                return match std::io::Read::read(stream, &mut chunk) {
                    Ok(0) => Ok(None),
                    Ok(read) => {
                        chunk.truncate(read);
                        Ok(Some(chunk))
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        Err(negated(EAGAIN))
                    }
                    Err(error) => Err(errno_of(&error)),
                };
            }
        };
        let Some(Some(other)) = objects.sockets.get(peer) else {
            return Ok(None);
        };
        if other.outbound.is_empty() {
            return if other.open {
                Err(negated(EAGAIN))
            } else {
                Ok(None)
            };
        }
        let take = count.min(other.outbound.len());
        let Some(Some(other)) = objects.sockets.get_mut(peer) else {
            return Ok(None);
        };
        Ok(Some(other.outbound.drain(..take).collect()))
    }

    /// The pipe a descriptor names, if it is still open.
    ///
    /// The borrow lives as long as the returned guard, so a caller must not reach
    /// for another object while it holds one. Nothing here does: each caller takes
    /// one object, does one thing with it, and drops it.
    fn pipe_mut(&self, index: usize) -> Option<RefMut<'_, Pipe>> {
        let objects = self.objects.borrow_mut();
        if objects.pipes.get(index).is_none_or(Option::is_none) {
            return None;
        }
        Some(RefMut::map(objects, |objects| {
            objects.pipes[index].as_mut().expect("checked above")
        }))
    }

    /// The pipe a descriptor names, for reading its facts.
    fn pipe(&self, index: usize) -> Option<Ref<'_, Pipe>> {
        let objects = self.objects.borrow();
        if objects.pipes.get(index).is_none_or(Option::is_none) {
            return None;
        }
        Some(Ref::map(objects, |objects| {
            objects.pipes[index].as_ref().expect("checked above")
        }))
    }

    /// The open directory a descriptor names, if it is still open.
    fn dir_mut(&self, index: usize) -> Option<RefMut<'_, OpenDir>> {
        let objects = self.objects.borrow_mut();
        if objects.dirs.get(index).is_none_or(Option::is_none) {
            return None;
        }
        Some(RefMut::map(objects, |objects| {
            objects.dirs[index].as_mut().expect("checked above")
        }))
    }

    /// The open directory a descriptor names, for reading its facts.
    fn dir(&self, index: usize) -> Option<Ref<'_, OpenDir>> {
        let objects = self.objects.borrow();
        if objects.dirs.get(index).is_none_or(Option::is_none) {
            return None;
        }
        Some(Ref::map(objects, |objects| {
            objects.dirs[index].as_ref().expect("checked above")
        }))
    }

    /// The open file a descriptor names, if it is still open.
    fn file_mut(&self, index: usize) -> Option<RefMut<'_, OpenFile>> {
        let objects = self.objects.borrow_mut();
        if objects.files.get(index).is_none_or(Option::is_none) {
            return None;
        }
        Some(RefMut::map(objects, |objects| {
            objects.files[index].as_mut().expect("checked above")
        }))
    }

    /// The open file a descriptor names, for reading its facts.
    fn file(&self, index: usize) -> Option<Ref<'_, OpenFile>> {
        let objects = self.objects.borrow();
        if objects.files.get(index).is_none_or(Option::is_none) {
            return None;
        }
        Some(Ref::map(objects, |objects| {
            objects.files[index].as_ref().expect("checked above")
        }))
    }

    /// Drop what a stream held, which is what closing a descriptor does.
    /// Count one more descriptor holding `stream`.
    ///
    /// A pipe's reader and writer counts are what say whether the other side is still
    /// there: `write` answers `EPIPE` when no reader is left, `read` answers end of file
    /// when no writer is, and `ppoll` reports `POLLHUP` off the same numbers. So every
    /// descriptor that comes to hold a pipe end has to be counted, not only the two that
    /// `pipe2` made - a `dup` adds one, and a fork's copy of the table adds one for every
    /// end the child inherits. Without that the counts only ever fall, and a child that
    /// closes its own copy of the read end tells the parent's write that nobody is
    /// reading.
    fn acquire(&mut self, stream: Stream) {
        if let Stream::Pipe { index, end } = stream {
            let mut objects = self.objects.borrow_mut();
            if let Some(Some(pipe)) = objects.pipes.get_mut(index) {
                match end {
                    PipeEnd::Read => pipe.readers += 1,
                    PipeEnd::Write => pipe.writers += 1,
                }
            }
        }
    }

    fn release(&mut self, stream: Stream) {
        let mut objects = self.objects.borrow_mut();
        match stream {
            Stream::File(index) => {
                if let Some(slot) = objects.files.get_mut(index) {
                    *slot = None;
                }
            }
            Stream::Dir(index) => {
                if let Some(slot) = objects.dirs.get_mut(index) {
                    *slot = None;
                }
            }
            Stream::Pipe { index, end } => {
                if let Some(Some(pipe)) = objects.pipes.get_mut(index) {
                    match end {
                        PipeEnd::Read => pipe.readers = pipe.readers.saturating_sub(1),
                        PipeEnd::Write => pipe.writers = pipe.writers.saturating_sub(1),
                    }
                    // The last end closed takes the buffer with it.
                    if pipe.readers == 0 && pipe.writers == 0 {
                        objects.pipes[index] = None;
                    }
                }
            }
            Stream::Socket(index) => {
                let peer = objects
                    .sockets
                    .get_mut(index)
                    .and_then(|slot| slot.as_mut())
                    .and_then(|socket| {
                        socket.open = false;
                        match socket.kind {
                            SocketKind::Pair { peer } => Some(peer),
                            SocketKind::Host(_) => None,
                        }
                    });
                // The last end closed takes the pair with it, and with it the bytes
                // nobody can read.
                let both_closed = peer
                    .and_then(|peer| objects.sockets.get(peer))
                    .and_then(Option::as_ref)
                    .is_some_and(|other| !other.open);
                if let Some(peer) = peer
                    && both_closed
                {
                    objects.sockets[index] = None;
                    objects.sockets[peer] = None;
                }
            }
            Stream::Input | Stream::Output | Stream::Error | Stream::Null => {}
        }
    }

    /// How many pipe slots the objects hold, open or not. For the tests that read
    /// the table's shape rather than what it names.
    #[cfg(test)]
    fn pipe_count(&self) -> usize {
        self.objects.borrow().pipes.len()
    }

    /// Whether every pipe slot is empty, which is what closing both ends of the
    /// only pipe leaves behind.
    #[cfg(test)]
    fn no_pipes(&self) -> bool {
        self.objects.borrow().pipes.iter().all(Option::is_none)
    }

    /// Record a child this process forked, before it runs.
    pub fn add_child(&mut self, pid: u64) {
        self.children.push(Child {
            pid,
            status: None,
            reaped: false,
        });
    }

    /// Record what a child exited with.
    pub fn set_child_status(&mut self, pid: u64, status: Option<u8>) {
        if let Some(child) = self.children.iter_mut().find(|child| child.pid == pid) {
            child.status = status;
        }
    }

    /// Take a child's status away, which is what a wait does.
    fn reap(&mut self, index: usize) {
        if let Some(child) = self.children.get_mut(index) {
            child.reaped = true;
        }
    }

    /// The children this process forked, in order.
    #[must_use]
    pub fn children(&self) -> &[Child] {
        &self.children
    }

    /// A copy of this process for a forked child: its own descriptor table, and
    /// the objects behind it shared with the parent.
    ///
    /// Everything a fork gives the child is copied - the table, the root, the
    /// working directory, the heap and the mapping top - except the objects, which
    /// are what a kernel shares, and the output, which is the run's rather than the
    /// process's.
    #[must_use]
    pub fn forked(&self, pid: u64) -> Self {
        let mut child = Self {
            descriptors: self.descriptors.clone(),
            io: StandardIo::default(),
            inaccessible: self.inaccessible.clone(),
            objects: Rc::clone(&self.objects),
            root: self.root.clone(),
            cwd: self.cwd.clone(),
            heap_start: self.heap_start,
            heap_end: self.heap_end,
            mapping_top: self.mapping_top,
            sigprocmask: self.sigprocmask,
            // The pid the parent was told, and the parent's own as the child's
            // parent: a child that asks who its parent is gets the process that
            // forked it, which is what a kernel answers.
            pid,
            parent_pid: self.pid,
            // The name is inherited, as it is across a fork: a child is the same
            // program until it says otherwise.
            name: self.name,
            // A child starts with no children of its own: the parent's are its
            // siblings, not its.
            children: Vec::new(),
            // The run's setting, not the process's: a fork does not give a child a
            // capability its parent did not have.
            permissions: self.permissions,
            notes: self.notes.clone(),
        };
        // The child holds its own copy of every descriptor, so every pipe end it
        // inherits is counted again: a child that closes its copy is one holder fewer,
        // not the last one.
        for stream in child.descriptors.streams().collect::<Vec<_>>() {
            child.acquire(stream);
        }
        child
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

/// Pages the guest has made inaccessible, and the bytes they held.
///
/// The engine's guest memory is a plain byte region with no page protection, so
/// a page it holds cannot refuse a store. The only way to make an access fault
/// is to take the page out of it: the address becomes a hole, and the engine
/// faults at the guest's own load or store with the guest's own address, which
/// is what a kernel does with a guard page.
///
/// The bytes are kept, because a page protected and unprotected again still
/// holds what the guest wrote. They are the guest's memory, held out of the
/// engine while the page is inaccessible, not a copy for the emulator's use.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Inaccessible {
    pages: Vec<ReservedPage>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ReservedPage {
    base: u64,
    bytes: Vec<u8>,
}

impl Inaccessible {
    /// Whether the page at `base` is one this process reserved.
    #[must_use]
    pub fn contains(&self, base: u64) -> bool {
        self.pages.iter().any(|page| page.base == base)
    }

    /// How many pages are reserved.
    #[must_use]
    pub fn len(&self) -> usize {
        self.pages.len()
    }

    /// Whether nothing is reserved.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }

    /// Reserve `length` bytes from `base`, holding zeros: what an `mmap` with
    /// `PROT_NONE` leaves behind, since a fresh anonymous page holds zeros.
    fn reserve(&mut self, base: u64, length: u64) {
        let mut page = base;
        while page < base + length {
            self.insert(page, vec![0; PAGE_SIZE as usize]);
            page += PAGE_SIZE;
        }
    }

    /// Reserve the page at `base`, holding `bytes`.
    fn insert(&mut self, base: u64, bytes: Vec<u8>) {
        match self.pages.binary_search_by_key(&base, |page| page.base) {
            Ok(index) => self.pages[index].bytes = bytes,
            Err(index) => self.pages.insert(index, ReservedPage { base, bytes }),
        }
    }

    /// Forget the page at `base`, and hand back the bytes it held.
    fn take(&mut self, base: u64) -> Option<Vec<u8>> {
        let index = self
            .pages
            .binary_search_by_key(&base, |page| page.base)
            .ok()?;
        Some(self.pages.remove(index).bytes)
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
    let unanswered = Err(Unanswered {
        number,
        detail: None,
    });
    match number {
        SYS_EXIT | SYS_EXIT_GROUP => Ok(Answer::Exit((arguments[0] & 0xff) as u8)),
        SYS_WRITE => Ok(Answer::Return(write(arguments, memory, process))),
        SYS_WRITEV => Ok(Answer::Return(writev(arguments, memory, process))),
        SYS_SENDFILE => Ok(Answer::Return(sendfile(arguments, memory, process))),
        SYS_IOCTL => Ok(Answer::Return(ioctl(arguments, process))),
        SYS_GETCWD => Ok(Answer::Return(getcwd(arguments, memory, process))),
        SYS_DUP => Ok(Answer::Return(dup(arguments, process, 0))),
        SYS_DUP3 => Ok(Answer::Return(dup3(arguments, process))),
        SYS_FCNTL => fcntl(arguments, process).map(Answer::Return),
        SYS_CLOSE => Ok(Answer::Return(close(arguments, process))),
        SYS_READ => Ok(Answer::Return(read(arguments, memory, process))),
        SYS_NEWFSTATAT => Ok(Answer::Return(newfstatat(arguments, memory, process))),
        SYS_STATFS => Ok(Answer::Return(statfs(arguments, memory, process))),
        SYS_FSTATFS => fstatfs(arguments, memory, process).map(Answer::Return),
        SYS_FSTAT => Ok(Answer::Return(fstat(arguments, memory, process))),
        SYS_CLOCK_GETTIME => Ok(Answer::Return(clock_gettime(arguments, memory))),
        SYS_RT_SIGPROCMASK => Ok(Answer::Return(rt_sigprocmask(arguments, memory, process))),
        SYS_OPENAT => openat(arguments, memory, process).map(Answer::Return),
        SYS_LSEEK => Ok(Answer::Return(lseek(arguments, process))),
        SYS_GETDENTS64 => Ok(Answer::Return(getdents64(arguments, memory, process))),
        SYS_MKDIRAT => Ok(Answer::Return(mkdirat(arguments, memory, process))),
        SYS_UNLINKAT => Ok(Answer::Return(unlinkat(arguments, memory, process))),
        SYS_LINKAT => Ok(Answer::Return(linkat(arguments, memory, process))),
        SYS_FACCESSAT => Ok(Answer::Return(faccessat(arguments, memory, process))),
        SYS_RENAMEAT => Ok(Answer::Return(renameat(arguments, memory, process))),
        SYS_CHDIR => Ok(Answer::Return(chdir(arguments, memory, process))),
        SYS_PIPE2 => Ok(Answer::Return(pipe2(arguments, memory, process))),
        SYS_SOCKET => Ok(Answer::Return(socket(arguments, process))),
        SYS_SOCKETPAIR => Ok(Answer::Return(socketpair(arguments, memory, process))),
        SYS_BIND => Ok(Answer::Return(bind(arguments, memory, process))),
        SYS_LISTEN => Ok(Answer::Return(listen(arguments, process))),
        SYS_ACCEPT => Ok(Answer::Return(accept(arguments, memory, process))),
        SYS_CONNECT => Ok(Answer::Return(connect(arguments, memory, process))),
        SYS_GETSOCKNAME => Ok(Answer::Return(getsockname(arguments, memory, process))),
        SYS_GETPEERNAME => Ok(Answer::Return(getpeername(arguments, memory, process))),
        SYS_SETSOCKOPT => setsockopt(arguments, memory, process).map(Answer::Return),
        SYS_GETSOCKOPT => getsockopt(arguments, memory, process).map(Answer::Return),
        SYS_SHUTDOWN => Ok(Answer::Return(shutdown(arguments, process))),
        SYS_SENDMSG | SYS_RECVMSG => Err(Unanswered {
            number,
            detail: Some(
                "a scatter-gather socket message is not implemented; sendto and recvfrom are, and \
                 they carry one buffer each"
                    .to_owned(),
            ),
        }),
        SYS_ACCEPT4 => Ok(Answer::Return(accept4(arguments, memory, process))),
        // `rseq` is answered the way a kernel built without `CONFIG_RSEQ` answers
        // it, which is the case both glibc and musl handle: the guest reads the
        // refusal as "this kernel has no restartable sequences", turns the feature
        // off and carries on. Answering success would tell the guest it holds a
        // guarantee the emulator cannot keep - a registered area that is never
        // restarted - and the failure would surface somewhere else, in a program
        // that had done nothing wrong.
        SYS_RSEQ => Ok(Answer::Return(negated(ENOSYS))),
        SYS_READLINKAT => Ok(Answer::Return(readlinkat(arguments, memory, process))),
        SYS_PPOLL => match ppoll(arguments, memory, process) {
            Some(value) => Ok(Answer::Return(value)),
            None => unanswered,
        },
        SYS_SET_ROBUST_LIST => Ok(Answer::Return(0)),
        SYS_UNAME => Ok(Answer::Return(uname(arguments, memory))),
        SYS_GETRLIMIT => Ok(Answer::Return(getrlimit(arguments, memory))),
        SYS_GETTIMEOFDAY => Ok(Answer::Return(gettimeofday(arguments, memory))),
        SYS_PRLIMIT64 => Ok(Answer::Return(prlimit64(arguments, memory))),
        SYS_SYSINFO => Ok(Answer::Return(sysinfo(arguments, memory))),
        // The emulator has one identity and no user database: a process it runs
        // is a plain user, and saying "root" would let a guest take a path this
        // emulator cannot honour - a privileged applet would run as if it could
        // do something it cannot. The number is the same for every guest because
        // there is only one, and `getgroups` is answered from the same place.
        174..=177 => Ok(Answer::Return(PLAIN_USER)),
        // The setters, answered the way a kernel answers an unprivileged
        // process: a request that names the identity the guest already has is a
        // no-op that succeeds, and anything else is refused. Answering 0 to
        // everything would tell the guest it had dropped privileges it never
        // had, and the next thing it did would assume a capability this
        // emulator does not have.
        SYS_SETREGID | SYS_SETREUID => Ok(Answer::Return(set_identity(arguments, 2))),
        SYS_SETGID | SYS_SETUID => Ok(Answer::Return(set_identity(arguments, 1))),
        SYS_SETRESUID | SYS_SETRESGID => Ok(Answer::Return(set_identity(arguments, 3))),
        SYS_PRCTL => Ok(Answer::Return(prctl(arguments, memory, process))),
        // The two identity calls a program asks about itself. Answered from the
        // process rather than from a constant, because a guest that forks and then
        // asks is asking a question the emulator can answer.
        SYS_GETPID => Ok(Answer::Return(process.pid)),
        SYS_GETPPID => Ok(Answer::Return(process.parent_pid)),
        SYS_BRK => Ok(Answer::Return(brk(arguments, memory, process))),
        SYS_CLONE => Ok(Answer::Fork),
        SYS_WAIT4 => Ok(Answer::Return(wait4(arguments, memory, process))),
        SYS_EXECVE => execve(arguments, memory, process),
        SYS_SET_TID_ADDRESS => Ok(Answer::Return(1)),
        SYS_MMAP => Ok(Answer::Return(mmap(arguments, memory, process))),
        SYS_MUNMAP => Ok(Answer::Return(munmap(arguments, memory, process))),
        SYS_MPROTECT => Ok(Answer::Return(mprotect(arguments, memory, process))),
        SYS_SIGALTSTACK | SYS_RT_SIGACTION => Ok(Answer::Return(0)),
        SYS_GETRANDOM => Ok(Answer::Return(getrandom(arguments, memory))),
        // Everything else is refused, and the refusal names the call when this
        // emulator knows the name: a stop that says "fchmodat is not answered"
        // sends the next reader to the right place, and one that says "unanswered
        // syscall 53" sends them to a table.
        _ => Err(Unanswered {
            number,
            detail: refusal_name(number)
                .map(|name| format!("{name} is not answered by this emulator")),
        }),
    }
}

/// The names of the calls this emulator refuses on purpose, so a stop can say
/// which one it was.
///
/// A name here is not an answer: nothing in this list is implemented, and the
/// numbers are the asm-generic table's. They are the calls a program on a file
/// model asks for next - the link, permission and timestamp calls it would use to
/// finish the model - plus the process calls that would need things this
/// emulator does not have.
fn refusal_name(number: u64) -> Option<&'static str> {
    let name = match number {
        SYS_SYMLINKAT => "symlinkat",
        SYS_FCHMODAT => "fchmodat",
        SYS_UTIMENSAT => "utimensat",
        SYS_TRUNCATE => "truncate",
        SYS_FCHMOD => "fchmod",
        SYS_FCHOWNAT => "fchownat",
        SYS_FCHOWN => "fchown",
        SYS_RENAMEAT2 => "renameat2",
        SYS_PREAD64 => "pread64",
        SYS_PWRITE64 => "pwrite64",
        SYS_PREADV => "preadv",
        SYS_PWRITEV => "pwritev",
        SYS_PSELECT6 => "pselect6",
        SYS_VMSPLICE => "vmsplice",
        SYS_SPLICE => "splice",
        SYS_TEE => "tee",
        SYS_FUTEX => "futex",
        SYS_KILL => "kill",
        SYS_TKILL => "tkill",
        SYS_TGKILL => "tgkill",
        SYS_RT_SIGRETURN => "rt_sigreturn",
        _ => return None,
    };
    Some(name)
}

/// The stream a descriptor writes to, or a negative errno.
fn stream_for(descriptor: u64, process: &Process) -> Result<Stream, u64> {
    match process.descriptors.stream(descriptor) {
        Some(Stream::Input) | None => Err(negated(EBADF)),
        Some(stream) => Ok(stream),
    }
}

/// `openat(dirfd, path, flags, mode)`: a new descriptor, or a refusal.
///
/// Three things can be opened. `/dev/null` is a descriptor on nothing. A path the
/// guest's root holds is a real host file, opened for the access the flags ask
/// for. Everything else is refused by name: a path outside the root, a directory
/// descriptor other than `AT_FDCWD`, a flag this emulator does not implement. A
/// refusal names what was asked for, because a fabricated answer - `ENOENT` for a
/// file that exists, say - is the class of lie this table exists to avoid.
///
/// The guest's paths are resolved under the root the process was given, and a
/// root that can be walked out of is not a root: `..` is refused rather than
/// normalised, and a path whose parent resolves through a symlink to somewhere
/// outside, or whose last component is a symlink, is refused too.
fn openat(
    arguments: &[u64; 6],
    memory: &GuestMemory,
    process: &mut Process,
) -> Result<u64, Unanswered> {
    /// The longest path this emulator will read, so a guest pointer that runs off
    /// the end of a mapping stops here rather than walking memory.
    const PATH_LIMIT: usize = 4096;
    // The flag numbers are the guest's, from `crate::abi::open`, and they are not
    // the x86 ones this table carried first. The table here is not the numbers: it
    // is which of the guest's flags this emulator acts on, which it accepts and
    // ignores and why, and which it refuses by name.
    use crate::abi::open::{
        O_ACCMODE, O_APPEND, O_ASYNC, O_CLOEXEC, O_CREAT, O_DIRECT, O_DIRECTORY, O_DSYNC, O_EXCL,
        O_LARGEFILE, O_NOATIME, O_NOCTTY, O_NOFOLLOW, O_NONBLOCK, O_PATH, O_SYNC, O_TMPFILE,
        O_TRUNC,
    };
    let (dirfd, path, flags) = (arguments[0], arguments[1], arguments[2]);
    let mut bytes = Vec::new();
    for offset in 0..PATH_LIMIT {
        let Some(byte) = guest_bytes(memory, path + offset as u64, 1) else {
            return Err(Unanswered {
                number: 56,
                detail: Some("openat: the path is not in guest memory".to_owned()),
            });
        };
        if byte[0] == 0 {
            break;
        }
        bytes.push(byte[0]);
    }
    let shown = String::from_utf8_lossy(&bytes).into_owned();
    // The directory descriptor is an `int` in the ABI, so the low 32 bits are
    // what a kernel compares: a guest that sign-extends `-100` into the full
    // register and one that passes it 32 bits wide mean the same thing.
    if dirfd as u32 != AT_FDCWD as u32 {
        return Err(Unanswered {
            number: 56,
            detail: Some(format!(
                "openat refused for the path `{shown}`: only AT_FDCWD is answered, and this call named a directory descriptor"
            )),
        });
    }
    if bytes == b"/dev/null" {
        // A descriptor on nothing: reads are end of file and writes are discarded.
        // The number is the lowest free slot, so a close frees it for the next open
        // and two opens never share one.
        let Some(descriptor) = process.descriptors.insert(Stream::Null, 3) else {
            return Err(Unanswered {
                number: 56,
                detail: Some("openat: no descriptor slot".to_owned()),
            });
        };
        if flags & O_CLOEXEC != 0 {
            process.descriptors.mark_close_on_exec(descriptor);
        }
        return Ok(descriptor);
    }
    // The flags that change what this emulator must *do*. The rest of the
    // vocabulary is accepted and ignored because the kernel semantics behind them
    // are already what a guest gets here: `O_NONBLOCK` on a regular file or a
    // directory never blocks, `O_LARGEFILE` is a no-op on a 64-bit ABI,
    // `O_NOATIME` asks about an access time this loader does not track, and
    // `O_DSYNC` asks for a flush the host file already has. `O_DIRECT`, `O_EXCL`
    // and `O_PATH` are not accepted: each changes what a descriptor means or what
    // the open does, and answering one without implementing it would hand back a
    // descriptor that lies.
    let supported = O_ACCMODE
        | O_CREAT
        | O_TRUNC
        | O_APPEND
        | O_NONBLOCK
        | O_DSYNC
        | O_DIRECTORY
        | O_NOFOLLOW
        | O_LARGEFILE
        | O_NOATIME
        | O_CLOEXEC;
    // The bits this emulator refuses on purpose, with the names it knows them by.
    // The table is the comparison and the message at once, so the bit a branch
    // tests and the bit an error text prints cannot drift apart - and a constant
    // that documents the guest's ABI without being compared against anything is
    // exactly how the host's numbers survived in this function for as long as they
    // did. Every flag in the guest's set is either above or here, so no bit a guest
    // can name comes back as a bare hexadecimal number.
    //
    // Four change what the open does and are refused rather than approximated:
    // `O_EXCL` asks that a create not reuse an existing file, `O_TMPFILE` asks for
    // an unnamed file, `O_PATH` for a descriptor that only resolves a name, and
    // `O_DIRECT` for I/O that skips the cache. Three ask for semantics this model
    // does not have: `O_NOCTTY` because there is no controlling terminal to decline,
    // `O_ASYNC` because nothing here sends a signal when a descriptor is ready, and
    // `O_SYNC` because it asks for the metadata to be on the medium too, which is
    // more than the flush `O_DSYNC` above is accepted for. Refusing them says so;
    // accepting them would hand back a descriptor that quietly did less than asked.
    const REFUSED: [(u64, &str); 7] = [
        (O_EXCL, "O_EXCL"),
        (O_NOCTTY, "O_NOCTTY"),
        (O_ASYNC, "O_ASYNC"),
        (O_DIRECT, "O_DIRECT"),
        (O_SYNC, "O_SYNC"),
        (O_PATH, "O_PATH"),
        (O_TMPFILE, "O_TMPFILE"),
    ];
    let refused = flags & !supported;
    if refused != 0 {
        let named: Vec<&str> = REFUSED
            .iter()
            .filter(|(bit, _)| refused & bit != 0)
            .map(|(_, name)| *name)
            .collect();
        let what = if named.is_empty() {
            format!("0x{refused:x}")
        } else {
            format!("0x{refused:x} ({})", named.join(", "))
        };
        return Err(Unanswered {
            number: 56,
            detail: Some(format!(
                "openat refused for the path `{shown}`: the flags {what} name an open mode this emulator does not implement"
            )),
        });
    }
    let Some(root) = process.root.clone() else {
        return Err(Unanswered {
            number: 56,
            detail: Some(format!(
                "openat refused for the path `{shown}`: no root was given, so the guest has no files"
            )),
        });
    };
    let Ok(text) = String::from_utf8(bytes) else {
        return Err(Unanswered {
            number: 56,
            detail: Some(format!(
                "openat refused for the path `{shown}`: the path is not UTF-8"
            )),
        });
    };
    let Some(path) = resolve(&root, process.working_directory(), &text) else {
        return Err(Unanswered {
            number: 56,
            detail: Some(format!(
                "openat refused for the path `{shown}`: it is not under the guest's root"
            )),
        });
    };
    // A directory is not opened as a file: the guest gets a descriptor on a
    // listing, and `getdents64` reads it.
    if flags & O_DIRECTORY != 0 {
        return match read_listing(&path, Some(&root)) {
            Ok(_) => {
                let Some(descriptor) = process.open_dir(OpenDir {
                    path: text,
                    host: path,
                    position: 0,
                }) else {
                    return Err(Unanswered {
                        number: 56,
                        detail: Some("openat: no descriptor slot".to_owned()),
                    });
                };
                if flags & O_CLOEXEC != 0 {
                    process.descriptors.mark_close_on_exec(descriptor);
                }
                Ok(descriptor)
            }
            Err(error) => Ok(errno_of(&error)),
        };
    }
    let access = flags & O_ACCMODE;
    let mut options = std::fs::OpenOptions::new();
    match access {
        0 => {
            options.read(true);
        }
        1 => {
            options.write(true);
        }
        2 => {
            options.read(true).write(true);
        }
        _ => {
            return Err(Unanswered {
                number: 56,
                detail: Some(format!(
                    "openat refused for the path `{shown}`: access mode {access} is not one this ABI defines"
                )),
            });
        }
    }
    if flags & O_CREAT != 0 {
        options.create(true);
    }
    if flags & O_TRUNC != 0 {
        options.truncate(true);
    }
    if flags & O_APPEND != 0 {
        options.append(true);
    }
    match options.open(&path) {
        Ok(file) => {
            let Some(descriptor) = process.open_file(OpenFile {
                file,
                path: text,
                writable: access != 0,
                append: flags & O_APPEND != 0,
                offset: 0,
            }) else {
                return Err(Unanswered {
                    number: 56,
                    detail: Some("openat: no descriptor slot".to_owned()),
                });
            };
            if flags & O_CLOEXEC != 0 {
                process.descriptors.mark_close_on_exec(descriptor);
            }
            Ok(descriptor)
        }
        // The host's answer is a true answer about the guest's file, so it is
        // returned as the errno a kernel would return rather than as a refusal.
        Err(error) => Ok(errno_of(&error)),
    }
}

/// `execve(path, argv, envp)`: the image to run in this process's place, or an errno.
///
/// This is the conservative answer, and the code says so rather than presenting
/// it as settled: a guest may run an AArch64 ELF that is under its own root. The
/// path goes through the same [`resolve`] the file model uses, so the rule is a
/// chroot's - `..` steps up and stops at the root, a symlink that leads outside it
/// is not followed, and the file has to start with an AArch64 ELF header. Nothing
/// else is runnable, and nothing outside the root is reachable.
///
/// What the new image inherits is the process's, not the image's: the descriptors,
/// the root and the working directory are left as they are, and the guest's own
/// `argv` and `envp` are read out of its memory and carried to the new image as it
/// wrote them.
///
/// The answers are the ones a guest can act on for a path that is its own to name:
/// `EACCES` for a path outside the root, `ENOENT` for a path that is not there,
/// `ENOEXEC` for a file that is not an AArch64 ELF, `EFAULT` for a pointer the
/// guest does not have or a string with no end in the first [`STRING_LIMIT`]
/// bytes. None of them ends the run: the call returns and the guest decides what
/// to do about it. A guest with no root at all is refused by name, the way
/// `openat` refuses one, because a guest with no files cannot exec.
fn execve(
    arguments: &[u64; 6],
    memory: &GuestMemory,
    process: &mut Process,
) -> Result<Answer, Unanswered> {
    let (path_pointer, argv_pointer, envp_pointer) = (arguments[0], arguments[1], arguments[2]);
    let Some(bytes) = guest_string(memory, path_pointer) else {
        return Ok(Answer::Return(negated(EFAULT)));
    };
    let shown = String::from_utf8_lossy(&bytes).into_owned();
    let Some(root) = process.root.clone() else {
        return Err(Unanswered {
            number: 221,
            detail: Some(format!(
                "execve refused for the path `{shown}`: no root was given, so the guest has no files"
            )),
        });
    };
    let Ok(text) = String::from_utf8(bytes) else {
        return Err(Unanswered {
            number: 221,
            detail: Some(format!(
                "execve refused for the path `{shown}`: the path is not UTF-8"
            )),
        });
    };
    let Some(host) = resolve(&root, process.working_directory(), &text) else {
        return Ok(Answer::Return(negated(EACCES)));
    };
    let image = match std::fs::read(&host) {
        Ok(image) => image,
        Err(error) => return Ok(Answer::Return(errno_of(&error))),
    };
    if !runs_here(&image) {
        return Ok(Answer::Return(negated(ENOEXEC)));
    }
    let Some(argv) = string_vector(memory, argv_pointer) else {
        return Ok(Answer::Return(negated(EFAULT)));
    };
    let Some(envp) = string_vector(memory, envp_pointer) else {
        return Ok(Answer::Return(negated(EFAULT)));
    };
    // The exec closes what the process was told not to pass on, and only after
    // everything else has succeeded: a refused exec closes nothing, which is what a
    // kernel does when `execve` returns an error.
    process.close_on_exec();
    Ok(Answer::Exec(ExecRequest {
        guest_path: text,
        host_path: host,
        image,
        argv,
        envp,
    }))
}

/// `wait4(pid, status, options, rusage)`: the pid of a child that has exited, or an errno.
///
/// The children here have already run - a fork runs its child to its exit - so a wait
/// never blocks and `WNOHANG` finds the same child a blocking wait would. What the
/// wait does is take the status away: the child's exit code is written into the
/// guest's own word, encoded the way a kernel encodes a normal exit, and the child is
/// reaped. A second wait for that pid finds nothing and answers `ECHILD`, which is
/// what a program that waits twice has to be able to rely on.
///
/// `pid` is -1 for any child or a pid this process forked. A process group, or an
/// option this emulator does not implement, is `EINVAL` rather than a guess.
fn wait4(arguments: &[u64; 6], memory: &mut GuestMemory, process: &mut Process) -> u64 {
    const WNOHANG: u64 = 1;
    let (pid, status_pointer, options) = (arguments[0], arguments[1], arguments[2]);
    // The pid is an `int` in the ABI, so the low 32 bits are what a kernel compares.
    let wanted = i64::from(pid as i32);
    if wanted < -1 {
        return negated(EINVAL);
    }
    if options & !WNOHANG != 0 {
        return negated(EINVAL);
    }
    let Some(index) = process
        .children()
        .iter()
        .position(|child| !child.reaped && (wanted == -1 || child.pid as i64 == wanted))
    else {
        return negated(ECHILD);
    };
    let child = process.children()[index].clone();
    // A child that stopped without exiting has no status to report, and inventing one
    // would be a lie about how the child died.
    let Some(status) = child.status else {
        return negated(ECHILD);
    };
    if status_pointer != 0 {
        let word = u32::from(status) << 8;
        if !write_guest(memory, status_pointer, &word.to_le_bytes()) {
            return negated(EFAULT);
        }
    }
    process.reap(index);
    child.pid
}

/// Whether these bytes are an AArch64 ELF executable.
///
/// The check is the header's own: the four magic bytes, the 64-bit class, the
/// little-endian encoding and `e_machine` for AArch64. It says the file is an
/// image this machine could run, not that this emulator can map it: a file that
/// passes here and fails [`Image::parse`](crate::elf::Image::parse) is a stop with
/// the parser's own complaint, not an `ENOEXEC` the guest could act on.
fn runs_here(image: &[u8]) -> bool {
    image.len() >= 20
        && image[0..4] == [0x7f, b'E', b'L', b'F']
        && image[4] == 2
        && image[5] == 1
        && u16::from_le_bytes([image[18], image[19]]) == 183
}

/// Resolve a guest path under `root`, or `None` when it leaves the root.
///
/// The rule is a chroot's rule. `..` is resolved rather than refused: it steps up
/// one component, and at the root it steps nowhere, so `..` from `/` is `/` and
/// no path can walk out. A symlink in the last component is refused, and the
/// parent directory has to resolve to something inside the root after the host's
/// own links are followed. A path that does not exist yet is fine - `O_CREAT` has
/// to be able to create one - because the parent is what is checked.
fn resolve(root: &std::path::Path, cwd: &str, guest: &str) -> Option<std::path::PathBuf> {
    let mut parts: Vec<&str> = Vec::new();
    // A relative path starts where the guest is; an absolute one starts at the
    // root, which is what `/` means to a guest that has a root.
    let mut sources: Vec<&str> = Vec::new();
    if !guest.starts_with('/') {
        sources.extend(cwd.split('/').filter(|part| !part.is_empty()));
    }
    sources.extend(guest.split('/'));
    for part in sources {
        match part {
            "" | "." => {}
            // A chroot's `..`: one step up, and nothing above the root to step
            // to. Popping an empty list is that no-op.
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    let mut candidate = root.to_path_buf();
    for part in &parts {
        candidate.push(part);
    }
    let parent = if parts.is_empty() {
        root.to_path_buf()
    } else {
        candidate
            .parent()
            .map_or_else(|| root.to_path_buf(), std::path::Path::to_path_buf)
    };
    if let Ok(real) = parent.canonicalize()
        && !real.starts_with(root)
    {
        return None;
    }
    if let Ok(metadata) = std::fs::symlink_metadata(&candidate)
        && metadata.file_type().is_symlink()
    {
        return None;
    }
    Some(candidate)
}

/// A host error as the errno a kernel would answer with.
fn errno_of(error: &std::io::Error) -> u64 {
    use std::io::ErrorKind;
    let errno = match error.kind() {
        ErrorKind::NotFound => ENOENT,
        ErrorKind::PermissionDenied => EACCES,
        ErrorKind::AlreadyExists => EEXIST,
        ErrorKind::IsADirectory => EISDIR,
        // `O_DIRECTORY` on something that is not one: `read_dir` answers this
        // kind, and mapping it to `EIO` would tell the guest the filesystem was
        // broken rather than that it asked the wrong question.
        ErrorKind::NotADirectory => ENOTDIR,
        ErrorKind::InvalidInput => EINVAL,
        // The kinds below are correct today only by accident: every call site that
        // can reach them catches them first, so the mapping was never exercised and
        // the catch-all answered `EIO` for all of them. A new call path that reached
        // this function with one of these told the guest the host's storage broke,
        // which is a plausible answer and the wrong one - `WouldBlock` is `EAGAIN`,
        // not "the filesystem failed". Naming them here is what makes the next call
        // path inherit the right answer instead of the catch-all's.
        ErrorKind::WouldBlock => EAGAIN,
        ErrorKind::TimedOut => ETIMEDOUT,
        ErrorKind::ConnectionRefused => ECONNREFUSED,
        ErrorKind::ConnectionReset => ECONNRESET,
        ErrorKind::ConnectionAborted => ECONNABORTED,
        ErrorKind::BrokenPipe => EPIPE,
        ErrorKind::AddrInUse => EADDRINUSE,
        ErrorKind::AddrNotAvailable => EADDRNOTAVAIL,
        ErrorKind::NetworkUnreachable => ENETUNREACH,
        ErrorKind::Unsupported => EOPNOTSUPP,
        ErrorKind::OutOfMemory => ENOMEM,
        ErrorKind::Interrupted => EINTR,
        // And the catch-all stays, because a host failure with no guest condition
        // behind it is `EIO` - the answer Linux gives when the storage itself is the
        // problem. A mapping where every kind has a guest condition would describe
        // such a failure as something else, which is a worse answer than a vague one.
        _ => EIO,
    };
    negated(errno)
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
    if let Stream::Socket(index) = stream {
        return process.socket_write(index, &bytes);
    }
    if let Stream::Pipe { index, end } = stream {
        if end == PipeEnd::Read {
            return negated(EBADF);
        }
        let Some(mut pipe) = process.pipe_mut(index) else {
            return negated(EBADF);
        };
        if pipe.readers == 0 {
            // Nobody can read it: a kernel raises SIGPIPE here and returns EPIPE
            // when that signal is ignored. This emulator delivers no signals, so
            // the errno is the whole answer.
            return negated(EPIPE);
        }
        if pipe.buffer.len() + bytes.len() > PIPE_CAPACITY {
            // A kernel waits for a reader. There is no other thread here to be
            // the reader, so waiting would hang the run; EAGAIN is the only
            // answer that is neither a lie about the bytes nor about the end.
            return negated(EAGAIN);
        }
        pipe.buffer.extend_from_slice(&bytes);
        return bytes.len() as u64;
    }
    // A write to a directory is `EISDIR`, and it is the one answer this function
    // used to get wrong in the worst direction: the descriptor resolved, no branch
    // claimed it, and it fell through to the standard-io push, which reported the
    // bytes as written and wrote them nowhere. A guest that wrote a file's bytes
    // into a directory descriptor was told the write succeeded.
    if let Stream::Dir(_) = stream {
        return negated(EISDIR);
    }
    if let Stream::File(index) = stream {
        use std::io::{Seek, SeekFrom, Write};
        let Some(mut open) = process.file_mut(index) else {
            return negated(EBADF);
        };
        if !open.writable {
            return negated(EBADF);
        }
        if open.append {
            let _ = open.file.seek(SeekFrom::End(0));
        }
        return match open.file.write(&bytes) {
            Ok(written) => {
                open.offset += written as u64;
                written as u64
            }
            Err(error) => errno_of(&error),
        };
    }
    process.io.push(stream, &bytes);
    count
}

/// `writev(fd, iovec, count)`: the bytes written, or a negative errno.
///
/// Each `iovec` is two 64-bit words, a guest address and a length. The whole
/// vector is assembled before anything is written, so a bad buffer in the middle
/// writes nothing rather than half a message.
/// `sendfile(out_fd, in_fd, offset, count)`: copy bytes from a file to a descriptor.
///
/// `cat` copies a file to standard output with this rather than reading and writing
/// through a buffer, which is why a program that reads files stops here.
///
/// A non-null `offset` is a pointer to the position to copy from, updated to the position
/// after the copy; the descriptor's own position is left alone. A null one uses and
/// advances the descriptor's position. The answer is the bytes copied, which is short when
/// the file ends before `count`.
///
/// A descriptor that cannot take bytes is `EINVAL`, not `EBADF`: the descriptor is real
/// and the request is wrong. An input that is not a regular file has no position, so a
/// caller that named one is `ESPIPE`.
fn sendfile(arguments: &[u64; 6], memory: &mut GuestMemory, process: &mut Process) -> u64 {
    use std::io::{Read, Seek, SeekFrom, Write};
    let (out_fd, in_fd, offset_at, count) =
        (arguments[0], arguments[1], arguments[2], arguments[3]);
    let output = match process.descriptors.stream(out_fd) {
        Some(Stream::Input) | Some(Stream::Null) => return negated(EINVAL),
        Some(stream) => stream,
        None => return negated(EBADF),
    };
    let input = match process.descriptors.stream(in_fd) {
        Some(Stream::File(index)) => index,
        Some(_) => return negated(ESPIPE),
        None => return negated(EBADF),
    };
    if count == 0 {
        return 0;
    }
    let offset = if offset_at == 0 {
        None
    } else {
        match memory.read_width(offset_at, 8) {
            Ok(value) => Some(value),
            Err(_) => return negated(EFAULT),
        }
    };
    let mut buffer = vec![0u8; count as usize];
    let copied = {
        let Some(mut open) = process.file_mut(input) else {
            return negated(EBADF);
        };
        if let Some(position) = offset
            && open.file.seek(SeekFrom::Start(position)).is_err()
        {
            return negated(EINVAL);
        }
        match open.file.read(&mut buffer) {
            Ok(bytes) => bytes,
            Err(_) => return negated(EIO),
        }
    };
    if copied == 0 {
        return 0;
    }
    if let Some(position) = offset {
        let advanced = position.saturating_add(copied as u64);
        if memory.write_width(offset_at, 8, advanced).is_err() {
            return negated(EFAULT);
        }
    }
    let bytes = &buffer[..copied];
    match output {
        Stream::Output => process.io.out.extend_from_slice(bytes),
        Stream::Error => process.io.err.extend_from_slice(bytes),
        Stream::File(index) => {
            let Some(mut open) = process.file_mut(index) else {
                return negated(EBADF);
            };
            if open.file.write_all(bytes).is_err() {
                return negated(EIO);
            }
        }
        // A pipe or a socket could take these bytes and this emulator does not copy into
        // them yet: `EINVAL` says the request is wrong rather than that the bytes arrived.
        _ => return negated(EINVAL),
    }
    copied as u64
}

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
    // The same answer `write` gives, for the same reason.
    if let Stream::Dir(_) = stream {
        return negated(EISDIR);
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
    if let Stream::Socket(index) = stream {
        return process.socket_write(index, &assembled);
    }
    if let Stream::Pipe { index, end } = stream {
        if end == PipeEnd::Read {
            return negated(EBADF);
        }
        let Some(mut pipe) = process.pipe_mut(index) else {
            return negated(EBADF);
        };
        if pipe.readers == 0 {
            return negated(EPIPE);
        }
        if pipe.buffer.len() + assembled.len() > PIPE_CAPACITY {
            return negated(EAGAIN);
        }
        pipe.buffer.extend_from_slice(&assembled);
        return written;
    }
    if let Stream::File(index) = stream {
        use std::io::Write;
        let Some(mut open) = process.file_mut(index) else {
            return negated(EBADF);
        };
        if !open.writable {
            return negated(EBADF);
        }
        return match open.file.write(&assembled) {
            Ok(count) => {
                open.offset += count as u64;
                count as u64
            }
            Err(error) => errno_of(&error),
        };
    }
    process.io.push(stream, &assembled);
    written
}

/// `ioctl(fd, request, argument)`: this process has no terminal.
///
/// A descriptor here is a stream the emulator collects, so every request that
/// asks about the device behind it is answered with `ENOTTY`, which is what Linux
/// answers for a pipe, and that is a fact about this process rather than a
/// placeholder.
/// `ppoll(fds, nfds, timeout, sigmask, sigsetsize)`.
///
/// The readiness this process can report is the readiness it has: a standard
/// output or error stream is writable and never readable, a stream that is not open
/// at all is `POLLNVAL`, and standard input is never readable because the emulator
/// gives the guest no input. A poll that asks about descriptors this process holds
/// therefore has an answer, and it is the true one.
///
/// Two cases have no answer here. A poll with nothing ready and an infinite
/// timeout would block for ever, since nothing in this process can become ready
/// after it starts waiting, so it is refused by number instead of hanging or
/// spinning. A finite timeout is honoured by waiting it out on the host, which is
/// the same thing the kernel would do and is why the wait can be reported as
/// having happened.
fn ppoll(arguments: &[u64; 6], memory: &mut GuestMemory, process: &Process) -> Option<u64> {
    use crate::layout::{POLLFD, POLLFD_SIZE, field};
    const POLLIN: u64 = 0x1;
    const POLLOUT: u64 = 0x4;
    const POLLNVAL: u64 = 0x20;
    let (fds, count, timeout) = (arguments[0], arguments[1], arguments[2]);
    let fd_at = field(POLLFD, "fd")?.offset as u64;
    let events_at = field(POLLFD, "events")?.offset as u64;
    let revents_at = field(POLLFD, "revents")?.offset as u64;
    let mut ready = 0u64;
    for index in 0..count {
        let base = fds + index * POLLFD_SIZE as u64;
        let descriptor = memory.read_width(base + fd_at, 4).ok()?;
        let asked = memory.read_width(base + events_at, 2).ok()?;
        let revents = match process.descriptors.stream(descriptor) {
            Some(Stream::Output | Stream::Error) => asked & POLLOUT,
            // Nothing is ever readable: the emulator gives the guest no input, so
            // a read is end of file and a poll for POLLIN waits for nothing.
            Some(Stream::Input | Stream::Null) => {
                let _ = (asked, POLLIN);
                0
            }
            // A regular file is always ready to be read and written, which is
            // what a kernel reports for one.
            Some(Stream::File(_)) => asked & (POLLIN | POLLOUT),
            // And a directory always has its next entry ready, or its end.
            Some(Stream::Dir(_)) => asked & POLLIN,
            // A socket is readable when its peer has written something or has
            // closed, and writable while its own queue has room and the peer is
            // open. Both are objects this process holds, so both are known rather
            // than guessed.
            Some(Stream::Socket(index)) => match process.socket(index) {
                Some(socket) => match &socket.kind {
                    SocketKind::Pair { peer } => {
                        let peer = process.socket(*peer);
                        let readable = peer
                            .as_ref()
                            .is_some_and(|peer| !peer.outbound.is_empty() || !peer.open);
                        let writable = peer.as_ref().is_some_and(|peer| peer.open)
                            && socket.outbound.len() < SOCKET_CAPACITY;
                        (if readable { asked & POLLIN } else { 0 })
                            | (if writable { asked & POLLOUT } else { 0 })
                    }
                    // A host stream is readable when a peek finds bytes or the end
                    // of the stream, and writable while it is connected: a stream
                    // with buffer room is the common case, and this is the one
                    // readiness that is a claim rather than a measurement.
                    SocketKind::Host(HostStream::Connected(stream)) => {
                        let mut probe = [0u8; 1];
                        let readable = match stream.peek(&mut probe) {
                            Ok(_) => true,
                            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => false,
                            Err(_) => true,
                        };
                        (if readable { asked & POLLIN } else { 0 }) | (asked & POLLOUT)
                    }
                    // A listener has no readiness this engine can measure: `std`
                    // has no peek for one. It is reported readable, which is a claim
                    // rather than a measurement - an accept that finds nothing
                    // answers EAGAIN, so a guest that polls and retries makes
                    // progress and one that polls and stops on the first answer
                    // sees a connection that is not there yet.
                    SocketKind::Host(HostStream::Listener(_)) => asked & POLLIN,
                    // A connect still running reports writable the moment the
                    // handshake ends - well or badly - and that is what the poll is
                    // for: the guest asks, then asks SO_ERROR how it went.
                    SocketKind::Host(HostStream::Connecting(stream)) => {
                        let finished =
                            crate::host::wait_writable(stream, std::time::Duration::from_millis(0))
                                .unwrap_or(false);
                        // Only POLLOUT: a poll that reports an error bit as well
                        // would be claiming to know how the connect ended, and the
                        // guest finds that out by asking SO_ERROR.
                        if finished { asked & POLLOUT } else { 0 }
                    }
                    SocketKind::Host(HostStream::Declared { .. }) => 0,
                },
                None => POLLNVAL,
            },
            // A pipe is ready for what it can do now: readable when it holds
            // bytes or has no writer left, writable when it has room and a reader.
            Some(Stream::Pipe { index, end }) => match process.pipe(index) {
                Some(pipe) => match end {
                    PipeEnd::Read if !pipe.buffer.is_empty() || pipe.writers == 0 => asked & POLLIN,
                    PipeEnd::Write if pipe.readers > 0 && pipe.buffer.len() < PIPE_CAPACITY => {
                        asked & POLLOUT
                    }
                    _ => 0,
                },
                None => POLLNVAL,
            },
            None => POLLNVAL,
        };
        memory.write_width(base + revents_at, 2, revents).ok()?;
        if revents != 0 {
            ready += 1;
        }
    }
    if ready > 0 {
        return Some(ready);
    }
    match timeout {
        0 => None,
        address => {
            let seconds = memory.read_width(address, 8).ok()?;
            let nanoseconds = memory.read_width(address + 8, 8).ok()?;
            if seconds == 0 && nanoseconds == 0 {
                return Some(0);
            }
            std::thread::sleep(std::time::Duration::new(seconds, nanoseconds as u32));
            Some(0)
        }
    }
}

/// `openat(dirfd, path, flags, mode)`: there is no filesystem, and that is the
/// answer.
///
/// `ENOENT` is what a process with no files gets, and it is true: no path names
/// anything here. The alternative - handing back a descriptor on something the
/// emulator invents, `/dev/null` included - would tell the guest it had opened a
/// file it never had.
///
/// `readlinkat` is the same call for links: `/proc/self/exe` does not exist because
/// there is no `/proc`, and a guest that asks what it was started as gets the same
/// answer a process on a kernel without `/proc` gets.
///
/// `sysinfo(buffer)`: the host's numbers, which is what a process on this machine
/// can truthfully report.
///
/// Nothing here is about the guest: `totalram` and `freeram` are the host's memory,
/// `uptime` is the host's uptime, `loads` are its load averages scaled by 65536 as
/// the ABI requires, and `procs` is the number of processes the host has. That is
/// the same thing a guest would read on a real kernel, because on a real kernel the
/// kernel is the host. `mem_unit` is 1, so every number is in bytes, and the high
/// memory fields are zero because this architecture has none.
fn sysinfo(arguments: &[u64; 6], memory: &mut GuestMemory) -> u64 {
    use crate::layout::{SYSINFO, SYSINFO_SIZE, field};
    let mut bytes = vec![0u8; SYSINFO_SIZE];
    let host = HostFacts::read();
    let put = |bytes: &mut Vec<u8>, name: &str, value: u64, width: usize| {
        if let Some(at) = field(SYSINFO, name) {
            let start = at.offset;
            let raw = value.to_le_bytes();
            bytes[start..start + width].copy_from_slice(&raw[..width]);
        }
    };
    put(&mut bytes, "uptime", host.uptime_seconds, 8);
    for (index, load) in host.loads.iter().enumerate() {
        if let Some(at) = field(SYSINFO, "loads") {
            let start = at.offset + index * 8;
            bytes[start..start + 8].copy_from_slice(&load.to_le_bytes());
        }
    }
    put(&mut bytes, "totalram", host.total_bytes, 8);
    put(&mut bytes, "freeram", host.free_bytes, 8);
    put(&mut bytes, "procs", host.processes, 2);
    put(&mut bytes, "mem_unit", 1, 4);
    for (index, byte) in bytes.iter().enumerate() {
        if memory
            .write_width(arguments[0] + index as u64, 1, u64::from(*byte))
            .is_err()
        {
            return negated(EFAULT);
        }
    }
    0
}

/// What the host says about itself, for [`sysinfo`].
///
/// Every field is read from `/proc`, and a field the host does not publish stays
/// zero rather than being filled with a plausible number: a guest reading zero
/// memory knows it was not told, while a guest reading a made-up figure would
/// believe it.
#[derive(Debug, Default, Clone, Copy)]
struct HostFacts {
    /// Seconds since the host booted, from `/proc/uptime`.
    uptime_seconds: u64,
    /// Load averages for one, five and fifteen minutes, scaled by 65536.
    loads: [u64; 3],
    /// Total memory in bytes, from `MemTotal`.
    total_bytes: u64,
    /// Available memory in bytes, from `MemAvailable`.
    free_bytes: u64,
    /// How many processes the host has.
    processes: u64,
}

impl HostFacts {
    /// Read what `/proc` publishes, and nothing that it does not.
    fn read() -> Self {
        let mut facts = Self::default();
        if let Ok(text) = std::fs::read_to_string("/proc/uptime")
            && let Some(seconds) = text.split_whitespace().next()
        {
            facts.uptime_seconds = seconds
                .split('.')
                .next()
                .and_then(|whole| whole.parse().ok())
                .unwrap_or(0);
        }
        if let Ok(text) = std::fs::read_to_string("/proc/loadavg") {
            for (index, field) in text.split_whitespace().take(3).enumerate() {
                let scaled = field
                    .parse::<f64>()
                    .map(|value| (value * 65536.0) as u64)
                    .unwrap_or(0);
                facts.loads[index] = scaled;
            }
        }
        if let Ok(text) = std::fs::read_to_string("/proc/meminfo") {
            let read = |name: &str| -> u64 {
                text.lines()
                    .find(|line| line.starts_with(name))
                    .and_then(|line| line.split_whitespace().nth(1))
                    .and_then(|value| value.parse::<u64>().ok())
                    .map(|kilobytes| kilobytes * 1024)
                    .unwrap_or(0)
            };
            facts.total_bytes = read("MemTotal:");
            facts.free_bytes = read("MemAvailable:");
        }
        if let Ok(entries) = std::fs::read_dir("/proc") {
            facts.processes = entries
                .filter_map(Result::ok)
                .filter(|entry| {
                    entry.file_name().to_str().is_some_and(|name| {
                        name.chars().all(|character| character.is_ascii_digit())
                    })
                })
                .count() as u64;
        }
        facts
    }
}

/// `lseek(fd, offset, whence)`: a stream cannot be seeked, and says `ESPIPE`.
///
/// That is the answer a pipe gives, and it is the true one here: the descriptors
/// name streams the process writes to, with no file behind them and no position to
/// move.
/// `lseek(fd, offset, whence)`: the new offset, or a negative errno.
///
/// The offset is the guest's, kept in the descriptor's own file entry: the host's
/// file position is moved too, so a read after a seek lands where the guest asked,
/// but the number reported is the one this emulator tracks.
fn lseek(arguments: &[u64; 6], process: &mut Process) -> u64 {
    use std::io::{Seek, SeekFrom};
    let (descriptor, offset, whence) = (arguments[0], arguments[1] as i64, arguments[2]);
    match process.descriptors.stream(descriptor) {
        Some(Stream::File(index)) => {
            let Some(mut open) = process.file_mut(index) else {
                return negated(EBADF);
            };
            let from = match whence {
                0 => SeekFrom::Start(offset as u64),
                1 => SeekFrom::Current(offset),
                2 => SeekFrom::End(offset),
                _ => return negated(EINVAL),
            };
            match open.file.seek(from) {
                Ok(at) => {
                    open.offset = at;
                    at
                }
                Err(error) => errno_of(&error),
            }
        }
        Some(Stream::Dir(index)) => {
            let Some(mut dir) = process.dir_mut(index) else {
                return negated(EBADF);
            };
            // A directory's position is a byte offset into the listing the way a
            // kernel's is, so a seek to zero rewinds it and a seek to a `d_off` the
            // guest saved goes back to the record that came after it. `SEEK_END` has
            // no meaning here: the end of a listing is a byte count the guest can
            // find by reading it, and inventing one would be a guess.
            let position = match whence {
                0 => offset.max(0) as u64,
                1 => (dir.position as i64 + offset).max(0) as u64,
                _ => return negated(EINVAL),
            };
            dir.position = position;
            position
        }
        Some(Stream::Pipe { .. }) | Some(_) => negated(ESPIPE),
        None => negated(EBADF),
    }
}

fn uname(arguments: &[u64; 6], memory: &mut GuestMemory) -> u64 {
    use crate::layout::{UTSNAME, UTSNAME_SIZE, field};
    let names = [
        ("sysname", "Linux"),
        ("nodename", "maabar"),
        ("release", env!("CARGO_PKG_VERSION")),
        ("version", env!("CARGO_PKG_VERSION")),
        ("machine", "aarch64"),
        ("domainname", ""),
    ];
    for byte in 0..UTSNAME_SIZE as u64 {
        if memory.write_width(arguments[0] + byte, 1, 0).is_err() {
            return negated(EFAULT);
        }
    }
    for (name, value) in names {
        let Some(at) = field(UTSNAME, name) else {
            return negated(EINVAL);
        };
        for (index, byte) in value.as_bytes().iter().enumerate() {
            if memory
                .write_width(
                    arguments[0] + at.offset as u64 + index as u64,
                    1,
                    u64::from(*byte),
                )
                .is_err()
            {
                return negated(EFAULT);
            }
        }
    }
    0
}

/// `getrlimit(resource, limit)` and `prlimit64(pid, resource, new, old)`.
///
/// The one limit this emulator enforces is the stack: the guest gets `STACK_SIZE`
/// bytes with a guard page below them, and that is the number it is told. Reporting
/// the host's limit instead would let a guest size a thread's stack for 8 MB and
/// fault at 64 KB. A resource this emulator does not model is `EINVAL`, which says
/// so rather than inventing a number.
fn getrlimit(arguments: &[u64; 6], memory: &mut GuestMemory) -> u64 {
    const RLIMIT_STACK: u64 = 3;
    use crate::layout::{RLIMIT, field};
    if arguments[0] != RLIMIT_STACK {
        return negated(EINVAL);
    }
    let Some(cur_at) = field(RLIMIT, "rlim_cur") else {
        return negated(EINVAL);
    };
    let Some(max_at) = field(RLIMIT, "rlim_max") else {
        return negated(EINVAL);
    };
    let written = memory
        .write_width(arguments[1] + cur_at.offset as u64, 8, STACK_SIZE as u64)
        .and_then(|()| {
            memory.write_width(arguments[1] + max_at.offset as u64, 8, STACK_SIZE as u64)
        });
    match written {
        Ok(()) => 0,
        Err(_) => negated(EFAULT),
    }
}

/// `prlimit64(pid, resource, new_limit, old_limit)`: the same limit, and no
/// changing it. A guest that asks to raise the stack would be told it succeeded and
/// then fault at the guard page, so the new limit is ignored and only the old one
/// is written.
fn prlimit64(arguments: &[u64; 6], memory: &mut GuestMemory) -> u64 {
    if arguments[3] == 0 {
        return 0;
    }
    getrlimit(&[arguments[1], arguments[3], 0, 0, 0, 0], memory)
}

/// `gettimeofday(timeval, timezone)`: the host's wall clock.
///
/// The timezone is not written: this process has no timezone of its own and the
/// second argument is obsolete everywhere it is still passed.
fn gettimeofday(arguments: &[u64; 6], memory: &mut GuestMemory) -> u64 {
    use crate::layout::{TIMEVAL, field};
    use std::time::{SystemTime, UNIX_EPOCH};
    if arguments[0] == 0 {
        return 0;
    }
    let Ok(elapsed) = SystemTime::now().duration_since(UNIX_EPOCH) else {
        return negated(EINVAL);
    };
    let Some(sec_at) = field(TIMEVAL, "tv_sec") else {
        return negated(EINVAL);
    };
    let Some(usec_at) = field(TIMEVAL, "tv_usec") else {
        return negated(EINVAL);
    };
    let written = memory
        .write_width(arguments[0] + sec_at.offset as u64, 8, elapsed.as_secs())
        .and_then(|()| {
            memory.write_width(
                arguments[0] + usec_at.offset as u64,
                8,
                u64::from(elapsed.subsec_micros()),
            )
        });
    match written {
        Ok(()) => 0,
        Err(_) => negated(EFAULT),
    }
}

/// `close(fd)`: zero, or `EBADF` when nothing is open there.
fn close(arguments: &[u64; 6], process: &mut Process) -> u64 {
    let Some(stream) = process.descriptors.stream(arguments[0]) else {
        return negated(EBADF);
    };
    process.descriptors.close(arguments[0]);
    // Closing the last descriptor on a file closes the file: the host handle is
    // dropped here, so a guest that closed and reopened does not hold two.
    process.release(stream);
    0
}

/// `read(fd, buffer, count)`: the count read, or a negative errno.
///
/// The emulator gives the guest no input, so a read of standard input is end of
/// file and says so with zero. A descriptor open on an output stream is not
/// readable, and one that was never opened or was closed is `EBADF`: those are
/// three different answers and the guest can tell them apart.
/// `read(fd, buffer, count)`: the bytes read, or a negative errno.
///
/// A file is read from the host at the guest's own offset, and the bytes land in
/// the guest's memory. A stream that is not a file reads end of file: this
/// emulator gives the guest no input, and saying so is the truth about the
/// process rather than a placeholder.
fn read(arguments: &[u64; 6], memory: &mut GuestMemory, process: &mut Process) -> u64 {
    let (descriptor, buffer, count) = (arguments[0], arguments[1], arguments[2]);
    if count == 0 {
        return 0;
    }
    match process.descriptors.stream(descriptor) {
        Some(Stream::File(index)) => {
            use std::io::Read;
            let mut chunk = vec![0u8; count.min(0x10_0000) as usize];
            let Some(mut open) = process.file_mut(index) else {
                return negated(EBADF);
            };
            let read = match open.file.read(&mut chunk) {
                Ok(read) => read,
                Err(error) => return errno_of(&error),
            };
            if read == 0 {
                return 0;
            }
            if !write_guest(memory, buffer, &chunk[..read]) {
                return negated(EFAULT);
            }
            open.offset += read as u64;
            read as u64
        }
        Some(Stream::Socket(index)) => match process.socket_read(index, count as usize) {
            Ok(Some(bytes)) => {
                if !write_guest(memory, buffer, &bytes) {
                    return negated(EFAULT);
                }
                bytes.len() as u64
            }
            Ok(None) => 0,
            Err(errno) => errno,
        },
        Some(Stream::Pipe { index, end }) => {
            if end == PipeEnd::Write {
                return negated(EBADF);
            }
            let Some(mut pipe) = process.pipe_mut(index) else {
                return negated(EBADF);
            };
            if pipe.buffer.is_empty() {
                // End of file only when every writer has closed; otherwise the
                // read would have waited, and this emulator has no one to wait
                // for.
                return if pipe.writers == 0 {
                    0
                } else {
                    negated(EAGAIN)
                };
            }
            let take = (count as usize).min(pipe.buffer.len());
            let bytes: Vec<u8> = pipe.buffer.drain(..take).collect();
            if !write_guest(memory, buffer, &bytes) {
                return negated(EFAULT);
            }
            take as u64
        }
        // Nothing is ever readable, so a read is end of file on both.
        Some(Stream::Input | Stream::Null) => {
            if guest_bytes(memory, buffer, count).is_none() {
                return negated(EFAULT);
            }
            0
        }
        // A directory is read with `getdents64`, not `read`: a kernel answers
        // EISDIR here, and so does this.
        Some(Stream::Dir(_)) => negated(EISDIR),
        Some(Stream::Output | Stream::Error) | None => negated(EBADF),
    }
}

fn dup(arguments: &[u64; 6], process: &mut Process, minimum: u64) -> u64 {
    // `dup` takes one argument. Reading `X1` here would take whatever the guest
    // happened to leave in it, which on the second call is a pointer from the
    // first - and a minimum of that size asks for a slot far past any table.
    let Some(stream) = process.descriptors.stream(arguments[0]) else {
        return negated(EBADF);
    };
    match process.descriptors.insert(stream, minimum) {
        Some(descriptor) => {
            process.acquire(stream);
            descriptor
        }
        None => negated(EBADF),
    }
}

/// `dup3(old, new, flags)`: put the stream of `old` in the slot `new`.
fn dup3(arguments: &[u64; 6], process: &mut Process) -> u64 {
    const O_CLOEXEC: u64 = 0o2000000;
    let (old, new, flags) = (arguments[0], arguments[1], arguments[2]);
    if old == new || flags & !O_CLOEXEC != 0 {
        return negated(EINVAL);
    }
    let Some(stream) = process.descriptors.stream(old) else {
        return negated(EBADF);
    };
    if process.descriptors.install(new, stream) {
        process.acquire(stream);
        if flags & O_CLOEXEC != 0 {
            process.descriptors.mark_close_on_exec(new);
        }
        new
    } else {
        negated(EBADF)
    }
}

/// `fcntl(fd, command, argument)`: the descriptor commands this process keeps.
///
/// The flags a descriptor can carry here are the ones the emulator has a state
/// for: `FD_CLOEXEC`, which the next exec reads, and nothing else. There are no
/// file-status flags because the streams have no state to change, and a command
/// that would have to invent an answer is `EINVAL`.
fn fcntl(arguments: &[u64; 6], process: &mut Process) -> Result<u64, Unanswered> {
    const F_DUPFD: u64 = 0;
    const F_GETFD: u64 = 1;
    const F_SETFD: u64 = 2;
    const F_GETFL: u64 = 3;
    const F_SETFL: u64 = 4;
    const F_SETPIPE_SZ: u64 = 1031;
    const F_GETPIPE_SZ: u64 = 1032;
    const O_RDONLY: u64 = 0;
    const O_WRONLY: u64 = 1;
    let (descriptor, command, argument) = (arguments[0], arguments[1], arguments[2]);
    let Some(stream) = process.descriptors.stream(descriptor) else {
        return Ok(negated(EBADF));
    };
    Ok(match command {
        F_GETFD => u64::from(process.descriptors.is_close_on_exec(descriptor)),
        // `FD_CLOEXEC` is bit zero of the descriptor flags, and it is the only one
        // this emulator has a state for.
        F_SETFD => {
            const FD_CLOEXEC: u64 = 1;
            if argument & FD_CLOEXEC != 0 {
                process.descriptors.mark_close_on_exec(descriptor);
            } else {
                process.descriptors.clear_close_on_exec(descriptor);
            }
            0
        }
        F_SETFL => 0,
        // The pipe's size is a constant here, and reporting it is a true answer.
        // Resizing it is not: answering with a size the buffer does not have would
        // be a lie the guest would act on, so the run stops and says which command
        // it was.
        F_GETPIPE_SZ if matches!(stream, Stream::Pipe { .. }) => PIPE_CAPACITY as u64,
        F_SETPIPE_SZ if matches!(stream, Stream::Pipe { .. }) => {
            return Err(Unanswered {
                number: 25,
                detail: Some(format!(
                    "fcntl F_SETPIPE_SZ: this emulator's pipe is a fixed {PIPE_CAPACITY}-byte buffer and cannot be resized"
                )),
            });
        }
        F_GETPIPE_SZ | F_SETPIPE_SZ => negated(EINVAL),
        F_GETFL => match stream {
            Stream::Input => O_RDONLY,
            Stream::Output | Stream::Error | Stream::Null => O_WRONLY,
            // The file's own access mode, as the guest opened it.
            Stream::File(index) => match process.file(index) {
                Some(open) if open.writable => 2, // O_RDWR
                Some(_) => O_RDONLY,
                None => negated(EBADF),
            },
            Stream::Dir(_) => O_RDONLY,
            Stream::Pipe { end, .. } => match end {
                PipeEnd::Read => O_RDONLY,
                PipeEnd::Write => O_WRONLY,
            },
            // A socket pair is read and written, which is what a kernel reports
            // for one.
            Stream::Socket(_) => 2, // O_RDWR
        },
        F_DUPFD => match process.descriptors.insert(stream, argument) {
            Some(descriptor) => {
                process.acquire(stream);
                descriptor
            }
            None => negated(EBADF),
        },
        _ => negated(EINVAL),
    })
}

/// `fstat(fd, statbuf)`: what this process can truthfully say about a stream.
///
/// The mode says character device, because that is what a stream is here: it has
/// no file behind it and no seek. The size is the bytes the guest has written to
/// that stream, which is a real number this process holds. The user and group are
/// `-1`: this process has no identity, and zero would be a claim to be root.
fn fstat(arguments: &[u64; 6], memory: &mut GuestMemory, process: &Process) -> u64 {
    let Some(stream) = process.descriptors.stream(arguments[0]) else {
        return negated(EBADF);
    };
    use std::os::unix::fs::MetadataExt;
    let (size, kind, device, inode, metadata) = match stream {
        Stream::Input | Stream::Null => (0, StatKind::Char, 0, 0, None),
        Stream::Output => (process.io.out.len() as u64, StatKind::Char, 0, 0, None),
        Stream::Error => (process.io.err.len() as u64, StatKind::Char, 0, 0, None),
        Stream::File(index) => match process.file(index) {
            Some(open) => match open.file.metadata() {
                Ok(metadata) => (
                    metadata.len(),
                    StatKind::File,
                    metadata.dev(),
                    metadata.ino(),
                    Some(metadata),
                ),
                Err(_) => (0, StatKind::File, 0, 0, None),
            },
            None => return negated(EBADF),
        },
        Stream::Dir(index) => match process.dir(index) {
            Some(dir) => match std::fs::metadata(&dir.host) {
                Ok(metadata) => (
                    metadata.len(),
                    StatKind::Dir,
                    metadata.dev(),
                    metadata.ino(),
                    Some(metadata),
                ),
                Err(_) => (0, StatKind::Dir, 0, 0, None),
            },
            None => return negated(EBADF),
        },
        // A socket's size is what is waiting to be read at its peer, which is the
        // only number there is: this end holds what it has written, not what it can
        // read.
        Stream::Socket(index) => match process.socket(index) {
            Some(socket) => {
                let waiting = match socket.kind {
                    SocketKind::Pair { peer } => process
                        .socket(peer)
                        .map_or(0, |peer| peer.outbound.len() as u64),
                    // A host socket's bytes are the host's, and this engine has no
                    // number for them that a guest may rely on.
                    SocketKind::Host(_) => 0,
                };
                (waiting, StatKind::Socket, 0, 0, None)
            }
            None => return negated(EBADF),
        },
        // A pipe is not a file and has no size a guest may rely on: a kernel
        // reports the bytes waiting, which is what this reports.
        Stream::Pipe { index, .. } => match process.pipe(index) {
            Some(pipe) => (pipe.buffer.len() as u64, StatKind::Char, 0, 0, None),
            None => return negated(EBADF),
        },
    };
    match fill_stat(
        memory,
        arguments[1],
        size,
        kind,
        device,
        inode,
        metadata.as_ref(),
    ) {
        Ok(()) => 0,
        Err(errno) => errno,
    }
}

/// `newfstatat(dirfd, path, statbuf, flags)`: there is no filesystem here.
fn newfstatat(arguments: &[u64; 6], memory: &mut GuestMemory, process: &mut Process) -> u64 {
    use std::os::unix::fs::MetadataExt;
    /// `AT_EMPTY_PATH`: an empty path names the object the descriptor is open on.
    const AT_EMPTY_PATH: u64 = 0x1000;
    let (dirfd, path, flags) = (arguments[0], arguments[1], arguments[3]);
    let Some(shown) = guest_path(memory, path) else {
        return negated(EFAULT);
    };
    if dirfd as u32 != AT_FDCWD as u32 {
        // A descriptor names a file only when the call says so: `AT_EMPTY_PATH` and
        // an empty path is the one form of `newfstatat` that stats the descriptor
        // itself, and it is the call `busybox ls /` makes after opening a directory.
        // Without the flag the descriptor is a directory to resolve the path under,
        // which this emulator does not do, so it is refused rather than guessed at.
        if flags & AT_EMPTY_PATH == 0 || !shown.is_empty() {
            return negated(EINVAL);
        }
        let metadata = match process.descriptors.stream(dirfd) {
            Some(Stream::File(index)) => process
                .file(index)
                .and_then(|open| open.file.metadata().ok()),
            Some(Stream::Dir(index)) => process
                .dir(index)
                .and_then(|dir| std::fs::metadata(&dir.host).ok()),
            // A pipe, a socket or a standard stream has no file behind it to stat:
            // the descriptor is real and the object is not one a guest may stat.
            Some(_) => None,
            None => return negated(EBADF),
        };
        let Some(metadata) = metadata else {
            return negated(ENOENT);
        };
        let kind = if metadata.is_dir() {
            StatKind::Dir
        } else {
            StatKind::File
        };
        return match fill_stat(
            memory,
            arguments[2],
            metadata.len(),
            kind,
            metadata.dev(),
            metadata.ino(),
            Some(&metadata),
        ) {
            Ok(()) => 0,
            Err(errno) => errno,
        };
    }
    let Some(root) = process.root.clone() else {
        // No root, no files: a path that names one is not there.
        return negated(ENOENT);
    };
    let Some(path) = resolve(&root, process.working_directory(), &shown) else {
        return negated(EACCES);
    };
    let Ok(metadata) = std::fs::metadata(&path) else {
        return negated(ENOENT);
    };
    let kind = if metadata.is_dir() {
        StatKind::Dir
    } else {
        StatKind::File
    };
    match fill_stat(
        memory,
        arguments[2],
        metadata.len(),
        kind,
        metadata.dev(),
        metadata.ino(),
        Some(&metadata),
    ) {
        Ok(()) => 0,
        Err(errno) => errno,
    }
}

/// The directory listing, as `d_type` values and inodes.
///
/// The entries are sorted by name, so a listing is the same between runs of the
/// same directory: a host that hands them back in hash order would make a
/// recorded run unrepeatable for a reason that has nothing to do with the guest.
fn read_listing(
    path: &std::path::Path,
    root: Option<&std::path::Path>,
) -> std::io::Result<Vec<DirEntry>> {
    use std::os::unix::fs::DirEntryExt;
    use std::os::unix::fs::FileTypeExt;
    use std::os::unix::fs::MetadataExt;
    // A kernel's listing starts with `.` and `..`, and a program that reads a
    // directory without libc's filter expects them. `.` is the directory itself and
    // `..` its parent, or itself when it has none that this emulator can name - the
    // root of the guest's tree.
    let here = std::fs::metadata(path)?;
    // At the guest's root there is no parent a guest may name, so `..` is the root
    // itself - the same rule `resolve` follows for a path, applied to the inode.
    let parent = match root {
        Some(root) if path == root => None,
        _ => path
            .parent()
            .and_then(|parent| std::fs::metadata(parent).ok()),
    };
    let mut entries = vec![
        DirEntry {
            name: ".".to_owned(),
            ino: here.ino(),
            kind: DT_DIR,
        },
        DirEntry {
            name: "..".to_owned(),
            ino: parent.map_or(here.ino(), |parent| parent.ino()),
            kind: DT_DIR,
        },
    ];
    for entry in std::fs::read_dir(path)? {
        let entry = entry?;
        // A type for everything the host can name, so a program that decides without
        // a `stat` gets a true answer rather than `DT_UNKNOWN` for a link.
        let kind = match entry.file_type() {
            Ok(kind) if kind.is_dir() => DT_DIR,
            Ok(kind) if kind.is_file() => DT_REG,
            Ok(kind) if kind.is_symlink() => DT_LNK,
            Ok(kind) if kind.is_fifo() => DT_FIFO,
            Ok(kind) if kind.is_socket() => DT_SOCK,
            Ok(kind) if kind.is_char_device() => DT_CHR,
            Ok(kind) if kind.is_block_device() => DT_BLK,
            _ => DT_UNKNOWN,
        };
        entries.push(DirEntry {
            name: entry.file_name().to_string_lossy().into_owned(),
            ino: entry.ino(),
            kind,
        });
    }
    // Sorted, with the dots first: `.` sorts before every name and `..` before every
    // name but `.`, so the sort keeps them at the front without a special case.
    entries.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(entries)
}

/// Where each record of a listing starts, in the bytes `getdents64` writes.
///
/// The offsets are the sum of the records before each entry, which is what makes a
/// position a number a guest can hold on to and come back to: a record's own offset
/// depends on the names before it and on nothing else.
fn record_offsets(entries: &[DirEntry]) -> Vec<u64> {
    let mut offsets = Vec::with_capacity(entries.len());
    let mut at = 0u64;
    for entry in entries {
        offsets.push(at);
        let length = DIRENT64_NAME as usize + entry.name.len() + 1;
        at += (length.div_ceil(8) * 8) as u64;
    }
    offsets
}

/// `getdents64(fd, buffer, count)`: the bytes written, 0 at the end, or a
/// negative errno.
///
/// Each record is `d_ino`, `d_off`, `d_reclen`, `d_type` and the name with a NUL,
/// padded to eight bytes. The records are built whole and written at once, so a
/// buffer too small for the next record ends the call rather than filling it with
/// half a record: that is what a kernel does, and it is why a guest can read a
/// directory with any buffer at all.
fn getdents64(arguments: &[u64; 6], memory: &mut GuestMemory, process: &mut Process) -> u64 {
    let (descriptor, buffer, count) = (arguments[0], arguments[1], arguments[2]);
    let Some(stream) = process.descriptors.stream(descriptor) else {
        return negated(EBADF);
    };
    let Stream::Dir(index) = stream else {
        return negated(ENOTDIR);
    };
    let Some(mut dir) = process.dir_mut(index) else {
        return negated(EBADF);
    };
    // The listing is read now, not remembered: a file that appeared since the
    // open is in it, and one that went away is not.
    let entries = match read_listing(&dir.host, process.root()) {
        Ok(entries) => entries,
        // A directory that went away under the guest reads as empty rather than as a
        // broken descriptor: the descriptor is still open, and a kernel's listing of a
        // removed directory runs out the same way. Anything else the host refuses is
        // the host's answer about the guest's own path.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return 0,
        Err(error) => return errno_of(&error),
    };
    // Where each record starts, so the position the guest was given is the position
    // it gets: the offset of a record is the sum of the records before it, and the
    // seek below is the same arithmetic.
    let offsets = record_offsets(&entries);
    let start = offsets.partition_point(|offset| *offset < dir.position);
    let mut written: Vec<u8> = Vec::new();
    for (index, entry) in entries.iter().enumerate().skip(start) {
        let name = entry.name.as_bytes();
        let length = DIRENT64_NAME as usize + name.len() + 1;
        let record = length.div_ceil(8) * 8;
        if written.len() + record > count as usize {
            break;
        }
        let mut bytes = vec![0u8; record];
        bytes[DIRENT64_INO as usize..DIRENT64_INO as usize + 8]
            .copy_from_slice(&entry.ino.to_le_bytes());
        // `d_off` is where the next record starts, which is what a caller saves to
        // come back here.
        let next = offsets[index] + record as u64;
        bytes[DIRENT64_OFF as usize..DIRENT64_OFF as usize + 8]
            .copy_from_slice(&next.to_le_bytes());
        bytes[DIRENT64_RECLEN as usize..DIRENT64_RECLEN as usize + 2]
            .copy_from_slice(&(record as u16).to_le_bytes());
        bytes[DIRENT64_TYPE as usize] = entry.kind;
        bytes[DIRENT64_NAME as usize..DIRENT64_NAME as usize + name.len()].copy_from_slice(name);
        written.extend_from_slice(&bytes);
        dir.position = next;
    }
    if written.is_empty() {
        return 0;
    }
    if !write_guest(memory, buffer, &written) {
        return negated(EFAULT);
    }
    written.len() as u64
}

/// `mkdirat(dirfd, path, mode)`: 0, or a negative errno.
///
/// The mode is accepted and not applied: this emulator has no permissions of its
/// own, and the host's `umask` decides what a directory gets. Saying that here is
/// better than pretending the guest's mode was honoured.
fn mkdirat(arguments: &[u64; 6], memory: &GuestMemory, process: &mut Process) -> u64 {
    let (dirfd, path) = (arguments[0], arguments[1]);
    let Some(shown) = guest_path(memory, path) else {
        return negated(EFAULT);
    };
    if dirfd as u32 != AT_FDCWD as u32 {
        return negated(EINVAL);
    }
    let Some(root) = process.root.clone() else {
        return negated(EACCES);
    };
    let Some(path) = resolve(&root, process.working_directory(), &shown) else {
        return negated(EACCES);
    };
    match std::fs::create_dir(&path) {
        Ok(()) => 0,
        Err(error) => errno_of(&error),
    }
}

/// `faccessat(dirfd, path, mode, flags)`: 0 when the guest may use the path as asked.
///
/// `rm` asks this before it removes anything, which is why a program that deletes a file
/// stops here.
///
/// The mode bits are `F_OK`, `R_OK`, `W_OK` and `X_OK`, and the answer is the owner's bits
/// because this process owns every file under its root: it created them. A path that is
/// not there is `ENOENT`, which is the same answer a kernel gives for `F_OK` on a path
/// that does not exist - the check is about the path first and the permissions second.
fn faccessat(arguments: &[u64; 6], memory: &GuestMemory, process: &mut Process) -> u64 {
    use std::os::unix::fs::PermissionsExt;
    const X_OK: u64 = 1;
    const W_OK: u64 = 2;
    const R_OK: u64 = 4;
    let (dirfd, path, mode) = (arguments[0], arguments[1], arguments[2]);
    let Some(shown) = guest_path(memory, path) else {
        return negated(EFAULT);
    };
    if dirfd as u32 != AT_FDCWD as u32 {
        return negated(EINVAL);
    }
    let Some(root) = process.root.clone() else {
        return negated(EACCES);
    };
    let Some(path) = resolve(&root, process.working_directory(), &shown) else {
        return negated(EACCES);
    };
    let Ok(metadata) = std::fs::metadata(&path) else {
        return negated(ENOENT);
    };
    if mode == 0 {
        return 0;
    }
    let bits = metadata.permissions().mode();
    let readable = mode & R_OK == 0 || bits & 0o400 != 0;
    let writable = mode & W_OK == 0 || bits & 0o200 != 0;
    let executable = mode & X_OK == 0 || bits & 0o100 != 0;
    if readable && writable && executable {
        0
    } else {
        negated(EACCES)
    }
}

/// `linkat(olddirfd, oldpath, newdirfd, newpath, flags)`: a second name for a file.
///
/// A hard link is the file itself under another name, so both paths resolve under the root
/// and a link cannot name something outside it. `flags` carries `AT_SYMLINK_FOLLOW`, which
/// decides whether a symbolic link at `oldpath` is followed; this emulator has no symbolic
/// links of its own to follow, so the flag changes nothing here and is accepted rather than
/// refused - a guest that passes it is asking for the behaviour it already gets.
fn linkat(arguments: &[u64; 6], memory: &GuestMemory, process: &mut Process) -> u64 {
    let (old_dirfd, old_path, new_dirfd, new_path) =
        (arguments[0], arguments[1], arguments[2], arguments[3]);
    if old_dirfd as u32 != AT_FDCWD as u32 || new_dirfd as u32 != AT_FDCWD as u32 {
        return negated(EINVAL);
    }
    let Some(old_shown) = guest_path(memory, old_path) else {
        return negated(EFAULT);
    };
    let Some(new_shown) = guest_path(memory, new_path) else {
        return negated(EFAULT);
    };
    let Some(root) = process.root.clone() else {
        return negated(EACCES);
    };
    let Some(old) = resolve(&root, process.working_directory(), &old_shown) else {
        return negated(EACCES);
    };
    let Some(new) = resolve(&root, process.working_directory(), &new_shown) else {
        return negated(EACCES);
    };
    match std::fs::hard_link(&old, &new) {
        Ok(()) => 0,
        Err(error) => errno_of(&error),
    }
}

/// `readlinkat(dirfd, path, buffer, size)`: the target of a symbolic link under the root.
///
/// It answered `ENOENT` for every path, which was honest about `/proc/self/exe` - there is
/// no `/proc` here - and wrong about a link the guest's own tree holds. A link inside the
/// root is a real link on the host, and a program that reads it should see its target.
///
/// The answer is the number of bytes written, with no terminator, truncated to `size` the
/// way a kernel truncates: a caller that asks for fewer bytes than the target holds gets
/// that many and no error, and finds out by the count.
fn readlinkat(arguments: &[u64; 6], memory: &mut GuestMemory, process: &mut Process) -> u64 {
    use std::os::unix::ffi::OsStrExt;
    let (dirfd, path, buffer, size) = (arguments[0], arguments[1], arguments[2], arguments[3]);
    let Some(shown) = guest_path(memory, path) else {
        return negated(EFAULT);
    };
    if dirfd as u32 != AT_FDCWD as u32 {
        return negated(EINVAL);
    }
    let Some(root) = process.root.clone() else {
        return negated(EACCES);
    };
    // The last component must not be followed: that is the whole question the call asks.
    // `resolve` refuses a path whose final component is a link, which is right for a call
    // that opens the target and wrong here, so only the directory above it is resolved.
    let (above, name) = match shown.rfind('/') {
        Some(0) => ("/".to_owned(), &shown[1..]),
        Some(index) => (shown[..index].to_owned(), &shown[index + 1..]),
        None => (".".to_owned(), shown.as_str()),
    };
    if name.is_empty() || name == "." || name == ".." {
        return negated(EINVAL);
    }
    let Some(above) = resolve(&root, process.working_directory(), &above) else {
        return negated(EACCES);
    };
    let path = above.join(name);
    let Ok(metadata) = std::fs::symlink_metadata(&path) else {
        return negated(ENOENT);
    };
    if !metadata.file_type().is_symlink() {
        // A path that is not a link is `EINVAL`, not an empty answer: the call asked the
        // wrong question of a path that exists.
        return negated(EINVAL);
    }
    let Ok(target) = std::fs::read_link(&path) else {
        return negated(EINVAL);
    };
    let bytes = target.as_os_str().as_bytes();
    let count = bytes.len().min(size as usize);
    for (index, byte) in bytes[..count].iter().enumerate() {
        if memory
            .write_width(buffer + index as u64, 1, u64::from(*byte))
            .is_err()
        {
            return negated(EFAULT);
        }
    }
    count as u64
}

/// `unlinkat(dirfd, path, flags)`: 0, or a negative errno.
///
/// `AT_REMOVEDIR` removes a directory and anything else removes a file, which is
/// how `rmdir` and `unlink` reach a kernel. A directory that still holds
/// something is `ENOTEMPTY` from the host, which is the true answer.
fn unlinkat(arguments: &[u64; 6], memory: &GuestMemory, process: &mut Process) -> u64 {
    /// `AT_REMOVEDIR`: remove a directory rather than a file.
    const AT_REMOVEDIR: u64 = 0x200;
    let (dirfd, path, flags) = (arguments[0], arguments[1], arguments[2]);
    let Some(shown) = guest_path(memory, path) else {
        return negated(EFAULT);
    };
    if dirfd as u32 != AT_FDCWD as u32 {
        return negated(EINVAL);
    }
    let Some(root) = process.root.clone() else {
        return negated(EACCES);
    };
    let Some(path) = resolve(&root, process.working_directory(), &shown) else {
        return negated(EACCES);
    };
    let result = if flags & AT_REMOVEDIR != 0 {
        std::fs::remove_dir(&path)
    } else {
        std::fs::remove_file(&path)
    };
    match result {
        Ok(()) => 0,
        Err(error) => errno_of(&error),
    }
}

/// `renameat(olddirfd, oldpath, newdirfd, newpath)`: 0, or a negative errno.
///
/// Both paths resolve under the root, so a rename cannot move something out of it.
fn renameat(arguments: &[u64; 6], memory: &GuestMemory, process: &mut Process) -> u64 {
    let (old_dirfd, old_path, new_dirfd, new_path) =
        (arguments[0], arguments[1], arguments[2], arguments[3]);
    if old_dirfd as u32 != AT_FDCWD as u32 || new_dirfd as u32 != AT_FDCWD as u32 {
        return negated(EINVAL);
    }
    let Some(old_shown) = guest_path(memory, old_path) else {
        return negated(EFAULT);
    };
    let Some(new_shown) = guest_path(memory, new_path) else {
        return negated(EFAULT);
    };
    let Some(root) = process.root.clone() else {
        return negated(EACCES);
    };
    let cwd = process.working_directory().to_owned();
    let Some(from) = resolve(&root, &cwd, &old_shown) else {
        return negated(EACCES);
    };
    let Some(to) = resolve(&root, &cwd, &new_shown) else {
        return negated(EACCES);
    };
    match std::fs::rename(&from, &to) {
        Ok(()) => 0,
        Err(error) => errno_of(&error),
    }
}

/// `chdir(path)`: 0, or a negative errno.
///
/// The working directory is a path inside the root, and a relative path after it
/// starts there. `..` is refused as it is everywhere else, so a guest cannot walk
/// out of its root by changing into it and back out again.
fn chdir(arguments: &[u64; 6], memory: &GuestMemory, process: &mut Process) -> u64 {
    let Some(shown) = guest_path(memory, arguments[0]) else {
        return negated(EFAULT);
    };
    let Some(root) = process.root.clone() else {
        return negated(EACCES);
    };
    let Some(path) = resolve(&root, process.working_directory(), &shown) else {
        return negated(EACCES);
    };
    match std::fs::metadata(&path) {
        Ok(metadata) if metadata.is_dir() => {
            process.set_working_directory(guest_form(&root, &path));
            0
        }
        Ok(_) => negated(ENOTDIR),
        Err(error) => errno_of(&error),
    }
}

/// The guest's own spelling of a host path under the root: `/` for the root, and
/// `/a/b` for a directory two deep.
fn guest_form(root: &std::path::Path, path: &std::path::Path) -> String {
    let relative = path.strip_prefix(root).unwrap_or(std::path::Path::new(""));
    let text = relative.to_string_lossy().replace('\\', "/");
    if text.is_empty() {
        "/".to_owned()
    } else {
        format!("/{text}")
    }
}

/// Refuse a call because the run was not granted the network, and say so once.
///
/// The errno is what the guest sees; the note is what the run prints, so a guest
/// that dies on `EACCES` leaves behind the reason rather than a puzzle.
fn refuse_the_network(process: &mut Process) -> u64 {
    process.note_once(
        "network: this run was not granted the network, so socket, connect and bind answer EACCES; \
         a run that should have it asks for Permissions::network()",
    );
    negated(EACCES)
}

/// `socket(domain, type, protocol)`: a stream socket whose peer will be the host.
///
/// `AF_INET` and `AF_INET6` with `SOCK_STREAM`, and nothing else: a datagram
/// socket has message boundaries this descriptor model has nowhere to put, and a
/// socket pair comes from `socketpair` rather than from a family the host would
/// have to be asked about.
fn socket(arguments: &[u64; 6], process: &mut Process) -> u64 {
    // A socket on a host address family is a socket that can reach the host, which
    // is what the permission governs. `socketpair` is not refused with it: both of
    // its ends are in this run, so it reaches nothing.
    if !process.permissions().may_reach_the_host() {
        return refuse_the_network(process);
    }
    const AF_INET: u64 = 2;
    const AF_INET6: u64 = 10;
    const SOCK_STREAM: u64 = 1;
    // The two flags a guest may pass in the type. Both are accepted and ignored:
    // every socket here is non-blocking from the moment it exists, and a
    // descriptor is close-on-exec only when the guest asks for it.
    const SOCK_CLOEXEC: u64 = 0x8_0000;
    const SOCK_NONBLOCK: u64 = 0x800;
    let (domain, kind, protocol) = (arguments[0], arguments[1], arguments[2]);
    let family = match domain {
        AF_INET => 2u16,
        AF_INET6 => 10u16,
        _ => return negated(EAFNOSUPPORT),
    };
    if kind & !(SOCK_CLOEXEC | SOCK_NONBLOCK) != SOCK_STREAM {
        return negated(EOPNOTSUPP);
    }
    if protocol != 0 {
        return negated(EOPNOTSUPP);
    }
    match process.make_host_socket(family) {
        Some(descriptor) => descriptor,
        None => negated(EMFILE),
    }
}

/// The host address a guest's `sockaddr` names, when it names one this emulator
/// can reach.
fn sockaddr_of(
    memory: &GuestMemory,
    address: u64,
    length: u64,
    family: u16,
) -> Option<std::net::SocketAddr> {
    use crate::layout::{SOCKADDR_IN, SOCKADDR_IN6, SOCKADDR_UN, field};
    let (fields, size) = match family {
        2 => (SOCKADDR_IN, 16u64),
        10 => (SOCKADDR_IN6, 28u64),
        _ => (SOCKADDR_UN, 110u64),
    };
    if length < size {
        return None;
    }
    let port_at = field(fields, "sin_port")
        .or_else(|| field(fields, "sin6_port"))?
        .offset as u64;
    let address_at = field(fields, "sin_addr")
        .or_else(|| field(fields, "sin6_addr"))?
        .offset as u64;
    let bytes = guest_bytes(memory, address, size)?;
    let port = u16::from_be_bytes(
        bytes[port_at as usize..port_at as usize + 2]
            .try_into()
            .ok()?,
    );
    match family {
        2 => {
            let octets: [u8; 4] = bytes[address_at as usize..address_at as usize + 4]
                .try_into()
                .ok()?;
            Some(std::net::SocketAddr::from((
                std::net::Ipv4Addr::from(octets),
                port,
            )))
        }
        10 => {
            let octets: [u8; 16] = bytes[address_at as usize..address_at as usize + 16]
                .try_into()
                .ok()?;
            Some(std::net::SocketAddr::from((
                std::net::Ipv6Addr::from(octets),
                port,
            )))
        }
        _ => None,
    }
}

/// `connect(fd, address, length)`: the one call here that waits.
///
/// `std` has no non-blocking connect, so this asks the host to connect and waits
/// for the answer, for at most 200 ms. That is a bounded wait and not the "nothing
/// blocks" the rest of the engine keeps: a guest that connects to something that
/// does not answer gets `ETIMEDOUT` after that, rather than an `EAGAIN` it could
/// poll for. The bound is short enough that a run is never a property of the
/// network, and the honest widening is a raw socket and `EINPROGRESS`, which needs
/// an FFI call this engine does not have yet.
fn connect(arguments: &[u64; 6], memory: &GuestMemory, process: &mut Process) -> u64 {
    if !process.permissions().may_reach_the_host() {
        return refuse_the_network(process);
    }
    let (descriptor, address, length) = (arguments[0], arguments[1], arguments[2]);
    let Some(Stream::Socket(index)) = process.descriptors.stream(descriptor) else {
        return negated(EBADF);
    };
    let family = {
        let Some(socket) = process.socket(index) else {
            return negated(EBADF);
        };
        match socket.kind {
            SocketKind::Host(HostStream::Declared { family }) => family,
            SocketKind::Host(HostStream::Connected(_) | HostStream::Connecting(_)) => {
                return negated(EISCONN);
            }
            // A listener is already bound to something: connecting it would be a
            // second meaning for one descriptor.
            SocketKind::Host(HostStream::Listener(_)) => return negated(EINVAL),
            SocketKind::Pair { .. } => return negated(EISCONN),
        }
    };
    // The address is checked by parsing it, and the guest's own bytes are what goes
    // to the host: one conversion fewer, and one fewer place for a byte order to be
    // got wrong twice.
    if sockaddr_of(memory, address, length, family).is_none() {
        return negated(EINVAL);
    }
    let Some(bytes) = guest_bytes(memory, address, length.min(128)) else {
        return negated(EFAULT);
    };
    let stream = match crate::host::nonblocking_stream(family) {
        Ok(stream) => stream,
        Err(error) => return errno_of(&error),
    };
    let connecting = match crate::host::connect_stream(&stream, bytes) {
        Ok(()) => false,
        // A non-blocking connect answers `EINPROGRESS` while the handshake runs: the
        // guest polls for writability and then asks SO_ERROR how it ended. It is
        // matched by number and not by `ErrorKind`, because the kind for it is
        // `InProgress` rather than `WouldBlock` and a match on the kind would fall
        // through to `EIO` - which is what it did the first time.
        Err(error) if error.raw_os_error() == Some(EINPROGRESS as i32) => true,
        Err(error) => return errno_of(&error),
    };
    let mut objects = process.objects.borrow_mut();
    let Some(Some(socket)) = objects.sockets.get_mut(index) else {
        return negated(EBADF);
    };
    socket.kind = SocketKind::Host(if connecting {
        HostStream::Connecting(stream)
    } else {
        HostStream::Connected(stream)
    });
    if connecting { negated(EINPROGRESS) } else { 0 }
}

/// Write a host address into the guest's `sockaddr`, and its length into the
/// guest's length word, the way a kernel reports where a connection came from.
fn write_sockaddr(
    memory: &mut GuestMemory,
    address: u64,
    length: u64,
    peer: std::net::SocketAddr,
) -> bool {
    use crate::layout::{SOCKADDR_IN, SOCKADDR_IN6, field};
    let (fields, size) = match peer {
        std::net::SocketAddr::V4(_) => (SOCKADDR_IN, 16u64),
        std::net::SocketAddr::V6(_) => (SOCKADDR_IN6, 28u64),
    };
    let family = if matches!(peer, std::net::SocketAddr::V4(_)) {
        2u16
    } else {
        10u16
    };
    let mut image = vec![0u8; size as usize];
    image[0..2].copy_from_slice(&family.to_ne_bytes());
    let port_at = field(fields, "sin_port")
        .or_else(|| field(fields, "sin6_port"))
        .map_or(2, |field| field.offset);
    let address_at = field(fields, "sin_addr")
        .or_else(|| field(fields, "sin6_addr"))
        .map_or(4, |field| field.offset);
    match peer {
        std::net::SocketAddr::V4(peer) => {
            image[port_at..port_at + 2].copy_from_slice(&peer.port().to_be_bytes());
            image[address_at..address_at + 4].copy_from_slice(&peer.ip().octets());
        }
        std::net::SocketAddr::V6(peer) => {
            image[port_at..port_at + 2].copy_from_slice(&peer.port().to_be_bytes());
            image[address_at..address_at + 16].copy_from_slice(&peer.ip().octets());
            let scope_at = field(fields, "sin6_scope_id").map_or(24, |field| field.offset);
            image[scope_at..scope_at + 4].copy_from_slice(&peer.scope_id().to_ne_bytes());
        }
    }
    let copied = if address == 0 {
        true
    } else {
        write_guest(memory, address, &image)
    };
    // The length word is written whether or not the address was: a kernel updates it
    // in place, and a guest that passed a short buffer relies on the real length.
    copied && (length == 0 || write_guest(memory, length, &(size as u32).to_le_bytes()))
}

/// `bind(fd, address, length)`: give a declared socket a host listener.
///
/// `std` has no bind without listen, so this binds and listens in one call and
/// `listen` afterwards is a no-op that succeeds. The backlog is the host's.
fn bind(arguments: &[u64; 6], memory: &GuestMemory, process: &mut Process) -> u64 {
    if !process.permissions().may_reach_the_host() {
        return refuse_the_network(process);
    }
    let (descriptor, address, length) = (arguments[0], arguments[1], arguments[2]);
    let Some(Stream::Socket(index)) = process.descriptors.stream(descriptor) else {
        return negated(EBADF);
    };
    let family = {
        let Some(socket) = process.socket(index) else {
            return negated(EBADF);
        };
        match socket.kind {
            SocketKind::Host(HostStream::Declared { family }) => family,
            SocketKind::Host(_) | SocketKind::Pair { .. } => return negated(EINVAL),
        }
    };
    let Some(target) = sockaddr_of(memory, address, length, family) else {
        return negated(EINVAL);
    };
    match std::net::TcpListener::bind(target) {
        Ok(listener) => {
            if listener.set_nonblocking(true).is_err() {
                return negated(EIO);
            }
            let mut objects = process.objects.borrow_mut();
            let Some(Some(socket)) = objects.sockets.get_mut(index) else {
                return negated(EBADF);
            };
            socket.kind = SocketKind::Host(HostStream::Listener(listener));
            0
        }
        Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => negated(EADDRINUSE),
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => negated(EACCES),
        Err(error) => errno_of(&error),
    }
}

/// `listen(fd, backlog)`: a socket bound here is already listening.
///
/// Answered as the no-op it is, rather than refused: a guest that binds and then
/// listens is doing what a program does, and the backlog is the host's.
fn listen(arguments: &[u64; 6], process: &Process) -> u64 {
    let Some(Stream::Socket(index)) = process.descriptors.stream(arguments[0]) else {
        return negated(EBADF);
    };
    match process.socket(index) {
        Some(socket) => match socket.kind {
            SocketKind::Host(HostStream::Listener(_)) => 0,
            _ => negated(EINVAL),
        },
        None => negated(EBADF),
    }
}

/// `accept(fd, address, length)`: the next connection a listener has.
///
/// Non-blocking, so a listener with nothing waiting answers `EAGAIN` and the guest
/// polls. The connection that is taken becomes a descriptor of its own, which is
/// what a kernel does with it.
fn accept(arguments: &[u64; 6], memory: &mut GuestMemory, process: &mut Process) -> u64 {
    let (descriptor, address, length) = (arguments[0], arguments[1], arguments[2]);
    let Some(Stream::Socket(index)) = process.descriptors.stream(descriptor) else {
        return negated(EBADF);
    };
    let accepted = {
        let Some(socket) = process.socket(index) else {
            return negated(EBADF);
        };
        let SocketKind::Host(HostStream::Listener(listener)) = &socket.kind else {
            return negated(EINVAL);
        };
        listener.accept()
    };
    match accepted {
        Ok((stream, peer)) => {
            if stream.set_nonblocking(true).is_err() {
                return negated(EIO);
            }
            let Some(new_descriptor) = process.add_host_stream(stream) else {
                return negated(EMFILE);
            };
            if !write_sockaddr(memory, address, length, peer) {
                return negated(EFAULT);
            }
            new_descriptor
        }
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => negated(EAGAIN),
        Err(error) => errno_of(&error),
    }
}

/// `getsockname(fd, address, length)`: what this end is bound or connected to.
fn getsockname(arguments: &[u64; 6], memory: &mut GuestMemory, process: &Process) -> u64 {
    let (descriptor, address, length) = (arguments[0], arguments[1], arguments[2]);
    let Some(Stream::Socket(index)) = process.descriptors.stream(descriptor) else {
        return negated(EBADF);
    };
    let Some(socket) = process.socket(index) else {
        return negated(EBADF);
    };
    let local = match &socket.kind {
        SocketKind::Host(HostStream::Listener(listener)) => listener.local_addr(),
        SocketKind::Host(HostStream::Connected(stream) | HostStream::Connecting(stream)) => {
            stream.local_addr()
        }
        SocketKind::Host(HostStream::Declared { .. }) | SocketKind::Pair { .. } => {
            return negated(EINVAL);
        }
    };
    match local {
        Ok(local) => {
            if write_sockaddr(memory, address, length, local) {
                0
            } else {
                negated(EFAULT)
            }
        }
        Err(error) => errno_of(&error),
    }
}

/// `getpeername(fd, address, length)`: who the other end is.
fn getpeername(arguments: &[u64; 6], memory: &mut GuestMemory, process: &Process) -> u64 {
    let (descriptor, address, length) = (arguments[0], arguments[1], arguments[2]);
    let Some(Stream::Socket(index)) = process.descriptors.stream(descriptor) else {
        return negated(EBADF);
    };
    let Some(socket) = process.socket(index) else {
        return negated(EBADF);
    };
    let SocketKind::Host(HostStream::Connected(stream)) = &socket.kind else {
        return negated(ENOTCONN);
    };
    match stream.peer_addr() {
        Ok(peer) => {
            if write_sockaddr(memory, address, length, peer) {
                0
            } else {
                negated(EFAULT)
            }
        }
        Err(error) => errno_of(&error),
    }
}

/// `setsockopt(fd, level, name, value, length)`: one option, accepted and ignored.
///
/// `SO_REUSEADDR` is the option a server sets before it binds, and honouring it here
/// would mean nothing: the host socket is bound once and closed with the run. So it
/// is accepted and ignored rather than refused, because a program that sets it is
/// doing the ordinary thing. Every other option is refused with the level and the
/// name in the report, since an option this engine silently dropped is a program
/// behaving differently for a reason nobody can see.
fn setsockopt(
    arguments: &[u64; 6],
    memory: &GuestMemory,
    process: &Process,
) -> Result<u64, Unanswered> {
    const SOL_SOCKET: u64 = 1;
    const SO_REUSEADDR: u64 = 2;
    let (descriptor, level, name) = (arguments[0], arguments[1], arguments[2]);
    let Some(Stream::Socket(index)) = process.descriptors.stream(descriptor) else {
        return Ok(negated(EBADF));
    };
    if process.socket(index).is_none() {
        return Ok(negated(EBADF));
    }
    if level == SOL_SOCKET && name == SO_REUSEADDR {
        return Ok(0);
    }
    let _ = memory;
    Err(Unanswered {
        number: 208,
        detail: Some(format!(
            "setsockopt level {level} option {name}: only SOL_SOCKET/SO_REUSEADDR is accepted, \
             and it is accepted and ignored"
        )),
    })
}

/// `getsockopt(fd, level, name, value, length)`: nothing to report yet.
fn getsockopt(
    arguments: &[u64; 6],
    memory: &GuestMemory,
    process: &mut Process,
) -> Result<u64, Unanswered> {
    const SOL_SOCKET: u64 = 1;
    const SO_REUSEADDR: u64 = 2;
    let (descriptor, level, name) = (arguments[0], arguments[1], arguments[2]);
    let Some(Stream::Socket(index)) = process.descriptors.stream(descriptor) else {
        return Ok(negated(EBADF));
    };
    let Some(socket) = process.socket(index) else {
        return Ok(negated(EBADF));
    };
    const SO_ERROR: u64 = 4;
    if level == SOL_SOCKET && name == SO_ERROR {
        let (answer, finished) = match &socket.kind {
            SocketKind::Host(HostStream::Connecting(stream)) => {
                match crate::host::take_error(stream) {
                    // Zero means the handshake completed; anything else is the error
                    // that ended it, and SO_ERROR clears as it reports.
                    Ok(0) => (0, true),
                    Ok(error) => (negated(error as u64), false),
                    Err(error) => return Ok(errno_of(&error)),
                }
            }
            // An established connection has nothing pending, and a socket that never
            // started has nothing to report.
            _ => (0, false),
        };
        drop(socket);
        if finished {
            // The connection is up: the descriptor is a stream from here on, and a
            // program that asks again gets what a connected socket answers.
            let mut objects = process.objects.borrow_mut();
            if let Some(Some(socket)) = objects.sockets.get_mut(index)
                && let SocketKind::Host(HostStream::Connecting(stream)) = std::mem::replace(
                    &mut socket.kind,
                    SocketKind::Host(HostStream::Declared { family: 0 }),
                )
            {
                let _ = stream;
                if let Some(Some(socket)) = objects.sockets.get_mut(index) {
                    socket.kind = SocketKind::Host(HostStream::Connected(stream));
                }
            }
        }
        let _ = memory;
        return Ok(answer);
    }
    if level == SOL_SOCKET && name == SO_REUSEADDR {
        // Nothing was kept, so what it reports is what was set: nothing.
        let _ = memory;
        return Ok(0);
    }
    let _ = memory;
    Err(Unanswered {
        number: 209,
        detail: Some(format!(
            "getsockopt level {level} option {name}: this emulator sets no other option it can \
             report"
        )),
    })
}

/// `accept4(fd, address, length, flags)`: `accept`, with two flags accepted.
///
/// `SOCK_CLOEXEC` and `SOCK_NONBLOCK` are accepted and ignored for the same reason
/// the flags on `openat` are: the accepted socket is non-blocking already, and a
/// descriptor is close-on-exec only when the guest asks for it.
fn accept4(arguments: &[u64; 6], memory: &mut GuestMemory, process: &mut Process) -> u64 {
    const SOCK_CLOEXEC: u64 = 0x8_0000;
    const SOCK_NONBLOCK: u64 = 0x800;
    if arguments[3] & !(SOCK_CLOEXEC | SOCK_NONBLOCK) != 0 {
        return negated(EINVAL);
    }
    accept(arguments, memory, process)
}

/// `shutdown(fd, how)`: half-close a connected stream.
fn shutdown(arguments: &[u64; 6], process: &Process) -> u64 {
    let (descriptor, how) = (arguments[0], arguments[1]);
    let Some(Stream::Socket(index)) = process.descriptors.stream(descriptor) else {
        return negated(EBADF);
    };
    let Some(socket) = process.socket(index) else {
        return negated(EBADF);
    };
    let SocketKind::Host(HostStream::Connected(stream)) = &socket.kind else {
        return negated(ENOTCONN);
    };
    let how = match how {
        0 => std::net::Shutdown::Read,
        1 => std::net::Shutdown::Write,
        2 => std::net::Shutdown::Both,
        _ => return negated(EINVAL),
    };
    match stream.shutdown(how) {
        Ok(()) => 0,
        Err(error) => errno_of(&error),
    }
}

/// `socketpair(domain, type, protocol, sv)`: two ends of one socket.
///
/// Only `AF_UNIX`/`SOCK_STREAM` is made here, and anything else is refused by name
/// rather than approximated: a datagram socket has message boundaries this
/// descriptor model has nowhere to put, and half of one is worse than none.
fn socketpair(arguments: &[u64; 6], memory: &mut GuestMemory, process: &mut Process) -> u64 {
    // Deliberately not behind the permission: a pair's ends are both in this run, so
    // it reaches nothing. The permission is about reaching the host, and this is the
    // socket a run without it can still have.
    const AF_UNIX: u64 = 1;
    const SOCK_STREAM: u64 = 1;
    let (domain, kind, protocol, array) = (arguments[0], arguments[1], arguments[2], arguments[3]);
    if domain != AF_UNIX {
        return negated(EAFNOSUPPORT);
    }
    if kind != SOCK_STREAM || protocol != 0 {
        return negated(EOPNOTSUPP);
    }
    let Some((first, second)) = process.make_socket_pair() else {
        return negated(EMFILE);
    };
    if !write_guest(memory, array, &first.to_le_bytes())
        || !write_guest(memory, array + 4, &second.to_le_bytes())
    {
        // The descriptors are already made; closing them is what a kernel does
        // when the array cannot be written.
        let first_stream = process.descriptors.stream(first);
        let second_stream = process.descriptors.stream(second);
        process.descriptors.close(first);
        process.descriptors.close(second);
        if let Some(stream) = first_stream {
            process.release(stream);
        }
        if let Some(stream) = second_stream {
            process.release(stream);
        }
        return negated(EFAULT);
    }
    0
}

/// `pipe2(fds, flags)`: 0, with the read end and the write end written into the
/// guest's array in that order, or a negative errno.
///
/// The flags are `O_CLOEXEC` and `O_NONBLOCK`, and both are accepted and ignored:
/// nothing is inherited across an `exec` here, and every read that would block
/// answers `EAGAIN` anyway, which is what non-blocking means.
fn pipe2(arguments: &[u64; 6], memory: &mut GuestMemory, process: &mut Process) -> u64 {
    use crate::abi::open::{O_CLOEXEC, O_NONBLOCK};
    let (array, flags) = (arguments[0], arguments[1]);
    if flags & !(O_CLOEXEC | O_NONBLOCK) != 0 {
        return negated(EINVAL);
    }
    let Some((read, write)) = process.make_pipe() else {
        return negated(ENOMEM);
    };
    if !write_guest(memory, array, &read.to_le_bytes())
        || !write_guest(memory, array + 4, &write.to_le_bytes())
    {
        // The descriptors are already made; closing them is what a kernel does
        // when the array cannot be written.
        let read_stream = process.descriptors.stream(read);
        let write_stream = process.descriptors.stream(write);
        process.descriptors.close(read);
        process.descriptors.close(write);
        if let Some(stream) = read_stream {
            process.release(stream);
        }
        if let Some(stream) = write_stream {
            process.release(stream);
        }
        return negated(EFAULT);
    }
    if flags & O_CLOEXEC != 0 {
        process.descriptors.mark_close_on_exec(read);
        process.descriptors.mark_close_on_exec(write);
    }
    0
}

/// A path out of the guest's memory, up to its terminator.
fn guest_path(memory: &GuestMemory, address: u64) -> Option<String> {
    /// The longest path this emulator will read.
    const PATH_LIMIT: usize = 4096;
    let mut bytes = Vec::new();
    for offset in 0..PATH_LIMIT {
        let byte = guest_bytes(memory, address + offset as u64, 1)?;
        if byte[0] == 0 {
            return String::from_utf8(bytes).ok();
        }
        bytes.push(byte[0]);
    }
    None
}

/// Write a `struct stat` into guest memory from the offsets in [`crate::layout`].
#[allow(clippy::too_many_arguments)]
/// `statfs(path, buf)`: what the guest's filesystem reports about itself.
///
/// The file model is a host directory, so the numbers are the host filesystem's,
/// read with `statfs` on the resolved host path. Every field is copied by the
/// offset `layout::STATFS` names rather than by a host structure's shape, and the
/// counts are the host's real ones: a fabricated capacity is the class of lie
/// this table exists to avoid, and `df` would print it as though it were true.
fn statfs(arguments: &[u64; 6], memory: &mut GuestMemory, process: &Process) -> u64 {
    /// The longest path this emulator will read, so a guest pointer that runs off
    /// the end of a mapping stops here rather than walking memory.
    const PATH_LIMIT: usize = 4096;
    let (path, buffer) = (arguments[0], arguments[1]);
    let mut bytes = Vec::new();
    for offset in 0..PATH_LIMIT {
        let Some(byte) = guest_bytes(memory, path + offset as u64, 1) else {
            return negated(EFAULT);
        };
        if byte[0] == 0 {
            break;
        }
        bytes.push(byte[0]);
    }
    let Ok(text) = String::from_utf8(bytes) else {
        return negated(ENOENT);
    };
    let Some(root) = process.root() else {
        return negated(ENOENT);
    };
    let Some(host) = resolve(root, process.working_directory(), &text) else {
        return negated(ENOENT);
    };
    fill_statfs(memory, buffer, &host)
}

/// `fstatfs(fd, buf)`: the same numbers, for the filesystem the descriptor is on.
///
/// A file or a directory descriptor answers with the filesystem its own host path
/// sits on. The three streams and `/dev/null` do not: they are the emulator's own
/// streams rather than a filesystem it models, and answering with the root's
/// numbers would tell the guest its stdout was the root directory. That is a
/// refusal by name instead.
fn fstatfs(
    arguments: &[u64; 6],
    memory: &mut GuestMemory,
    process: &Process,
) -> Result<u64, Unanswered> {
    let (descriptor, buffer) = (arguments[0], arguments[1]);
    let Some(stream) = process.descriptors.stream(descriptor) else {
        return Ok(negated(EBADF));
    };
    let host = match stream {
        Stream::File(index) => {
            let Some(open) = process.file(index) else {
                return Ok(negated(EBADF));
            };
            let guest = open.path.clone();
            drop(open);
            let Some(root) = process.root() else {
                return Ok(negated(ENOENT));
            };
            match resolve(root, process.working_directory(), &guest) {
                Some(path) => path,
                None => return Ok(negated(ENOENT)),
            }
        }
        Stream::Dir(index) => {
            let Some(dir) = process.dir(index) else {
                return Ok(negated(EBADF));
            };
            dir.host.clone()
        }
        Stream::Input
        | Stream::Output
        | Stream::Error
        | Stream::Null
        | Stream::Pipe { .. }
        | Stream::Socket(_) => {
            return Err(Unanswered {
                number: SYS_FSTATFS,
                detail: Some(
                    "fstatfs refused for a stream: the guest's three streams, /dev/null, its pipes and its sockets are the emulator's own, and it models no filesystem for them"
                        .to_owned(),
                ),
            });
        }
    };
    Ok(fill_statfs(memory, buffer, &host))
}

/// Write `host`'s filesystem numbers into the guest's `statfs` at `buffer`.
fn fill_statfs(memory: &mut GuestMemory, buffer: u64, host: &std::path::Path) -> u64 {
    use crate::layout::{STATFS, STATFS_SIZE, field};
    let Some(numbers) = crate::host::statfs_of(host) else {
        return negated(ENOENT);
    };
    let mut image = [0u8; STATFS_SIZE];
    for (name, value) in [
        ("f_type", numbers.f_type),
        ("f_bsize", numbers.f_bsize),
        ("f_blocks", numbers.f_blocks),
        ("f_bfree", numbers.f_bfree),
        ("f_bavail", numbers.f_bavail),
        ("f_files", numbers.f_files),
        ("f_ffree", numbers.f_ffree),
        ("f_fsid", numbers.f_fsid),
        ("f_namelen", numbers.f_namelen),
        ("f_frsize", numbers.f_frsize),
        ("f_flags", numbers.f_flags),
    ] {
        let at = field(STATFS, name).expect("the field is named").offset;
        image[at..at + 8].copy_from_slice(&value.to_ne_bytes());
    }
    // `f_spare` stays zero: the kernel leaves it zero and no consumer reads it.
    if !write_guest(memory, buffer, &image) {
        return negated(EFAULT);
    }
    0
}

fn fill_stat(
    memory: &mut GuestMemory,
    address: u64,
    size: u64,
    kind: StatKind,
    device: u64,
    inode: u64,
    metadata: Option<&std::fs::Metadata>,
) -> Result<(), u64> {
    use crate::layout::{STAT, STAT_SIZE, field};
    use std::os::unix::fs::MetadataExt;
    const S_IFCHR: u64 = 0o020000;
    const S_IFREG: u64 = 0o100000;
    const S_IFDIR: u64 = 0o040000;
    const S_IFSOCK: u64 = 0o140000;
    // A stream with no file behind it has no permission bits of its own; the
    // kernel answers one and this answers the same one. A file always has metadata,
    // and its own bits are used instead - a constant here printed `-rw-rw-rw-` on
    // every file in a guest's tree.
    const PERMISSIONS: u64 = 0o666;
    for byte in 0..STAT_SIZE as u64 {
        memory
            .write_width(address + byte, 1, 0)
            .map_err(|_| negated(EFAULT))?;
    }
    let fields = [
        // The two fields that say *which* object this is. They were left at zero,
        // which made every file in the guest's tree the same object to a program
        // that compares them - and made a comparison between the descriptor form and
        // the path form of `stat` hold for two different files.
        ("st_dev", device, 8),
        ("st_ino", inode, 8),
        (
            "st_mode",
            match kind {
                StatKind::Char => S_IFCHR,
                StatKind::Socket => S_IFSOCK,
                StatKind::File => S_IFREG,
                StatKind::Dir => S_IFDIR,
            } | metadata.map_or(PERMISSIONS, |metadata| metadata.mode() as u64 & 0o7777),
            4,
        ),
        ("st_nlink", metadata.map_or(1, MetadataExt::nlink), 4),
        // A stream has no owner: `-1` says "no identity", where zero would be a
        // claim to be root. A file's owner and group are the file's own.
        (
            "st_uid",
            metadata.map_or(u64::from(u32::MAX), |metadata| u64::from(metadata.uid())),
            4,
        ),
        (
            "st_gid",
            metadata.map_or(u64::from(u32::MAX), |metadata| u64::from(metadata.gid())),
            4,
        ),
        ("st_size", size, 8),
        ("st_blksize", PAGE_SIZE, 4),
        ("st_blocks", size.div_ceil(512), 8),
        // The times were never written, so a guest read zeros and `ls -l` printed
        // `Jan 1 00:00` for every file.
        (
            "st_mtim.tv_sec",
            metadata.map_or(0, |metadata| metadata.mtime() as u64),
            8,
        ),
        (
            "st_mtim.tv_nsec",
            metadata.map_or(0, |metadata| metadata.mtime_nsec() as u64),
            8,
        ),
    ];
    for (name, value, width) in fields {
        let at = field(STAT, name).ok_or(negated(EINVAL))?.offset as u64;
        memory
            .write_width(address + at, width, value)
            .map_err(|_| negated(EFAULT))?;
    }
    Ok(())
}

/// `clock_gettime(clock, timespec)`: the host's own clock.
///
/// The realtime clock is the host's, and the monotonic one counts from the first
/// time the guest asked, which is the only epoch a process without one can offer
/// and is still monotonic across calls.
fn clock_gettime(arguments: &[u64; 6], memory: &mut GuestMemory) -> u64 {
    use crate::layout::{TIMESPEC, field};
    use std::sync::OnceLock;
    use std::time::{Instant, SystemTime, UNIX_EPOCH};
    const CLOCK_REALTIME: u64 = 0;
    const CLOCK_MONOTONIC: u64 = 1;
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    let (seconds, nanoseconds) = match arguments[0] {
        CLOCK_REALTIME => match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(elapsed) => (elapsed.as_secs(), u64::from(elapsed.subsec_nanos())),
            Err(_) => (0, 0),
        },
        CLOCK_MONOTONIC => {
            let elapsed = EPOCH.get_or_init(Instant::now).elapsed();
            (elapsed.as_secs(), u64::from(elapsed.subsec_nanos()))
        }
        _ => return negated(EINVAL),
    };
    let Some(sec_at) = field(TIMESPEC, "tv_sec") else {
        return negated(EINVAL);
    };
    let Some(nsec_at) = field(TIMESPEC, "tv_nsec") else {
        return negated(EINVAL);
    };
    let written = memory
        .write_width(arguments[1] + sec_at.offset as u64, 8, seconds)
        .and_then(|()| memory.write_width(arguments[1] + nsec_at.offset as u64, 8, nanoseconds));
    match written {
        Ok(()) => 0,
        Err(_) => negated(EFAULT),
    }
}

/// `getcwd(buffer, size)`: the emulator's process stands at the root.
///
/// It has no directory to report and no way to change one, so `/` is the whole
/// truth about it: a path built from this names the root, which is where a process
/// with no working directory is.
fn getcwd(arguments: &[u64; 6], memory: &mut GuestMemory, process: &Process) -> u64 {
    let (buffer, size) = (arguments[0], arguments[1]);
    let directory = process.working_directory().as_bytes();
    let needed = directory.len() as u64 + 1;
    if size < needed {
        return negated(EINVAL);
    }
    for (index, byte) in directory.iter().enumerate() {
        if memory
            .write_width(buffer + index as u64, 1, u64::from(*byte))
            .is_err()
        {
            return negated(EFAULT);
        }
    }
    match memory.write_width(buffer + directory.len() as u64, 1, 0) {
        Ok(()) => buffer,
        Err(_) => negated(EFAULT),
    }
}

/// `rt_sigprocmask(how, set, oldset, sigsetsize)`: the mask, kept and not acted on.
///
/// No signal is ever delivered to this process, so a mask can only be bookkeeping.
/// It is still kept, because a guest that blocks and unblocks and reads the old
/// mask back is asking a question this emulator can answer truthfully.
fn rt_sigprocmask(arguments: &[u64; 6], memory: &mut GuestMemory, process: &mut Process) -> u64 {
    const SIG_BLOCK: u64 = 0;
    const SIG_UNBLOCK: u64 = 1;
    const SIG_SETMASK: u64 = 2;
    let (how, set, oldset, size) = (arguments[0], arguments[1], arguments[2], arguments[3]);
    if size != 8 {
        return negated(EINVAL);
    }
    let previous = process.sigprocmask;
    if oldset != 0 && memory.write_width(oldset, 8, previous).is_err() {
        return negated(EFAULT);
    }
    if set != 0 {
        let requested = match guest_bytes(memory, set, 8) {
            Some(bytes) => u64::from_le_bytes(bytes.try_into().expect("8 bytes")),
            None => return negated(EFAULT),
        };
        process.sigprocmask = match how {
            SIG_BLOCK => previous | requested,
            SIG_UNBLOCK => previous & !requested,
            SIG_SETMASK => requested,
            _ => return negated(EINVAL),
        };
    }
    if oldset != 0 { oldset } else { 0 }
}

fn ioctl(arguments: &[u64; 6], process: &mut Process) -> u64 {
    match stream_for(arguments[0], process) {
        Ok(_) => negated(ENOTTY),
        Err(errno) => errno,
    }
}

/// The user and group id every guest is told it has.
///
/// Not root: a guest that believes it is root takes paths the emulator cannot
/// follow, and the failure then reads as a missing feature rather than as an
/// answer the emulator gave. Not zero for any of the four either, because a
/// process with uid 0 is root by definition.
const PLAIN_USER: u64 = 1000;

/// `setreuid`, `setregid`, `setuid` and `setgid`: an identity change this
/// emulator cannot make.
///
/// Each argument is either `-1` for "leave this one alone" or an id the guest
/// asks to become. Only the id it already has is allowed: the emulator has one
/// identity and no privilege to hand out, so anything else is `EPERM`, which is
/// exactly what a kernel says to an unprivileged process asking to be someone
/// else.
fn set_identity(arguments: &[u64; 6], count: usize) -> u64 {
    const UNCHANGED: u64 = u64::MAX;
    for value in &arguments[..count] {
        if *value != UNCHANGED && *value != PLAIN_USER {
            return negated(EPERM);
        }
    }
    0
}

/// `prctl(option, ...)`: the options this process can honour, and no others.
///
/// Setting the process name, its dumpable flag or a parent-death signal are all
/// things this emulator has no notion of, so they succeed and change nothing.
/// Any other option is `EINVAL`, because answering it with a success would tell
/// the guest something about itself that is not true.
fn prctl(arguments: &[u64; 6], memory: &mut GuestMemory, process: &mut Process) -> u64 {
    const PR_SET_PDEATHSIG: u64 = 1;
    const PR_SET_DUMPABLE: u64 = 4;
    const PR_SET_NAME: u64 = 15;
    const PR_GET_NAME: u64 = 16;
    match arguments[0] {
        PR_SET_PDEATHSIG | PR_SET_DUMPABLE => 0,
        PR_SET_NAME => {
            // Sixteen bytes, and a name that fills the buffer is not terminated
            // - the kernel's rule, and the reason the field is fixed width.
            //
            // A buffer the guest cannot read is `EFAULT`, not a name of zeros:
            // `unwrap_or(0)` here answered a call whose pointer named nothing
            // with success and an empty name, which is the shape of answer this
            // emulator refuses to give.
            let mut name = [0u8; 16];
            for (index, byte) in name.iter_mut().enumerate() {
                let Ok(value) = memory.read_width(arguments[1] + index as u64, 1) else {
                    return negated(EFAULT);
                };
                *byte = value as u8;
            }
            process.name = name;
            0
        }
        PR_GET_NAME => {
            if write_guest(memory, arguments[1], &process.name) {
                0
            } else {
                negated(EFAULT)
            }
        }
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
        // The page the old break stands in is part of the heap: a guest may write
        // anywhere between the old break and the new one, and the break is not
        // page-aligned - the image's own heap starts at 0x5dab28. Starting the
        // mapping at the next page boundary left that page unmapped, and a guest
        // that wrote into it faulted on an address the emulator had promised it.
        let mut from = process.heap_end / PAGE_SIZE * PAGE_SIZE;
        let to = requested.div_ceil(PAGE_SIZE) * PAGE_SIZE;
        // A page already mapped is left alone rather than mapped twice: a second
        // growth from inside the same page starts below what the first one mapped.
        while from < to && mapped_page(memory, from) {
            from += PAGE_SIZE;
        }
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
///
/// `PROT_NONE` is the one protection bit that is enforced, and it is enforced by
/// not mapping the range at all. The engine's guest memory is a plain byte
/// region, so a page it holds cannot refuse a store; the only way to make an
/// access fault at the guest's own address is to leave a hole, and that is what
/// a kernel does with a page nobody may touch. The range is remembered as a
/// reservation, so a later `mprotect` or `munmap` sees what the guest asked for
/// rather than a hole that was never anybody's.
fn mmap(arguments: &[u64; 6], memory: &mut GuestMemory, process: &mut Process) -> u64 {
    const MAP_ANONYMOUS: u64 = 0x20;
    const MAP_FIXED: u64 = 0x10;
    let (hint, length, protection, flags, _fd, offset) = (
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
    // `MAP_FIXED` replaces whatever is at the address rather than failing on it:
    // a kernel unmaps the range first, and a program that maps over its own heap
    // is doing something a kernel allows. Without it the address is only a hint,
    // so a mapping that will not fit there falls back to an address that will.
    let fixed = flags & MAP_FIXED != 0;
    if fixed {
        let mut page = address;
        while page < address + length {
            let _ = memory.unmap(page, PAGE_SIZE as usize);
            process.inaccessible.take(page);
            page += PAGE_SIZE;
        }
    }
    if protection & (PROT_READ | PROT_WRITE | PROT_EXEC) == 0 {
        process.inaccessible.reserve(address, length);
        if address == process.mapping_top.saturating_sub(length) {
            process.mapping_top = address;
        }
        return address;
    }
    if memory
        .map_region(address, vec![0u8; length as usize])
        .is_err()
    {
        if fixed {
            return negated(ENOMEM);
        }
        let Some(fallback) = process.mapping_top.checked_sub(length) else {
            return negated(ENOMEM);
        };
        if fallback < process.heap_start
            || memory
                .map_region(fallback, vec![0u8; length as usize])
                .is_err()
        {
            return negated(ENOMEM);
        }
        if fallback == process.mapping_top.saturating_sub(length) {
            process.mapping_top = fallback;
        }
        return fallback;
    }
    if address == process.mapping_top.saturating_sub(length) {
        process.mapping_top = address;
    }
    address
}

/// `munmap(address, length)`: 0 when the range was unmapped, or a negative errno.
///
/// The engine owns the address space and does the work: it splits a region when
/// the range is part of one, refuses a range that is not fully mapped, and
/// leaves a real hole that a later access faults on. Nothing here checks a
/// pointer before an access - a use-after-free has to fault at the guest's own
/// load, not be caught by the syscall that freed it.
///
/// A range that is not page-aligned, or is empty, is `EINVAL`, which is what
/// Linux answers for both. A range that is not fully mapped is `EINVAL` as well:
/// the engine refuses it with the memory unchanged, and answering anything else
/// would tell the guest a hole exists where none does.
///
/// A page the guest reserved with `PROT_NONE` is one the engine never held, and
/// freeing it still succeeds: a guard page has to be freeable, or a thread that
/// reserved one could never tear its own stack down.
fn munmap(arguments: &[u64; 6], memory: &mut GuestMemory, process: &mut Process) -> u64 {
    let (address, length) = (arguments[0], arguments[1]);
    if length == 0 || address % PAGE_SIZE != 0 {
        return negated(EINVAL);
    }
    let Ok(length) = usize::try_from(length.div_ceil(PAGE_SIZE) * PAGE_SIZE) else {
        return negated(EINVAL);
    };
    let end = address + length as u64;
    // Every page has to be one the process owns before anything is freed: a
    // partial answer would leave the address space in a state the guest never
    // asked for.
    let mut page = address;
    let mut reserved = false;
    while page < end {
        if process.inaccessible.contains(page) {
            reserved = true;
        } else if !mapped_page(memory, page) {
            return negated(EINVAL);
        }
        page += PAGE_SIZE;
    }
    if !reserved {
        return match memory.unmap(address, length) {
            Ok(()) => 0,
            Err(_) => negated(EINVAL),
        };
    }
    let mut page = address;
    while page < end {
        if process.inaccessible.take(page).is_none() {
            let _ = memory.unmap(page, PAGE_SIZE as usize);
        }
        page += PAGE_SIZE;
    }
    0
}

/// `mprotect(address, length, protection)`: `PROT_NONE` is enforced, and the
/// other bits are not.
///
/// A guest that protects a page no-access and expects a fault now gets one at
/// the address of its own access, which is the case that bites: a guard page
/// below a stack that overflows used to be scribbled on silently, and the damage
/// showed up hours later as a corrupted value rather than as a fault in the
/// right place.
///
/// What is not enforced is the difference between read, write and execute. The
/// engine's guest memory is one byte region per mapping with no page
/// protection, so a page that may be read but not written is a page the engine
/// will write. Saying so is the honest thing: a guest that relies on a read-only
/// page staying read-only is relying on something this emulator does not do.
fn mprotect(arguments: &[u64; 6], memory: &mut GuestMemory, process: &mut Process) -> u64 {
    let (address, length, protection) = (arguments[0], arguments[1], arguments[2]);
    if address % PAGE_SIZE != 0 {
        return negated(EINVAL);
    }
    if length == 0 {
        return 0;
    }
    let Ok(length) = usize::try_from(length.div_ceil(PAGE_SIZE) * PAGE_SIZE) else {
        return negated(EINVAL);
    };
    let length = length as u64;
    let result = if protection & (PROT_READ | PROT_WRITE | PROT_EXEC) == 0 {
        make_inaccessible(memory, process, address, length)
    } else {
        make_accessible(memory, process, address, length)
    };
    match result {
        Ok(()) => 0,
        Err(errno) => negated(errno),
    }
}

/// Whether the engine holds the whole page at `base`.
fn mapped_page(memory: &GuestMemory, base: u64) -> bool {
    read_page(memory, base).is_some()
}

/// The bytes of one page, when the engine holds all of them.
fn read_page(memory: &GuestMemory, base: u64) -> Option<Vec<u8>> {
    let mut page = vec![0u8; PAGE_SIZE as usize];
    let mut covered = 0u64;
    for (region_base, region) in memory.regions() {
        let region_end = region_base + region.len() as u64;
        if region_end <= base || region_base >= base + PAGE_SIZE {
            continue;
        }
        let from = region_base.max(base);
        let to = region_end.min(base + PAGE_SIZE);
        let at = (from - base) as usize;
        let start = (from - region_base) as usize;
        let count = (to - from) as usize;
        page[at..at + count].copy_from_slice(&region[start..start + count]);
        covered += count as u64;
    }
    (covered == PAGE_SIZE).then_some(page)
}

/// Take the pages of `[base, base + length)` out of the guest's address space,
/// keeping what they held.
fn make_inaccessible(
    memory: &mut GuestMemory,
    process: &mut Process,
    base: u64,
    length: u64,
) -> Result<(), u64> {
    // Every page has to be one the process owns before anything moves: a
    // partial answer would leave the address space in a state the guest never
    // asked for.
    let mut page = base;
    while page < base + length {
        if !process.inaccessible.contains(page) && read_page(memory, page).is_none() {
            return Err(ENOMEM);
        }
        page += PAGE_SIZE;
    }
    let mut page = base;
    while page < base + length {
        if !process.inaccessible.contains(page) {
            let bytes = read_page(memory, page).expect("checked above");
            let _ = memory.unmap(page, PAGE_SIZE as usize);
            process.inaccessible.insert(page, bytes);
        }
        page += PAGE_SIZE;
    }
    Ok(())
}

/// Put the pages of `[base, base + length)` back, holding what they held.
fn make_accessible(
    memory: &mut GuestMemory,
    process: &mut Process,
    base: u64,
    length: u64,
) -> Result<(), u64> {
    let mut page = base;
    while page < base + length {
        if !process.inaccessible.contains(page) && read_page(memory, page).is_none() {
            return Err(ENOMEM);
        }
        page += PAGE_SIZE;
    }
    let mut page = base;
    while page < base + length {
        if let Some(bytes) = process.inaccessible.take(page)
            && memory.map_region(page, bytes).is_err()
        {
            return Err(ENOMEM);
        }
        page += PAGE_SIZE;
    }
    Ok(())
}

/// The seed `getrandom` starts its stream from.
///
/// Fixed rather than read from the host: a run that does not reproduce cannot be
/// compared with the next one, and this emulator's value is in being able to say
/// exactly what a guest saw. A guest that needs unpredictable bytes is asking for
/// something this emulator does not have and never did - `/dev/urandom` here was
/// the host's randomness, not the guest's.
const GETRANDOM_SEED: u64 = 0x6d61_6162_6172_5f67; // "maabar_g" in the stream's byte order

/// `getrandom(buffer, length, flags)`: a fixed stream of bytes.
///
/// The stream is a xorshift mix of [`GETRANDOM_SEED`], so it is different for every
/// call and identical between runs of the same image. It is not a cryptographic
/// source and does not claim to be.
fn getrandom(arguments: &[u64; 6], memory: &mut GuestMemory) -> u64 {
    let (buffer, length) = (arguments[0], arguments[1]);
    if length == 0 {
        return 0;
    }
    if length > 0x10_0000 {
        return negated(EINVAL);
    }
    let mut state = GETRANDOM_SEED | 1;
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
/// The longest string this emulator will read out of guest memory, so a pointer
/// that runs off the end of a mapping stops here rather than walking memory.
const STRING_LIMIT: usize = 4096;

/// A NUL-terminated string at `address`, without the NUL.
///
/// `None` when the pointer is not in guest memory or no NUL turns up within
/// [`STRING_LIMIT`] bytes: neither is something this emulator can read, and the
/// call that asked for it answers the guest with `EFAULT`.
fn guest_string(memory: &GuestMemory, address: u64) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    for offset in 0..STRING_LIMIT {
        let at = address.checked_add(offset as u64)?;
        let byte = guest_bytes(memory, at, 1)?;
        if byte[0] == 0 {
            return Some(bytes);
        }
        bytes.push(byte[0]);
    }
    None
}

/// An array of string pointers, ended by a null pointer: a guest's `argv` or
/// `envp`.
///
/// A null array is an empty one, which is what a kernel makes of `argv` given as
/// `NULL`. `None` when the array or one of its strings is not in guest memory,
/// or when it carries no null pointer in the first 1024 slots.
fn string_vector(memory: &GuestMemory, address: u64) -> Option<Vec<Vec<u8>>> {
    /// More arguments than any program is given, so a runaway array stops here.
    const SLOTS: u64 = 1024;
    let mut strings = Vec::new();
    if address == 0 {
        return Some(strings);
    }
    for index in 0..SLOTS {
        let at = address.checked_add(index * 8)?;
        let slot = guest_bytes(memory, at, 8)?;
        let pointer = u64::from_le_bytes(slot.try_into().ok()?);
        if pointer == 0 {
            return Some(strings);
        }
        strings.push(guest_string(memory, pointer)?);
    }
    None
}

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
    /// `O_DIRECTORY` in the guest's ABI: `0x4000`, not the host's `0x10000`.
    /// Three tests in this file carried the host's number, which is how the table
    /// came to be read that way in the first place.
    const O_DIRECTORY_OF_THE_GUEST_ABI: u64 = 0x4000;

    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Which fixture directory this is within the process. One per `rooted()`
    /// call, because the tests are parallel threads of one binary and a root
    /// keyed only by the process id is one root for all of them at once.
    static NEXT_ROOT: AtomicUsize = AtomicUsize::new(0);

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
    fn rseq_answers_the_way_a_kernel_without_it_does() {
        // A guest that registers a restartable-sequence area and is told ENOSYS
        // turns the feature off and carries on, which is what glibc and musl do
        // on a kernel built without CONFIG_RSEQ. What this pins is the answer and
        // that the process is still usable afterwards: answering success would
        // promise a guarantee the emulator cannot keep, and the failure would
        // surface somewhere else entirely.
        let (mut memory, mut process) = setup(&[]);
        let registered = answer(293, &[0x1000, 0x20, 0, 0, 0, 0], &mut memory, &mut process)
            .expect("rseq is answered, not left unanswered");
        assert_eq!(registered, Answer::Return(negated(ENOSYS)));
        assert_eq!(negated(ENOSYS), (-38i64) as u64, "ENOSYS is 38 on aarch64");

        // The call changed nothing: the next call answers for itself.
        let after = answer(113, &[0, 0x1000, 0, 0, 0, 0], &mut memory, &mut process)
            .expect("the guest can carry on");
        assert!(matches!(after, Answer::Return(_)));
    }

    /// A memory with one whole page at `0x1000`, so a protection change has a
    /// page to work on rather than a region that ends in the middle of one.
    fn page() -> (GuestMemory, Process) {
        let mut memory = GuestMemory::new().expect("memory");
        memory
            .map_region(0x1000, vec![0x11; PAGE_SIZE as usize])
            .expect("region");
        (memory, Process::new(0x2000, 0x8000))
    }

    /// Drive a connect to its answer the way a program does: poll for writability,
    /// then ask `SO_ERROR`. Answers the value `connect` gave, so a test can assert
    /// what the call itself said before the handshake finished.
    ///
    /// Every wait is bounded and the bound says what it waited for, because a poll
    /// that never reports writable would hang the suite rather than fail it.
    fn finish_connect(
        memory: &mut GuestMemory,
        process: &mut Process,
        descriptor: u64,
        address: u64,
        port: u16,
    ) -> u64 {
        let mut wire = [0u8; 16];
        wire[0..2].copy_from_slice(&2u16.to_ne_bytes());
        wire[2..4].copy_from_slice(&port.to_be_bytes());
        wire[4..8].copy_from_slice(&[127, 0, 0, 1]);
        assert!(write_guest(memory, address, &wire));
        let answered = match answer(203, &[descriptor, address, 16, 0, 0, 0], memory, process) {
            Ok(Answer::Return(value)) => value,
            other => panic!("connect answered {other:?}"),
        };
        if answered == 0 {
            return answered;
        }
        assert_eq!(
            answered,
            negated(EINPROGRESS),
            "a connect that did not complete answers EINPROGRESS"
        );
        let mut watch = [0u8; 8];
        watch[0..4].copy_from_slice(&(descriptor as u32).to_le_bytes());
        watch[4..6].copy_from_slice(&4u16.to_le_bytes()); // POLLOUT
        assert!(write_guest(memory, 0x1F00, &watch));
        let mut timeout = [0u8; 16];
        timeout[0..8].copy_from_slice(&2u64.to_le_bytes()); // two seconds
        assert!(write_guest(memory, 0x1F20, &timeout));
        let mut ready = 0;
        for _ in 0..200 {
            match answer(73, &[0x1F00, 1, 0x1F20, 0, 0, 0], memory, process) {
                Ok(Answer::Return(1)) => {
                    ready = 1;
                    break;
                }
                Ok(Answer::Return(0)) => std::thread::sleep(std::time::Duration::from_millis(5)),
                other => panic!("the poll answered {other:?}"),
            }
        }
        assert_eq!(ready, 1, "the connect became writable within two seconds");
        let error = match answer(209, &[descriptor, 1, 4, 0x1F40, 0x1F50, 0], memory, process) {
            Ok(Answer::Return(value)) => value,
            other => panic!("getsockopt answered {other:?}"),
        };
        assert_eq!(error, 0, "SO_ERROR after a completed connect");
        answered
    }

    /// A root of this test's own, holding a 64-byte AArch64 ELF header at `second`.
    ///
    /// Sixty-four bytes is as much of an image as the `execve` check reads: the
    /// magic, the class, the encoding and `e_machine`. Parsing the rest is the run
    /// loop's job, and `Image::parse` is what says whether it can be mapped.
    fn exec_root(label: &str) -> std::path::PathBuf {
        let root =
            std::env::temp_dir().join(format!("maabar-execve-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("root");
        let mut header = vec![0u8; 64];
        header[0..4].copy_from_slice(b"\x7fELF");
        header[4] = 2;
        header[5] = 1;
        header[18..20].copy_from_slice(&183u16.to_le_bytes());
        std::fs::write(root.join("second"), &header).expect("the image");
        root
    }

    /// A memory holding the given strings, one per 64-byte slot from `0x1000`, and a
    /// process rooted at `root`.
    fn with_paths(root: &std::path::Path, paths: &[&str]) -> (GuestMemory, Process) {
        let mut memory = GuestMemory::new().expect("memory");
        let mut region = vec![0u8; 0x400];
        for (index, path) in paths.iter().enumerate() {
            let at = index * 64;
            region[at..at + path.len()].copy_from_slice(path.as_bytes());
        }
        memory.map_region(0x1000, region).expect("region");
        let mut process = Process::new(0x2000, 0x8000);
        process.set_root(Some(root.to_path_buf()));
        (memory, process)
    }

    #[test]
    fn a_directory_removed_while_it_is_open_reads_as_empty() {
        // The descriptor is still open and the directory is gone. A kernel's listing
        // runs out rather than failing, and a program that removes a directory it is
        // reading should see the end of the listing and not a broken descriptor.
        let root = std::env::temp_dir().join(format!("maabar-gone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("root");
        std::fs::write(root.join("a.txt"), b"").expect("a");
        let (mut memory, mut process) = with_paths(&root, &["/"]);
        let opened = answer(
            56,
            &[AT_FDCWD, 0x1000, O_DIRECTORY_OF_THE_GUEST_ABI, 0, 0, 0],
            &mut memory,
            &mut process,
        )
        .expect("openat");
        let Answer::Return(descriptor) = opened else {
            panic!("expected a descriptor, got {opened:?}");
        };
        std::fs::remove_dir_all(&root).expect("the directory goes away");
        assert_eq!(
            answer(
                61,
                &[descriptor, 0x1200, 256, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(0)),
            "the listing runs out rather than answering EBADF"
        );
    }

    #[test]
    fn a_chdir_up_from_a_subdirectory_lands_in_the_root_and_getcwd_agrees() {
        // The case a program hits: walk down, walk back up, and ask where you are.
        // `..` at the root stops there rather than walking out of it, and `getcwd` has
        // to say the same thing the resolver did - the root, not an error.
        let root = std::env::temp_dir().join(format!("maabar-chdir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("a")).expect("a");
        let (mut memory, mut process) = with_paths(&root, &["a", "..", ".."]);
        let cwd = |memory: &mut GuestMemory, process: &mut Process| -> String {
            let read = answer(17, &[0x1200, 64, 0, 0, 0, 0], memory, process);
            assert_eq!(
                read,
                Ok(Answer::Return(0x1200)),
                "getcwd answers the buffer"
            );
            let mut bytes = Vec::new();
            for offset in 0..64u64 {
                let byte = memory.read_width(0x1200 + offset, 1).expect("a byte") as u8;
                if byte == 0 {
                    break;
                }
                bytes.push(byte);
            }
            String::from_utf8(bytes).expect("utf8")
        };

        assert_eq!(cwd(&mut memory, &mut process), "/", "it starts at the root");
        assert_eq!(
            answer(49, &[0x1000, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0)),
            "chdir into a"
        );
        assert_eq!(cwd(&mut memory, &mut process), "/a");
        assert_eq!(
            answer(49, &[0x1040, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0)),
            "chdir .. back out"
        );
        assert_eq!(cwd(&mut memory, &mut process), "/", "and getcwd agrees");
        assert_eq!(
            answer(49, &[0x1080, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0)),
            ".. at the root is not an error"
        );
        assert_eq!(
            cwd(&mut memory, &mut process),
            "/",
            "and it is still the root: the resolver and getcwd say the same thing"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_chdir_of_a_file_is_enotdir_and_one_out_of_the_root_is_eacces() {
        let root = std::env::temp_dir().join(format!("maabar-chdir2-{}", std::process::id()));
        let outside =
            std::env::temp_dir().join(format!("maabar-chdir2-out-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
        std::fs::create_dir_all(&root).expect("root");
        std::fs::create_dir_all(&outside).expect("outside");
        std::fs::write(root.join("file.txt"), b"").expect("a file");
        std::os::unix::fs::symlink(&outside, root.join("out")).expect("a link out of the root");

        let (mut memory, mut process) = with_paths(&root, &["file.txt", "out"]);
        assert_eq!(
            answer(49, &[0x1000, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(negated(ENOTDIR))),
            "a file is not a directory"
        );
        assert_eq!(
            answer(49, &[0x1040, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(negated(EACCES))),
            "a link that leads out of the root is refused, as it is for a path"
        );
        assert_eq!(process.working_directory(), "/", "and neither moved it");
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[test]
    fn a_listing_starts_with_the_dots_and_names_what_each_entry_is() {
        // A kernel's listing begins with `.` and `..`, and it says what each entry is
        // rather than leaving a program to `stat` every one. The root's `..` is the
        // root itself: a guest cannot name the directory its root sits in.
        let root = std::env::temp_dir().join(format!("maabar-dots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("root");
        std::fs::write(root.join("file.txt"), b"").expect("a file");
        std::os::unix::fs::symlink("/nowhere", root.join("link")).expect("a link");

        let listing = read_listing(&root, Some(&root)).expect("a listing");
        let names: Vec<&str> = listing.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, [".", "..", "file.txt", "link"]);
        assert_eq!(listing[0].kind, DT_DIR, "`.` is a directory");
        assert_eq!(listing[1].kind, DT_DIR, "`..` is a directory");
        assert_eq!(listing[2].kind, DT_REG, "a file is a file");
        assert_eq!(
            listing[3].kind, DT_LNK,
            "a link is a link rather than something to stat"
        );
        assert_eq!(
            listing[0].ino, listing[1].ino,
            "at the root, `..` is the root: the same inode, not the host's parent"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_directory_stream_can_be_rewound_and_seeked_to_a_saved_position() {
        // A directory's position is a byte offset into its listing, so a guest that
        // saves the `d_off` a record reported comes back to the record after it, and a
        // seek to zero rewinds. Without that, `rewinddir` is ESPIPE and a program that
        // reads a listing twice cannot.
        let root = std::env::temp_dir().join(format!("maabar-dirent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("root");
        std::fs::write(root.join("a.txt"), b"").expect("a");
        std::fs::write(root.join("b.txt"), b"").expect("b");

        let mut region = vec![0u8; 0x200];
        region[0] = b'/';
        let mut memory = GuestMemory::new().expect("memory");
        memory.map_region(0x1000, region).expect("region");
        let mut process = Process::new(0x2000, 0x8000);
        process.set_root(Some(root.clone()));

        // openat(AT_FDCWD, "/", O_DIRECTORY, 0)
        let opened = answer(
            56,
            &[AT_FDCWD, 0x1000, O_DIRECTORY_OF_THE_GUEST_ABI, 0, 0, 0],
            &mut memory,
            &mut process,
        )
        .expect("openat is answered");
        let Answer::Return(descriptor) = opened else {
            panic!("expected a descriptor, got {opened:?}");
        };

        /// Walk the records a `getdents64` call wrote: the names, and where each
        /// record starts.
        fn records(memory: &GuestMemory, count: u64) -> Vec<(String, u64)> {
            let mut found = Vec::new();
            let mut at = 0u64;
            while at < count {
                let record = memory
                    .read_width(0x1100 + at + DIRENT64_RECLEN, 2)
                    .expect("a record length");
                if record == 0 {
                    break;
                }
                let mut bytes = Vec::new();
                for offset in 0..32u64 {
                    let byte = memory
                        .read_width(0x1100 + at + DIRENT64_NAME + offset, 1)
                        .expect("a name byte") as u8;
                    if byte == 0 {
                        break;
                    }
                    bytes.push(byte);
                }
                found.push((String::from_utf8(bytes).expect("utf8"), at));
                at += record;
            }
            found
        }

        let read = |descriptor: u64, memory: &mut GuestMemory, process: &mut Process| {
            answer(61, &[descriptor, 0x1100, 256, 0, 0, 0], memory, process)
        };
        let written = read(descriptor, &mut memory, &mut process).expect("getdents64");
        let Answer::Return(count) = written else {
            panic!("expected a count, got {written:?}");
        };
        let all = records(&memory, count);
        let names: Vec<&str> = all.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            names,
            [".", "..", "a.txt", "b.txt"],
            "the listing a kernel gives"
        );

        // The offset `a.txt`'s record reported is where `b.txt` starts: seek to it.
        let a_off = memory
            .read_width(0x1100 + all[2].1 + DIRENT64_OFF, 8)
            .expect("d_off");
        assert_eq!(
            answer(62, &[descriptor, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0)),
            "SEEK_SET to zero is a rewind, not ESPIPE"
        );
        let written = read(descriptor, &mut memory, &mut process).expect("getdents64");
        let Answer::Return(count) = written else {
            panic!("expected a count, got {written:?}");
        };
        let rewound = records(&memory, count);
        assert_eq!(
            rewound.first().map(|(name, _)| name.as_str()),
            Some("."),
            "the listing starts again"
        );

        assert_eq!(
            answer(
                62,
                &[descriptor, a_off, 0, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(a_off)),
            "the position a record reported is one a seek takes"
        );
        let written = read(descriptor, &mut memory, &mut process).expect("getdents64");
        let Answer::Return(count) = written else {
            panic!("expected a count, got {written:?}");
        };
        let after = records(&memory, count);
        assert_eq!(
            after.first().map(|(name, _)| name.as_str()),
            Some("b.txt"),
            "the record that followed the saved position"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_forked_process_shares_the_objects_its_descriptors_name() {
        // What a kernel shares across a fork is the file description, not the
        // descriptor table. A pipe made before the fork is one pipe: the child writes
        // through its own descriptor number and the parent reads the bytes it wrote.
        // If the objects were copied instead of shared, the parent's read would find
        // an empty pipe and this is the test that says so.
        let (mut memory, mut parent) = setup(b"");
        let (read, write) = parent.make_pipe().expect("a pipe");
        let mut child = parent.forked(2);
        assert_eq!(
            parent.descriptors.stream(write),
            child.descriptors.stream(write),
            "the same object behind two tables"
        );

        let buffer = 0x1000;
        for (index, byte) in b"ping".iter().enumerate() {
            memory
                .write_width(buffer + index as u64, 1, u64::from(*byte))
                .expect("buffer");
        }
        assert_eq!(
            answer(64, &[write, buffer, 4, 0, 0, 0], &mut memory, &mut child),
            Ok(Answer::Return(4)),
            "the child's write"
        );
        assert_eq!(
            answer(63, &[read, buffer, 4, 0, 0, 0], &mut memory, &mut parent),
            Ok(Answer::Return(4)),
            "the parent's read of what the child wrote"
        );
        let mut got = [0u8; 4];
        for (index, slot) in got.iter_mut().enumerate() {
            *slot = memory.read_width(buffer + index as u64, 1).expect("read") as u8;
        }
        assert_eq!(&got, b"ping");
    }

    #[test]
    fn a_forked_process_shares_a_file_offset() {
        // The other half of the same rule: a read in the child moves the offset the
        // parent sees, because there is one file description behind both tables.
        let path = std::env::temp_dir().join(format!("maabar-fork-{}", std::process::id()));
        let file = std::fs::File::create(&path).expect("create");
        let (_, mut parent) = setup(b"");
        let descriptor = parent
            .open_file(OpenFile {
                file,
                path: "shared".to_owned(),
                writable: true,
                append: false,
                offset: 0,
            })
            .expect("a descriptor");
        let child = parent.forked(2);
        assert_eq!(
            parent.descriptors.stream(descriptor),
            child.descriptors.stream(descriptor)
        );

        child.file_mut(0).expect("the child's file").offset = 7;
        assert_eq!(
            parent.file(0).expect("the parent's file").offset,
            7,
            "one file description, one offset"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn execve_carries_the_guest_argv_and_envp() {
        // The vectors are the part of an exec no run can show yet: the new image's
        // entry block lays out an argument vector of its own until step four of
        // docs/MILESTONE-13.md. What is checked here is that the guest's own words
        // are read out of its memory and carried, in its order, to the request.
        let root = exec_root("argv");
        let header = std::fs::read(root.join("second")).expect("the image");
        let mut region = vec![0u8; 0x100];
        let mut put = |at: usize, bytes: &[u8]| region[at..at + bytes.len()].copy_from_slice(bytes);
        put(0x00, b"/second\0");
        put(0x10, b"second\0");
        put(0x20, b"K=V\0");
        // argv = { "/second", "second", NULL }, envp = { "K=V", NULL }
        region[0x30..0x38].copy_from_slice(&0x1000u64.to_le_bytes());
        region[0x38..0x40].copy_from_slice(&0x1010u64.to_le_bytes());
        region[0x40..0x48].copy_from_slice(&0u64.to_le_bytes());
        region[0x50..0x58].copy_from_slice(&0x1020u64.to_le_bytes());
        region[0x58..0x60].copy_from_slice(&0u64.to_le_bytes());
        let mut memory = GuestMemory::new().expect("memory");
        memory.map_region(0x1000, region).expect("region");
        let mut process = Process::new(0x2000, 0x8000);
        process.set_root(Some(root.clone()));

        let answer = answer(
            221,
            &[0x1000, 0x1030, 0x1050, 0, 0, 0],
            &mut memory,
            &mut process,
        )
        .expect("execve is answered");
        let Answer::Exec(request) = answer else {
            panic!("expected an exec request, got {answer:?}");
        };
        assert_eq!(request.guest_path, "/second");
        assert_eq!(request.host_path, root.join("second"));
        assert_eq!(request.image, header, "the image's own bytes");
        assert_eq!(
            request.argv,
            vec![b"/second".to_vec(), b"second".to_vec()],
            "the guest's argv, in the guest's order"
        );
        assert_eq!(request.envp, vec![b"K=V".to_vec()]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn execve_of_a_pointer_the_guest_does_not_have_returns_efault() {
        // The array itself is in memory and its first pointer is not: the guest
        // gets EFAULT and continues, because a pointer it cannot read is a fact
        // about its own address space and not a reason to stop the run.
        let root = exec_root("efault");
        let (mut memory, mut process) = setup(b"/second\0");
        process.set_root(Some(root.clone()));
        let mut slot = vec![0u8; 8];
        slot.copy_from_slice(&0x9000u64.to_le_bytes());
        memory.map_region(0x1100, slot).expect("region");
        assert_eq!(
            answer(
                221,
                &[0x1000, 0x1100, 0, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(negated(EFAULT)))
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_page_protected_none_leaves_the_address_space_and_takes_its_bytes_with_it() {
        let (mut memory, mut process) = page();
        // Something the guest wrote, so the round trip has a value to lose.
        assert_eq!(
            answer(64, &[1, 0x1000, 2, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(2))
        );
        assert_eq!(process.io.out, &[0x11, 0x11]);

        assert_eq!(
            answer(
                226,
                &[0x1000, PAGE_SIZE, 0, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(0)),
            "mprotect(PROT_NONE) succeeded"
        );
        assert_eq!(process.inaccessible.len(), 1, "one page is reserved");
        assert!(
            read_page(&memory, 0x1000).is_none(),
            "the engine no longer holds the page"
        );
        // A call that reads the guest's memory sees the hole, which is EFAULT.
        assert_eq!(
            answer(64, &[1, 0x1000, 2, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(negated(EFAULT))),
            "a buffer in a protected page is not readable"
        );
        assert_eq!(process.io.out, &[0x11, 0x11], "and nothing was written");

        assert_eq!(
            answer(
                226,
                &[0x1000, PAGE_SIZE, 3, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(0)),
            "mprotect(PROT_READ|PROT_WRITE) succeeded"
        );
        assert!(process.inaccessible.is_empty());
        assert_eq!(
            answer(64, &[1, 0x1000, 2, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(2))
        );
        assert_eq!(
            process.io.out,
            &[0x11, 0x11, 0x11, 0x11],
            "the bytes the page held came back with it"
        );
    }

    #[test]
    fn a_protection_change_on_a_range_the_process_does_not_have_is_enomem() {
        let (mut memory, mut process) = page();
        for (address, length, protection) in [(0x5000, PAGE_SIZE, 0), (0x5000, PAGE_SIZE, 3)] {
            assert_eq!(
                answer(
                    226,
                    &[address, length, protection, 0, 0, 0],
                    &mut memory,
                    &mut process
                ),
                Ok(Answer::Return(negated(ENOMEM))),
                "0x{address:x} with protection {protection} is not the process's to change"
            );
        }
    }

    #[test]
    fn an_unmapped_range_is_not_a_protection_change_either() {
        let (mut memory, mut process) = page();
        // 0x1000 is the process's, 0x2000 is the heap and holds nothing yet.
        assert_eq!(
            answer(
                226,
                &[0x2000, PAGE_SIZE, 0, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(negated(ENOMEM)))
        );
    }

    #[test]
    fn an_mmap_protected_none_is_reserved_rather_than_mapped() {
        let (mut memory, mut process) = page();
        // mmap(NULL, 0x1000, PROT_NONE, MAP_PRIVATE|MAP_ANONYMOUS, 0, 0)
        let mapped = answer(
            222,
            &[0, PAGE_SIZE, 0, 0x22, 0, 0],
            &mut memory,
            &mut process,
        );
        let Ok(Answer::Return(address)) = mapped else {
            panic!("the mmap was not answered with an address: {mapped:?}");
        };
        assert!(
            read_page(&memory, address).is_none(),
            "a PROT_NONE mapping is not in the engine"
        );
        assert!(process.inaccessible.contains(address));
        // Writing through it is EFAULT rather than a store, and the guest can
        // still free it: a guard page has to be freeable.
        assert_eq!(
            answer(64, &[1, address, 1, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(negated(EFAULT)))
        );
        assert_eq!(
            answer(
                215,
                &[address, PAGE_SIZE, 0, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(0)),
            "munmap of a reserved page succeeds"
        );
        assert!(process.inaccessible.is_empty());
    }

    /// A process whose guest paths resolve under a directory of its own, with
    /// `data.txt` in it.
    ///
    /// One directory per call, not one per process. These tests are threads of
    /// one binary and cargo runs them in parallel, so a root keyed only by the
    /// process id was one root for every test at once: one test's fixture write
    /// was another test's truncated or grown `data.txt`, and `std::fs::write`
    /// truncates before it writes, so a read landing in that window sees an
    /// empty file.
    ///
    /// Measured on the tree before this, guest fixtures built, one core.
    /// `a_file_is_read_written_seeked_and_reported_through_its_descriptor` and
    /// `a_directory_listing_is_refused_on_a_file_and_a_directory_can_be_made`,
    /// run as the only two tests at `--test-threads=2`, failed **15 runs in 20**:
    /// the listing test found eight bytes in a file it had opened as six. The
    /// whole binary at `--test-threads=9` failed 5 runs in 30, where the read
    /// test saw `"abcdef"` in place of `"abcdefab"`, six zero bytes and `ab`,
    /// and - in CI, on both renovate branches - `Ok(Return(0))` where
    /// `Ok(Return(3))` was owed. After this change: 0 in 20 and 0 in 10.
    fn rooted() -> (GuestMemory, Process, std::path::PathBuf) {
        let (memory, mut process) = page();
        let directory = std::env::temp_dir().join(format!(
            "maabar-unit-{}-{}",
            std::process::id(),
            NEXT_ROOT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&directory).expect("create the root");
        std::fs::write(directory.join("data.txt"), b"abcdef").expect("write the file");
        process.set_root(Some(directory.clone()));
        (memory, process, directory)
    }

    /// The property the fixture above rests on, and the one that was false: two
    /// roots are two directories, so a write in one is not a file another test
    /// reads.
    #[test]
    fn every_fixture_root_is_a_directory_of_its_own() {
        let (_memory, _process, first) = rooted();
        let (_memory, _process, second) = rooted();
        assert_ne!(first, second, "two fixtures, one directory");
        std::fs::write(second.join("data.txt"), b"changed").expect("write the second");
        assert_eq!(
            std::fs::read(first.join("data.txt")).expect("read the first"),
            b"abcdef",
            "a write to the second fixture reached the first fixture's file"
        );
    }

    /// Open a path in the rooted process, answering with the descriptor.
    fn open(
        memory: &mut GuestMemory,
        process: &mut Process,
        path: &str,
        flags: u64,
    ) -> Result<u64, Unanswered> {
        // The path goes into the guest's own memory, because that is where a
        // guest's path comes from.
        let mut bytes = path.as_bytes().to_vec();
        bytes.push(0);
        assert!(write_guest(memory, 0x1000, &bytes), "the path fits");
        openat(&[(-100i64) as u64, 0x1000, flags, 0, 0, 0], memory, process)
    }

    /// The flag numbers are the guest's ABI, and `O_DIRECTORY` is the one that
    /// proves it.
    ///
    /// `busybox ls /` asks for `O_DIRECTORY|O_NONBLOCK`, which is `0x4800` on an
    /// AArch64 kernel. The table carried the x86 numbers first, where `0x4000` is
    /// nothing, `O_DIRECTORY` is `0x10000` (`O_DIRECT` here) and `O_NONBLOCK` is
    /// missing - so the guest was told it had named an unimplemented open mode and
    /// `ls` never reached the directory it asked for. A per-value fix would have
    /// made `0x4800` work and left the next combination to fail the same way,
    /// which is why the vocabulary is the whole ABI's.
    #[test]
    fn the_open_flags_are_the_guest_abis_and_o_directory_means_a_directory() {
        let (mut memory, mut process, _directory) = rooted();
        // O_DIRECTORY | O_NONBLOCK, the pair `ls` sends.
        let descriptor = open(&mut memory, &mut process, "/", 0x4000 | 0x800)
            .expect("openat(/, O_DIRECTORY|O_NONBLOCK) is answered");
        assert!(
            descriptor >= 3,
            "a descriptor above the three standard ones"
        );
        // The descriptor is a listing rather than a file: getdents64 reads names
        // out of it, which is what says the guest was handed the thing it asked
        // for and not a descriptor that merely opened.
        let read = answer(
            61,
            &[descriptor, 0x1100, 512, 0, 0, 0],
            &mut memory,
            &mut process,
        );
        let Ok(Answer::Return(count)) = read else {
            panic!("getdents64 on the directory descriptor: {read:?}");
        };
        assert!(count > 0, "the listing has entries, not an empty read");
        let mut names = Vec::new();
        for offset in 0..count {
            let byte = memory
                .read_width(0x1100 + offset, 1)
                .expect("the listing is in guest memory") as u8;
            if byte.is_ascii_graphic() {
                names.push(byte as char);
            }
        }
        let names: String = names.into_iter().collect();
        assert!(
            names.contains("data.txt"),
            "the listing names the file in the root: {names}"
        );

        // The same flag on a file is `ENOTDIR`, not `EIO`: the guest asked the
        // wrong question and the answer has to say so.
        assert_eq!(
            open(&mut memory, &mut process, "/data.txt", 0x4000),
            Ok(negated(ENOTDIR)),
            "O_DIRECTORY on a regular file"
        );

        // A flag that changes what the open does, and is not implemented, is still
        // refused by name rather than accepted and ignored.
        let refused = open(&mut memory, &mut process, "/data.txt", 0x20_0000)
            .expect_err("O_PATH is not implemented");
        assert_eq!(refused.number, 56);
        assert!(
            refused
                .detail
                .as_deref()
                .is_some_and(|detail| detail.contains("0x200000") && detail.contains("O_PATH")),
            "the refusal names the bit and the flag: {refused:?}"
        );
    }

    #[test]
    fn a_path_cannot_walk_out_of_the_root_and_dot_dot_stops_at_it() {
        let (mut memory, mut process, directory) = rooted();
        // A file beside the root, which no guest path may reach.
        let outside = directory
            .parent()
            .expect("the root has a parent")
            .join(format!("outside-{}.txt", std::process::id()));
        std::fs::write(&outside, b"not the guest's").expect("write outside the root");

        // `..` from the root is the root, as it is in a chroot: this names
        // `outside.txt` under the root, which does not exist, so it is ENOENT and
        // not the file beside the root.
        assert_eq!(
            open(&mut memory, &mut process, "../outside.txt", 0),
            Ok(negated(ENOENT)),
            "one step up from the root stays at the root"
        );
        // And a path that climbs and comes back down still lands inside it.
        assert!(open(&mut memory, &mut process, "sub/../data.txt", 0).is_ok());
        assert!(open(&mut memory, &mut process, "../data.txt", 0).is_ok());
        // The file beside the root is still where the test put it, unread.
        assert_eq!(
            std::fs::read(&outside).expect("read it back"),
            b"not the guest's"
        );
        std::fs::remove_file(&outside).expect("clean up");
    }

    #[test]
    fn readlinkat_answers_a_link_under_the_root_and_refuses_a_path_that_is_not_one() {
        let (mut memory, mut process, directory) = rooted();
        std::os::unix::fs::symlink("data.txt", directory.join("link.txt")).expect("the link");
        let mut bytes = b"link.txt".to_vec();
        bytes.push(0);
        assert!(write_guest(&mut memory, 0x1000, &bytes));
        assert_eq!(
            answer(
                SYS_READLINKAT,
                &[(-100i64) as u64, 0x1000, 0x1200, 0x40, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(8)),
            "eight bytes of target, with no terminator"
        );
        let written: Vec<u8> = (0..8)
            .map(|index| memory.read_width(0x1200 + index, 1).expect("a byte") as u8)
            .collect();
        assert_eq!(
            written, b"data.txt",
            "the target, not the path that named it"
        );

        // A smaller buffer is a truncation with a short count, not an error.
        assert_eq!(
            answer(
                SYS_READLINKAT,
                &[(-100i64) as u64, 0x1000, 0x1200, 3, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(3)),
            "three bytes asked for, three answered"
        );

        // A path that is not a link is EINVAL; a path that is not there is ENOENT.
        let mut regular = b"data.txt".to_vec();
        regular.push(0);
        assert!(write_guest(&mut memory, 0x1000, &regular));
        assert_eq!(
            answer(
                SYS_READLINKAT,
                &[(-100i64) as u64, 0x1000, 0x1200, 0x40, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(negated(EINVAL))),
            "a regular file is not a link"
        );
        let mut absent = b"absent.txt".to_vec();
        absent.push(0);
        assert!(write_guest(&mut memory, 0x1000, &absent));
        assert_eq!(
            answer(
                SYS_READLINKAT,
                &[(-100i64) as u64, 0x1000, 0x1200, 0x40, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(negated(ENOENT)))
        );
    }

    #[test]
    fn linkat_gives_a_file_a_second_name_and_the_same_bytes() {
        let (mut memory, mut process, directory) = rooted();
        let path = |memory: &mut GuestMemory, name: &str| {
            let mut bytes = name.as_bytes().to_vec();
            bytes.push(0);
            assert!(write_guest(memory, 0x1000, &bytes));
            0x1000
        };
        // Two names in two buffers: one buffer for both would make the second write
        // overwrite the first and the test would pass a link of a file onto itself.
        let old = path(&mut memory, "data.txt");
        let mut second = b"second.txt".to_vec();
        second.push(0);
        assert!(write_guest(&mut memory, 0x1100, &second));
        let new = 0x1100;
        assert_eq!(
            answer(
                SYS_LINKAT,
                &[(-100i64) as u64, old, (-100i64) as u64, new, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(0)),
            "the link was made"
        );
        assert_eq!(
            std::fs::read(directory.join("second.txt")).expect("the second name reads"),
            b"abcdef",
            "a hard link is the same bytes, not a copy"
        );
        // A link to a name that is already taken is EEXIST, not a silent replacement.
        assert_eq!(
            answer(
                SYS_LINKAT,
                &[(-100i64) as u64, old, (-100i64) as u64, new, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(negated(EEXIST)))
        );
    }

    #[test]
    fn faccessat_answers_about_the_path_and_then_about_the_bits() {
        use std::os::unix::fs::PermissionsExt;
        let (mut memory, mut process, directory) = rooted();
        let path = |memory: &mut GuestMemory, name: &str| {
            let mut bytes = name.as_bytes().to_vec();
            bytes.push(0);
            assert!(write_guest(memory, 0x1000, &bytes));
            0x1000
        };
        // F_OK on a file that is there, and on one that is not.
        let at = path(&mut memory, "data.txt");
        assert_eq!(
            answer(
                SYS_FACCESSAT,
                &[(-100i64) as u64, at, 0, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(0)),
            "the file is there"
        );
        let missing = path(&mut memory, "absent.txt");
        assert_eq!(
            answer(
                SYS_FACCESSAT,
                &[(-100i64) as u64, missing, 0, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(negated(ENOENT))),
            "and a path that is not there is ENOENT, not EACCES"
        );

        // The bits come from the file's own mode: a file with no write bit is not
        // writable, and the same file is still readable.
        std::fs::set_permissions(
            directory.join("data.txt"),
            std::fs::Permissions::from_mode(0o400),
        )
        .expect("take the write bit away");
        let at = path(&mut memory, "data.txt");
        assert_eq!(
            answer(
                SYS_FACCESSAT,
                &[(-100i64) as u64, at, 2, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(negated(EACCES))),
            "W_OK on a read-only file is EACCES"
        );
        assert_eq!(
            answer(
                SYS_FACCESSAT,
                &[(-100i64) as u64, at, 4, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(0)),
            "and R_OK on the same file is allowed"
        );
    }

    #[test]
    fn sendfile_copies_what_was_asked_for_and_moves_the_position() {
        // The file holds six bytes. A copy of three must give three, not six: a
        // sendfile that ignores `count` passes any case that asks for the whole file.
        let (mut memory, mut process, _directory) = rooted();
        let descriptor = open(&mut memory, &mut process, "data.txt", 0).expect("the open");
        assert_eq!(
            answer(
                SYS_SENDFILE,
                &[1u64, descriptor, 0, 3, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(3)),
            "three bytes asked for, three bytes copied"
        );
        assert_eq!(
            process.io.out, b"abc",
            "and the first three are the ones copied"
        );

        // The descriptor's position moved, so the next copy continues rather than
        // starting again: a copy that answers the right count and leaves the offset
        // somewhere else passes a bytes-only case.
        assert_eq!(
            answer(
                SYS_SENDFILE,
                &[1u64, descriptor, 0, 3, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(3))
        );
        assert_eq!(process.io.out, b"abcdef", "the second copy took the rest");

        // An offset pointer is read, used, and advanced, and the descriptor's own
        // position is left where it was.
        memory.write_width(0x1400, 8, 1).expect("the offset word");
        assert_eq!(
            answer(
                SYS_SENDFILE,
                &[1u64, descriptor, 0x1400, 2, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(2))
        );
        assert_eq!(
            &process.io.out[6..],
            b"bc",
            "the copy started at the offset"
        );
        assert_eq!(
            memory.read_width(0x1400, 8).expect("the offset word"),
            3,
            "the offset advanced by the bytes copied"
        );
    }

    #[test]
    fn sendfile_refuses_an_output_that_cannot_take_bytes_and_an_input_with_no_position() {
        let (mut memory, mut process, _directory) = rooted();
        let descriptor = open(&mut memory, &mut process, "data.txt", 0).expect("the open");
        // Standard input cannot take bytes: the descriptor is real and the request
        // is wrong, which is EINVAL rather than EBADF.
        assert_eq!(
            answer(
                SYS_SENDFILE,
                &[0u64, descriptor, 0, 3, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(negated(EINVAL)))
        );
        // And an input that is not a regular file has no position to copy from.
        assert_eq!(
            answer(
                SYS_SENDFILE,
                &[1u64, 0, 0, 3, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(negated(ESPIPE)))
        );
    }

    #[test]
    fn a_file_is_read_written_seeked_and_reported_through_its_descriptor() {
        let (mut memory, mut process, _directory) = rooted();
        // O_RDWR: read and write on one descriptor.
        let descriptor = open(&mut memory, &mut process, "data.txt", 2).expect("the open");
        assert_eq!(descriptor, 3, "the lowest free slot");

        // read(fd, 0x1100, 3) reads the first three bytes into the guest's memory.
        assert_eq!(
            answer(
                63,
                &[descriptor, 0x1100, 3, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(3))
        );
        assert_eq!(
            memory.read_width(0x1100, 8).expect("mapped") & 0xff_ffff,
            u64::from_le_bytes([b'a', b'b', b'c', 0, 0, 0, 0, 0])
        );

        // lseek back to the start, and the same three bytes come again.
        assert_eq!(
            answer(62, &[descriptor, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0)),
            "SEEK_SET 0"
        );
        assert_eq!(
            answer(
                63,
                &[descriptor, 0x1100, 3, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(3))
        );

        // lseek to the end, and the offset is the file's size.
        assert_eq!(
            answer(62, &[descriptor, 0, 2, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(6)),
            "SEEK_END 0 on a six-byte file"
        );

        // fstat reports a regular file of that size.
        assert_eq!(
            answer(
                80,
                &[descriptor, 0x1200, 0, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(0))
        );
        let mode = memory.read_width(0x1200 + 16, 4).expect("st_mode");
        assert_eq!(mode & 0o170000, 0o100000, "S_IFREG");
        let size = memory.read_width(0x1200 + 48, 8).expect("st_size");
        assert_eq!(size, 6);

        // write(fd, 0x1100, 2) puts two bytes in the file at the offset the seek
        // left, and a fresh read of the whole file shows them.
        assert_eq!(
            answer(
                64,
                &[descriptor, 0x1100, 2, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(2))
        );
        assert_eq!(
            std::fs::read_to_string(_directory.join("data.txt")).expect("read back"),
            "abcdefab"
        );

        // close, and the descriptor is not open any more.
        assert_eq!(
            answer(57, &[descriptor, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0))
        );
        assert_eq!(
            answer(
                63,
                &[descriptor, 0x1100, 1, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(negated(EBADF)))
        );
    }

    #[test]
    fn an_open_mode_this_emulator_does_not_implement_is_refused_by_name() {
        let (mut memory, mut process, _directory) = rooted();
        // O_PATH is a descriptor that is not open for anything, which is not a
        // thing this emulator has, so it is refused rather than ignored.
        let result = open(&mut memory, &mut process, "data.txt", 0x20_0000);
        let Err(refusal) = result else {
            panic!("O_PATH was answered with {result:?}");
        };
        let detail = refusal.detail.clone().unwrap_or_default();
        assert!(
            detail.contains("does not implement"),
            "the refusal names the flags: {detail}"
        );
    }

    #[test]
    fn a_directory_listing_is_refused_on_a_file_and_a_directory_can_be_made() {
        let (mut memory, mut process, directory) = rooted();
        // A file descriptor is not a directory descriptor.
        let descriptor = open(&mut memory, &mut process, "data.txt", 0).expect("the open");
        assert_eq!(
            answer(
                61,
                &[descriptor, 0x1100, 512, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(negated(ENOTDIR))),
            "getdents64 on a file"
        );

        // mkdirat makes a directory, and the host has it afterwards.
        let mut path = b"made".to_vec();
        path.push(0);
        assert!(write_guest(&mut memory, 0x1000, &path));
        assert_eq!(
            answer(
                34,
                &[(-100i64) as u64, 0x1000, 0o755, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(0))
        );
        assert!(directory.join("made").is_dir());

        // newfstatat of it says directory, and of a file says regular file.
        assert!(write_guest(&mut memory, 0x1000, &path));
        assert_eq!(
            answer(
                79,
                &[(-100i64) as u64, 0x1000, 0x1300, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(0))
        );
        let mode = memory.read_width(0x1300 + 16, 4).expect("st_mode");
        assert_eq!(mode & 0o170000, 0o040000, "S_IFDIR");

        let mut path = b"data.txt".to_vec();
        path.push(0);
        assert!(write_guest(&mut memory, 0x1000, &path));
        assert_eq!(
            answer(
                79,
                &[(-100i64) as u64, 0x1000, 0x1300, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(0))
        );
        let mode = memory.read_width(0x1300 + 16, 4).expect("st_mode");
        assert_eq!(mode & 0o170000, 0o100000, "S_IFREG");
        let size = memory.read_width(0x1300 + 48, 8).expect("st_size");
        assert_eq!(size, 6, "the six bytes the file holds");

        // Every field a program reads to describe a file comes from the file. The
        // three that did not - permission bits, owner and time - are the ones
        // `busybox ls -l` printed as `-rw-rw-rw- 1 42949672 42949672 Jan 1 00:00`.
        // Asserted against the host's own metadata for the same path, so a constant
        // that happens to equal the answer on this machine still fails on another.
        use std::os::unix::fs::MetadataExt;
        let host = std::fs::metadata(directory.join("data.txt")).expect("the host file");
        let stat_field = |name: &str| {
            crate::layout::field(crate::layout::STAT, name)
                .expect("the field is in the layout")
                .offset as u64
        };
        let mode = memory
            .read_width(0x1300 + stat_field("st_mode"), 4)
            .expect("st_mode");
        assert_eq!(
            mode & 0o7777,
            host.mode() as u64 & 0o7777,
            "the permission bits are the file's, not a constant 0666"
        );
        let uid = memory
            .read_width(0x1300 + stat_field("st_uid"), 4)
            .expect("st_uid");
        assert_eq!(
            uid,
            u64::from(host.uid()),
            "the owner is the file's, not a placeholder"
        );
        let gid = memory
            .read_width(0x1300 + stat_field("st_gid"), 4)
            .expect("st_gid");
        assert_eq!(
            gid,
            u64::from(host.gid()),
            "the group is the file's, not a placeholder"
        );
        let links = memory
            .read_width(0x1300 + stat_field("st_nlink"), 4)
            .expect("st_nlink");
        assert_eq!(
            links,
            host.nlink(),
            "the link count is the file's, not a constant 1"
        );
        let modified = memory
            .read_width(0x1300 + stat_field("st_mtim.tv_sec"), 8)
            .expect("st_mtime");
        assert_eq!(
            modified,
            host.mtime() as u64,
            "the modification time is the file's, not a zero that formats as midnight"
        );

        // And a path that is not there is ENOENT rather than a refusal.
        let mut path = b"absent".to_vec();
        path.push(0);
        assert!(write_guest(&mut memory, 0x1000, &path));
        assert_eq!(
            answer(
                79,
                &[(-100i64) as u64, 0x1000, 0x1300, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(negated(ENOENT)))
        );
    }

    /// A listing is live, which is what a kernel's is.
    ///
    /// This test used to assert the opposite. When the listing was a snapshot
    /// taken at the open, it was a divergence with a test that named it, so that
    /// making the listing live would break something on purpose. This is that
    /// break: the same shape, asserting the behaviour a program expects instead of
    /// the behaviour that was cheap.
    #[test]
    fn a_listing_is_live_so_a_file_created_after_the_open_appears() {
        let (mut memory, mut process, directory) = rooted();
        let mut path = b"/".to_vec();
        path.push(0);
        assert!(write_guest(&mut memory, 0x1000, &path));
        let descriptor = openat(
            &[AT_FDCWD, 0x1000, O_DIRECTORY_OF_THE_GUEST_ABI, 0, 0, 0],
            &memory,
            &mut process,
        )
        .expect("the directory opens");
        // A file that appears after the open is in the next read, because the
        // listing is read then and not remembered from the open.
        std::fs::write(directory.join("later.txt"), b"later").expect("a file after the open");
        let written = match answer(
            61,
            &[descriptor, 0x1100, 512, 0, 0, 0],
            &mut memory,
            &mut process,
        ) {
            Ok(Answer::Return(written)) => written,
            other => panic!("getdents64 was not answered with a count: {other:?}"),
        };
        assert!(written > 0, "the listing is not empty");
        let listing = guest_bytes(&memory, 0x1100, written).expect("the records are in memory");
        let text = String::from_utf8_lossy(listing).into_owned();
        assert!(text.contains("data.txt"), "the file that was there");
        assert!(
            text.contains("later.txt"),
            "and the one that appeared after the open: the listing is live"
        );

        // Reading on to the end answers zero, and the descriptor remembers it has
        // handed out the last name rather than the number of entries it saw once.
        let mut more = Vec::new();
        loop {
            match answer(
                61,
                &[descriptor, 0x1100, 512, 0, 0, 0],
                &mut memory,
                &mut process,
            ) {
                Ok(Answer::Return(0)) => break,
                Ok(Answer::Return(count)) => more.push(count),
                other => panic!("getdents64 was not answered with a count: {other:?}"),
            }
        }
        assert!(more.is_empty(), "two entries fit in one buffer of 512");
    }

    /// The divergence the pipe answers carry, named as a divergence rather than
    /// left in a not-claimed list.
    ///
    /// A kernel makes a read on an empty pipe with a writer open wait until
    /// something is written. This emulator runs one thread, so it answers EAGAIN
    /// instead: a guest that expects to block gets a call that returns, and one
    /// that treats EAGAIN as "try again" is fine while one that treats it as an
    /// error fails in a way that looks like its own bug. That is the failure shape
    /// this project exists to avoid, so it is a test: when the emulator grows a
    /// second thread or a real wait, this fails and has to be deleted on purpose.
    #[test]
    fn a_read_that_would_block_answers_eagain_and_that_is_a_divergence() {
        let (mut memory, mut process) = page();
        assert_eq!(
            answer(59, &[0x1100, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0))
        );
        let read_end = memory.read_width(0x1100, 4).expect("read end");
        assert_eq!(
            answer(
                63,
                &[read_end, 0x1200, 8, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(negated(EAGAIN))),
            "a kernel would have waited here; this emulator returns EAGAIN instead"
        );
        // And a write into a pipe that is full answers the same way, for the same
        // reason: the reader that would have drained it is the same thread.
        let write_end = memory.read_width(0x1104, 4).expect("write end");
        let full = vec![0u8; PIPE_CAPACITY];
        memory
            .map_region(0x1_0000, full.clone())
            .expect("a 64 KiB buffer for the write");
        assert_eq!(
            answer(
                64,
                &[write_end, 0x1_0000, PIPE_CAPACITY as u64, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(PIPE_CAPACITY as u64))
        );
        assert!(write_guest(&mut memory, 0x1200, b"x"));
        assert_eq!(
            answer(
                64,
                &[write_end, 0x1200, 1, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(negated(EAGAIN))),
            "a full pipe answers EAGAIN rather than waiting for a reader"
        );
    }

    /// A pair made by `socketpair` carries bytes both ways, which is the whole of
    /// what the descriptor model has to get right before a socket points anywhere
    /// outside the run.
    ///
    /// What would have to go wrong for this to fail: a write landing in the queue
    /// the writing end reads from, a read draining its own queue instead of its
    /// peer's, or the two ends not pointing at each other.
    #[test]
    fn a_socket_pair_carries_bytes_both_ways() {
        let (mut memory, mut process) = page();
        assert_eq!(
            answer(199, &[1, 1, 0, 0x1100, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0))
        );
        let first = memory.read_width(0x1100, 4).expect("the first end");
        let second = memory.read_width(0x1104, 4).expect("the second end");
        assert_ne!(first, second);

        assert!(write_guest(&mut memory, 0x1200, b"ping"));
        assert_eq!(
            answer(64, &[first, 0x1200, 4, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(4))
        );
        assert_eq!(
            answer(63, &[second, 0x1300, 4, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(4))
        );
        assert_eq!(
            guest_bytes(&memory, 0x1300, 4).expect("the read bytes"),
            b"ping"
        );

        // And back the other way, on the same pair.
        assert!(write_guest(&mut memory, 0x1400, b"pong"));
        assert_eq!(
            answer(64, &[second, 0x1400, 4, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(4))
        );
        assert_eq!(
            answer(63, &[first, 0x1500, 4, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(4))
        );
        assert_eq!(
            guest_bytes(&memory, 0x1500, 4).expect("the read bytes"),
            b"pong"
        );
    }

    /// A socket with nothing waiting is `EAGAIN`, and the same socket is end of
    /// file once its peer has closed: the two answers a guest tells apart to know
    /// whether to retry or to stop.
    ///
    /// What would have to go wrong for this to fail: an empty queue answered as end
    /// of file while the peer is open (a program stops reading early), or a closed
    /// peer answered as `EAGAIN` (a program retries for ever).
    #[test]
    fn an_empty_socket_is_eagain_until_its_peer_closes() {
        let (mut memory, mut process) = page();
        assert_eq!(
            answer(199, &[1, 1, 0, 0x1100, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0))
        );
        let first = memory.read_width(0x1100, 4).expect("the first end");
        let second = memory.read_width(0x1104, 4).expect("the second end");
        assert_eq!(
            answer(63, &[first, 0x1200, 8, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(negated(EAGAIN))),
            "a kernel would have waited; this emulator answers EAGAIN"
        );
        assert_eq!(
            answer(57, &[second, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0)),
            "closing the other end"
        );
        assert_eq!(
            answer(63, &[first, 0x1200, 8, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0)),
            "end of file once the peer is closed"
        );
    }

    /// Writing to a socket whose peer has closed is `EPIPE`, and the bytes already
    /// written are still readable before it.
    ///
    /// What would have to go wrong for this to fail: a write into a queue nobody
    /// can read answered as success, which is a program believing it sent something
    /// nobody will ever receive.
    #[test]
    fn a_write_to_a_closed_socket_is_epipe() {
        let (mut memory, mut process) = page();
        assert_eq!(
            answer(199, &[1, 1, 0, 0x1100, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0))
        );
        let first = memory.read_width(0x1100, 4).expect("the first end");
        let second = memory.read_width(0x1104, 4).expect("the second end");
        assert!(write_guest(&mut memory, 0x1200, b"last"));
        assert_eq!(
            answer(64, &[first, 0x1200, 4, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(4))
        );
        assert_eq!(
            answer(57, &[second, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0))
        );
        assert!(write_guest(&mut memory, 0x1300, b"gone"));
        assert_eq!(
            answer(64, &[first, 0x1300, 4, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(negated(EPIPE))),
            "the peer is closed, so a kernel would raise SIGPIPE and answer EPIPE"
        );
        // And what was written before the close is still there to read.
        assert_eq!(
            answer(63, &[second, 0x1400, 4, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(negated(EBADF))),
            "a descriptor this process closed is closed"
        );
        assert_eq!(
            answer(63, &[first, 0x1400, 4, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0)),
            "the other end is closed too, so this is end of file, not the bytes"
        );
    }

    /// A socket says it is a socket, and its size is what is waiting to be read at
    /// its peer rather than what it has written.
    ///
    /// What would have to go wrong for this to fail: a socket reported as a
    /// character device, which is what every other stream here is, or a size read
    /// from the wrong end's queue.
    #[test]
    fn a_socket_reports_itself_as_one_and_sizes_what_waits() {
        let (mut memory, mut process) = page();
        assert_eq!(
            answer(199, &[1, 1, 0, 0x1100, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0))
        );
        let first = memory.read_width(0x1100, 4).expect("the first end");
        let second = memory.read_width(0x1104, 4).expect("the second end");
        assert!(write_guest(&mut memory, 0x1200, b"seven!!"));
        assert_eq!(
            answer(64, &[first, 0x1200, 7, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(7))
        );
        assert_eq!(
            answer(80, &[second, 0x1300, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0))
        );
        let mode = memory.read_width(0x1300 + 16, 4).expect("the mode");
        assert_eq!(mode & 0o170000, 0o140000, "S_IFSOCK");
        let size = memory.read_width(0x1300 + 48, 8).expect("the size");
        assert_eq!(size, 7, "the bytes waiting to be read at this end");
    }

    /// A guest socket reaching the host: the test process listens on loopback,
    /// the guest connects, writes a line and reads the echo back.
    ///
    /// What would have to go wrong for this to fail: a sockaddr read with the port
    /// in the wrong byte order (the connection goes to a port nobody is on), a
    /// host stream left blocking (the read never returns EAGAIN and the loop below
    /// times out), or a read draining the wrong buffer.
    #[test]
    fn a_guest_connects_to_the_host_and_reads_its_echo() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a loopback listener");
        let port = listener.local_addr().expect("an address").port();
        let peer = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("a connection");
            let mut buffer = [0u8; 16];
            let read = stream.read(&mut buffer).expect("the guest's bytes");
            stream.write_all(&buffer[..read]).expect("the echo");
        });

        let (mut memory, mut process) = page();
        // This test reaches the host, so it says so: the default is deny.
        process.set_permissions(Permissions::network());
        assert_eq!(
            answer(198, &[2, 1, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(3)),
            "socket(AF_INET, SOCK_STREAM, 0) is the first free descriptor"
        );
        // The connect answers EINPROGRESS on this host and is finished the way a
        // program finishes one: poll for writability, then ask SO_ERROR.
        finish_connect(&mut memory, &mut process, 3, 0x1100, port);
        // A connected socket is non-blocking, so a read with nothing there answers
        // EAGAIN - not an error a guest has never heard of. That is the whole
        // contract a non-blocking descriptor changes, and it changes it for every
        // call on the socket, not only for connect.
        assert_eq!(
            answer(63, &[3, 0x1300, 16, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(negated(EAGAIN))),
            "a connected socket with nothing to read"
        );
        assert!(write_guest(&mut memory, 0x1200, b"hello"));
        assert_eq!(
            answer(64, &[3, 0x1200, 5, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(5))
        );

        // The echo comes back on the host's schedule, so this is the retry loop a
        // guest that polls would run: EAGAIN means "nothing yet", not an error.
        let mut echoed = None;
        for _ in 0..400 {
            match answer(63, &[3, 0x1300, 16, 0, 0, 0], &mut memory, &mut process) {
                Ok(Answer::Return(5)) => {
                    echoed = Some(5);
                    break;
                }
                Ok(Answer::Return(value)) if value == negated(EAGAIN) => {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                other => panic!("the read answered {other:?}"),
            }
        }
        assert_eq!(echoed, Some(5), "the echo arrived within two seconds");
        assert_eq!(guest_bytes(&memory, 0x1300, 5).expect("the echo"), b"hello");
        peer.join().expect("the peer thread");
    }

    /// A guest listener: it binds, learns its own port from `getsockname`, listens,
    /// and accepts a connection the host makes to it.
    ///
    /// What would have to go wrong for this to fail: a listener reported as
    /// something else (the accept answers EINVAL), a port read back in the wrong
    /// byte order (the host connects to nothing and the accept loop never succeeds),
    /// or an accepted connection not becoming a descriptor of its own (the read
    /// finds nothing).
    #[test]
    fn a_guest_listens_and_accepts_a_connection_from_the_host() {
        use std::io::Write;
        let (mut memory, mut process) = page();
        // This test reaches the host, so it says so: the default is deny.
        process.set_permissions(Permissions::network());
        assert_eq!(
            answer(198, &[2, 1, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(3))
        );
        // 127.0.0.1:0 - the port is the host's to choose.
        let mut address = [0u8; 16];
        address[0..2].copy_from_slice(&2u16.to_ne_bytes());
        address[2..4].copy_from_slice(&0u16.to_be_bytes());
        address[4..8].copy_from_slice(&[127, 0, 0, 1]);
        assert!(write_guest(&mut memory, 0x1100, &address));
        assert_eq!(
            answer(200, &[3, 0x1100, 16, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0)),
            "bind"
        );
        assert_eq!(
            answer(
                204,
                &[3, 0x1200, 0x1300, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(0)),
            "getsockname"
        );
        let port = u16::from_be_bytes(
            guest_bytes(&memory, 0x1202, 2)
                .expect("the port")
                .try_into()
                .expect("two bytes"),
        );
        assert_ne!(port, 0, "the host chose a port and the guest can read it");
        assert_eq!(
            answer(201, &[3, 16, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0)),
            "listen on a socket that is already bound"
        );

        let peer = std::thread::spawn(move || {
            let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))
                .expect("the host connects to the guest's listener");
            stream.write_all(b"hi").expect("the host writes");
        });

        let mut accepted = None;
        for _ in 0..400 {
            match answer(
                202,
                &[3, 0x1400, 0x1500, 0, 0, 0],
                &mut memory,
                &mut process,
            ) {
                // The EAGAIN arm has to come first: a negated errno is a huge
                // unsigned number, so `descriptor >= 4` would match it and the test
                // would go on to read a descriptor that does not exist.
                Ok(Answer::Return(value)) if value == negated(EAGAIN) => {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Ok(Answer::Return(descriptor)) if descriptor >= 4 => {
                    accepted = Some(descriptor);
                    break;
                }
                other => panic!("accept answered {other:?}"),
            }
        }
        let connection = accepted.expect("the connection was accepted");
        let mut read = None;
        for _ in 0..400 {
            match answer(
                63,
                &[connection, 0x1600, 8, 0, 0, 0],
                &mut memory,
                &mut process,
            ) {
                Ok(Answer::Return(2)) => {
                    read = Some(2);
                    break;
                }
                Ok(Answer::Return(value)) if value == negated(EAGAIN) => {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                other => panic!("the read answered {other:?}"),
            }
        }
        assert_eq!(
            read,
            Some(2),
            "the host's bytes came through the accepted end"
        );
        assert_eq!(guest_bytes(&memory, 0x1600, 2).expect("the bytes"), b"hi");
        assert_eq!(
            answer(
                205,
                &[connection, 0x1700, 0x1800, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(0)),
            "getpeername on the accepted connection"
        );
        assert_eq!(
            answer(210, &[connection, 1, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0)),
            "shutdown of the writing half"
        );
        peer.join().expect("the peer thread");
    }

    /// A run that ends with a host socket open leaves no host descriptor behind.
    ///
    /// The handle lives in `Objects`, `Objects` in the `Process`, and the `Process`
    /// is dropped when the run returns its report. This is that claim as a test
    /// rather than a sentence: a process binds a listener, never closes it, and is
    /// dropped; the host's own descriptor count has to come back to what it was. If
    /// the handle leaked, the count after the drop is higher than before it.
    ///
    /// The listener is bound rather than connected on purpose: a connection needs a
    /// peer thread, and a peer thread opens and closes descriptors of its own while
    /// this counts, which is enough to hide a leak of exactly one. Binding needs no
    /// other thread, so the count is the only thing moving.
    #[test]
    fn a_socket_open_when_the_process_ends_leaves_no_host_descriptor_behind() {
        // The assertion is on the descriptor this run's socket got, not on how many
        // the process holds. Counting `/proc/self/fd` before and after compares this
        // test's run against every other test in the binary: `cargo test` runs them
        // on threads, so a socket another test holds across this window moved the
        // number and failed a branch that changed a markdown file. A count is what a
        // leak moves, and it is also what a neighbour moves, so the count is the
        // evidence printed beside a failure and the descriptor is the verdict.
        let count = || std::fs::read_dir("/proc/self/fd").map(|entries| entries.count());
        let before = count().expect("this host has /proc");
        let listener_fd;
        {
            let (mut memory, mut process) = page();
            // This test reaches the host, so it says so: the default is deny.
            process.set_permissions(Permissions::network());
            assert_eq!(
                answer(198, &[2, 1, 0, 0, 0, 0], &mut memory, &mut process),
                Ok(Answer::Return(3))
            );
            let mut address = [0u8; 16];
            address[0..2].copy_from_slice(&2u16.to_ne_bytes());
            address[2..4].copy_from_slice(&0u16.to_be_bytes());
            address[4..8].copy_from_slice(&[127, 0, 0, 1]);
            assert!(write_guest(&mut memory, 0x1100, &address));
            assert_eq!(
                answer(200, &[3, 0x1100, 16, 0, 0, 0], &mut memory, &mut process),
                Ok(Answer::Return(0)),
                "the socket is bound, so a host handle exists"
            );
            // The number the host gave the listener, read out of the process that
            // owns it: this is the descriptor that has to be gone afterwards.
            listener_fd = {
                let objects = process.objects.borrow();
                objects
                    .sockets
                    .iter()
                    .flatten()
                    .find_map(|socket| match &socket.kind {
                        SocketKind::Host(HostStream::Listener(listener)) => {
                            Some(std::os::fd::AsRawFd::as_raw_fd(listener))
                        }
                        _ => None,
                    })
                    .expect("the bound listener is a host socket")
            };
            assert!(
                std::path::Path::new(&format!("/proc/self/fd/{listener_fd}")).exists(),
                "descriptor {listener_fd} is open while the process that bound it is alive"
            );
            // The guest never closes it: the process simply ends here.
        }
        let after = count().expect("this host has /proc");
        assert!(
            !std::path::Path::new(&format!("/proc/self/fd/{listener_fd}")).exists(),
            "host descriptor {listener_fd}, the listener this run bound, is still open after the process ended: {before} descriptors before the run and {after} after it"
        );
    }

    /// A connect that fails is reported through `SO_ERROR`, not by the connect call
    /// and not by an error the guest has to guess at.
    ///
    /// The port is one nobody listens on: a non-blocking connect to it answers
    /// `EINPROGRESS`, the handshake ends with a refusal, the poll reports writable,
    /// and `SO_ERROR` is `ECONNREFUSED` - which is the path every program that does a
    /// non-blocking connect runs, and the reason `SO_ERROR` belongs to the same step
    /// as `EINPROGRESS`.
    ///
    /// What would have to go wrong for this to fail: a `SO_ERROR` that answers zero
    /// for a connection that failed (a program believes it is connected and every
    /// later call fails somewhere else), or a poll that never reports writable (the
    /// guest waits for a handshake that already ended).
    #[test]
    fn a_connect_that_fails_is_reported_through_so_error() {
        // A listener that is dropped before the guest connects: the port is free and
        // nothing is listening on it.
        let port = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a listener");
            listener.local_addr().expect("an address").port()
        };
        let (mut memory, mut process) = page();
        process.set_permissions(Permissions::network());
        assert_eq!(
            answer(198, &[2, 1, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(3))
        );
        let mut wire = [0u8; 16];
        wire[0..2].copy_from_slice(&2u16.to_ne_bytes());
        wire[2..4].copy_from_slice(&port.to_be_bytes());
        wire[4..8].copy_from_slice(&[127, 0, 0, 1]);
        assert!(write_guest(&mut memory, 0x1100, &wire));
        let answered = match answer(203, &[3, 0x1100, 16, 0, 0, 0], &mut memory, &mut process) {
            Ok(Answer::Return(value)) => value,
            other => panic!("connect answered {other:?}"),
        };
        assert!(
            answered == 0 || answered == negated(EINPROGRESS),
            "connect answers zero or EINPROGRESS, not {answered}"
        );
        if answered == 0 {
            // The host refused at once; SO_ERROR still has to carry the reason.
            let error = match answer(
                209,
                &[3, 1, 4, 0x1200, 0x1300, 0],
                &mut memory,
                &mut process,
            ) {
                Ok(Answer::Return(value)) => value,
                other => panic!("getsockopt answered {other:?}"),
            };
            assert_eq!(
                error,
                negated(ECONNREFUSED),
                "the refusal, through SO_ERROR"
            );
            return;
        }
        // The pending path: poll for writability, bounded, then ask SO_ERROR.
        let mut watch = [0u8; 8];
        watch[0..4].copy_from_slice(&3u32.to_le_bytes());
        watch[4..6].copy_from_slice(&4u16.to_le_bytes()); // POLLOUT
        assert!(write_guest(&mut memory, 0x1400, &watch));
        let mut timeout = [0u8; 16];
        timeout[0..8].copy_from_slice(&2u64.to_le_bytes());
        assert!(write_guest(&mut memory, 0x1420, &timeout));
        let mut ready = 0;
        for _ in 0..200 {
            match answer(73, &[0x1400, 1, 0x1420, 0, 0, 0], &mut memory, &mut process) {
                Ok(Answer::Return(1)) => {
                    ready = 1;
                    break;
                }
                Ok(Answer::Return(0)) => std::thread::sleep(std::time::Duration::from_millis(5)),
                other => panic!("the poll answered {other:?}"),
            }
        }
        assert_eq!(
            ready, 1,
            "the refused handshake became writable within two seconds"
        );
        let error = match answer(
            209,
            &[3, 1, 4, 0x1200, 0x1300, 0],
            &mut memory,
            &mut process,
        ) {
            Ok(Answer::Return(value)) => value,
            other => panic!("getsockopt answered {other:?}"),
        };
        assert_eq!(
            error,
            negated(ECONNREFUSED),
            "SO_ERROR after a handshake that ended in a refusal"
        );
    }

    /// A run with the network switched off refuses a socket by name, and one with it
    /// on makes one: the switch is the escape hatch for the first capability in this
    /// engine that leaves the run's directory.
    ///
    /// What would have to go wrong for this to fail: the switch read from the wrong
    /// place (a socket made anyway), or a refusal that names the wrong call.
    #[test]
    fn a_run_with_the_network_off_refuses_a_socket_by_name() {
        let (mut memory, mut process) = page();
        process.set_permissions(Permissions::none());
        assert!(!process.permissions().may_reach_the_host());
        assert_eq!(
            answer(198, &[2, 1, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(negated(EACCES))),
            "a socket on a host family with the network off"
        );
        assert_eq!(
            answer(199, &[1, 1, 0, 0x1100, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0)),
            "a socket pair still works: both ends are in this run, so it reaches nothing"
        );
        // The pair took the lowest free slot, so the socket that follows is the next
        // one: descriptor 3 is the pair's first end.
        process.set_permissions(Permissions::network());
        assert_eq!(
            answer(198, &[2, 1, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(5)),
            "and with it on, the socket is made, in the slot after the pair's two ends"
        );
    }

    /// The edges a socket has that are answers rather than refusals: a second
    /// connect, a close that drops what nobody read, and an unknown flag.
    ///
    /// What would have to go wrong for each to fail: a second connect that quietly
    /// reconnects (a program believes it moved an established connection), a close
    /// that leaves the bytes for the peer to read anyway (the peer reads a message the
    /// guest never sent), or an unknown flag accepted silently.
    #[test]
    fn a_socket_answers_the_edges_rather_than_refusing_them() {
        use std::io::Write;
        // accept4 with a flag nobody knows is EINVAL, on a pair end that is not a
        // listener anyway.
        let (mut memory, mut process) = page();
        assert_eq!(
            answer(199, &[1, 1, 0, 0x1100, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0))
        );
        let first = memory.read_width(0x1100, 4).expect("the first end");
        let second = memory.read_width(0x1104, 4).expect("the second end");
        assert_eq!(
            answer(
                242,
                &[first, 0x1200, 0x1300, 0x10_0000, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(negated(EINVAL))),
            "an unknown accept4 flag"
        );

        // A close with bytes nobody read drops them, and the peer's next write is
        // EPIPE because the end that could have read it is gone.
        assert!(write_guest(&mut memory, 0x1400, b"unread"));
        assert_eq!(
            answer(64, &[first, 0x1400, 6, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(6))
        );
        assert_eq!(
            answer(57, &[second, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0)),
            "the reader closes without reading"
        );
        assert!(write_guest(&mut memory, 0x1500, b"after"));
        assert_eq!(
            answer(64, &[first, 0x1500, 5, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(negated(EPIPE))),
            "the peer that could read is gone"
        );

        // A second connect on a socket that is already connected is EISCONN. The peer
        // is the host, so this needs a listener, and every wait is bounded.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a loopback listener");
        let port = listener.local_addr().expect("an address").port();
        let peer = std::thread::spawn(move || {
            listener
                .set_nonblocking(true)
                .expect("a non-blocking listener");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while std::time::Instant::now() < deadline {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ =
                            stream.set_read_timeout(Some(std::time::Duration::from_millis(500)));
                        let mut buffer = [0u8; 8];
                        let _ = std::io::Read::read(&mut stream, &mut buffer);
                        let _ = stream.write_all(b"ok");
                        return;
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                    Err(error) => panic!("accept failed: {error}"),
                }
            }
            panic!("the guest did not connect within ten seconds");
        });
        let (mut memory, mut process) = page();
        process.set_permissions(Permissions::network());
        assert_eq!(
            answer(198, &[2, 1, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(3))
        );
        finish_connect(&mut memory, &mut process, 3, 0x1600, port);
        assert_eq!(
            answer(203, &[3, 0x1600, 16, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(negated(EISCONN))),
            "and the second is EISCONN"
        );
        peer.join().expect("the peer thread");
    }

    /// The socket options and the calls this emulator does not answer say which call
    /// and which option they were, rather than failing as an unknown number.
    ///
    /// What would have to go wrong for this to fail: an option silently dropped, so a
    /// program behaves differently for a reason nobody can see; or a refusal with no
    /// number in it, which reads as a broken engine rather than as a missing feature.
    #[test]
    fn a_socket_option_this_emulator_does_not_keep_says_which_one_it_was() {
        let (mut memory, mut process) = page();
        assert_eq!(
            answer(199, &[1, 1, 0, 0x1100, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0))
        );
        let end = memory.read_width(0x1100, 4).expect("the first end");
        assert_eq!(
            answer(208, &[end, 1, 2, 0, 4, 0], &mut memory, &mut process),
            Ok(Answer::Return(0)),
            "SO_REUSEADDR is accepted and ignored"
        );
        let refused = answer(208, &[end, 1, 7, 0, 4, 0], &mut memory, &mut process)
            .expect_err("SO_SNDBUF is not kept");
        let detail = refused.detail.expect("a refusal with a detail");
        assert!(
            detail.contains("option 7"),
            "the refusal names the option: {detail}"
        );
        let refused = answer(211, &[end, 0, 0, 0, 0, 0], &mut memory, &mut process)
            .expect_err("sendmsg is refused");
        assert!(
            refused
                .detail
                .expect("a detail")
                .contains("sendto and recvfrom"),
            "and names what to use instead"
        );
        // accept4 on something that is not a listener is EINVAL, not a new call.
        assert_eq!(
            answer(
                242,
                &[end, 0x1200, 0x1300, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(negated(EINVAL)))
        );
    }

    /// A refusal says so: the run carries a line naming the capability that refused,
    /// once, however many calls it refuses.
    ///
    /// What would have to go wrong for this to fail: a refusal that only reaches the
    /// guest as an errno, which leaves the next person deciding whether the engine is
    /// broken - or a note per call, which turns a loop of refused calls into a wall
    /// of the same sentence.
    #[test]
    fn a_refused_call_leaves_one_line_naming_the_capability() {
        let (mut memory, mut process) = page();
        assert!(process.notes().is_empty());
        assert_eq!(
            answer(198, &[2, 1, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(negated(EACCES)))
        );
        assert_eq!(
            answer(198, &[2, 1, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(negated(EACCES)))
        );
        assert_eq!(process.notes().len(), 1, "one line, not one per call");
        assert!(
            process.notes()[0].starts_with("network:"),
            "the line names the capability: {:?}",
            process.notes()[0]
        );
        // A run that was granted nothing still has the socket pair.
        assert_eq!(
            answer(199, &[1, 1, 0, 0x1100, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0)),
            "a pair reaches nothing, so it is not refused"
        );
        assert_eq!(process.notes().len(), 1, "and the pair added no line");
    }

    /// Readiness for a socket in both directions: nothing to read is not ready, and
    /// something to read is `POLLIN`.
    ///
    /// The second direction is the one that hangs a program rather than failing it:
    /// a poll that says ready and then has nothing sends a guest into a read that
    /// answers `EAGAIN`, and a guest that trusts the poll loops for ever. This is a
    /// unit test rather than a fixture because a fixture that hung would stop the
    /// run instead of failing it.
    #[test]
    fn a_socket_is_ready_only_when_its_peer_has_written() {
        let (mut memory, mut process) = page();
        assert_eq!(
            answer(199, &[1, 1, 0, 0x1100, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0))
        );
        let first = memory.read_width(0x1100, 4).expect("the first end");
        let second = memory.read_width(0x1104, 4).expect("the second end");
        // A zero timeout, so a poll with nothing ready answers at once.
        assert!(write_guest(&mut memory, 0x1200, &[0u8; 16]));
        let watch = |memory: &mut GuestMemory, descriptor: u64| {
            let mut entry = [0u8; 8];
            entry[0..4].copy_from_slice(&(descriptor as u32).to_le_bytes());
            entry[4..6].copy_from_slice(&1u16.to_le_bytes()); // POLLIN
            assert!(write_guest(memory, 0x1300, &entry));
        };
        watch(&mut memory, second);
        assert_eq!(
            answer(73, &[0x1300, 1, 0x1200, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0)),
            "nothing has been written, so nothing is ready"
        );
        assert!(write_guest(&mut memory, 0x1400, b"ready"));
        assert_eq!(
            answer(64, &[first, 0x1400, 5, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(5))
        );
        assert_eq!(
            answer(73, &[0x1300, 1, 0x1200, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(1)),
            "the peer has written, so one descriptor is ready"
        );
        let revents = memory.read_width(0x1300 + 6, 2).expect("revents");
        assert_eq!(revents & 1, 1, "POLLIN");
    }

    /// The families and types this emulator does not make are refused by name, and
    /// a connect with an address too short to hold a sockaddr is EINVAL rather than
    /// a read past the end of what the guest wrote.
    ///
    /// What would have to go wrong for this to fail: a datagram socket accepted as
    /// if it were a stream, or a short address parsed from whatever followed it in
    /// guest memory.
    #[test]
    fn the_socket_families_this_emulator_does_not_make_are_refused_by_name() {
        let (mut memory, mut process) = page();
        // This test reaches the host, so it says so: the default is deny.
        process.set_permissions(Permissions::network());
        assert_eq!(
            answer(198, &[1, 1, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(negated(EAFNOSUPPORT))),
            "AF_UNIX is a pair, and a pair comes from socketpair"
        );
        assert_eq!(
            answer(198, &[2, 2, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(negated(EOPNOTSUPP))),
            "SOCK_DGRAM has message boundaries this model has nowhere to put"
        );
        assert_eq!(
            answer(198, &[2, 1, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(3))
        );
        assert_eq!(
            answer(203, &[3, 0x1100, 8, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(negated(EINVAL))),
            "eight bytes is not a sockaddr_in"
        );
        assert_eq!(
            answer(203, &[4, 0x1100, 16, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(negated(EBADF))),
            "and a descriptor that names no socket is EBADF"
        );
    }

    #[test]
    fn a_call_this_emulator_refuses_says_which_call_it_was() {
        let (mut memory, mut process) = page();
        let refused = answer(53, &[0x1000, 0o644, 0, 0, 0, 0], &mut memory, &mut process)
            .expect_err("fchmodat is not answered");
        assert_eq!(refused.number, 53);
        assert_eq!(
            refused.detail.as_deref(),
            Some("fchmodat is not answered by this emulator"),
            "the stop names the call, so the next reader does not need a table"
        );
        // A number nobody knows still stops, and says only the number.
        let unknown = answer(4000, &[0; 6], &mut memory, &mut process).expect_err("not answered");
        assert_eq!(unknown.number, 4000);
        assert_eq!(unknown.detail, None);
    }

    #[test]
    fn a_known_call_this_emulator_refuses_names_itself_too() {
        let (mut memory, mut process) = page();
        for (number, name) in [(36, "symlinkat"), (53, "fchmodat"), (88, "utimensat")] {
            let refused = answer(number, &[0; 6], &mut memory, &mut process)
                .expect_err("these are refused on purpose");
            assert_eq!(refused.number, number);
            assert_eq!(
                refused.detail.as_deref(),
                Some(&*format!("{name} is not answered by this emulator")),
                "the stop names the call"
            );
        }
    }

    #[test]
    fn a_pipe_carries_bytes_between_two_descriptors_on_one_object() {
        let (mut memory, mut process) = page();
        // pipe2(array, 0): two descriptors, the read end first.
        assert_eq!(
            answer(59, &[0x1100, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0))
        );
        let read_end = memory.read_width(0x1100, 4).expect("read end");
        let write_end = memory.read_width(0x1104, 4).expect("write end");
        assert_eq!((read_end, write_end), (3, 4), "the lowest two free slots");
        assert_eq!(process.pipe_count(), 1, "one pipe, two descriptors");

        // Nothing has been written yet, and a writer is open: the read would have
        // waited, and this emulator does not wait.
        assert_eq!(
            answer(
                63,
                &[read_end, 0x1200, 8, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(negated(EAGAIN)))
        );

        // write(write_end, "hi", 2), then read it back.
        assert!(write_guest(&mut memory, 0x1300, b"hi"));
        assert_eq!(
            answer(
                64,
                &[write_end, 0x1300, 2, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(2))
        );
        assert_eq!(
            answer(
                63,
                &[read_end, 0x1200, 8, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(2))
        );
        assert_eq!(
            memory.read_width(0x1200, 2).expect("the bytes"),
            u64::from(u16::from_le_bytes(*b"hi"))
        );

        // Closing the last writer turns an empty pipe into end of file.
        assert_eq!(
            answer(57, &[write_end, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0))
        );
        assert_eq!(
            answer(
                63,
                &[read_end, 0x1200, 8, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(0)),
            "end of file, because no writer is left"
        );

        // And closing the last read end takes the pipe with it.
        assert_eq!(
            answer(57, &[read_end, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0))
        );
        assert!(process.no_pipes(), "no ends left, no pipe");
    }

    #[test]
    fn a_write_to_a_pipe_nobody_can_read_is_epipe() {
        let (mut memory, mut process) = page();
        assert_eq!(
            answer(59, &[0x1100, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0))
        );
        let read_end = memory.read_width(0x1100, 4).expect("read end");
        let write_end = memory.read_width(0x1104, 4).expect("write end");
        assert_eq!(
            answer(57, &[read_end, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0))
        );
        assert!(write_guest(&mut memory, 0x1300, b"x"));
        assert_eq!(
            answer(
                64,
                &[write_end, 0x1300, 1, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(negated(EPIPE))),
            "no reader, and no signal delivery to raise SIGPIPE"
        );
        // And the wrong end is EBADF, which is a different answer from EPIPE.
        assert_eq!(
            answer(
                63,
                &[write_end, 0x1200, 1, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(negated(EBADF)))
        );
    }
    #[test]
    fn a_pipe_reports_its_size_and_refuses_to_be_resized() {
        let (mut memory, mut process) = page();
        assert_eq!(
            answer(59, &[0x1100, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0))
        );
        let read_end = memory.read_width(0x1100, 4).expect("read end");
        // F_GETPIPE_SZ is a true answer: the buffer is exactly this big.
        assert_eq!(
            answer(25, &[read_end, 1032, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(PIPE_CAPACITY as u64))
        );
        // F_SETPIPE_SZ is not: the run stops and names the command, rather than
        // answering with a size the buffer does not have.
        let refused = answer(
            25,
            &[read_end, 1031, 4096, 0, 0, 0],
            &mut memory,
            &mut process,
        )
        .expect_err("a pipe here cannot be resized");
        assert_eq!(refused.number, 25);
        assert!(
            refused
                .detail
                .as_deref()
                .unwrap_or_default()
                .starts_with("fcntl F_SETPIPE_SZ:"),
            "the stop names the command: {:?}",
            refused.detail
        );
        // And on something that is not a pipe the command is EINVAL, as a kernel
        // answers it.
        assert_eq!(
            answer(25, &[1, 1032, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(negated(EINVAL)))
        );
    }

    #[test]
    fn the_pipe_splicing_calls_are_refused_by_name() {
        let (mut memory, mut process) = page();
        for (number, name) in [(75, "vmsplice"), (76, "splice"), (77, "tee")] {
            let refused = answer(number, &[0; 6], &mut memory, &mut process)
                .expect_err("none of these is answered");
            assert_eq!(refused.number, number);
            assert_eq!(
                refused.detail.as_deref(),
                Some(&*format!("{name} is not answered by this emulator"))
            );
        }
    }

    /// The table and the refusal list are checked as lists, not one entry at a
    /// time.
    ///
    /// Two of these would have caught a defect from this week: a call that is
    /// answered and has no name is why a trace printed `call 34` for `mkdirat` -
    /// the answer worked and the label was missing - and a number in both lists
    /// would be a call the emulator both answers and says it refuses.
    #[test]
    fn every_call_the_emulator_answers_has_a_name_and_is_not_also_refused() {
        let (mut memory, mut process) = page();
        let mut answered = Vec::new();
        for number in 0..=400u64 {
            if answer(number, &[0; 6], &mut memory, &mut process).is_ok() {
                answered.push(number);
                assert!(
                    call(number).is_some(),
                    "call {number} is answered and has no name, so a trace prints `call {number}`"
                );
                assert!(
                    refusal_name(number).is_none(),
                    "call {number} is answered and is also in the refusal list"
                );
            }
        }
        assert!(
            answered.len() >= 20,
            "the probe reached the table: {answered:?}"
        );
    }

    #[test]
    fn the_refusal_list_holds_no_call_the_table_answers() {
        let mut named = Vec::new();
        for number in 0..=400u64 {
            if let Some(name) = refusal_name(number) {
                assert!(
                    call(number).is_none(),
                    "{name} ({number}) is in the refusal list and the table answers it"
                );
                assert!(!name.is_empty(), "{number} has an empty name");
                named.push((number, name));
            }
        }
        assert!(
            named.len() >= 10,
            "the refusal list is not empty: {named:?}"
        );
    }

    #[test]
    fn the_table_names_the_calls_it_answers() {
        assert_eq!(call(64).map(|call| call.name), Some("write"));
        assert_eq!(call(93).map(|call| call.name), Some("exit"));
        assert_eq!(call(94).map(|call| call.name), Some("exit_group"));
        assert_eq!(call(222).map(|call| call.name), Some("mmap"));
        assert_eq!(call(214).map(|call| call.name), Some("brk"));
        assert_eq!(call(63).map(|call| call.name), Some("read"));
        assert_eq!(call(57).map(|call| call.name), Some("close"));
        assert_eq!(call(96).map(|call| call.name), Some("set_tid_address"));
        assert_eq!(call(98), None, "futex is not answered");
        // 218 is request_key on this ABI. It was here as set_tid_address, which is
        // the x86_64 number, and the fixture used the same wrong number, so nothing
        // disagreed until the image's __init_tp called 96.
        assert_eq!(call(218), None, "218 is request_key, which is not answered");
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

    /// A heap whose first page is not page-aligned.
    ///
    /// The image's own `.bss` ends at 0x5d9608 and its heap starts at 0x5dab28,
    /// so the break stands in the middle of a page. A growth to 0x5000 has to map
    /// the page the old break stood in, because the guest may write anywhere from
    /// the old break up to the new one - and `0x2b28..0x3000` is exactly the range
    /// that a growth computed from the next page boundary leaves behind.
    #[test]
    fn brk_maps_the_page_the_old_break_stands_in() {
        let (mut memory, mut process) = setup(b"x");
        process.heap_start = 0x2b28;
        process.heap_end = 0x2b28;
        assert_eq!(
            answer(214, &[0x5000, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0x5000)),
            "the break moves"
        );
        assert!(
            write_guest(&mut memory, 0x2b28, b"heap"),
            "the page the old break stood in is mapped, not just the pages after it"
        );
        assert!(
            write_guest(&mut memory, 0x4ffc, b"top"),
            "and so is the page the new break stands in"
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
    fn a_partial_unmap_keeps_both_halves_and_leaves_a_hole_between_them() {
        let (mut memory, mut process) = setup(b"x");
        let Ok(Answer::Return(address)) = answer(
            222,
            &[0, 3 * PAGE_SIZE, 3, 0x22, u64::MAX, 0],
            &mut memory,
            &mut process,
        ) else {
            panic!("three pages are mapped");
        };
        for page in 0..3 {
            let at = address + page * PAGE_SIZE;
            assert!(write_guest(&mut memory, at, &[page as u8 + 1]), "mapped");
        }

        // The middle page only: a kernel splits the mapping and leaves both
        // halves where they were.
        let result = answer(
            215,
            &[address + PAGE_SIZE, PAGE_SIZE, 0, 0, 0, 0],
            &mut memory,
            &mut process,
        );
        assert_eq!(result, Ok(Answer::Return(0)), "the middle page is unmapped");

        assert_eq!(
            guest_bytes(&memory, address, 1),
            Some([1u8].as_slice()),
            "the page below the hole still reads"
        );
        assert_eq!(
            guest_bytes(&memory, address + 2 * PAGE_SIZE, 1),
            Some([3u8].as_slice()),
            "the page above the hole still reads"
        );
        assert_eq!(
            guest_bytes(&memory, address + PAGE_SIZE, 1),
            None,
            "and the hole itself does not: the guest's own next access faults, \
             which is where a use-after-free has to be caught"
        );
    }

    #[test]
    fn a_range_that_is_not_fully_mapped_is_refused_and_changes_nothing() {
        let (mut memory, mut process) = setup(b"x");
        let Ok(Answer::Return(address)) = answer(
            222,
            &[0, PAGE_SIZE, 3, 0x22, u64::MAX, 0],
            &mut memory,
            &mut process,
        ) else {
            panic!("one page is mapped");
        };
        assert!(write_guest(&mut memory, address, b"kept"), "mapped");

        // Two pages asked for, one mapped: refused, and the mapped page is
        // still there afterwards rather than half-unmapped.
        let result = answer(
            215,
            &[address, 2 * PAGE_SIZE, 0, 0, 0, 0],
            &mut memory,
            &mut process,
        );
        assert_eq!(result, Ok(Answer::Return(negated(EINVAL))));
        assert_eq!(
            guest_bytes(&memory, address, 4),
            Some(b"kept".as_slice()),
            "a refused unmap leaves the range as it was"
        );
    }

    #[test]
    fn an_unaligned_or_empty_unmap_is_refused() {
        let (mut memory, mut process) = setup(b"x");
        for arguments in [[0x1001, PAGE_SIZE, 0, 0, 0, 0], [0x1000, 0, 0, 0, 0, 0]] {
            let result = answer(215, &arguments, &mut memory, &mut process);
            assert_eq!(result, Ok(Answer::Return(negated(EINVAL))), "{arguments:?}");
        }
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
        // The identity calls: one plain user, and not root. A guest that is
        // told it is root takes paths this emulator cannot follow, and the
        // failure then reads as a missing feature rather than as an answer.
        // The setters: the identity the guest already has is a no-op, and any
        // other identity is refused rather than pretended.
        assert_eq!(
            answer(
                SYS_SETGID,
                &[1000, 1000, 0, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(0))
        );
        assert_eq!(
            answer(
                SYS_SETREUID,
                &[u64::MAX, u64::MAX, 0, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(0)),
            "leaving the identity alone is allowed"
        );
        for number in [
            SYS_SETREGID,
            SYS_SETGID,
            SYS_SETREUID,
            SYS_SETUID,
            SYS_SETRESUID,
            SYS_SETRESGID,
        ] {
            assert_eq!(
                answer(number, &[0, 0, 0, 0, 0, 0], &mut memory, &mut process),
                Ok(Answer::Return(negated(EPERM))),
                "becoming root is refused, call {number}"
            );
        }
        for number in [174, 175, 176, 177] {
            assert_eq!(
                answer(number, &[0; 6], &mut memory, &mut process),
                Ok(Answer::Return(1000)),
                "call {number}"
            );
        }
        // The thread id, and the no-ops.
        assert_eq!(
            answer(96, &[0; 6], &mut memory, &mut process),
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
    fn the_process_name_can_be_set_and_read_back() {
        // A setter that answers 0 and stores nothing leaves the getter with
        // nothing to say, and `EINVAL` for a getter the emulator could answer
        // reads as correct behaviour rather than as a gap. busybox asks for the
        // name it has just set, which is how the gap was found.
        let (mut memory, mut process) = setup(b"x");
        let source = 0x4000;
        let readback = 0x4100;
        memory.map_zeroed(source, 16).expect("mapped");
        memory.map_zeroed(readback, 16).expect("mapped");
        assert!(write_guest(&mut memory, source, b"busybox\0"));

        assert_eq!(
            answer(167, &[15, source, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0)),
            "PR_SET_NAME"
        );
        assert_eq!(
            answer(167, &[16, readback, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0)),
            "PR_GET_NAME answers what was set, rather than EINVAL"
        );
        let mut got = [0u8; 16];
        for (index, byte) in got.iter_mut().enumerate() {
            *byte = memory
                .read_width(readback + index as u64, 1)
                .expect("mapped") as u8;
        }
        assert_eq!(&got[..8], b"busybox\0");
        assert_eq!(&got[8..], &[0u8; 8], "and the rest is the padding");
    }

    /// A refused call is refused at the number the guest's ABI gives it.
    ///
    /// The refusal table is a list of numbers and names, and a name at the wrong
    /// number sends the next reader to the wrong place. `rename` sat at 82, which on
    /// this ABI is `fsync`: a guest that asked to rename a file would have been told
    /// it had asked to sync one, and a guest that really called 82 for a sync would
    /// have been told it had asked to rename. So the test asks for the calls by the
    /// number a guest uses and reads the name out of the stop, and it checks that the
    /// two numbers that used to hold x86_64 names carry none now.
    #[test]
    fn a_refused_call_is_refused_at_the_number_the_guest_uses() {
        let (mut memory, mut process) = setup(b"x");
        for (number, name) in [
            (276u64, "renameat2"),
            (36, "symlinkat"),
            (53, "fchmodat"),
            (88, "utimensat"),
            (98, "futex"),
            (130, "tkill"),
            (131, "tgkill"),
        ] {
            let stop = answer(number, &[0; 6], &mut memory, &mut process)
                .expect_err("a refused call stops the run");
            assert_eq!(stop.number, number, "the stop carries the number");
            let detail = stop.detail.expect("the stop names the call");
            assert!(
                detail.starts_with(&format!("{name} ")),
                "call {number} should stop as {name}: {detail}"
            );
        }
        // 82 and 87 are `fsync` and `timerfd_gettime` on this ABI, not the `rename`
        // and `unlink` an x86_64 table put there, and this emulator names neither.
        for number in [82u64, 87] {
            assert_eq!(refusal_name(number), None, "call {number}");
        }
        // And the answered half, from the same place: `setuid` is 146, so a call at
        // 146 with an id this process does not have is answered `EPERM` by the
        // setuid path - one argument, and that argument is not the plain user.
        assert_eq!(
            answer(146, &[0; 6], &mut memory, &mut process),
            Ok(Answer::Return(negated(EPERM))),
            "setuid(0) is refused as a setuid"
        );
    }

    /// A host error becomes the errno a kernel would answer with.
    ///
    /// `errno_of` is the one place where the architecture-independence of errno does
    /// not protect this emulator: the values are fixed, but which of two plausible
    /// errors a condition produces is a decision. The mapping answered `EIO` for
    /// every kind it did not name, and the kinds it did not name were the ones that
    /// matter - `WouldBlock`, `TimedOut`, `ConnectionRefused`, `BrokenPipe`. They
    /// were right only because the call sites that can reach them catch them first,
    /// so the mapping was never exercised; the next call path to reach this function
    /// with one of them would have told the guest the storage broke.
    #[test]
    fn a_host_error_becomes_the_errno_a_kernel_would() {
        use std::io::{Error, ErrorKind};
        for (kind, expected) in [
            (ErrorKind::NotFound, ENOENT),
            (ErrorKind::PermissionDenied, EACCES),
            (ErrorKind::AlreadyExists, EEXIST),
            (ErrorKind::IsADirectory, EISDIR),
            (ErrorKind::NotADirectory, ENOTDIR),
            (ErrorKind::InvalidInput, EINVAL),
            (ErrorKind::WouldBlock, EAGAIN),
            (ErrorKind::TimedOut, ETIMEDOUT),
            (ErrorKind::ConnectionRefused, ECONNREFUSED),
            (ErrorKind::ConnectionReset, ECONNRESET),
            (ErrorKind::ConnectionAborted, ECONNABORTED),
            (ErrorKind::BrokenPipe, EPIPE),
            (ErrorKind::AddrInUse, EADDRINUSE),
            (ErrorKind::AddrNotAvailable, EADDRNOTAVAIL),
            (ErrorKind::NetworkUnreachable, ENETUNREACH),
            (ErrorKind::Unsupported, EOPNOTSUPP),
            (ErrorKind::OutOfMemory, ENOMEM),
            (ErrorKind::Interrupted, EINTR),
            // And a host failure with no guest condition behind it stays `EIO`,
            // which is what Linux answers when the storage itself is the problem.
            (ErrorKind::Other, EIO),
        ] {
            assert_eq!(
                errno_of(&Error::from(kind)),
                negated(expected),
                "{kind:?} should answer {expected}"
            );
        }
        // `EWOULDBLOCK` is `EAGAIN` in the header, not a second value.
        assert_eq!(EAGAIN, 11);
    }

    /// The same conditions, asked through the calls a guest makes.
    ///
    /// The mapping above is a table; this is the half that says the emulator answers
    /// with the condition's errno rather than with a number that happens to be in the
    /// table. Each of these has a defensible wrong answer: a bad descriptor could be
    /// `EINVAL`, a bad flag could be `EBADF`, a write to a directory could be
    /// `EINVAL`, and a call this kernel does not have could be `EPERM`.
    #[test]
    fn each_condition_answers_the_errno_a_kernel_would() {
        let (mut memory, mut process, _directory) = rooted();
        // A descriptor that is not open is `EBADF`, not `EINVAL`: the call is fine.
        assert_eq!(
            answer(64, &[9, 0x1000, 1, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(negated(EBADF))),
            "write to a descriptor that is not open"
        );
        // A flag the call does not take is `EINVAL`, not `EBADF`.
        assert_eq!(
            answer(
                59,
                &[0x1000, 0x8000_0000, 0, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(negated(EINVAL))),
            "pipe2 with a flag it does not take"
        );
        // A write to a directory is `EISDIR`, not `EINVAL` or `EBADF`.
        let directory = open(&mut memory, &mut process, "/", 0x4000).expect("a directory");
        assert_eq!(
            answer(
                64,
                &[directory, 0x1100, 1, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(negated(EISDIR))),
            "write to a directory"
        );
        // A path whose parent is a file is `ENOTDIR`, not `ENOENT`: the name does
        // not exist, but the reason it does not is that nothing can be looked up
        // under a file, and a guest that is told `ENOENT` looks for a missing file
        // that cannot be created rather than a path that is wrong.
        assert_eq!(
            open(&mut memory, &mut process, "/data.txt/inside", 0),
            Ok(negated(ENOTDIR)),
            "a path under a file"
        );
        // And the same question in the other direction: a read of a directory is
        // `EISDIR`, not end of file. A guest that reads a directory descriptor and
        // is told zero bytes concludes the directory is empty.
        assert_eq!(
            answer(
                63,
                &[directory, 0x1100, 8, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(negated(EISDIR))),
            "read from a directory"
        );
        // A call this kernel does not have is `ENOSYS`, never `EPERM` or `EINVAL`:
        // those tell the guest the call exists and was refused.
        assert_eq!(
            answer(293, &[0; 6], &mut memory, &mut process),
            Ok(Answer::Return(negated(ENOSYS))),
            "rseq is answered ENOSYS"
        );
    }

    /// The descriptor form of `stat` answers the same file the path form does.
    ///
    /// `busybox ls /` opens the directory, then asks `newfstatat(dirfd, "",
    /// &st, AT_EMPTY_PATH)` for the descriptor's own metadata, and this emulator
    /// answers `EINVAL` - so the listing stops before it names an entry. The proof
    /// that the descriptor form is right is not that it answers, it is that it
    /// answers **the same file**: the same `st_dev` and `st_ino` (which together
    /// name the object - `st_ino` alone is unique only within a device, so a stat of
    /// the parent directory could agree on it), the same `st_mode`, the same
    /// `st_size`.
    #[test]
    fn the_descriptor_form_of_stat_answers_the_same_file_as_the_path_form() {
        let (mut memory, mut process, _directory) = rooted();
        const AT_EMPTY_PATH: u64 = 0x1000;
        let descriptor = open(&mut memory, &mut process, "/data.txt", 0).expect("the file opens");
        // The descriptor's own metadata, with an empty path.
        assert!(write_guest(&mut memory, 0x1200, &[0u8]), "a NUL fits");
        let (by_descriptor, by_path) = (0x1300u64, 0x1400u64);
        assert_eq!(
            answer(
                79,
                &[descriptor, 0x1200, by_descriptor, AT_EMPTY_PATH, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(0)),
            "newfstatat(dirfd, \"\", &st, AT_EMPTY_PATH) is answered"
        );
        let path = b"/data.txt\0";
        assert!(write_guest(&mut memory, 0x1500, path));
        assert_eq!(
            answer(
                79,
                &[(-100i64) as u64, 0x1500, by_path, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(0)),
            "the path form is answered"
        );
        for (name, width) in [
            ("st_dev", 8u64),
            ("st_ino", 8),
            ("st_mode", 4),
            ("st_size", 8),
        ] {
            let at = crate::layout::field(crate::layout::STAT, name)
                .expect("the field is in the layout")
                .offset as u64;
            let one = memory
                .read_width(by_descriptor + at, width)
                .expect("mapped");
            let other = memory.read_width(by_path + at, width).expect("mapped");
            assert_eq!(
                one, other,
                "{name}: the descriptor form and the path form disagree"
            );
        }
        // And the object is named rather than left as zero: two different files must
        // not stat alike, or the comparison above would hold for a struct of zeros.
        let other = open(&mut memory, &mut process, "/", 0x4000).expect("the root opens");
        let (root_descriptor, root_path) = (0x1600u64, 0x1700u64);
        assert_eq!(
            answer(
                79,
                &[other, 0x1200, root_descriptor, AT_EMPTY_PATH, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(0))
        );
        let at = crate::layout::field(crate::layout::STAT, "st_ino")
            .expect("st_ino")
            .offset as u64;
        let file_ino = memory.read_width(by_descriptor + at, 8).expect("mapped");
        let root_ino = memory.read_width(root_descriptor + at, 8).expect("mapped");
        assert_ne!(
            file_ino, root_ino,
            "two different files have two different inodes"
        );
        let _ = root_path;
    }

    /// The identity setters answer at the numbers the guest's ABI gives them.
    ///
    /// `setuid` is 146 and `setresuid` is 147, and they take a different number of
    /// arguments: `setuid` one, `setresuid` three. So `(1000, 2000, 2000)` succeeds
    /// at 146 - the one id it names is the id this process has - and is `EPERM` at
    /// 147, where two of the three are not. The literal table answered 146 with the
    /// three-argument call, which refused a `setuid` a kernel allows and named the
    /// wrong syscall in the trace while it did it.
    #[test]
    fn setuid_answers_at_146_and_setresuid_at_147() {
        let (mut memory, mut process) = setup(b"x");
        assert_eq!(
            answer(146, &[1000, 2000, 2000, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0)),
            "setuid(1000) asks for the id the process already has"
        );
        assert_eq!(
            answer(147, &[1000, 2000, 2000, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(negated(EPERM))),
            "setresuid(1000, 2000, 2000) asks to become two ids it is not"
        );
    }

    /// A name pointer that names nothing is `EFAULT`. The first version read
    /// sixteen bytes with `unwrap_or(0)`, so a null pointer set the name to
    /// sixteen zero bytes and answered success - and the guest fixture beside
    /// this test passes exactly that pointer, which is how it went unnoticed.
    #[test]
    fn a_name_pointer_that_names_nothing_is_refused() {
        let (mut memory, mut process) = setup(b"x");
        assert_eq!(
            answer(167, &[15, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(negated(EFAULT))),
            "PR_SET_NAME from an unmapped address"
        );
        let mut expected = [0u8; 16];
        expected[..6].copy_from_slice(b"maabar");
        assert_eq!(
            process.name, expected,
            "and the name it already had is left alone"
        );
    }

    #[test]
    fn prctl_answers_the_options_it_can_and_refuses_the_rest() {
        let (mut memory, mut process) = setup(b"x");
        for option in [1, 4] {
            assert_eq!(
                answer(167, &[option, 0, 0, 0, 0, 0], &mut memory, &mut process),
                Ok(Answer::Return(0))
            );
        }
        // `PR_SET_NAME` reads a buffer, so the option is honoured only when the
        // pointer names one: with a null pointer the answer is `EFAULT`, which
        // is the difference between "this option is not supported" and "this
        // call was given nothing to read".
        let name = 0x5000;
        memory.map_zeroed(name, 16).expect("mapped");
        assert_eq!(
            answer(167, &[15, name, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0)),
            "PR_SET_NAME from a mapped buffer"
        );
        assert_eq!(
            answer(167, &[15, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(negated(EFAULT))),
            "PR_SET_NAME from nowhere"
        );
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
            answer(98, &[0; 6], &mut memory, &mut process),
            Err(Unanswered {
                number: 98,
                detail: Some("futex is not answered by this emulator".to_owned())
            }),
            "futex has no honest answer in a process with one thread, and the stop says which call it was"
        );
    }
    #[test]
    fn a_descriptor_can_be_closed_and_the_slot_reused() {
        let mut descriptors = FileDescriptors::standard();
        assert_eq!(descriptors.stream(2), Some(Stream::Error));
        assert!(descriptors.close(2), "the slot was open");
        assert_eq!(descriptors.stream(2), None, "and now it is not");
        assert!(!descriptors.close(2), "closing it again is EBADF");
        assert_eq!(
            descriptors.insert(Stream::Output, 0),
            Some(2),
            "the lowest free slot, which is the one just closed"
        );
        assert_eq!(descriptors.stream(2), Some(Stream::Output));
    }

    #[test]
    fn dup_takes_the_lowest_free_descriptor_and_shares_the_stream() {
        let mut process = Process::new(0x20_0000, 0x7fff_0000_0000);
        process.descriptors.close(1);
        assert_eq!(
            dup(&[2, 0, 0, 0, 0, 0], &mut process, 0),
            1,
            "slot 1 is free and is the lowest"
        );
        assert_eq!(process.descriptors.stream(1), Some(Stream::Error));
        assert_eq!(
            dup(&[7, 0, 0, 0, 0, 0], &mut process, 0),
            negated(EBADF),
            "a descriptor that was never opened"
        );
    }

    #[test]
    fn dup_ignores_the_second_argument_the_guest_left_in_x1() {
        // `dup` takes one argument. A handler that read X1 would take whatever the
        // guest left there, and on a second call that is a pointer from the first:
        // the table then grows to that index and the call returns it.
        let mut process = Process::new(0x20_0000, 0x7fff_0000_0000);
        assert_eq!(
            dup(&[1, 0x20_0190, 0, 0, 0, 0], &mut process, 0),
            3,
            "the lowest free slot, not the number in X1"
        );
        assert_eq!(process.descriptors.len(), 4, "and the table did not grow");
    }

    #[test]
    fn fcntl_answers_only_the_commands_it_has_state_for() {
        let mut process = Process::new(0x20_0000, 0x7fff_0000_0000);
        assert_eq!(fcntl(&[1, 1, 0, 0, 0, 0], &mut process), Ok(0), "F_GETFD");
        assert_eq!(
            fcntl(&[1, 3, 0, 0, 0, 0], &mut process),
            Ok(1),
            "F_GETFL says write-only for standard output"
        );
        assert_eq!(
            fcntl(&[1, 99, 0, 0, 0, 0], &mut process),
            Ok(negated(EINVAL)),
            "a command with no answer here"
        );
        assert_eq!(
            fcntl(&[9, 1, 0, 0, 0, 0], &mut process),
            Ok(negated(EBADF)),
            "a descriptor that is not open"
        );
    }

    #[test]
    fn fstat_fills_a_stat_with_the_offsets_the_layout_names() {
        use crate::layout::{STAT, field};
        let mut memory = GuestMemory::new().expect("memory");
        memory
            .map_region(0x30_0000, vec![0u8; 0x1000])
            .expect("map");
        let mut process = Process::new(0x20_0000, 0x7fff_0000_0000);
        process.io.push(Stream::Output, b"abc");
        assert_eq!(fstat(&[1, 0x30_0000, 0, 0, 0, 0], &mut memory, &process), 0);
        let mode_at = field(STAT, "st_mode").expect("st_mode").offset as u64;
        let size_at = field(STAT, "st_size").expect("st_size").offset as u64;
        let mode = memory.read_width(0x30_0000 + mode_at, 4).expect("mode");
        assert_eq!(mode & 0o170000, 0o020000, "a character device");
        let size = memory.read_width(0x30_0000 + size_at, 8).expect("size");
        assert_eq!(size, 3, "the bytes written to that stream");
    }

    #[test]
    fn read_is_end_of_file_on_input_and_ebadf_on_a_closed_descriptor() {
        let mut memory = GuestMemory::new().expect("memory");
        memory
            .map_region(0x30_0000, vec![0u8; 0x1000])
            .expect("map");
        let mut process = Process::new(0x20_0000, 0x7fff_0000_0000);
        assert_eq!(
            read(&[0, 0x30_0000, 4, 0, 0, 0], &mut memory, &mut process),
            0,
            "the emulator gives the guest no input"
        );
        process.descriptors.close(0);
        assert_eq!(
            read(&[0, 0x30_0000, 4, 0, 0, 0], &mut memory, &mut process),
            negated(EBADF)
        );
    }

    #[test]
    fn sysinfo_reports_the_hosts_numbers_in_the_bytes_the_abi_asks_for() {
        use crate::layout::{SYSINFO, field};
        let mut memory = GuestMemory::new().expect("memory");
        memory
            .map_region(0x30_0000, vec![0u8; 0x1000])
            .expect("map");
        assert_eq!(sysinfo(&[0x30_0000, 0, 0, 0, 0, 0], &mut memory), 0);
        let total_at = field(SYSINFO, "totalram").expect("totalram").offset as u64;
        let unit_at = field(SYSINFO, "mem_unit").expect("mem_unit").offset as u64;
        assert_eq!(
            memory.read_width(0x30_0000 + unit_at, 4).expect("unit"),
            1,
            "mem_unit is 1, so every number is in bytes"
        );
        assert!(
            memory.read_width(0x30_0000 + total_at, 8).expect("total") > 0,
            "the host publishes MemTotal, so the guest is told it"
        );
    }

    #[test]
    fn getrlimit_reports_the_stack_this_emulator_enforces() {
        use crate::layout::{RLIMIT, field};
        let mut memory = GuestMemory::new().expect("memory");
        memory
            .map_region(0x30_0000, vec![0u8; 0x1000])
            .expect("map");
        assert_eq!(
            getrlimit(&[3, 0x30_0000, 0, 0, 0, 0], &mut memory),
            0,
            "RLIMIT_STACK is a limit this process has"
        );
        let cur_at = field(RLIMIT, "rlim_cur").expect("rlim_cur").offset as u64;
        assert_eq!(
            memory.read_width(0x30_0000 + cur_at, 8).expect("cur"),
            STACK_SIZE as u64,
            "the stack the loader maps, not the host's"
        );
        assert_eq!(
            getrlimit(&[7, 0x30_0000, 0, 0, 0, 0], &mut memory),
            negated(EINVAL),
            "a resource this emulator does not model"
        );
    }

    #[test]
    fn ppoll_reports_the_readiness_this_process_actually_has() {
        use crate::layout::{POLLFD, field};
        let mut memory = GuestMemory::new().expect("memory");
        memory
            .map_region(0x30_0000, vec![0u8; 0x1000])
            .expect("map");
        let process = Process::new(0x20_0000, 0x7fff_0000_0000);
        let fd_at = field(POLLFD, "fd").expect("fd").offset as u64;
        let events_at = field(POLLFD, "events").expect("events").offset as u64;
        let revents_at = field(POLLFD, "revents").expect("revents").offset as u64;
        let ask = |memory: &mut GuestMemory, descriptor: u64, events: u64| {
            memory
                .write_width(0x30_0000 + fd_at, 4, descriptor)
                .expect("fd");
            memory
                .write_width(0x30_0000 + events_at, 2, events)
                .expect("events");
        };
        let timeout = 0x30_0100;

        ask(&mut memory, 1, 0x4);
        assert_eq!(
            ppoll(&[0x30_0000, 1, timeout, 0, 0, 0], &mut memory, &process),
            Some(1),
            "standard output is writable, and that is true"
        );
        assert_eq!(
            memory
                .read_width(0x30_0000 + revents_at, 2)
                .expect("revents"),
            0x4
        );

        ask(&mut memory, 1, 0x1);
        assert_eq!(
            ppoll(&[0x30_0000, 1, timeout, 0, 0, 0], &mut memory, &process),
            Some(0),
            "nothing is readable and the timeout is zero"
        );

        ask(&mut memory, 9, 0x1);
        assert_eq!(
            ppoll(&[0x30_0000, 1, timeout, 0, 0, 0], &mut memory, &process),
            Some(1),
            "a descriptor that is not open is ready with POLLNVAL"
        );
        assert_eq!(
            memory
                .read_width(0x30_0000 + revents_at, 2)
                .expect("revents"),
            0x20
        );

        ask(&mut memory, 1, 0x1);
        assert_eq!(
            ppoll(&[0x30_0000, 1, 0, 0, 0, 0], &mut memory, &process),
            None,
            "nothing ready and no timeout: the one case with no answer here"
        );
    }

    #[test]
    fn openat_serves_dev_null_and_refuses_every_other_path() {
        let (mut memory, mut process) = setup(b"/dev/null\0");
        let at_fdcwd = 0xffff_ffff_ffff_ff9c;
        assert_eq!(
            answer(
                56,
                &[at_fdcwd, 0x1000, 2, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(3)),
            "the lowest free slot above the three standard descriptors"
        );
        assert_eq!(
            answer(
                56,
                &[at_fdcwd, 0x1000, 2, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(4)),
            "a second open gets its own descriptor, not the same number again"
        );
        assert_eq!(
            answer(57, &[3, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0)),
            "closing it succeeds"
        );
        assert_eq!(
            answer(
                56,
                &[at_fdcwd, 0x1000, 2, 0, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(3)),
            "and the number is free again for the next open"
        );

        // Nothing is kept from a null descriptor and nothing is read from one.
        let written = answer(64, &[3, 0x1000, 5, 0, 0, 0], &mut memory, &mut process);
        assert_eq!(
            written,
            Ok(Answer::Return(5)),
            "the count, as write returns it"
        );
        assert!(
            process.io.out.is_empty() && process.io.err.is_empty(),
            "a write to /dev/null lands nowhere"
        );
        assert_eq!(
            answer(63, &[3, 0x1000, 5, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0)),
            "a read from /dev/null is end of file"
        );
    }

    #[test]
    fn openat_refuses_a_path_it_cannot_serve_and_says_which() {
        let (mut memory, mut process) = setup(b"/proc/self/auxv\0");
        let refused = answer(
            56,
            &[0xffff_ff9c, 0x1000, 0, 0, 0, 0],
            &mut memory,
            &mut process,
        )
        .expect_err("no filesystem is served beyond /dev/null");
        assert_eq!(refused.number, 56);
        let detail = refused.detail.as_deref().unwrap_or_default();
        assert!(
            detail.starts_with("openat refused for the path `/proc/self/auxv`"),
            "the refusal names the path, so the next reader does not need a run: {detail}"
        );
        assert_eq!(
            answer(
                78,
                &[0xffff_ff9c, 0x1000, 0x1100, 64, 0, 0],
                &mut memory,
                &mut process
            ),
            Ok(Answer::Return(negated(EACCES))),
            "readlinkat with no root: this process has no tree to read a link out of, so the \
             answer is the same permission `linkat` gives, not the empty `ENOENT` this call used \
             to answer for every path whatever the tree held"
        );
    }

    #[test]
    fn lseek_says_espipe_for_a_stream_and_ebadf_for_nothing() {
        let mut process = Process::new(0x20_0000, 0x7fff_0000_0000);
        assert_eq!(
            lseek(&[1, 0, 0, 0, 0, 0], &mut process),
            negated(ESPIPE),
            "a stream has no position"
        );
        assert_eq!(lseek(&[9, 0, 0, 0, 0, 0], &mut process), negated(EBADF));
    }

    #[test]
    fn uname_names_the_machine_the_guest_runs_on() {
        use crate::layout::{UTSNAME, field};
        let mut memory = GuestMemory::new().expect("memory");
        memory
            .map_region(0x30_0000, vec![0u8; 0x1000])
            .expect("map");
        assert_eq!(uname(&[0x30_0000, 0, 0, 0, 0, 0], &mut memory), 0);
        let machine_at = field(UTSNAME, "machine").expect("machine").offset as u64;
        let mut machine = Vec::new();
        for index in 0..7 {
            machine.push(
                memory
                    .read_width(0x30_0000 + machine_at + index, 1)
                    .expect("byte") as u8,
            );
        }
        assert_eq!(machine, b"aarch64");
    }

    #[test]
    fn getcwd_says_the_root_and_refuses_a_buffer_that_cannot_hold_it() {
        let mut memory = GuestMemory::new().expect("memory");
        memory
            .map_region(0x30_0000, vec![0u8; 0x1000])
            .expect("map");
        let process = Process::new(0x20_0000, 0x7fff_0000_0000);
        assert_eq!(
            getcwd(&[0x30_0000, 64, 0, 0, 0, 0], &mut memory, &process),
            0x30_0000
        );
        assert_eq!(
            memory.read_width(0x30_0000, 1).expect("byte"),
            u64::from(b'/')
        );
        assert_eq!(memory.read_width(0x30_0001, 1).expect("byte"), 0);
        assert_eq!(
            getcwd(&[0x30_0000, 1, 0, 0, 0, 0], &mut memory, &process),
            negated(EINVAL),
            "a buffer that cannot hold the slash and its terminator"
        );

        // And after a chdir it reports where the guest is, not the root.
        let (mut memory, mut process, _directory) = rooted();
        let mut path = b"/".to_vec();
        path.push(0);
        assert!(write_guest(&mut memory, 0x1000, &path));
        assert_eq!(
            answer(49, &[0x1000, 0, 0, 0, 0, 0], &mut memory, &mut process),
            Ok(Answer::Return(0)),
            "chdir(\"/\")"
        );
        assert_eq!(
            getcwd(&[0x1100, 64, 0, 0, 0, 0], &mut memory, &process),
            0x1100
        );
        let byte = memory.read_width(0x1100, 1).expect("byte");
        assert_eq!(byte, u64::from(b'/'), "the root is still the root");
    }
}

#[test]
fn getpid_and_getppid_answer_from_the_process() {
    // The root process is 1, because the fork path already numbers children from
    // 2 upwards; a constant would have been the other choice and would disagree
    // with the pid the parent is handed by its own fork.
    let mut memory = GuestMemory::new().expect("memory");
    let mut process = Process::new(0x20_0000, 0x7fff_0000_0000);
    assert_eq!(
        answer(172, &[0; 6], &mut memory, &mut process),
        Ok(Answer::Return(1)),
        "getpid of the root process"
    );
    assert_eq!(
        answer(173, &[0; 6], &mut memory, &mut process),
        Ok(Answer::Return(0)),
        "getppid of the root process, which has no parent inside the guest"
    );

    let mut child = process.forked(2);
    assert_eq!(
        answer(172, &[0; 6], &mut memory, &mut child),
        Ok(Answer::Return(2)),
        "getpid in the child, which is the pid its parent was told"
    );
    assert_eq!(
        answer(173, &[0; 6], &mut memory, &mut child),
        Ok(Answer::Return(1)),
        "getppid in the child, which is the process that forked it"
    );
}
