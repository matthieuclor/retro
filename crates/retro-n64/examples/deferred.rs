use std::time::Instant;

use retro_n64::{Capture, Frame};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let paths: Vec<String> = std::env::args().skip(1).collect();
    if paths.is_empty() {
        return Err("usage: deferred <capture>...".into());
    }
    println!(
        "{:<24} {:>7} {:>9} {:>9} {:>8} {:>8} {:>9} {:>9}",
        "capture", "fields", "batches", "draws", "states", "loads", "direct", "deferred"
    );
    for path in paths {
        let capture = Capture::decode(&std::fs::read(&path)?)?;
        let mut direct: Vec<Option<Frame>> = Vec::new();
        let timer = Instant::now();
        let expected = capture.replay(|frame| direct.push(frame));
        let direct_ms = timer.elapsed().as_secs_f64() * 1000.0;
        let mut deferred: Vec<Option<Frame>> = Vec::new();
        let timer = Instant::now();
        let (memory, batches) = capture.replay_deferred(|frame| deferred.push(frame));
        let deferred_ms = timer.elapsed().as_secs_f64() * 1000.0;
        let fields = capture.fields();
        let matching = direct
            .iter()
            .zip(&deferred)
            .filter(|(direct, deferred)| direct == deferred)
            .count();
        let name = std::path::Path::new(&path)
            .file_stem()
            .map_or_else(|| path.clone(), |stem| stem.to_string_lossy().into_owned());
        println!(
            "{name:<24} {matching:>3}/{fields:<3} {:>9.1} {:>9.0} {:>8.1} {:>8.1} {:>7.1}ms {:>7.1}ms {}",
            batches.count as f64 / fields as f64,
            batches.draws as f64 / fields as f64,
            batches.states as f64 / fields as f64,
            batches.loads as f64 / fields as f64,
            direct_ms / fields as f64,
            deferred_ms / fields as f64,
            if memory == expected {
                "memory ok"
            } else {
                "MEMORY DIFFERS"
            }
        );
    }
    Ok(())
}
