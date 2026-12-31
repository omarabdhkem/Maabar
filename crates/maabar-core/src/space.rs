//! The guest address space.
//!
//! The engine executes guest memory through
//! [`translation_core::GuestMemory`], which is bounds checked and never turns a
//! guest address into a host pointer. Maabar owns what goes into it: one region
//! per run of the image's loadable segments, plus the guest stack the engine
//! allocates and the guard page below it.
//!
//! Two segments that describe the same byte are merged rather than dropped: the
//! later segment wins that byte, and the byte is kept in the region the two
//! segments become. Nothing an image declares is silently thrown away.

use translation_core::GuestMemory;

use crate::elf::{Image, Segment};
use crate::error::MaabarError;

/// The page the stack guard is measured in, and the granularity the layout is
/// reported at.
pub const PAGE_SIZE: u64 = 4096;

/// Guest stack size handed to the engine, in bytes.
pub const STACK_SIZE: usize = 64 * 1024;

/// The largest single region the engine will map.
///
/// `translation_core::GuestMemory` refuses a region bigger than this with
/// `InvalidMemoryRegion`; the emulator checks it first so the error names the
/// segment instead of the engine's byte count. The test
/// `the_engine_region_limit_is_sixteen_mebibytes` measures the engine's limit
/// against this number.
pub const ENGINE_REGION_LIMIT: usize = 16 * 1024 * 1024;

/// What a region is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegionKind {
    /// Bytes described by the image's loadable segments.
    Image,
    /// The initial thread's copy of the image's thread-local storage.
    ThreadLocal,
    /// The guest stack the engine allocates.
    Stack,
    /// The argument block the guest's entry stack pointer points at.
    Arguments,
}

/// The initial thread's copy of the image's thread-local storage.
///
/// The block is `[base, base + size)`, and the thread pointer the AArch64 ABI
/// uses points at its end, so the block a thread addresses is
/// `[thread_pointer - size, thread_pointer)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TlsBlock {
    /// First address of the block.
    pub base: u64,
    /// Block size in bytes: the image's file bytes plus its zero-filled tail.
    pub size: u64,
    /// Alignment the block was placed at, taken from the image.
    pub align: u64,
    /// Thread pointer for this block.
    pub thread_pointer: u64,
}

/// One mapped region of guest memory.
///
/// The permission bits are descriptive: the engine's guest memory is a plain
/// byte region with no page protection, so a write to an `r--` region succeeds
/// here where a kernel would fault. What is enforced is presence: an address
/// outside every region faults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Region {
    /// First guest address in the region.
    pub base: u64,
    /// Region length in bytes.
    pub size: u64,
    /// What the region is for.
    pub kind: RegionKind,
    /// Whether any segment that contributed to the region is executable.
    pub executable: bool,
    /// Whether any segment that contributed to the region is writable.
    pub writable: bool,
    /// Indices of the image segments that contributed bytes, in the image's
    /// program-header order. Empty for the stack.
    pub segments: Vec<usize>,
}

impl Region {
    /// One past the last guest address in the region.
    #[must_use]
    pub fn end(&self) -> u64 {
        self.base + self.size
    }

    /// Whether `address` falls inside the region.
    #[must_use]
    pub fn contains(&self, address: u64) -> bool {
        address >= self.base && address < self.end()
    }

    /// The three-character permission string the layout is printed with.
    ///
    /// Read is always set: every region the emulator maps is readable, and a
    /// segment with no read bit is not something the loader has seen.
    #[must_use]
    pub fn permissions(&self) -> String {
        let write = if self.writable || self.kind == RegionKind::Stack {
            'w'
        } else {
            '-'
        };
        let execute = if self.executable { 'x' } else { '-' };
        format!("r{write}{execute}")
    }
}

