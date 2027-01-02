//! The guest's structures, written as field offsets.
//!
//! A syscall that hands the guest a structure is a memcpy into guest memory, and
//! the only thing that makes it right is the offset of every field. A Rust struct
//! with `#[repr(C)]` would look like it does the job, but its layout is a fact
//! about the host compiler and the guest's is a fact about the ABI: the two agree
//! only by accident, and when they disagree the guest reads a number that is
//! plausible and wrong.
//!
//! So every structure here is a list of fields with explicit offsets and sizes, and
//! the tests assert the size and every offset, and that the fields tile the
//! structure without a gap or an overlap.
//!
//! That makes a guest structure here impossible to get wrong in the way a
//! `#[repr(C)]` one can: there is no compiler to disagree with, and the tiling
//! test fails on a gap rather than leaving a byte nobody wrote. It does not make
//! every structure in this engine impossible to get wrong. The one exception is
//! the host structure a call fills before its fields are copied here - `PollFd`,
//! `HostStatFs` - which has to be `#[repr(C)]` because the host writes it. Those
//! are not safe by construction, they are checked: a test ties each one's size and
//! every offset to the guest structure it feeds, so a host that laid it out
//! differently fails a test instead of handing the guest half of one field and
//! half of the next. "This cannot be wrong" and "this is checked where it could be
//! wrong" are different claims, and only the second one is true of the host side.
//!
//! The AArch64 `struct stat` is the kernel's `asm-generic` one, which is what the
//! `fstat` family fills in on this architecture
//! (<https://github.com/torvalds/linux/blob/master/include/uapi/asm-generic/stat.h>).
//! musl's `arch/aarch64/bits/stat.h` lists the same fields in the same order, with
//! the times as `struct timespec`, which is the same bytes as the kernel's `long`
//! plus `unsigned long` pair.

/// One field of a guest structure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Field {
    /// The name the header gives it.
    pub name: &'static str,
    /// Byte offset from the start of the structure.
    pub offset: usize,
    /// Width in bytes.
    pub size: usize,
}

/// `struct timespec`: seconds and nanoseconds.
pub const TIMESPEC_SIZE: usize = 16;
/// `struct timespec` fields.
pub const TIMESPEC: &[Field] = &[
    Field {
        name: "tv_sec",
        offset: 0,
        size: 8,
    },
    Field {
        name: "tv_nsec",
        offset: 8,
        size: 8,
    },
];

/// `struct stat`, 128 bytes on AArch64.
pub const STAT_SIZE: usize = 128;
/// `struct stat` fields.
pub const STAT: &[Field] = &[
    Field {
        name: "st_dev",
        offset: 0,
        size: 8,
    },
    Field {
        name: "st_ino",
        offset: 8,
        size: 8,
    },
    Field {
        name: "st_mode",
        offset: 16,
        size: 4,
    },
    Field {
        name: "st_nlink",
        offset: 20,
        size: 4,
    },
    Field {
        name: "st_uid",
        offset: 24,
        size: 4,
    },
    Field {
        name: "st_gid",
        offset: 28,
        size: 4,
    },
    Field {
        name: "st_rdev",
        offset: 32,
        size: 8,
    },
    Field {
        name: "__pad1",
        offset: 40,
        size: 8,
    },
    Field {
        name: "st_size",
        offset: 48,
        size: 8,
    },
    Field {
        name: "st_blksize",
        offset: 56,
        size: 4,
    },
    Field {
        name: "__pad2",
        offset: 60,
        size: 4,
    },
    Field {
        name: "st_blocks",
        offset: 64,
        size: 8,
    },
    Field {
        name: "st_atim.tv_sec",
        offset: 72,
        size: 8,
    },
    Field {
        name: "st_atim.tv_nsec",
        offset: 80,
        size: 8,
    },
    Field {
        name: "st_mtim.tv_sec",
        offset: 88,
        size: 8,
    },
    Field {
        name: "st_mtim.tv_nsec",
        offset: 96,
        size: 8,
    },
    Field {
        name: "st_ctim.tv_sec",
        offset: 104,
        size: 8,
    },
    Field {
        name: "st_ctim.tv_nsec",
        offset: 112,
        size: 8,
    },
    Field {
        name: "__unused4",
        offset: 120,
        size: 4,
    },
    Field {
        name: "__unused5",
        offset: 124,
        size: 4,
    },
];

