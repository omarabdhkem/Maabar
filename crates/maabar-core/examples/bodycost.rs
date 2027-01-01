//! What the loader's body list costs to build, and what the walk seeds it from.
//!
//! A measurement, not part of the product: `Image::function_bodies` is the whole path the
//! loader takes - the symbol table, the engine's code map, then the walk from the entry
//! point and the image's own pointers - and this prints the seeds, the bodies and the
//! milliseconds it took, so a change to the walk is judged by a number on the image it was
//! measured on rather than by how it felt.
use std::path::PathBuf;
use std::time::Instant;

use maabar_core::Image;

fn main() {
    let path = PathBuf::from(std::env::args().nth(1).expect("usage: bodycost <image>"));
    let bytes = std::fs::read(&path).expect("the image reads");
    let image = Image::parse(&bytes).expect("the image parses");
    let seeds = maabar_core::discover::pointer_seeds(&image.segments).len();
    let started = Instant::now();
    let bodies = image.function_bodies().expect("the bodies are read");
    let elapsed = started.elapsed();
    let words: usize = bodies.iter().map(|body| body.bytes.len()).sum::<usize>() / 4;
    println!(
        "seeds {seeds} | bodies {} | words {words} | map build {} ms",
        bodies.len(),
        elapsed.as_millis()
    );
}
