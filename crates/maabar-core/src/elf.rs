//! ELF64 AArch64 reader for the guest side.
//!
//! The emulator, not the engine, owns the loader. This module reads only what
//! the execution loop needs: the entry address, the loadable segments, and the
//! function symbols with the bytes each one covers. Nothing here interprets
//! machine code.

use thiserror::Error;

/// ELF magic bytes.
const ELF_MAGIC: [u8; 4] = [0x7f, b'E', b'L', b'F'];
/// `EM_AARCH64`, the machine this emulator loads.
const EM_AARCH64: u16 = 183;
/// `ET_EXEC` and `ET_DYN`, the two types a runnable image can carry.
const ET_EXEC: u16 = 2;
const ET_DYN: u16 = 3;
/// Program header type for a loadable segment.
const PT_LOAD: u32 = 1;
/// Program header type for the thread-local storage image.
const PT_TLS: u32 = 7;
/// Section header type for the static symbol table.
const SHT_SYMTAB: u32 = 2;
/// Section type: the section occupies no file space.
const SHT_NOBITS: u32 = 8;
/// Section flag: the section holds machine instructions.
const SHF_EXECINSTR: u64 = 0x4;
/// `STT_FUNC` in the low nibble of `st_info`.
const STT_FUNC: u8 = 2;

/// Why an image could not be read.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ElfError {
    /// The file is shorter than the structure it claims to contain.
    #[error("truncated ELF at offset {offset}: needed {needed} byte(s), have {have}")]
    Truncated {
        /// Offset the read started at.
        offset: usize,
        /// Bytes the structure needed.
        needed: usize,
        /// Bytes actually available.
        have: usize,
    },
    /// The magic is not ELF.
    #[error("not an ELF file")]
    NotElf,
    /// The file is not a 64-bit little-endian image.
    #[error("unsupported ELF class or byte order (class {class}, data {data})")]
    UnsupportedClass {
        /// `EI_CLASS` byte.
        class: u8,
        /// `EI_DATA` byte.
        data: u8,
    },
    /// The image is built for another machine.
    #[error("image is for machine {machine}, not AArch64 ({expected})")]
    WrongMachine {
        /// `e_machine` in the header.
        machine: u16,
        /// The machine this emulator loads.
        expected: u16,
    },
    /// The image is not an executable or a shared object.
    #[error("image type {kind} is neither ET_EXEC nor ET_DYN")]
    WrongType {
        /// `e_type` in the header.
        kind: u16,
    },
    /// A header field points outside the file.
    #[error("ELF header field {field} points outside the file")]
    BadHeader {
        /// Name of the field.
        field: &'static str,
    },
    /// A loadable segment's alignment is not a power of two, or its virtual
    /// address and file offset do not agree modulo that alignment.
    #[error(
        "segment {index} is misaligned: vaddr 0x{vaddr:x} and offset 0x{offset:x} disagree modulo 0x{align:x}"
    )]
    MisalignedSegment {
        /// Program header index.
        index: usize,
        /// Segment virtual address.
        vaddr: u64,
        /// Segment file offset.
        offset: u64,
        /// Declared alignment.
        align: u64,
    },
    /// A segment claims more file bytes than memory bytes.
    #[error("segment {index} has {file_size} file byte(s) but only {memory_size} in memory")]
    BadSegmentSizes {
        /// Program header index.
        index: usize,
        /// `p_filesz`.
        file_size: u64,
        /// `p_memsz`.
        memory_size: u64,
    },
    /// The entry point is not inside an executable segment.
    #[error("entry 0x{entry:x} is not inside an executable segment")]
    EntryNotExecutable {
        /// `e_entry` in the header.
        entry: u64,
    },
    /// The thread-local storage image is not something a loader can copy.
    #[error(
        "thread-local storage is unusable: {file_size} file byte(s), {memory_size} in memory, alignment 0x{align:x}"
    )]
    BadThreadLocalStorage {
        /// `p_filesz` of the `PT_TLS` header.
        file_size: u64,
        /// `p_memsz` of the `PT_TLS` header.
        memory_size: u64,
        /// `p_align` of the `PT_TLS` header.
        align: u64,
    },
    /// More than one `PT_TLS` header is present.
    #[error("the image carries {count} thread-local storage headers, at most one is allowed")]
    DuplicateThreadLocalStorage {
        /// How many were seen.
        count: usize,
    },
}