/// The guest memory layout: every region the guest can reach, and the page it
/// cannot.
/// The argument block a process starts with, at the top of its stack.
///
/// Linux hands a new process a stack pointer that points at `argc`, with `argv`,
/// `envp` and the auxiliary vector above it, so the first thing a real `_start`
/// does is load through `[sp]`. An emulator that leaves `sp` at the end of the
/// stack gives the guest an address nothing is mapped at, and the load faults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryBlock {
    /// The address the guest's `SP` holds at entry: where `argc` is.
    pub address: u64,
    /// The end of the block, which is the top of the stack.
    pub end: u64,
    /// The argument count.
    pub argc: u64,
    /// The address `argv[0]` points at.
    pub argv0: u64,
    /// The program name the block carries: `argv[0]` for an image the emulator
    /// started, and the path the guest asked for when it execs one.
    pub name: String,
    /// Address of the auxiliary vector's first type word.
    pub auxv: u64,
    /// The program header table's guest address, or 0 when the image's headers
    /// are not mapped and `AT_PHDR` cannot name them.
    pub phdr: u64,
    /// Address of the 16 bytes `AT_RANDOM` points at.
    pub random: u64,
    /// The page size the block told the guest through `AT_PAGESZ`, which is the
    /// same constant the loader guards the stack and rounds `brk` and `mmap` to.
    pub pagesz: u64,
}

/// The program name the emulator puts in `argv[0]`.
const ENTRY_NAME: &str = "maabar";

/// Pairs in the auxiliary vector, counting the final `AT_NULL`.
const ENTRY_AUXV_PAIRS: u64 = 12;

/// Bytes the auxiliary vector occupies, each pair a type and a value.
const ENTRY_AUXV_SIZE: u64 = ENTRY_AUXV_PAIRS * 16;

/// Bytes `AT_RANDOM` points at.
const ENTRY_RANDOM_SIZE: u64 = 16;

/// The bytes `AT_RANDOM` points at, fixed rather than fresh.
///
/// A run that does not reproduce cannot be compared with the next one, and the
/// value of this emulator is being able to say exactly what the guest saw. Two runs
/// of the same image at the same head differed by five steps and one supervisor call
/// while this was read from `/dev/urandom`, which is five steps nobody can explain.
/// A caller that wants different bytes can pass its own; nothing in this emulator
/// needs them to be unpredictable.
const ENTRY_RANDOM: [u8; ENTRY_RANDOM_SIZE as usize] = *b"maabar-guest-see";

/// Bytes mapped for the arguments, which is the whole page the block sits in.
///
/// The block itself is a couple of hundred bytes, but a kernel's stack mapping does
/// not end where the argument block does: the page above the initial stack pointer is
/// mapped and zero. A program that walks past `argc` - and one did, reading a `revents`
/// field at `stack_top + 0x106` - then reads zero instead of falling off the end of its
/// own stack.
const ENTRY_REGION_SIZE: u64 = 4096;

/// The auxiliary vector entry types a static process needs to start.
///
/// A type this block does not emit is one the guest will not find, which is the
/// truth about a process the emulator started: it has no environment of its own
/// and no identity to report, so `AT_UID`, `AT_GID` and the rest of that group
/// are absent rather than zero.
mod auxv {
    pub const AT_NULL: u64 = 0;
    pub const AT_PHDR: u64 = 3;
    pub const AT_PHENT: u64 = 4;
    pub const AT_PHNUM: u64 = 5;
    pub const AT_PAGESZ: u64 = 6;
    pub const AT_BASE: u64 = 7;
    pub const AT_FLAGS: u64 = 8;
    pub const AT_ENTRY: u64 = 9;
    pub const AT_HWCAP: u64 = 16;
    pub const AT_SECURE: u64 = 23;
    pub const AT_RANDOM: u64 = 25;
    pub const AT_EXECFN: u64 = 31;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    /// Address the image is entered at.
    pub entry: u64,
    /// Mapped regions, in ascending address order.
    pub regions: Vec<Region>,
    /// First address of the guest stack.
    pub stack_base: u64,
    /// The guest stack pointer at entry: one past the last stack byte.
    pub stack_top: u64,
    /// First address of the guard page below the stack.
    pub guard_base: u64,
    /// Guard page size.
    pub guard_size: u64,
    /// The argument block the guest's entry stack pointer points at.
    pub entry_block: Option<EntryBlock>,
    /// The thread-local block, when the image declares one.
    pub tls: Option<TlsBlock>,
    /// Loadable segments that abutted an earlier run and were joined to it.
    pub joined: usize,
    /// Loadable segments that overlapped an earlier run and were merged into
    /// it, later bytes winning where both describe the same byte.
    pub merged: usize,
}

