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
    /// The guest stack the engine allocates.
    Stack,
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    /// Address the image is entered at.
    pub entry: u64,
    /// Mapped regions, image regions first, in ascending address order, then
    /// the stack.
    pub regions: Vec<Region>,
    /// First address of the guest stack.
    pub stack_base: u64,
    /// The guest stack pointer at entry: one past the last stack byte.
    pub stack_top: u64,
    /// First address of the guard page below the stack.
    pub guard_base: u64,
    /// Guard page size.
    pub guard_size: u64,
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
        self.regions
            .iter()
            .find(|region| region.contains(address))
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
        let mut memory = GuestMemory::with_stack(STACK_SIZE)?;
        let stack_top = memory.stack_pointer();
        let stack_base = stack_top - STACK_SIZE as u64;
        let guard_base = stack_base - PAGE_SIZE;

        let runs = merge_segments(image)?;
        let mut regions = Vec::with_capacity(runs.len() + 1);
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
        regions.sort_by_key(|region| region.base);
        regions.push(Region {
            base: stack_base,
            size: STACK_SIZE as u64,
            kind: RegionKind::Stack,
            executable: false,
            writable: true,
            segments: Vec::new(),
        });

        Ok(Self {
            memory,
            layout: Layout {
                entry: image.entry,
                regions,
                stack_base,
                stack_top,
                guard_base,
                guard_size: PAGE_SIZE,
                joined,
                merged: merged_overlaps(image),
            },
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

    /// Initial guest stack pointer.
    #[must_use]
    pub fn stack_pointer(&self) -> u64 {
        self.memory.stack_pointer()
    }

    /// The layout the image produced.
    #[must_use]
    pub fn layout(&self) -> &Layout {
        &self.layout
    }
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