/// One loadable segment of the image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    /// Guest virtual address the segment is loaded at.
    pub vaddr: u64,
    /// Segment contents, zero-filled to the memory size.
    pub bytes: Vec<u8>,
    /// Whether the segment carries code.
    pub executable: bool,
    /// Whether the segment is writable (`PF_W`).
    pub writable: bool,
    /// Bytes the file supplies; the rest of [`Self::bytes`] is zero fill.
    pub file_size: u64,
    /// Declared segment alignment (`p_align`).
    pub align: u64,
}

/// Where the image's program header table sits in guest memory.
///
/// The kernel tells a new process where its own program headers are through
/// `AT_PHDR`, and static libc uses them to find the thread-local template. The
/// table is only addressable when the file's headers fall inside a loadable
/// segment, which is the usual case but not a rule, so this is `None` when they
/// do not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProgramHeaders {
    /// Guest address of the first header.
    pub address: u64,
    /// Bytes per header.
    pub entry_size: u64,
    /// Number of headers.
    pub count: u64,
}

/// One symbol from the image's static symbol table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    /// Symbol name.
    pub name: String,
    /// Guest virtual address.
    pub value: u64,
    /// Declared size in bytes, zero when the assembler did not set one.
    pub size: u64,
    /// Whether the symbol is `STT_FUNC`.
    pub is_function: bool,
    /// Whether the symbol is defined in this image.
    pub defined: bool,
}

/// One function body: a symbol and the bytes it covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionBody {
    /// Symbol name.
    pub name: String,
    /// Guest virtual address of the first instruction.
    pub address: u64,
    /// Machine code of the body.
    pub bytes: Vec<u8>,
}

/// One executable section: the range a body of code may occupy.
///
/// A segment is not this boundary. `PT_LOAD` groups everything with the same
/// permissions, so a distribution image's `.text` and `.rodata` share one
/// executable segment, and a walk that only knows segments reads the strings and
/// jump tables after the last function as instructions. On the pinned busybox
/// that is 421 words - "uppe", "thun", `0x03020100` - counted as refused
/// instructions when the section they sit in says they are data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeSection {
    /// Guest virtual address of the first byte.
    pub start: u64,
    /// Guest virtual address one past the last byte.
    pub end: u64,
}

/// The image of a thread's initial thread-local storage.
///
/// The bytes live inside a loadable segment at [`Self::address`]; this is the
/// template a loader copies into each thread's own block, not the block itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadLocalStorage {
    /// Guest address the initialisation image is linked at.
    pub address: u64,
    /// Bytes the file supplies.
    pub file_size: u64,
    /// Size of the block each thread needs, which is what the file supplies
    /// plus the zero-filled tail.
    pub memory_size: u64,
    /// Required alignment of the block.
    pub align: u64,
    /// The initialisation bytes, `file_size` long.
    pub bytes: Vec<u8>,
}

/// A loaded guest image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    /// Address the image is entered at.
    pub entry: u64,
    /// Loadable segments, in the order the program headers give them.
    pub segments: Vec<Segment>,
    /// Symbols from the static symbol table.
    pub symbols: Vec<Symbol>,
    /// The executable sections, sorted by address.
    ///
    /// The bound a function body may not cross. Empty when the file has no
    /// section headers, in which case a caller that needs the bound has nothing
    /// to clamp to and must say so rather than guess.
    pub code_sections: Vec<CodeSection>,
    /// The thread-local storage image, when the image declares one.
    pub tls: Option<ThreadLocalStorage>,
    /// The program header table, when the file's headers are inside a segment
    /// that gets mapped.
    pub program_headers: Option<ProgramHeaders>,
    /// The file itself.
    ///
    /// Kept because the engine's loader takes bytes rather than a parsed image: the
    /// seam for bodies without symbols is `LoadedLibrary::from_bytes` and then
    /// `code_map_for`, and this is what it reads. It is one copy of an image that is
    /// already mapped, which is the price of asking the engine rather than growing a
    /// second parser here.
    pub bytes: Vec<u8>,
}