impl Layout {
    /// The region containing `address`, if any.
    #[must_use]
    pub fn region_at(&self, address: u64) -> Option<&Region> {
        self.regions.iter().find(|region| region.contains(address))
    }

    /// Whether `address` is inside a mapped region.
    #[must_use]
    pub fn is_mapped(&self, address: u64) -> bool {
        self.region_at(address).is_some()
    }

    /// Whether `address` falls inside the guard page below the stack.
    #[must_use]
    pub fn is_guard(&self, address: u64) -> bool {
        address >= self.guard_base && address < self.guard_base + self.guard_size
    }

    /// The image regions, in address order.
    pub fn image_regions(&self) -> impl Iterator<Item = &Region> {
        self.regions
            .iter()
            .filter(|region| region.kind == RegionKind::Image)
    }
}

/// A guest address space built from an image.
#[derive(Debug)]
pub struct AddressSpace {
    memory: GuestMemory,
    layout: Layout,
}

impl AddressSpace {
    /// Map every loadable segment of `image`, and take the stack the engine
    /// allocates as the top of the layout.
    ///
    /// # Errors
    ///
    /// Returns [`MaabarError::SegmentTooLarge`] when a segment is bigger than
    /// the engine's per-region limit, [`MaabarError::SegmentOverlapsStack`]
    /// when a segment reaches the stack or its guard page, and an engine error
    /// when the stack cannot be allocated or a region cannot be mapped.
    pub fn from_image(image: &Image) -> Result<Self, MaabarError> {
        Self::from_image_with_arguments(image, &[ENTRY_NAME.as_bytes().to_vec()], &[], ENTRY_NAME)
    }

    /// The same, with the argument vector and environment a process was given.
    ///
    /// A process the emulator starts is given its own name and no environment,
    /// which is a plausible entry and nothing more. A process that execs is given
    /// what the guest passed to `execve`: its own words, in its own order, laid
    /// out on the stack the way a kernel lays them out, with `execfn` naming the
    /// path it asked for in `AT_EXECFN`.
    ///
    /// # Errors
    ///
    /// As [`AddressSpace::from_image`], and [`MaabarError::EntryBlockTooLarge`]
    /// when the vectors and their strings do not fit in the page the block sits
    /// in.
    pub fn from_image_with_arguments(
        image: &Image,
        argv: &[Vec<u8>],
        envp: &[Vec<u8>],
        execfn: &str,
    ) -> Result<Self, MaabarError> {
        let mut memory = GuestMemory::with_stack(STACK_SIZE)?;
        let stack_top = memory.stack_pointer();
        let stack_base = stack_top - STACK_SIZE as u64;
        let guard_base = stack_base - PAGE_SIZE;

        let tls = place_thread_local(image, guard_base)?;
        let runs = page_align(merge_segments(image)?)?;
        let mut regions = Vec::with_capacity(runs.len() + 2);
        for run in runs {
            let end = run.base + run.bytes.len() as u64;
            if end > guard_base && run.base < stack_top {
                return Err(MaabarError::SegmentOverlapsStack {
                    address: run.base,
                    stack_base,
                });
            }
            memory.map_region(run.base, run.bytes)?;
            regions.push(Region {
                base: run.base,
                size: end - run.base,
                kind: RegionKind::Image,
                executable: run.executable,
                writable: run.writable,
                segments: run.segments,
            });
        }
        let joined = image
            .segments
            .iter()
            .filter(|segment| !segment.bytes.is_empty())
            .count()
            .saturating_sub(regions.len());
        if let Some((block, bytes)) = &tls {
            for region in &regions {
                if block.base < region.end() && region.base < block.base + block.size {
                    return Err(MaabarError::ThreadLocalOverlaps {
                        address: block.base,
                        region: region.base,
                    });
                }
            }
            memory.map_region(block.base, bytes.clone())?;
            regions.push(Region {
                base: block.base,
                size: block.size,
                kind: RegionKind::ThreadLocal,
                executable: false,
                writable: true,
                segments: Vec::new(),
            });
        }
        regions.sort_by_key(|region| region.base);
        regions.push(Region {
            base: stack_base,
            size: STACK_SIZE as u64,
            kind: RegionKind::Stack,
            executable: false,
            writable: true,
            segments: Vec::new(),
        });
        // The argument block goes in last, on top of the stack the engine
        // allocated, so the guest's entry `SP` points at `argc` the way a
        // kernel's does.
        let block =
            build_entry_block(&mut memory, stack_top, image, PAGE_SIZE, argv, envp, execfn)?;
        regions.push(Region {
            base: block.address,
            size: ENTRY_REGION_SIZE,
            kind: RegionKind::Arguments,
            executable: false,
            writable: true,
            segments: Vec::new(),
        });
        regions.sort_by_key(|region| region.base);

        Ok(Self {
            memory,
            layout: Layout {
                entry: image.entry,
                regions,
                stack_base,
                stack_top,
                guard_base,
                guard_size: PAGE_SIZE,
                entry_block: Some(block),
                tls: tls.map(|(block, _)| block),
                joined,
                merged: merged_overlaps(image),
            },
        })
    }

