//! The host calls this engine makes that `std` does not offer.
//!
//! There is exactly one reason for this module: `std` has no non-blocking connect.
//! Everything else this engine does to a host socket - `read`, `write`, `peek`,
//! `local_addr`, `accept`, closing - is `std`, and stays there. A second call
//! belongs here only if `std` genuinely cannot make it, and it has to argue with
//! this paragraph to get in.
//!
//! The symbols are resolved by the linker, so a host without them is a link error
//! rather than a run-time absence: loud, at build time, before a guest exists.

use std::io;
use std::os::raw::{c_int, c_void};
use std::os::unix::io::FromRawFd;

/// `struct pollfd`, as the host's `poll` takes it.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct PollFd {
    /// The descriptor to watch.
    pub fd: c_int,
    /// The events asked about.
    pub events: i16,
    /// The events that happened.
    pub revents: i16,
}

unsafe extern "C" {
    fn socket(domain: c_int, kind: c_int, protocol: c_int) -> c_int;
    fn connect(fd: c_int, address: *const u8, length: u32) -> c_int;
    fn poll(fds: *mut PollFd, count: u64, timeout: c_int) -> c_int;
    fn getsockopt(
        fd: c_int,
        level: c_int,
        name: c_int,
        value: *mut c_void,
        length: *mut u32,
    ) -> c_int;
}

/// `AF_INET`, the family this engine connects over.
pub const AF_INET: c_int = 2;
/// `AF_INET6`.
pub const AF_INET6: c_int = 10;
/// `SOCK_STREAM`.
const SOCK_STREAM: c_int = 1;
/// `SOCK_NONBLOCK`, so the descriptor is non-blocking from the moment it exists.
const SOCK_NONBLOCK: c_int = 0o4000;
/// `POLLOUT`, which is how a connect that is still running reports that it ended.
pub const POLLOUT: i16 = 0x004;
/// `SOL_SOCKET`, the level `SO_ERROR` lives at.
pub const SOL_SOCKET: c_int = 1;
/// `SO_ERROR`, the option that says how a connect ended and clears itself.
pub const SO_ERROR: c_int = 4;

/// The last host error, as an `io::Error`.
fn last_error() -> io::Error {
    io::Error::last_os_error()
}

/// A stream socket on a host family, non-blocking from the moment it exists.
///
/// `std` has no unbound socket, which is why this is here: the descriptor has to
/// exist before `connect`, and `TcpStream` can only be made from one that is
/// already connected. `from_raw_fd` takes ownership, so closing stays with `Drop`.
pub fn nonblocking_stream(family: u16) -> io::Result<std::net::TcpStream> {
    let domain = match family {
        2 => AF_INET,
        10 => AF_INET6,
        _ => return Err(io::Error::from(io::ErrorKind::InvalidInput)),
    };
    // SAFETY: the three arguments are the constants the host's own headers define,
    // and the return is a fresh descriptor this function takes ownership of.
    let fd = unsafe { socket(domain, SOCK_STREAM | SOCK_NONBLOCK, 0) };
    if fd < 0 {
        return Err(last_error());
    }
    // SAFETY: `fd` is a socket the call above just made and nothing else owns.
    Ok(unsafe { std::net::TcpStream::from_raw_fd(fd) })
}

/// `connect` on a socket that is already non-blocking.
///
/// The guest's own `sockaddr` bytes go straight to the host: there is no conversion
/// here, which is one fewer place for a byte order to be got wrong twice.
pub fn connect_stream(stream: &std::net::TcpStream, address: &[u8]) -> io::Result<()> {
    use std::os::unix::io::AsRawFd;
    let length =
        u32::try_from(address.len()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    // SAFETY: `address` is a live slice of the length passed, and the descriptor is
    // open for the duration of the call.
    let answered = unsafe { connect(stream.as_raw_fd(), address.as_ptr(), length) };
    if answered == 0 {
        return Ok(());
    }
    Err(last_error())
}

/// Wait until a connect that answered `EINPROGRESS` has finished, or the bound runs
/// out.
///
/// Answers `true` when the descriptor is writable - which for a connecting socket
/// means the handshake ended, well or badly - and `false` when the bound ran out.
pub fn wait_writable(
    stream: &std::net::TcpStream,
    timeout: std::time::Duration,
) -> io::Result<bool> {
    use std::os::unix::io::AsRawFd;
    let mut entry = PollFd {
        fd: stream.as_raw_fd(),
        events: POLLOUT,
        revents: 0,
    };
    let millis = c_int::try_from(timeout.as_millis()).unwrap_or(c_int::MAX);
    // SAFETY: `entry` is one initialised `pollfd` and the count says one.
    let ready = unsafe { poll(&mut entry, 1, millis) };
    if ready < 0 {
        return Err(last_error());
    }
    Ok(ready > 0)
}

/// `getsockopt(SO_ERROR)`: how a connect ended, cleared as it is read.
///
/// Zero is a connection that completed; anything else is the error that ended it.
pub fn take_error(stream: &std::net::TcpStream) -> io::Result<i32> {
    use std::os::unix::io::AsRawFd;
    let mut value: c_int = 0;
    let mut length = u32::try_from(std::mem::size_of::<c_int>()).expect("four bytes");
    // SAFETY: `value` and `length` are initialised, and the call writes at most the
    // `length` bytes it was given.
    let answered = unsafe {
        getsockopt(
            stream.as_raw_fd(),
            SOL_SOCKET,
            SO_ERROR,
            std::ptr::addr_of_mut!(value).cast::<c_void>(),
            &mut length,
        )
    };
    if answered < 0 {
        return Err(last_error());
    }
    Ok(value)
}