impl Image {
    /// Read an image from the bytes of an ELF file.
    ///
    /// # Errors
    ///
    /// Returns an [`ElfError`] when the bytes are not a 64-bit little-endian
    /// AArch64 executable or shared object, or when a header points outside
    /// the file.
    pub fn parse(bytes: &[u8]) -> Result<Self, ElfError> {
        if bytes.len() < 64 {
            return Err(ElfError::Truncated {
                offset: 0,
                needed: 64,
                have: bytes.len(),
            });
        }
        if bytes[0..4] != ELF_MAGIC {
            return Err(ElfError::NotElf);
        }
        let (class, data) = (bytes[4], bytes[5]);
        if class != 2 || data != 1 {
            return Err(ElfError::UnsupportedClass { class, data });
        }
        let kind = u16_at(bytes, 16)?;
        if kind != ET_EXEC && kind != ET_DYN {
            return Err(ElfError::WrongType { kind });
        }
        let machine = u16_at(bytes, 18)?;
        if machine != EM_AARCH64 {
            return Err(ElfError::WrongMachine {
                machine,
                expected: EM_AARCH64,
            });
        }
        let entry = u64_at(bytes, 24)?;
        let phoff = u64_at(bytes, 32)? as usize;
        let shoff = u64_at(bytes, 40)? as usize;
        let phentsize = u16_at(bytes, 54)? as usize;
        let phnum = u16_at(bytes, 56)? as usize;
        let shentsize = u16_at(bytes, 58)? as usize;
        let shnum = u16_at(bytes, 60)? as usize;

        let mut segments = Vec::new();
        let mut loads = Vec::new();
        let mut tls = None;
        for index in 0..phnum {
            let base = phoff
                .checked_add(index * phentsize)
                .ok_or(ElfError::BadHeader { field: "e_phoff" })?;
            let header = slice(bytes, base, 56)?;
            let kind = u32::from_le_bytes(header[0..4].try_into().expect("4 bytes"));
            if kind == PT_TLS {
                if tls.is_some() {
                    return Err(ElfError::DuplicateThreadLocalStorage { count: 2 });
                }
                tls = Some(read_thread_local_storage(bytes, header)?);
                continue;
            }
            if kind != PT_LOAD {
                continue;
            }
            let flags = u32::from_le_bytes(header[4..8].try_into().expect("4 bytes"));
            let offset = u64::from_le_bytes(header[8..16].try_into().expect("8 bytes"));
            let vaddr = u64::from_le_bytes(header[16..24].try_into().expect("8 bytes"));
            let filesz = u64::from_le_bytes(header[32..40].try_into().expect("8 bytes"));
            let memsz = u64::from_le_bytes(header[40..48].try_into().expect("8 bytes"));
            let align = u64::from_le_bytes(header[48..56].try_into().expect("8 bytes"));
            check_segment(index, offset, vaddr, filesz, memsz, align)?;
            loads.push((offset, filesz, vaddr));
            let mut contents = slice(bytes, offset as usize, filesz as usize)?.to_vec();
            if memsz > filesz {
                contents.resize(memsz as usize, 0);
            }
            segments.push(Segment {
                vaddr,
                bytes: contents,
                executable: flags & 0x1 != 0,
                writable: flags & 0x2 != 0,
                file_size: filesz,
                align,
            });
        }

        let mut symbols = Vec::new();
        let mut code_sections: Vec<CodeSection> = Vec::new();
        for index in 0..shnum {
            let base = shoff
                .checked_add(index * shentsize)
                .ok_or(ElfError::BadHeader { field: "e_shoff" })?;
            let header = slice(bytes, base, 64)?;
            let kind = u32::from_le_bytes(header[4..8].try_into().expect("4 bytes"));
            let sh_flags = u64::from_le_bytes(header[8..16].try_into().expect("8 bytes"));
            if sh_flags & SHF_EXECINSTR != 0 && kind != SHT_NOBITS {
                let address = u64::from_le_bytes(header[16..24].try_into().expect("8 bytes"));
                let size = u64::from_le_bytes(header[32..40].try_into().expect("8 bytes"));
                if size != 0 {
                    code_sections.push(CodeSection {
                        start: address,
                        end: address.saturating_add(size),
                    });
                }
            }
            if kind != SHT_SYMTAB {
                continue;
            }
            let offset = u64::from_le_bytes(header[24..32].try_into().expect("8 bytes")) as usize;
            let size = u64::from_le_bytes(header[32..40].try_into().expect("8 bytes")) as usize;
            let link = u32::from_le_bytes(header[40..44].try_into().expect("4 bytes")) as usize;
            let entsize = u64::from_le_bytes(header[56..64].try_into().expect("8 bytes")) as usize;
            if entsize == 0 {
                continue;
            }
            let strings = strings_section(bytes, shoff, shentsize, shnum, link)?;
            let count = size / entsize;
            for entry in 0..count {
                let start = offset + entry * entsize;
                let record = slice(bytes, start, 24)?;
                let name_offset =
                    u32::from_le_bytes(record[0..4].try_into().expect("4 bytes")) as usize;
                let info = record[4];
                let shndx = u16::from_le_bytes(record[6..8].try_into().expect("2 bytes"));
                let value = u64::from_le_bytes(record[8..16].try_into().expect("8 bytes"));
                let size = u64::from_le_bytes(record[16..24].try_into().expect("8 bytes"));
                let name = string_at(strings, name_offset).unwrap_or_default();
                if name.is_empty() {
                    continue;
                }
                symbols.push(Symbol {
                    name,
                    value,
                    size,
                    is_function: info & 0xf == STT_FUNC,
                    defined: shndx != 0,
                });
            }
        }

        if !segments
            .iter()
            .any(|segment| segment.executable && contains(segment, entry))
        {
            return Err(ElfError::EntryNotExecutable { entry });
        }

        // `AT_PHDR` can only name the table if the file's headers land inside a
        // segment that is mapped; the address is the segment's own base plus how
        // far into its file bytes the headers start.
        let table_end = phentsize
            .checked_mul(phnum)
            .and_then(|bytes| (phoff as u64).checked_add(bytes as u64));
        let program_headers = if phnum == 0 {
            None
        } else {
            table_end.and_then(|end| {
                loads
                    .iter()
                    .find(|(offset, filesz, _)| {
                        (phoff as u64) >= *offset && end <= offset.saturating_add(*filesz)
                    })
                    .map(|(offset, _, vaddr)| ProgramHeaders {
                        address: vaddr + (phoff as u64 - offset),
                        entry_size: phentsize as u64,
                        count: phnum as u64,
                    })
            })
        };

        Ok(Self {
            entry,
            segments,
            symbols,
            code_sections,
            tls,
            program_headers,
            bytes: bytes.to_vec(),
        })
    }