    /// A copy of this address space: every region's bytes, and the layout.
    ///
    /// A forked child gets its own memory rather than a view of its parent's, so
    /// this is a copy and not a reference: a store in the child is not visible in
    /// the parent. That is what a fork does, and it is also the honest version of it
    /// here - copy-on-write would be a claim about this address space, which is a
    /// list of regions rather than pages with a shared reference count.
    ///
    /// The engine allocates the copy its own stack, so the parent's stack bytes are
    /// written over that stack rather than mapped a second time at the same address.
    ///
    /// # Errors
    ///
    /// Returns an engine error when a region cannot be mapped or a stack word cannot
    /// be written.
    pub fn duplicate(&self) -> Result<Self, MaabarError> {
        let mut memory = GuestMemory::with_stack(STACK_SIZE)?;
        let stack_base = self.layout.stack_base;
        for (base, bytes) in self.memory.regions() {
            if base != stack_base {
                memory.map_region(base, bytes.to_vec())?;
                continue;
            }
            // The stack is already mapped by `with_stack`: its contents go in a word
            // at a time, with the tail written at its own width so the last word
            // cannot reach past the region.
            for (index, chunk) in bytes.chunks(8).enumerate() {
                let at = base + index as u64 * 8;
                let mut word = 0u64;
                for (offset, byte) in chunk.iter().enumerate() {
                    word |= u64::from(*byte) << (offset * 8);
                }
                memory.write_width(at, chunk.len() as u64, word)?;
            }
        }
        memory.set_stack_pointer(self.memory.stack_pointer())?;
        for index in 0..32 {
            memory.set_vector_register(index, self.memory.vector_register(index));
        }
        Ok(Self {
            memory,
            layout: self.layout.clone(),
        })
    }

    /// The guest memory the engine executes against.
    #[must_use]
    pub fn memory(&self) -> &GuestMemory {
        &self.memory
    }

    /// The guest memory the engine executes against, mutably.
    pub fn memory_mut(&mut self) -> &mut GuestMemory {
        &mut self.memory
    }

    /// Initial guest stack pointer: where `argc` is, not the end of the stack.
    #[must_use]
    pub fn stack_pointer(&self) -> u64 {
        self.layout
            .entry_block
            .as_ref()
            .map_or_else(|| self.memory.stack_pointer(), |block| block.address)
    }

    /// The layout the image produced.
    #[must_use]
    pub fn layout(&self) -> &Layout {
        &self.layout
    }
}

