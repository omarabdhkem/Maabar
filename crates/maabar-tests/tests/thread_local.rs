//! Milestone 3: thread-local storage.
//!
//! The image declares a thread-local template; the loader copies it into a block
//! for the initial thread, zero-fills the part the file does not supply, and
//! leaves a thread pointer at the block's end, which is the address the AArch64
//! ABI addresses the block from.
//!
//! The last test is a sentinel. A guest cannot read that pointer at the pinned
//! engine commit, because both backends lower `MRS Xt, TPIDR_EL0` to a constant
//! zero. The test asserts the zero so that it fails, loudly, the day the engine
//! starts carrying a real thread pointer.

mod common;

use common::{elf, image, Load, PF_R, PF_W, PF_X};

use maabar_core::{run_image, AddressSpace, Backend, Fault, Image, RegionKind};

#[test]
fn the_thread_local_block_carries_the_images_bytes() {
    let image = image("tls_read");
    let tls = image.tls.as_ref().expect("the fixture declares .tdata");
    assert_eq!(tls.file_size, 8, "one word of .tdata");
    assert_eq!(tls.memory_size, 16, "that word plus one word of .tbss");
    assert_eq!(tls.align, 8);

    let space = AddressSpace::from_image(&image).expect("space");
    let layout = space.layout();
    let block = layout.tls.expect("the layout has a block");

    assert_eq!(block.size, tls.memory_size);
    assert_eq!(block.align, tls.align);
    assert_eq!(block.base % block.align, 0, "the block is aligned as asked");
    assert_eq!(
        block.thread_pointer % 16,
        0,
        "the thread pointer is 16-byte aligned"
    );
    assert_eq!(
        block.thread_pointer,
        block.base + block.size,
        "the pointer is the block's end"
    );
    assert!(
        block.base + block.size <= layout.guard_base,
        "the block sits below the stack's guard page"
    );

    let region = layout.region_at(block.base).expect("the block is mapped");
    assert_eq!(region.kind, RegionKind::ThreadLocal);
    assert!(region.writable, "a thread writes to its own block");
    assert!(!region.executable);
    assert_eq!(region.size, block.size);

    assert_eq!(
        space.memory().read_u64(block.base).expect("first word"),
        21,
        "the file's word was copied into the block"
    );
    assert_eq!(
        space.memory().read_u64(block.base + 8).expect("tail word"),
        0,
        "the part the file does not supply is zero"
    );
}

#[test]
fn a_guest_addresses_the_block_from_the_thread_pointer() {
    let image = image("tls_read");
    let space = AddressSpace::from_image(&image).expect("space");
    let pointer = space.layout().tls.expect("block").thread_pointer;

    let run = run_image(&image, None, [pointer, 0, 0, 0, 0, 0]).expect("run");
    assert_eq!(run.backend, Backend::Translator);
    assert_eq!(run.fault, Fault::None);
    assert_eq!(
        run.x0, 55,
        "21 from the block, 0 from its zero-filled tail, 34 from the guest"
    );
}

#[test]
fn an_image_without_thread_local_storage_has_no_block() {
    let image = image("sum_bl");
    assert!(image.tls.is_none());
    let space = AddressSpace::from_image(&image).expect("space");
    assert!(space.layout().tls.is_none());
    assert!(
        !space
            .layout()
            .regions
            .iter()
            .any(|region| region.kind == RegionKind::ThreadLocal),
        "no thread-local region for an image that declares none"
    );
}