    /// Address of a defined symbol.
    ///
    /// # Errors
    ///
    /// Returns `None` when no defined symbol carries that name.
    #[must_use]
    pub fn symbol_address(&self, name: &str) -> Option<u64> {
        self.symbols
            .iter()
            .find(|symbol| symbol.defined && symbol.name == name)
            .map(|symbol| symbol.value)
    }

    /// The function bodies in executable segments, sorted by address.
    ///
    /// A symbol with a declared size covers exactly that range. A symbol with
    /// no declared size, which assembly produces when it omits `.size`, runs
    /// from its address to the next defined symbol or to the end of its
    /// segment, whichever comes first.
    ///
    /// # Errors
    ///
    /// Returns [`ElfError::BadHeader`] when a symbol range falls outside the
    /// segment that contains it.
    pub fn function_bodies(&self) -> Result<Vec<FunctionBody>, ElfError> {
        // The symbol table first, and not only because it is what this loader has
        // always done: it is the only one of the two sources that names a body, and a
        // name is what a slot, a fixture and a report are written in terms of. An image
        // with symbols therefore behaves exactly as it did before the seam existed.
        match self.symbol_bodies() {
            Ok(bodies) if !bodies.is_empty() => {
                return Ok(self.clamp_to_code_sections(bodies));
            }
            _ => {}
        }
        // No symbols: a distribution binary. The engine's code map reads FDE starts
        // from `.eh_frame`, which a stripped image keeps, so the bodies come from
        // there. The map is asked for bodies, not for a layout: this loader still maps
        // from `Image::segments`, one run per segment, because `image_len` on the
        // engine's side is the highest `vaddr` rather than a size - for a real image
        // that is megabytes of mostly-empty span, and mapping it would reserve pages
        // the image never asked for.
        // An empty answer here is not this function's error to raise: the caller turns
        // "no bodies at all" into a stop with a message, and that message now says
        // neither source named a body rather than blaming the symbol table alone.
        let mut bodies = self.engine_bodies();
        // A stripped image names almost nothing, but it still holds the addresses of the
        // functions it means to call: `.data.rel.ro`, `.init_array` and the GOT are full of
        // pointers into the text. Walking from the entry point alone left the musl
        // fixture's startup reachable only through register branches, so the run needed
        // six discoveries to get through it, and a body entered mid-function is where a
        // frame goes missing. Seeding the walk from the image's own pointers names those
        // bodies up front: on the musl fixture it is the difference between six
        // discoveries and none, and between exit 1 and the 42 the program leaves under
        // real ARM64.
        //
        // A body a table named keeps its place and its extent; the walk only adds what the
        // tables left out, which is why the merge tests the address against the table's
        // bodies rather than replacing the list.
        let mut seeds = vec![self.entry];
        seeds.extend(crate::discover::pointer_seeds(&self.segments));
        // The tables' bodies as ranges, sorted once so the merge is a binary search rather
        // than a scan per walked body: the walk names thousands of bodies on a
        // distribution image, and a scan of the table's list for each one is the
        // difference between a map that builds in a quarter of a second and one that takes
        // two and a half. The ranges a table gives do not overlap, so the last one that
        // starts at or before an address is the only one that can contain it.
        let mut named: Vec<(u64, u64)> = bodies
            .iter()
            .map(|body| (body.address, body.address + body.bytes.len() as u64))
            .collect();
        named.sort_unstable();
        let inside_named = |address: u64| {
            let after = named.partition_point(|&(start, _)| start <= address);
            after > 0 && address < named[after - 1].1
        };
        for body in crate::discover::bodies_from_seeds(&self.segments, &seeds) {
            if !inside_named(body.address) {
                bodies.push(body);
            }
        }
        bodies.sort_by_key(|body| body.address);
        Ok(self.clamp_to_code_sections(bodies))
    }

