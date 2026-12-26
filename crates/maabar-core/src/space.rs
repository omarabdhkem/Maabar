//! The guest address space.
//!
//! The engine executes guest memory through
//! [`translation_core::GuestMemory`], which is bounds checked and never turns a
//! guest address into a host pointer. Maabar owns what goes into it: one region
//! per loadable segment, plus the guest stack the engine allocates.

use translation_core::GuestMemory;

use crate::elf::{Image, Segment};
use crate::error::MaabarError;

/// Guest stack size handed to the engine, in bytes.
pub const STACK_SIZE: usize = 64 * 1024;

/// A guest address space built from an image.
pub struct AddressSpace {
    memory: GuestMemory,
    segments: Vec<Segment>,
    skipped: Vec<Segment>,
}

impl AddressSpace {
    /// Map every loadable segment of `image` and allocate the guest stack.
    ///
    /// Segments that overlap a segment already mapped are skipped and kept in
    /// [`Self::skipped_segments`]: page-aligned loaders sometimes describe the
    /// same page twice, and mapping the second copy would be rejected by the
    /// engine as an overlap.
    ///
    /// # Errors
    ///
    /// Returns an engine error when the stack cannot be allocated or a segment
    /// cannot be mapped.
    pub fn from_image(image: &Image) -> Result<Self, MaabarError> {
        let mut memory = GuestMemory::with_stack(STACK_SIZE)?;
        let mut segments = Vec::new();
        let mut skipped = Vec::new();
        for segment in &image.segments {
            let start = segment.vaddr;
            let end = start + segment.bytes.len() as u64;
            let overlaps = segments.iter().any(|mapped: &Segment| {
                let mapped_end = mapped.vaddr + mapped.bytes.len() as u64;
                start < mapped_end && mapped.vaddr < end
            });
            if overlaps {
                skipped.push(segment.clone());
                continue;
            }
            memory.map_region(segment.vaddr, segment.bytes.clone())?;
            segments.push(segment.clone());
        }
        Ok(Self {
            memory,
            segments,
            skipped,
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

    /// Segments that were mapped, in image order.
    #[must_use]
    pub fn mapped_segments(&self) -> &[Segment] {
        &self.segments
    }

    /// Segments that were skipped because another segment already covered them.
    #[must_use]
    pub fn skipped_segments(&self) -> &[Segment] {
        &self.skipped
    }
}
