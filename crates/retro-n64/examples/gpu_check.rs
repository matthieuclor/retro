use std::path::Path;

use retro_n64::Capture;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args().skip(1);
    let (Some(output), paths) = (arguments.next(), arguments.collect::<Vec<_>>()) else {
        return Err("usage: gpu_check <output directory> <capture>...".into());
    };
    std::fs::create_dir_all(&output)?;
    for path in paths {
        let capture = Capture::decode(&std::fs::read(&path)?)?;
        let (bytes, passes) = capture.gpu_check();
        let stem = Path::new(&path)
            .file_stem()
            .map_or_else(|| path.clone(), |stem| stem.to_string_lossy().into_owned());
        let target = Path::new(&output).join(format!("{stem}.gpu"));
        std::fs::write(&target, &bytes)?;
        std::fs::write(
            Path::new(&output).join(format!("{stem}.stream")),
            capture.stream(),
        )?;
        println!("{stem:<24} {passes:>5} batches {:>9} bytes", bytes.len());
    }
    Ok(())
}