    /// Cut every body to the executable section that contains its start, and drop
    /// a body whose start is in none.
    ///
    /// This is the rule that keeps data out of a census. A `PT_LOAD` segment
    /// groups `.text` with `.rodata`, so a walk that stops at the segment's end
    /// runs on past the last function into the strings and jump tables behind it
    /// and decodes them as instructions: on the pinned busybox that was 421 of
    /// 669 refused words, every one of them in `.rodata`. The section table says
    /// where the code ends, so that is where the body is cut. A body whose start
    /// is not inside an executable section is not code whatever named it, and is
    /// dropped rather than cut to nothing.
    ///
    /// An image with no section headers has nothing to clamp to, and every body
    /// comes back as it arrived: the file did not say where its code ends, and
    /// inventing a boundary would be the same mistake pointing the other way.
    fn clamp_to_code_sections(&self, bodies: Vec<FunctionBody>) -> Vec<FunctionBody> {
        if self.code_sections.is_empty() {
            return bodies;
        }
        let mut clamped = Vec::with_capacity(bodies.len());
        for mut body in bodies {
            let Some(section) = self
                .code_sections
                .iter()
                .find(|section| body.address >= section.start && body.address < section.end)
            else {
                continue;
            };
            let room = usize::try_from(section.end - body.address).unwrap_or(usize::MAX);
            body.bytes.truncate(body.bytes.len().min(room));
            if body.bytes.is_empty() {
                continue;
            }
            clamped.push(body);
        }
        clamped
    }