/// Write the argument block a process starts with into the top of the stack.
///
/// The shape is the one Linux uses: `argc`, then `argv` terminated by a null,
/// then `envp` terminated by a null, then the auxiliary vector terminated by
/// `AT_NULL`, with the strings above it. A process the emulator starts is given
/// `argv = ["maabar"]` and no environment, which is a plausible process entry and
/// nothing more: it is not the caller's environment and it does not pretend to be.
/// A process that execs is given the guest's own words, and the block is as long as
/// they are.
///
/// The auxiliary vector is not decoration. A static libc reads `AT_PAGESZ` to
/// size its own allocator, `AT_RANDOM` for the stack canary, `AT_HWCAP` to pick
/// between instruction-set variants of its string routines, and `AT_PHDR` to
/// find the thread-local template in the program headers. A block that ended at
/// `AT_NULL` would hand libc zeros for all four, and it would divide by a zero
/// page size or scan a null program header table long before it printed
/// anything.
fn build_entry_block(
    memory: &mut GuestMemory,
    stack_top: u64,
    image: &Image,
    page_size: u64,
    argv: &[Vec<u8>],
    envp: &[Vec<u8>],
    execfn: &str,
) -> Result<EntryBlock, MaabarError> {
    /// Where a string starts: on an eight-byte boundary, so a guest that walks the
    /// block a word at a time reads whole pointers and then whole strings.
    fn aligned(value: u64) -> u64 {
        value.div_ceil(8) * 8
    }
    let address = stack_top;
    memory.map_region(address, vec![0; ENTRY_REGION_SIZE as usize])?;
    let words = 1 + (argv.len() as u64 + 1) + (envp.len() as u64 + 1);
    let auxv = address + words * 8;
    let mut cursor = auxv + ENTRY_AUXV_SIZE;

    let mut argv_pointers = Vec::with_capacity(argv.len());
    for string in argv {
        argv_pointers.push(cursor);
        cursor = aligned(cursor + string.len() as u64 + 1);
    }
    let mut envp_pointers = Vec::with_capacity(envp.len());
    for string in envp {
        envp_pointers.push(cursor);
        cursor = aligned(cursor + string.len() as u64 + 1);
    }
    // The exec path and `argv[0]` are the same bytes for an image the emulator
    // starts, and for a guest that execs its own name. A kernel shares one string
    // between the two pointers when they are equal, and this does too: it keeps the
    // block of the image the emulator starts byte for byte what it was, so the
    // record of the real image does not move for a change made for a second image.
    let name = match argv.first() {
        Some(first) if first.as_slice() == execfn.as_bytes() => argv_pointers[0],
        _ => {
            let at = cursor;
            cursor = aligned(cursor + execfn.len() as u64 + 1);
            at
        }
    };
    let random = cursor;
    let end = random + ENTRY_RANDOM_SIZE;
    if end > address + ENTRY_REGION_SIZE {
        return Err(MaabarError::EntryBlockTooLarge {
            needed: end - address,
            available: ENTRY_REGION_SIZE,
        });
    }

    memory.write_u64(address, argv.len() as u64)?;
    let mut at = address + 8;
    for pointer in &argv_pointers {
        memory.write_u64(at, *pointer)?;
        at += 8;
    }
    memory.write_u64(at, 0)?; // argv terminator
    at += 8;
    for pointer in &envp_pointers {
        memory.write_u64(at, *pointer)?;
        at += 8;
    }
    memory.write_u64(at, 0)?; // envp terminator

    // `AT_HWCAP` is zero because this emulator implements the base instruction
    // set and none of the optional extensions, so that is the honest answer for
    // a guest asking what it may rely on. `AT_BASE` is zero because there is no
    // dynamic loader: a static image is the only thing that can run here.
    let table = image.program_headers;
    let entries = [
        (auxv::AT_PHDR, table.map_or(0, |headers| headers.address)),
        (
            auxv::AT_PHENT,
            table.map_or(0, |headers| headers.entry_size),
        ),
        (auxv::AT_PHNUM, table.map_or(0, |headers| headers.count)),
        (auxv::AT_PAGESZ, page_size),
        (auxv::AT_BASE, 0),
        (auxv::AT_FLAGS, 0),
        (auxv::AT_ENTRY, image.entry),
        (auxv::AT_HWCAP, 0),
        (auxv::AT_SECURE, 0),
        (auxv::AT_RANDOM, random),
        (auxv::AT_EXECFN, name),
        (auxv::AT_NULL, 0),
    ];
    for (index, (kind, value)) in entries.iter().enumerate() {
        let at = auxv + index as u64 * 16;
        memory.write_u64(at, *kind)?;
        memory.write_u64(at + 8, *value)?;
    }

    let pointers = argv_pointers.iter().chain(envp_pointers.iter());
    for (string, pointer) in argv.iter().chain(envp.iter()).zip(pointers) {
        for (index, byte) in string.iter().enumerate() {
            memory.write_width(pointer + index as u64, 1, u64::from(*byte))?;
        }
    }
    for (index, byte) in execfn.as_bytes().iter().enumerate() {
        memory.write_width(name + index as u64, 1, u64::from(*byte))?;
    }
    for (index, byte) in ENTRY_RANDOM.iter().enumerate() {
        memory.write_width(random + index as u64, 1, u64::from(*byte))?;
    }
    Ok(EntryBlock {
        address,
        end,
        argc: argv.len() as u64,
        argv0: argv_pointers.first().copied().unwrap_or(0),
        name: execfn.to_owned(),
        auxv,
        phdr: table.map_or(0, |headers| headers.address),
        random,
        pagesz: page_size,
    })
}

