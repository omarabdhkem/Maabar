//! Helpers shared by the integration tests: the guest fixture build, and a
//! hand-written ELF assembler for the image shapes a linker will not produce
//! on demand.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Once;

use maabar_core::Image;

static BUILD: Once = Once::new();

/// Repository root, from this crate's manifest directory.
pub fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root")
}

/// The bytes of one guest fixture, building all of them once per test binary.
pub fn guest(name: &str) -> Vec<u8> {
    let root = repository_root();
    let path = root.join("guest/bin").join(format!("{name}.elf"));
    BUILD.call_once(|| {
        let status = Command::new("sh")
            .arg(root.join("scripts/build-guest.sh"))
            .current_dir(&root)
            .status()
            .expect(
                "run scripts/build-guest.sh (needs rustc with the aarch64-unknown-none target)",
            );
        assert!(status.success(), "guest fixture build failed");
    });
    std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// One guest fixture, parsed.
pub fn image(name: &str) -> Image {
    Image::parse(&guest(name)).expect("parse")
}

/// Read, write and execute permission bits as the ELF header spells them.
pub const PF_X: u32 = 1;
pub const PF_W: u32 = 2;
pub const PF_R: u32 = 4;

/// One program header for [`elf`].
pub struct Load<'a> {
    pub vaddr: u64,
    pub offset: u64,
    pub file_bytes: &'a [u8],
    pub memory_size: u64,
    pub flags: u32,
    pub align: u64,
}

/// Assemble a minimal ELF64 AArch64 executable around the given program
/// headers: `loads` become `PT_LOAD`, and `tls` becomes the single `PT_TLS`
/// header when it is given.
pub fn elf(entry: u64, loads: &[Load<'_>], tls: Option<&Load<'_>>) -> Vec<u8> {
    let count = loads.len() + usize::from(tls.is_some());
    let mut bytes = vec![0u8; 64 + 56 * count];
    bytes[0..4].copy_from_slice(&[0x7f, b'E', b'L', b'F']);
    bytes[4] = 2; // ELFCLASS64
    bytes[5] = 1; // ELFDATA2LSB
    bytes[6] = 1; // EV_CURRENT
    bytes[16..18].copy_from_slice(&2u16.to_le_bytes()); // ET_EXEC
    bytes[18..20].copy_from_slice(&183u16.to_le_bytes()); // EM_AARCH64
    bytes[20..24].copy_from_slice(&1u32.to_le_bytes());
    bytes[24..32].copy_from_slice(&entry.to_le_bytes());
    bytes[32..40].copy_from_slice(&64u64.to_le_bytes()); // e_phoff
    bytes[54..56].copy_from_slice(&56u16.to_le_bytes()); // e_phentsize
    bytes[56..58].copy_from_slice(&(count as u16).to_le_bytes());

    let mut headers: Vec<(u32, &Load<'_>)> = loads.iter().map(|load| (1u32, load)).collect();
    if let Some(tls) = tls {
        headers.push((7u32, tls)); // PT_TLS
    }
    for (index, (kind, load)) in headers.iter().enumerate() {
        let base = 64 + 56 * index;
        bytes[base..base + 4].copy_from_slice(&kind.to_le_bytes());
        bytes[base + 4..base + 8].copy_from_slice(&load.flags.to_le_bytes());
        bytes[base + 8..base + 16].copy_from_slice(&load.offset.to_le_bytes());
        bytes[base + 16..base + 24].copy_from_slice(&load.vaddr.to_le_bytes());
        bytes[base + 24..base + 32].copy_from_slice(&load.vaddr.to_le_bytes());
        bytes[base + 32..base + 40].copy_from_slice(&(load.file_bytes.len() as u64).to_le_bytes());
        bytes[base + 40..base + 48].copy_from_slice(&load.memory_size.to_le_bytes());
        bytes[base + 48..base + 56].copy_from_slice(&load.align.to_le_bytes());
        let end = load.offset as usize + load.file_bytes.len();
        if bytes.len() < end {
            bytes.resize(end, 0);
        }
        bytes[load.offset as usize..end].copy_from_slice(load.file_bytes);
    }
    bytes
}