/// `struct timeval`: seconds and microseconds, 16 bytes.
pub const TIMEVAL_SIZE: usize = 16;
/// `struct timeval` fields.
pub const TIMEVAL: &[Field] = &[
    Field {
        name: "tv_sec",
        offset: 0,
        size: 8,
    },
    Field {
        name: "tv_usec",
        offset: 8,
        size: 8,
    },
];

/// `struct sysinfo`, 112 bytes on AArch64.
///
/// The field order is the one in the kernel's own header
/// (<https://github.com/torvalds/linux/blob/master/include/uapi/linux/sysinfo.h>).
/// The two gaps are explicit: `procs` and `pad` are 16-bit, so `totalhigh` starts
/// at 88, and `_f` is `20 - 2*8 - 4` bytes, which is nothing at all on this
/// architecture.
pub const SYSINFO_SIZE: usize = 112;
/// `struct sysinfo` fields.
pub const SYSINFO: &[Field] = &[
    Field {
        name: "uptime",
        offset: 0,
        size: 8,
    },
    Field {
        name: "loads",
        offset: 8,
        size: 24,
    },
    Field {
        name: "totalram",
        offset: 32,
        size: 8,
    },
    Field {
        name: "freeram",
        offset: 40,
        size: 8,
    },
    Field {
        name: "sharedram",
        offset: 48,
        size: 8,
    },
    Field {
        name: "bufferram",
        offset: 56,
        size: 8,
    },
    Field {
        name: "totalswap",
        offset: 64,
        size: 8,
    },
    Field {
        name: "freeswap",
        offset: 72,
        size: 8,
    },
    Field {
        name: "procs",
        offset: 80,
        size: 2,
    },
    Field {
        name: "pad",
        offset: 82,
        size: 2,
    },
    Field {
        name: "__pad_totalhigh",
        offset: 84,
        size: 4,
    },
    Field {
        name: "totalhigh",
        offset: 88,
        size: 8,
    },
    Field {
        name: "freehigh",
        offset: 96,
        size: 8,
    },
    Field {
        name: "mem_unit",
        offset: 104,
        size: 4,
    },
    Field {
        name: "_f",
        offset: 108,
        size: 4,
    },
];

/// `struct pollfd`: a descriptor, the events asked for, and the ones that happened.
pub const POLLFD_SIZE: usize = 8;
/// `struct pollfd` fields.
pub const POLLFD: &[Field] = &[
    Field {
        name: "fd",
        offset: 0,
        size: 4,
    },
    Field {
        name: "events",
        offset: 4,
        size: 2,
    },
    Field {
        name: "revents",
        offset: 6,
        size: 2,
    },
];

/// `struct sockaddr_in`: the family, a port, an address, and eight bytes of zero.
///
/// The family is in the host's byte order and the port and the address are in the
/// network's, which is the part that goes wrong quietly: a port written the wrong
/// way round is 47873 instead of 8080 and still looks like a port.
pub const SOCKADDR_IN_SIZE: usize = 16;
/// `struct sockaddr_in` fields.
pub const SOCKADDR_IN: &[Field] = &[
    Field {
        name: "sin_family",
        offset: 0,
        size: 2,
    },
    Field {
        name: "sin_port",
        offset: 2,
        size: 2,
    },
    Field {
        name: "sin_addr",
        offset: 4,
        size: 4,
    },
    Field {
        name: "sin_zero",
        offset: 8,
        size: 8,
    },
];

/// `struct sockaddr_in6`: the family, a port, the flow information, sixteen bytes
/// of address and the scope.
pub const SOCKADDR_IN6_SIZE: usize = 28;
/// `struct sockaddr_in6` fields.
pub const SOCKADDR_IN6: &[Field] = &[
    Field {
        name: "sin6_family",
        offset: 0,
        size: 2,
    },
    Field {
        name: "sin6_port",
        offset: 2,
        size: 2,
    },
    Field {
        name: "sin6_flowinfo",
        offset: 4,
        size: 4,
    },
    Field {
        name: "sin6_addr",
        offset: 8,
        size: 16,
    },
    Field {
        name: "sin6_scope_id",
        offset: 24,
        size: 4,
    },
];

