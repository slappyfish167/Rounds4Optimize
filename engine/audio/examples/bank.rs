//! Write every synthesized sound to `<dir>/<name>.wav` (default `audio_bank/`) to
//! listen to them, plus a summary table.
//!
//! cargo run --release -p ss_audio --example bank -- [dir]

fn main() -> std::io::Result<()> {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "audio_bank".into()));
    std::fs::create_dir_all(&dir)?;
    let t = std::time::Instant::now();
    let bank = ss_audio::Bank::generate();
    println!("generated {} sounds ({} KB) in {:.1} ms", bank.sounds.len(), bank.bytes() / 1024, t.elapsed().as_secs_f32() * 1e3);
    for id in ss_audio::SoundId::ALL {
        let s = bank.get(id);
        let stereo: Vec<f32> = s.samples.iter().flat_map(|&x| [x, x]).collect();
        ss_audio::write_wav(&dir.join(format!("{}.wav", id.name())), ss_audio::synth::SR, &stereo)?;
        let rms = (s.samples.iter().map(|x| x * x).sum::<f32>() / s.samples.len() as f32).sqrt();
        let dc = s.samples.iter().sum::<f32>() / s.samples.len() as f32;
        // Zero-crossing rate as a cheap brightness estimate.
        let zc = s.samples.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count() as f32 / s.seconds() / 2.0;
        println!("{:<12} {:>5.0} ms  rms {rms:.3}  dc {dc:+.4}  ~{zc:>5.0} Hz", id.name(), s.seconds() * 1e3);
    }
    println!("wrote {}", dir.display());
    Ok(())
}