/// Build the initial thread's block from the image's thread-local storage and
/// place it below the guard page.
///
/// The block starts at an address aligned to the image's own alignment, and it
/// ends at a 16-byte boundary, because that is what the AArch64 ABI requires of
/// the thread pointer: the block a thread addresses is the `size` bytes below
/// the pointer, so the pointer's alignment is the block's end, not its start.
fn place_thread_local(
    image: &Image,
    guard_base: u64,
) -> Result<Option<(TlsBlock, Vec<u8>)>, MaabarError> {
    let Some(tls) = &image.tls else {
        return Ok(None);
    };
    if tls.memory_size == 0 {
        return Ok(None);
    }
    if tls.memory_size > ENGINE_REGION_LIMIT as u64 {
        return Err(MaabarError::SegmentTooLarge {
            address: tls.address,
            size: tls.memory_size as usize,
            limit: ENGINE_REGION_LIMIT,
        });
    }
    let size = tls.memory_size;
    let align = tls.align.max(1);
    // The thread pointer is chosen first and the block's base follows from it, because
    // the ABI constrains the pointer to 16 bytes and the block only to its own
    // alignment. Doing it the other way round - aligning the base, then hoping the end
    // lands on 16 - cannot work when the size is not a multiple of 16: a base aligned to
    // 16 puts the pointer 152 bytes past a boundary, and stepping by 16 moves it to the
    // next boundary without ever landing on one. That is busybox's `PT_TLS` exactly
    // (152 bytes, alignment 16), and it is what the first real image hit.
    let mut thread_pointer = guard_base / 16 * 16;
    let mut placed = false;
    for _ in 0..=1 {
        let Some(base) = thread_pointer.checked_sub(size) else {
            break;
        };
        // Only the pointer's alignment is a hard requirement. A block whose size is not
        // a multiple of its own alignment cannot have both - 152 bytes at alignment 16
        // leaves the base 8 bytes off a boundary - and the ABI's 16-byte pointer wins,
        // because that is what a guest computes addresses from. The block's own
        // alignment is satisfied up to 8 bytes, which is what a thread-local word needs.
        if base >= PAGE_SIZE {
            placed = true;
            break;
        }
        let Some(next) = thread_pointer.checked_sub(16) else {
            break;
        };
        thread_pointer = next;
    }
    if !placed {
        return Err(MaabarError::ThreadLocalUnplaceable { size, align });
    }
    let base = thread_pointer - size;
    let mut bytes = tls.bytes.clone();
    bytes.resize(size as usize, 0);
    Ok(Some((
        TlsBlock {
            base,
            size,
            align,
            thread_pointer,
        },
        bytes,
    )))
}

/// A run of image bytes that became one region.
struct Run {
    base: u64,
    bytes: Vec<u8>,
    executable: bool,
    writable: bool,
    segments: Vec<usize>,
}

/// Fold the image's loadable segments into the fewest regions that carry every
/// byte they describe.
///
/// Segments are taken in ascending address order. A segment that starts at or
/// before the end of the run so far extends that run, zero fill included; where
/// both describe the same byte the later segment's byte wins, which is the rule
/// a loader applying program headers in order also follows.
fn merge_segments(image: &Image) -> Result<Vec<Run>, MaabarError> {
    let mut ordered: Vec<(usize, &Segment)> = image
        .segments
        .iter()
        .enumerate()
        .filter(|(_, segment)| !segment.bytes.is_empty())
        .collect();
    ordered.sort_by_key(|(_, segment)| segment.vaddr);

    let mut runs: Vec<Run> = Vec::new();
    for (index, segment) in ordered {
        let size = segment.bytes.len();
        if size > ENGINE_REGION_LIMIT {
            return Err(MaabarError::SegmentTooLarge {
                address: segment.vaddr,
                size,
                limit: ENGINE_REGION_LIMIT,
            });
        }
        let end = segment.vaddr + size as u64;
        match runs.last_mut() {
            Some(run) if segment.vaddr <= run.base + run.bytes.len() as u64 => {
                let run_end = run.base + run.bytes.len() as u64;
                if end > run_end {
                    run.bytes.resize((end - run.base) as usize, 0);
                }
                let offset = (segment.vaddr - run.base) as usize;
                run.bytes[offset..offset + size].copy_from_slice(&segment.bytes);
                run.executable |= segment.executable;
                run.writable |= segment.writable;
                run.segments.push(index);
            }
            _ => runs.push(Run {
                base: segment.vaddr,
                bytes: segment.bytes.clone(),
                executable: segment.executable,
                writable: segment.writable,
                segments: vec![index],
            }),
        }
    }
    Ok(runs)
}

