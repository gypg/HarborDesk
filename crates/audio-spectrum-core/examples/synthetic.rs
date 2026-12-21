//! An offline console probe: only generated PCM in RAM, no audio output.
use harbor_audio_spectrum_core::{Analyzer, Config, State};
use std::f64::consts::TAU;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = Config {
        channels: 2,
        attack_ms: 0.0,
        release_ms: 0.0,
        ..Config::default()
    };
    let mut analyzer = Analyzer::new(config)?;
    let input: Vec<f32> = (0..config.fft_size)
        .flat_map(|i| {
            let t = i as f64 / f64::from(config.sample_rate);
            let v = (0.5 * (TAU * 750.0 * t).sin() + 0.25 * (TAU * 3000.0 * t).sin()) as f32;
            // Antiphase stereo must retain the same visible energy.
            [v, -v]
        })
        .collect();
    let report = analyzer.push_interleaved(&input)?;
    assert_eq!((report.clipped_samples, report.non_finite_samples), (0, 0));
    let mut peaks = Vec::new();
    for band in analyzer.update() {
        if band.amplitude > 0.1 {
            peaks.push(band.peak_hz.unwrap());
            println!(
                "peak_hz={:.3} amplitude={:.6} dbfs={:.6} level={:.6}",
                band.peak_hz.unwrap(),
                band.amplitude,
                band.dbfs,
                band.level
            );
        }
    }
    assert_eq!(peaks, [750.0, 3000.0]);
    analyzer.pause();
    assert!(analyzer
        .bands()
        .iter()
        .all(|b| b.amplitude == 0.0 && b.level == 0.0));
    analyzer.resume()?;
    assert!(!analyzer.is_ready());
    analyzer.close();
    assert_eq!(analyzer.state(), State::Closed);
    println!("PASS synthetic PCM spectrum: two tones, antiphase stereo, pause/resume/close");
    Ok(())
}
