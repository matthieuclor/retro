use retro_n64::{Capture, Console, RamSize, Rom};

const FNV_OFFSET: u32 = 0x811C_9DC5;
const FNV_PRIME: u32 = 0x0100_0193;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args().skip(1);
    let usage = "usage: capture <rom> <skip> <fields> <output>";
    let path = arguments.next().ok_or(usage)?;
    let skip: usize = arguments.next().ok_or(usage)?.parse()?;
    let fields: usize = arguments.next().ok_or(usage)?.parse()?;
    let output = arguments.next().ok_or(usage)?;
    let rom = Rom::parse(&std::fs::read(&path)?)?;
    let mut console = Console::new(&rom, RamSize::Expanded);
    for _ in 0..skip {
        console.run_frame();
    }
    if !console.start_recording() {
        return Err("the RDP runs on its own thread".into());
    }
    let mut live = Vec::with_capacity(fields);
    for _ in 0..fields {
        console.run_frame();
        live.push(console.frame().map_or(0, |frame| fnv(&frame.pixels)));
    }
    let capture = console.stop_recording().ok_or("recording stopped")?;
    let bytes = capture.encode();
    std::fs::write(&output, &bytes)?;
    let decoded = Capture::decode(&std::fs::read(&output)?)?;
    let mut replayed = Vec::with_capacity(fields);
    decoded.replay(|frame| replayed.push(frame.map_or(0, |frame| fnv(&frame.pixels))));
    let matching = live
        .iter()
        .zip(&replayed)
        .filter(|(live, replayed)| live == replayed)
        .count();
    let first = live
        .iter()
        .zip(&replayed)
        .position(|(live, replayed)| live != replayed);
    println!(
        "{} fields, {} events, {:.1} MiB, replay matches {matching}/{}, first mismatch {first:?}",
        decoded.fields(),
        decoded.events.len(),
        bytes.len() as f64 / (1024.0 * 1024.0),
        live.len()
    );
    Ok(())
}

fn fnv(bytes: &[u8]) -> u32 {
    bytes.iter().fold(FNV_OFFSET, |hash, &byte| {
        (hash ^ u32::from(byte)).wrapping_mul(FNV_PRIME)
    })
}