    /// The engine's bodies for this image, from its unwind tables.
    fn engine_bodies(&self) -> Vec<FunctionBody> {
        let Ok(library) = translation_core::guest::elf::LoadedLibrary::from_bytes(&self.bytes)
        else {
            return Vec::new();
        };
        let Ok(map) = translation_core::guest::code_map::code_map_for(&library) else {
            return Vec::new();
        };
        let mut bodies: Vec<FunctionBody> = map
            .addresses()
            .filter_map(|address| {
                map.body_at(address).map(|bytes| FunctionBody {
                    // The engine names no body: an FDE start is an address. The name a
                    // report would print is the address, in the same shape a symbol-less
                    // frame has in every tool that prints one.
                    name: format!("{address:#x}"),
                    address,
                    bytes: bytes.to_vec(),
                })
            })
            .collect();
        bodies.sort_by_key(|body| body.address);
        bodies
    }

    /// The bodies the static symbol table names.
    fn symbol_bodies(&self) -> Result<Vec<FunctionBody>, ElfError> {
        // Every address a body must stop before, which is where the next symbol
        // that describes code of its own starts. A local label is not one of
        // those: `lld` emits a NOTYPE symbol for every label an assembly fixture
        // writes, and cutting a function at a label inside it would leave the
        // branch that jumps over the label naming an address no body holds.
        // A symbol with a size does describe an extent, so it still counts.
        let mut starts: Vec<u64> = self
            .symbols
            .iter()
            .filter(|symbol| symbol.defined && symbol.value != 0)
            .filter(|symbol| symbol.is_function || symbol.size > 0)
            .map(|symbol| symbol.value)
            .collect();
        starts.sort_unstable();
        starts.dedup();

        // One body per address: a folded generic instantiation leaves several
        // function symbols at the same address with the same size, and they are
        // one body of code, not several. The first in symbol-table order names
        // it.
        let mut seen: Vec<u64> = Vec::new();
        let mut bodies = Vec::new();
        for symbol in self
            .symbols
            .iter()
            .filter(|symbol| symbol.defined && symbol.is_function && symbol.value != 0)
        {
            if seen.contains(&symbol.value) {
                continue;
            }
            let Some(segment) = self
                .segments
                .iter()
                .find(|segment| segment.executable && contains(segment, symbol.value))
            else {
                continue;
            };
            let segment_end = segment.vaddr + segment.bytes.len() as u64;
            // Where the next body begins. A declared size past that point is a
            // size that disagrees with the symbol table's own addresses, and the
            // next address wins: bodies that overlap cannot both go into the
            // engine's code map, and the address is the fact the linker got
            // right.
            let next_start = starts
                .iter()
                .copied()
                .find(|start| *start > symbol.value)
                .unwrap_or(segment_end)
                .min(segment_end);
            let declared_end = symbol
                .value
                .checked_add(symbol.size)
                .filter(|end| *end > symbol.value && *end <= segment_end);
            let end = declared_end.map_or(next_start, |end| end.min(next_start));
            if end <= symbol.value {
                continue;
            }
            let start = (symbol.value - segment.vaddr) as usize;
            let length = (end - symbol.value) as usize;
            let bytes = segment
                .bytes
                .get(start..start + length)
                .ok_or(ElfError::BadHeader { field: "sh_offset" })?
                .to_vec();
            seen.push(symbol.value);
            bodies.extend(split_at_exceptions(&symbol.name, symbol.value, bytes));
        }
        bodies.sort_by_key(|body| body.address);
        Ok(bodies)
    }
}

/// Split a body at every point another body has to start, so that a resumed guest
/// and a branching one both land on an address the code map names.
///
/// A supervisor call is a place the guest leaves translated code and comes back:
/// the engine surfaces the instruction and reports no address, and the emulator
/// resumes the guest at the instruction after it. Resuming means entering the
/// engine at an address, and the engine enters only an address the map holds, so
/// the boundary has to be there before the run rather than inserted afterwards,
/// when the body it belongs to is already in the map.
///
/// The first segment keeps the symbol's name and the rest are named by their
/// offset into it, which is also what a refusal report wants to say: a segment is
/// still part of the function it came from.
fn split_at_exceptions(name: &str, address: u64, bytes: Vec<u8>) -> Vec<FunctionBody> {
    let starts = split_points(&bytes);
    if starts.len() == 1 {
        return vec![FunctionBody {
            name: name.to_owned(),
            address,
            bytes,
        }];
    }
    let mut segments = Vec::with_capacity(starts.len());
    for (position, start) in starts.iter().copied().enumerate() {
        let end = starts.get(position + 1).copied().unwrap_or(bytes.len());
        let segment = bytes[start..end].to_vec();
        segments.push(FunctionBody {
            name: if start == 0 {
                name.to_owned()
            } else {
                format!("{name}+0x{start:x}")
            },
            address: address + start as u64,
            bytes: segment,
        });
    }
    segments
}