#[test]
fn the_block_is_placed_at_the_alignment_the_image_asks_for() {
    // An 8-byte block at 8-byte alignment: the block's end, which is the thread
    // pointer, cannot also sit on a page boundary, so the placement has to move
    // the base until the pointer is 16-byte aligned.
    let tls = Load {
        vaddr: 0x3000,
        offset: 0x300,
        file_bytes: &[1, 2, 3, 4, 5, 6, 7, 8],
        memory_size: 8,
        flags: PF_R,
        align: 8,
    };
    let bytes = elf(
        0x2000,
        &[Load {
            vaddr: 0x2000,
            offset: 0x200,
            file_bytes: &[0, 0, 0, 0],
            memory_size: 4,
            flags: PF_R | PF_X,
            align: 0,
        }],
        Some(&tls),
    );
    let image = Image::parse(&bytes).expect("parse");
    let space = AddressSpace::from_image(&image).expect("space");
    let block = space.layout().tls.expect("block");

    assert_eq!(block.size, 8);
    assert_eq!(block.base % 8, 0, "the base keeps the image's alignment");
    assert_eq!(block.thread_pointer % 16, 0, "the pointer is 16-byte aligned");
    assert_eq!(block.thread_pointer, block.base + 8);
    assert_eq!(
        space.memory().read_u64(block.base).expect("block word"),
        0x0807_0605_0403_0201,
        "the file's bytes, in order"
    );
}

#[test]
fn a_thread_local_header_with_impossible_sizes_is_refused() {
    let tls = Load {
        vaddr: 0x3000,
        offset: 0x300,
        file_bytes: &[0; 16],
        memory_size: 8,
        flags: PF_R,
        align: 8,
    };
    let bytes = elf(
        0x2000,
        &[Load {
            vaddr: 0x2000,
            offset: 0x200,
            file_bytes: &[0, 0, 0, 0],
            memory_size: 4,
            flags: PF_R | PF_X,
            align: 0,
        }],
        Some(&tls),
    );
    let error = Image::parse(&bytes).expect_err("more file bytes than memory bytes");
    assert!(
        matches!(error, maabar_core::ElfError::BadThreadLocalStorage { .. }),
        "{error:?}"
    );
}

#[test]
fn the_guest_reads_tpidr_el0_as_zero_while_the_loader_has_a_pointer() {
    let image = image("thread_pointer");
    let space = AddressSpace::from_image(&image).expect("space");
    let block = space.layout().tls.expect("the fixture declares .tdata");
    assert_ne!(block.thread_pointer, 0, "the loader built a block");

    let run = run_image(&image, None, [0; 6]).expect("run");
    assert_eq!(run.backend, Backend::Translator);
    assert_eq!(
        run.x0, 0,
        "TPIDR_EL0 reads as a constant zero at the pinned engine commit; when this \
         fails the engine carries a real thread pointer and this test has to change"
    );
}

#[test]
fn a_writable_thread_local_block_is_not_shared_with_the_image() {
    // The template lives in the image at 0x3000; the block is a copy elsewhere,
    // so writing the block leaves the template alone.
    let tls = Load {
        vaddr: 0x3000,
        offset: 0x300,
        file_bytes: &[9, 0, 0, 0, 0, 0, 0, 0],
        memory_size: 16,
        flags: PF_R | PF_W,
        align: 8,
    };
    let bytes = elf(
        0x2000,
        &[
            Load {
                vaddr: 0x2000,
                offset: 0x200,
                file_bytes: &[0, 0, 0, 0],
                memory_size: 4,
                flags: PF_R | PF_X,
                align: 0,
            },
            Load {
                vaddr: 0x3000,
                offset: 0x300,
                file_bytes: &[9, 0, 0, 0, 0, 0, 0, 0],
                memory_size: 16,
                flags: PF_R | PF_W,
                align: 8,
            },
        ],
        Some(&tls),
    );
    let image = Image::parse(&bytes).expect("parse");
    let mut space = AddressSpace::from_image(&image).expect("space");
    let block = space.layout().tls.expect("block");
    assert_ne!(block.base, 0x3000, "the block is not the template");

    space
        .memory_mut()
        .write_u64(block.base, 0xdead)
        .expect("write the block");
    assert_eq!(
        space.memory().read_u64(0x3000).expect("template"),
        9,
        "the image's template is untouched"
    );
    assert_eq!(
        space.memory().read_u64(block.base).expect("block"),
        0xdead,
        "the write landed in the block"
    );
}