/// The page boundary at or below `address`.
fn page_floor(address: u64) -> u64 {
    address & !(PAGE_SIZE - 1)
}

/// The first page boundary at or after `address`.
fn page_ceil(address: u64) -> u64 {
    let last = address.saturating_add(PAGE_SIZE - 1);
    page_floor(last)
}

/// Widen each run to the pages its bytes fall in, and fold together the runs
/// that then share a page.
///
/// A kernel maps pages. This emulator maps regions, and the supervisor-call
/// layer reads them a page at a time: `mprotect` refuses a page the engine holds
/// only part of, which is how busybox's RELRO pass met `ENOMEM` on a page a
/// segment started in the middle of. So what the loader maps is the pages the
/// image's bytes land in, not the bytes themselves. The padding a page picks up
/// is zero, so a byte just past a segment but inside its last page reads zero
/// where a byte in the next page still faults.
///
/// Two runs that share a page become one region carrying the union of their
/// permissions, which is what a page holds when two program headers describe
/// parts of it, and the segments they came from are kept in image order.
fn page_align(runs: Vec<Run>) -> Result<Vec<Run>, MaabarError> {
    let mut aligned: Vec<Run> = Vec::with_capacity(runs.len());
    for run in runs {
        let base = page_floor(run.base);
        let end = page_ceil(run.base + run.bytes.len() as u64);
        match aligned.last_mut() {
            Some(previous) if base <= previous.base + previous.bytes.len() as u64 => {
                let previous_end = previous.base + previous.bytes.len() as u64;
                if end > previous_end {
                    previous.bytes.resize((end - previous.base) as usize, 0);
                }
                // Only the bytes this run describes are copied: its own page
                // padding is zero and must not overwrite a byte an earlier
                // segment put in the same page.
                let offset = (run.base - previous.base) as usize;
                let reach = offset + run.bytes.len();
                if reach > previous.bytes.len() {
                    previous.bytes.resize(reach, 0);
                }
                previous.bytes[offset..reach].copy_from_slice(&run.bytes);
                previous.executable |= run.executable;
                previous.writable |= run.writable;
                previous.segments.extend(run.segments);
            }
            _ => {
                let mut bytes = vec![0u8; (run.base - base) as usize];
                bytes.extend_from_slice(&run.bytes);
                bytes.resize((end - base) as usize, 0);
                aligned.push(Run {
                    base,
                    bytes,
                    executable: run.executable,
                    writable: run.writable,
                    segments: run.segments,
                });
            }
        }
    }
    for region in &aligned {
        if region.bytes.len() > ENGINE_REGION_LIMIT {
            return Err(MaabarError::SegmentTooLarge {
                address: region.base,
                size: region.bytes.len(),
                limit: ENGINE_REGION_LIMIT,
            });
        }
    }
    Ok(aligned)
}

/// How many loadable segments start before the end of the segment in front of
/// them, which is the case that used to drop a segment.
fn merged_overlaps(image: &Image) -> usize {
    let mut ordered: Vec<&Segment> = image
        .segments
        .iter()
        .filter(|segment| !segment.bytes.is_empty())
        .collect();
    ordered.sort_by_key(|segment| segment.vaddr);
    let mut count = 0;
    let mut end = 0;
    for segment in ordered {
        if segment.vaddr < end {
            count += 1;
        }
        end = end.max(segment.vaddr + segment.bytes.len() as u64);
    }
    count
}