/// Every offset inside a body where a new body has to start.
///
/// Two things need one: the entry, and the instruction after anything that leaves
/// translated code and comes back - a supervisor call, a `BL`, a `BLR` - because
/// the emulator resumes there and the engine enters only a body start.
///
/// A branch target is deliberately *not* one. Every rule that makes it one has been
/// measured against this engine and is wrong, and each for its own reason:
///
/// - splitting at every direct branch target, so the target is a body start, makes
///   the unit carry the body the branch reaches - `syscalls_poll` passes with it -
///   but it changes what branches *do*: `branch_over_label` exits 1 where it must
///   exit 9, the taken branch having skipped its own target, and `auxv_walk` fails
///   with it too. It also makes the 5.1 MB image stop earlier, at `0x264b60` with
///   "branch target address 0x264b60 was not emitted", where without it the image
///   reaches `0x264ba4`;
/// - splitting *after* every direct branch, so each body is a basic block, leaves
///   the fallthrough running off the end of its body, which stops the run with a
///   guest fault after one answered call;
/// - splitting nowhere but after calls and supervisor calls leaves a branch whose
///   target is inside a body to the engine, and Barzek `4761edf` carries it: the
///   unit's block starts are the body's first instruction and every instruction a
///   branch in the unit names, so a mid-body target is emitted as a start of its
///   own. Fixtures `branch_into_body_32`, `branch_into_body_64` and
///   `branch_after_branch` cover it, and `syscalls_poll` runs to the end.
///
/// What a body may be split at is therefore only the points where the code leaves
/// and comes back - a call and a supervisor call. A branch that spans one of those
/// is the engine's to carry, not the loader's.
fn split_points(bytes: &[u8]) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (index, chunk) in bytes.as_chunks::<4>().0.iter().enumerate() {
        let word = u32::from_le_bytes(*chunk);
        let after = (index + 1) * 4;
        if (is_exception(word) || is_call(word)) && after < bytes.len() {
            starts.push(after);
        }
    }
    starts.sort_unstable();
    starts.dedup();
    starts
}

/// The address a direct branch names, when `word` is one.
///
/// It is here because the loader has to know what a branch is even though it does
/// not split at one: the tests use it to check that the bodies a fixture produces
/// are the ones the measurement in STATE.md describes.
#[allow(dead_code)]
fn branch_target(word: u32, at: u64) -> Option<u64> {
    // A field is a two's complement displacement in instructions; sign-extending
    // it from its own width is the whole of the arithmetic.
    let displacement = |field: u32, bits: u32| -> i64 {
        let shift = 32 - bits;
        ((field << shift) as i32 >> shift) as i64
    };
    let offset = if word & 0x7c00_0000 == 0x1400_0000 {
        displacement(word & 0x03ff_ffff, 26) * 4 // B
    } else if word & 0xff00_0010 == 0x5400_0000 || word & 0x7e00_0000 == 0x3400_0000 {
        displacement((word >> 5) & 0x7ffff, 19) * 4 // B.cond, CBZ, CBNZ
    } else if word & 0x7e00_0000 == 0x3600_0000 {
        displacement((word >> 5) & 0x3fff, 14) * 4 // TBZ, TBNZ
    } else {
        return None;
    };
    Some((at as i64 + offset) as u64)
}

/// Whether a word is one of the three exception instructions the engine
/// surfaces: `SVC`, `BRK` and `HLT`, immediate included.
fn is_exception(word: u32) -> bool {
    const MASK: u32 = 0xffe0_001f;
    matches!(word & MASK, 0xd400_0001 | 0xd420_0000 | 0xd440_0000)
}