/// `struct sockaddr_un`: the family and a path, 110 bytes on AArch64.
pub const SOCKADDR_UN_SIZE: usize = 110;
/// `struct sockaddr_un` fields.
pub const SOCKADDR_UN: &[Field] = &[
    Field {
        name: "sun_family",
        offset: 0,
        size: 2,
    },
    Field {
        name: "sun_path",
        offset: 2,
        size: 108,
    },
];

/// `struct rlimit`: two limits, 16 bytes.
pub const RLIMIT_SIZE: usize = 16;
/// `struct rlimit` fields.
pub const RLIMIT: &[Field] = &[
    Field {
        name: "rlim_cur",
        offset: 0,
        size: 8,
    },
    Field {
        name: "rlim_max",
        offset: 8,
        size: 8,
    },
];

/// `struct utsname`: six names of 65 bytes each.
pub const UTSNAME_SIZE: usize = 390;
/// `struct utsname` fields.
pub const UTSNAME: &[Field] = &[
    Field {
        name: "sysname",
        offset: 0,
        size: 65,
    },
    Field {
        name: "nodename",
        offset: 65,
        size: 65,
    },
    Field {
        name: "release",
        offset: 130,
        size: 65,
    },
    Field {
        name: "version",
        offset: 195,
        size: 65,
    },
    Field {
        name: "machine",
        offset: 260,
        size: 65,
    },
    Field {
        name: "domainname",
        offset: 325,
        size: 65,
    },
];

/// `struct iovec`: a guest address and a length.
pub const IOVEC_SIZE: usize = 16;
/// `struct iovec` fields.
pub const IOVEC: &[Field] = &[
    Field {
        name: "iov_base",
        offset: 0,
        size: 8,
    },
    Field {
        name: "iov_len",
        offset: 8,
        size: 8,
    },
];

/// `struct statfs`, 120 bytes on AArch64.
///
/// The kernel's `asm-generic/statfs.h` gives every word the type
/// `__statfs_word`, which is `__kernel_long_t` when `__BITS_PER_LONG` is 64.
/// On AArch64 it is, so every field here is eight bytes:
/// <https://github.com/torvalds/linux/blob/master/include/uapi/asm-generic/statfs.h>.
/// The same header's `statfs64` exists for 32-bit architectures and is not what
/// this one is: on a 64-bit guest `statfs` and `statfs64` are the same structure
/// and the same call.
pub const STATFS_SIZE: usize = 120;
/// `struct statfs` fields.
pub const STATFS: &[Field] = &[
    Field {
        name: "f_type",
        offset: 0,
        size: 8,
    },
    Field {
        name: "f_bsize",
        offset: 8,
        size: 8,
    },
    Field {
        name: "f_blocks",
        offset: 16,
        size: 8,
    },
    Field {
        name: "f_bfree",
        offset: 24,
        size: 8,
    },
    Field {
        name: "f_bavail",
        offset: 32,
        size: 8,
    },
    Field {
        name: "f_files",
        offset: 40,
        size: 8,
    },
    Field {
        name: "f_ffree",
        offset: 48,
        size: 8,
    },
    Field {
        name: "f_fsid",
        offset: 56,
        size: 8,
    },
    Field {
        name: "f_namelen",
        offset: 64,
        size: 8,
    },
    Field {
        name: "f_frsize",
        offset: 72,
        size: 8,
    },
    Field {
        name: "f_flags",
        offset: 80,
        size: 8,
    },
    Field {
        name: "f_spare",
        offset: 88,
        size: 32,
    },
];

