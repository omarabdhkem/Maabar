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

/// A function symbol for [`elf_with_symbols`].
pub struct Sym<'a> {
    pub name: &'a str,
    pub value: u64,
    pub size: u64,
}

/// Assemble an ELF64 AArch64 executable with a static symbol table.
///
/// The sections are the three the loader reads: the code, `.symtab` and the
/// string table it links to. Section names are left empty because the loader
/// reads them by type and index, not by name.
pub fn elf_with_symbols(entry: u64, loads: &[Load<'_>], symbols: &[Sym<'_>]) -> Vec<u8> {
    let raw: Vec<RawSym<'_>> = symbols
        .iter()
        .map(|symbol| RawSym {
            name: symbol.name,
            value: symbol.value,
            size: symbol.size,
            info: 0x12, // STB_GLOBAL | STT_FUNC
        })
        .collect();
    elf_with_raw_symbols(entry, loads, &raw)
}

/// One symbol record with its own `st_info`, for the shapes a linker emits that
/// [`Sym`] cannot: a local label is `STT_NOTYPE` with a zero size, and it must
/// not cut the function it sits inside.
pub struct RawSym<'a> {
    pub name: &'a str,
    pub value: u64,
    pub size: u64,
    pub info: u8,
}

/// Assemble an ELF64 AArch64 executable with a static symbol table whose records
/// carry the `st_info` the caller chose.
pub fn elf_with_raw_symbols(entry: u64, loads: &[Load<'_>], symbols: &[RawSym<'_>]) -> Vec<u8> {
    let mut bytes = elf(entry, loads, None);
    let align = |value: usize, to: usize| value.div_ceil(to) * to;

    let symtab_offset = align(bytes.len(), 8);
    let mut symtab = vec![0u8; 24]; // the null symbol comes first
    let mut strtab = vec![0u8];
    for symbol in symbols {
        let name_offset = strtab.len() as u32;
        strtab.extend_from_slice(symbol.name.as_bytes());
        strtab.push(0);
        let mut record = vec![0u8; 24];
        record[0..4].copy_from_slice(&name_offset.to_le_bytes());
        record[4] = symbol.info;
        record[6..8].copy_from_slice(&1u16.to_le_bytes()); // st_shndx: the code
        record[8..16].copy_from_slice(&symbol.value.to_le_bytes());
        record[16..24].copy_from_slice(&symbol.size.to_le_bytes());
        symtab.extend_from_slice(&record);
    }
    bytes.resize(symtab_offset, 0);
    bytes.extend_from_slice(&symtab);
    let strtab_offset = bytes.len();
    bytes.extend_from_slice(&strtab);

    let shoff = align(bytes.len(), 8);
    bytes.resize(shoff, 0);
    let mut push_section =
        |kind: u32, flags: u64, address: u64, offset: u64, size: u64, link: u32, entsize: u64| {
            let mut header = vec![0u8; 64];
            header[4..8].copy_from_slice(&kind.to_le_bytes());
            header[8..16].copy_from_slice(&flags.to_le_bytes());
            header[16..24].copy_from_slice(&address.to_le_bytes());
            header[24..32].copy_from_slice(&offset.to_le_bytes());
            header[32..40].copy_from_slice(&size.to_le_bytes());
            header[40..44].copy_from_slice(&link.to_le_bytes());
            header[56..64].copy_from_slice(&entsize.to_le_bytes());
            bytes.extend_from_slice(&header);
        };
    let code = loads
        .iter()
        .find(|load| load.flags & PF_X != 0)
        .expect("a code segment");
    push_section(0, 0, 0, 0, 0, 0, 0); // SHT_NULL
    push_section(
        1,
        0x6,
        code.vaddr,
        code.offset,
        code.file_bytes.len() as u64,
        0,
        0,
    ); // PROGBITS, AX
    push_section(2, 0, 0, symtab_offset as u64, symtab.len() as u64, 3, 24); // SYMTAB, link 3
    push_section(3, 0, 0, strtab_offset as u64, strtab.len() as u64, 0, 0); // STRTAB

    bytes[40..48].copy_from_slice(&(shoff as u64).to_le_bytes()); // e_shoff
    bytes[58..60].copy_from_slice(&64u16.to_le_bytes()); // e_shentsize
    bytes[60..62].copy_from_slice(&4u16.to_le_bytes()); // e_shnum
    bytes[62..64].copy_from_slice(&0u16.to_le_bytes()); // e_shstrndx
    bytes
}