/// Whether `word` is a call, which puts a return address into `X30`.
///
/// `BL` is the immediate form and `BLR` the register one. Both are split points
/// for the same reason a supervisor call is: the guest comes back to the
/// instruction after the call, and the engine enters only an address the code map
/// names as a body, so that address has to be one before the run starts.
fn is_call(word: u32) -> bool {
    const BL: u32 = 0x9400_0000;
    const BL_MASK: u32 = 0xfc00_0000;
    const BLR: u32 = 0xd63f_0000;
    const BLR_MASK: u32 = 0xffff_fc1f;
    word & BL_MASK == BL || word & BLR_MASK == BLR
}

/// Read the `PT_TLS` header into the template a loader copies per thread.
fn read_thread_local_storage(bytes: &[u8], header: &[u8]) -> Result<ThreadLocalStorage, ElfError> {
    let offset = u64::from_le_bytes(header[8..16].try_into().expect("8 bytes"));
    let address = u64::from_le_bytes(header[16..24].try_into().expect("8 bytes"));
    let file_size = u64::from_le_bytes(header[32..40].try_into().expect("8 bytes"));
    let memory_size = u64::from_le_bytes(header[40..48].try_into().expect("8 bytes"));
    let align = u64::from_le_bytes(header[48..56].try_into().expect("8 bytes"));
    if file_size > memory_size || (align > 1 && !align.is_power_of_two()) {
        return Err(ElfError::BadThreadLocalStorage {
            file_size,
            memory_size,
            align,
        });
    }
    Ok(ThreadLocalStorage {
        address,
        file_size,
        memory_size,
        align,
        bytes: slice(bytes, offset as usize, file_size as usize)?.to_vec(),
    })
}

/// Reject a loadable segment the kernel would also reject: an alignment that
/// is not a power of two, an address and offset that disagree modulo that
/// alignment, or more file bytes than memory bytes.
fn check_segment(
    index: usize,
    offset: u64,
    vaddr: u64,
    file_size: u64,
    memory_size: u64,
    align: u64,
) -> Result<(), ElfError> {
    if file_size > memory_size {
        return Err(ElfError::BadSegmentSizes {
            index,
            file_size,
            memory_size,
        });
    }
    if align > 1 && (!align.is_power_of_two() || vaddr % align != offset % align) {
        return Err(ElfError::MisalignedSegment {
            index,
            vaddr,
            offset,
            align,
        });
    }
    Ok(())
}

fn contains(segment: &Segment, address: u64) -> bool {
    address >= segment.vaddr && address < segment.vaddr + segment.bytes.len() as u64
}

fn slice(bytes: &[u8], offset: usize, length: usize) -> Result<&[u8], ElfError> {
    let end = offset.checked_add(length).ok_or(ElfError::BadHeader {
        field: "offset+length",
    })?;
    bytes.get(offset..end).ok_or(ElfError::Truncated {
        offset,
        needed: length,
        have: bytes.len().saturating_sub(offset),
    })
}

fn u16_at(bytes: &[u8], offset: usize) -> Result<u16, ElfError> {
    let slice = slice(bytes, offset, 2)?;
    Ok(u16::from_le_bytes(slice.try_into().expect("2 bytes")))
}

fn u64_at(bytes: &[u8], offset: usize) -> Result<u64, ElfError> {
    let slice = slice(bytes, offset, 8)?;
    Ok(u64::from_le_bytes(slice.try_into().expect("8 bytes")))
}

fn strings_section(
    bytes: &[u8],
    shoff: usize,
    shentsize: usize,
    shnum: usize,
    index: usize,
) -> Result<&[u8], ElfError> {
    if index >= shnum {
        return Err(ElfError::BadHeader { field: "sh_link" });
    }
    let base = shoff
        .checked_add(index * shentsize)
        .ok_or(ElfError::BadHeader { field: "e_shoff" })?;
    let header = slice(bytes, base, 64)?;
    let offset = u64::from_le_bytes(header[24..32].try_into().expect("8 bytes")) as usize;
    let size = u64::from_le_bytes(header[32..40].try_into().expect("8 bytes")) as usize;
    slice(bytes, offset, size)
}

fn string_at(strings: &[u8], offset: usize) -> Option<String> {
    let tail = strings.get(offset..)?;
    let end = tail.iter().position(|byte| *byte == 0)?;
    String::from_utf8(tail[..end].to_vec()).ok()
}
