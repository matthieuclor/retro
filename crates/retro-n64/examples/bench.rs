use std::time::Instant;

use retro_n64::{Console, RamSize, Rom};

const DEFAULT_FIELDS: usize = 600;
const DEFAULT_WINDOW: usize = 150;
const FNV_OFFSET: u32 = 0x811C_9DC5;
const FNV_PRIME: u32 = 0x0100_0193;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args().skip(1);
    let path = arguments
        .next()
        .ok_or("usage: bench <rom> [fields] [window] [thread]")?;
    let fields = arguments
        .next()
        .map_or(Ok(DEFAULT_FIELDS), |value| value.parse())?;
    let window = arguments
        .next()
        .map_or(Ok(DEFAULT_WINDOW), |value| value.parse())?;
    let rom = Rom::parse(&std::fs::read(&path)?)?;
    let mut console = Console::new(&rom, RamSize::Expanded);
    if arguments.next().as_deref() == Some("thread") {
        console.spawn_rdp();
    }
    println!("{:>6} {:>9} {:>10}", "field", "ms/field", "hash");
    let start = Instant::now();
    for first in (0..fields).step_by(window) {
        let count = window.min(fields - first);
        let timer = Instant::now();
        for _ in 0..count {
            console.run_frame();
        }
        let milliseconds = timer.elapsed().as_secs_f64() * 1000.0 / count as f64;
        let hash = console.frame().map_or(0, |frame| fnv(&frame.pixels));
        println!("{:>6} {milliseconds:>9.2} {hash:>10x}", first + count);
    }
    let total = start.elapsed().as_secs_f64();
    println!(
        "total {fields} fields in {total:.2} s, {:.2} ms/field",
        total * 1000.0 / fields as f64
    );
    Ok(())
}

fn fnv(bytes: &[u8]) -> u32 {
    bytes.iter().fold(FNV_OFFSET, |hash, &byte| {
        (hash ^ u32::from(byte)).wrapping_mul(FNV_PRIME)
    })
}
