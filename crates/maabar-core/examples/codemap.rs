//! How many bodies the engine's code map finds in an image, and from where.
//!
//! A measurement, not part of the product: `code_map_for` takes the symbol table
//! and then the FDE starts, so this prints both counts beside the map's own, which
//! is the number that says whether the seam is real for an image with no symbols.
use std::path::PathBuf;

use translation_core::guest::code_map::code_map_for;
use translation_core::guest::elf::LoadedLibrary;

fn main() {
    let path = PathBuf::from(std::env::args().nth(1).expect("usage: codemap <image>"));
    let library = match LoadedLibrary::load(&path) {
        Ok(library) => library,
        Err(error) => {
            println!("load refused: {error:?}");
            return;
        }
    };
    let symbols = library.symbols().map(|symbols| symbols.len());
    println!(
        "base {:#x} | fde ranges {} | symbols {}",
        library.base(),
        library.fde_ranges().len(),
        match symbols {
            Ok(count) => count.to_string(),
            Err(error) => format!("refused: {error:?}"),
        }
    );
    match code_map_for(&library) {
        Ok(map) => println!("bodies {}", map.addresses().count()),
        Err(error) => println!("map refused: {error:?}"),
    }
}