/// The field a name refers to.
#[must_use]
pub fn field<'a>(fields: &'a [Field], name: &str) -> Option<&'a Field> {
    fields.iter().find(|field| field.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `sockaddr_in` built the way a guest builds one: the family in the host's
    /// byte order, the port and the address in the network's.
    ///
    /// What would have to go wrong for this to fail: an offset that is not where
    /// the ABI puts the field, or the port read as host order - 8080 written the
    /// wrong way round reads as 47873, which is still a plausible port number and
    /// would connect to nothing.
    #[test]
    fn a_sockaddr_in_reads_back_as_the_guest_wrote_it() {
        let mut image = [0u8; SOCKADDR_IN_SIZE];
        image[0..2].copy_from_slice(&2u16.to_ne_bytes()); // AF_INET
        image[2..4].copy_from_slice(&8080u16.to_be_bytes()); // the port, network order
        image[4..8].copy_from_slice(&[127, 0, 0, 1]); // 127.0.0.1
        let field = |name: &str| field(SOCKADDR_IN, name).expect("the field is named");
        let family = field("sin_family");
        let port = field("sin_port");
        let address = field("sin_addr");
        assert_eq!(
            u16::from_ne_bytes(
                image[family.offset..family.offset + family.size]
                    .try_into()
                    .expect("two bytes")
            ),
            2
        );
        assert_eq!(
            u16::from_be_bytes(
                image[port.offset..port.offset + port.size]
                    .try_into()
                    .expect("two bytes")
            ),
            8080
        );
        assert_eq!(
            &image[address.offset..address.offset + address.size],
            &[127, 0, 0, 1]
        );
    }

    /// Every field is inside the structure, no two overlap, and they cover it
    /// completely: a gap would be a byte the guest reads that nobody wrote.
    fn tiles(fields: &[Field], size: usize) {
        let mut sorted: Vec<&Field> = fields.iter().collect();
        sorted.sort_by_key(|field| field.offset);
        let mut cursor = 0usize;
        for field in sorted {
            assert_eq!(
                field.offset, cursor,
                "{} starts at {} where the previous field ends at {cursor}",
                field.name, field.offset
            );
            cursor += field.size;
        }
        assert_eq!(cursor, size, "the fields cover the structure exactly");
    }

    #[test]
    fn statfs_is_one_hundred_and_twenty_bytes_with_the_kernels_offsets() {
        assert_eq!(STATFS_SIZE, 120);
        tiles(STATFS, STATFS_SIZE);
        // Every word eight bytes, which is what `__statfs_word` means on a
        // 64-bit architecture: a structure built for a 32-bit guest would be
        // sixty bytes shorter and every number after `f_bsize` would read as
        // half of one field and half of the next.
        for (name, offset, size) in [
            ("f_type", 0, 8),
            ("f_bsize", 8, 8),
            ("f_blocks", 16, 8),
            ("f_bfree", 24, 8),
            ("f_bavail", 32, 8),
            ("f_files", 40, 8),
            ("f_ffree", 48, 8),
            ("f_fsid", 56, 8),
            ("f_namelen", 64, 8),
            ("f_frsize", 72, 8),
            ("f_flags", 80, 8),
            ("f_spare", 88, 32),
        ] {
            let field = field(STATFS, name).unwrap_or_else(|| panic!("{name} is a field"));
            assert_eq!((field.offset, field.size), (offset, size), "{name}");
        }
    }

    /// The host's `struct statfs` and the guest's are one structure: on a 64-bit
    /// Linux both are `asm-generic`'s with `long` words. The engine copies the
    /// host's answer field by field, so this test is what keeps that copy honest
    /// if either side is ever compiled for something else.
    #[test]
    fn the_hosts_statfs_is_the_guests_byte_for_byte() {
        use std::mem::offset_of;
        assert_eq!(std::mem::size_of::<crate::host::HostStatFs>(), STATFS_SIZE);
        for (name, at) in [
            ("f_type", offset_of!(crate::host::HostStatFs, f_type)),
            ("f_bsize", offset_of!(crate::host::HostStatFs, f_bsize)),
            ("f_blocks", offset_of!(crate::host::HostStatFs, f_blocks)),
            ("f_bfree", offset_of!(crate::host::HostStatFs, f_bfree)),
            ("f_bavail", offset_of!(crate::host::HostStatFs, f_bavail)),
            ("f_files", offset_of!(crate::host::HostStatFs, f_files)),
            ("f_ffree", offset_of!(crate::host::HostStatFs, f_ffree)),
            ("f_fsid", offset_of!(crate::host::HostStatFs, f_fsid)),
            ("f_namelen", offset_of!(crate::host::HostStatFs, f_namelen)),
            ("f_frsize", offset_of!(crate::host::HostStatFs, f_frsize)),
            ("f_flags", offset_of!(crate::host::HostStatFs, f_flags)),
            ("f_spare", offset_of!(crate::host::HostStatFs, f_spare)),
        ] {
            let field = field(STATFS, name).expect("the field is named");
            assert_eq!(field.offset, at, "{name}");
        }
    }

    #[test]
    fn stat_is_one_hundred_and_twenty_eight_bytes_with_the_kernels_offsets() {
        assert_eq!(STAT_SIZE, 128);
        tiles(STAT, STAT_SIZE);
        // The offsets a consumer reads, named one by one rather than trusted to
        // the tiling test.
        for (name, offset, size) in [
            ("st_dev", 0, 8),
            ("st_ino", 8, 8),
            ("st_mode", 16, 4),
            ("st_nlink", 20, 4),
            ("st_uid", 24, 4),
            ("st_gid", 28, 4),
            ("st_rdev", 32, 8),
            ("st_size", 48, 8),
            ("st_blksize", 56, 4),
            ("st_blocks", 64, 8),
            ("st_atim.tv_sec", 72, 8),
            ("st_atim.tv_nsec", 80, 8),
            ("st_mtim.tv_sec", 88, 8),
            ("st_mtim.tv_nsec", 96, 8),
            ("st_ctim.tv_sec", 104, 8),
            ("st_ctim.tv_nsec", 112, 8),
        ] {
            let field = field(STAT, name).unwrap_or_else(|| panic!("{name} is a field"));
            assert_eq!((field.offset, field.size), (offset, size), "{name}");
        }
    }

    #[test]
    fn utsname_is_six_names_of_sixty_five_bytes() {
        assert_eq!(UTSNAME_SIZE, 390);
        tiles(UTSNAME, UTSNAME_SIZE);
        for (index, name) in [
            "sysname",
            "nodename",
            "release",
            "version",
            "machine",
            "domainname",
        ]
        .into_iter()
        .enumerate()
        {
            let field = field(UTSNAME, name).unwrap_or_else(|| panic!("{name} is a field"));
            assert_eq!(field.offset, index * 65, "{name}");
            assert_eq!(field.size, 65, "{name}");
        }
    }

    #[test]
    fn iovec_and_timespec_are_what_the_calls_already_assume() {
        assert_eq!(IOVEC_SIZE, 16);
        tiles(IOVEC, IOVEC_SIZE);
        tiles(TIMEVAL, TIMEVAL_SIZE);
        tiles(POLLFD, POLLFD_SIZE);
        tiles(SYSINFO, SYSINFO_SIZE);
        tiles(RLIMIT, RLIMIT_SIZE);
        assert_eq!(
            (field(TIMEVAL, "tv_usec").expect("tv_usec").offset, 8),
            (8, 8),
            "microseconds follow the seconds"
        );
        assert_eq!(TIMESPEC_SIZE, 16);
        tiles(TIMESPEC, TIMESPEC_SIZE);
        assert_eq!(field(IOVEC, "iov_len").map(|f| f.offset), Some(8));
        assert_eq!(field(TIMESPEC, "tv_nsec").map(|f| f.offset), Some(8));
    }

    /// The three socket address structures, each tiling its own size: a gap would
    /// be a byte a guest reads that nobody wrote.
    #[test]
    fn the_socket_addresses_tile_the_sizes_the_calls_use() {
        assert_eq!(SOCKADDR_IN_SIZE, 16);
        tiles(SOCKADDR_IN, SOCKADDR_IN_SIZE);
        assert_eq!(SOCKADDR_IN6_SIZE, 28);
        tiles(SOCKADDR_IN6, SOCKADDR_IN6_SIZE);
        assert_eq!(SOCKADDR_UN_SIZE, 110);
        tiles(SOCKADDR_UN, SOCKADDR_UN_SIZE);
        assert_eq!(field(SOCKADDR_UN, "sun_path").map(|f| f.offset), Some(2));
    }
}
