use super::*;

#[test]
fn visual_resampling_preserves_endpoints_and_every_log_band() {
    let ramp = std::array::from_fn(|index| index as f32 / 23.);
    let bins = visual_bins(&ramp);
    assert_eq!(bins.len(), 32);
    for (index, sample) in bins.iter().enumerate() {
        assert!((sample - index as f32 / 31.).abs() < 1e-6);
    }
    for band in 0..DISPLAY_BANDS {
        let mut input = [0.; DISPLAY_BANDS];
        input[band] = 1.;
        let mapped = visual_bins(&input);
        assert!(mapped.iter().any(|sample| *sample > 0.5));
        assert!(mapped.iter().filter(|sample| **sample != 0.).count() <= 3);
    }
    assert_eq!(visual_bins(&[f32::NAN; 24]), [0.; 32]);
    assert_eq!(visual_bins(&[0.; 24]), [0.; 32]);
    assert_eq!(visual_bins(&[2.; 24]), [1.; 32]);
}

fn immediate() -> Config {
    Config {
        channels: 1,
        attack_ms: 0.0,
        release_ms: 0.0,
        ..Config::default()
    }
}

fn tone(config: Config, hz: f64, amplitude: f64, phase: f64) -> Vec<f32> {
    (0..config.fft_size)
        .flat_map(|i| {
            let value = (amplitude
                * (TAU * hz * i as f64 / f64::from(config.sample_rate) + phase).sin())
                as f32;
            std::iter::repeat_n(value, usize::from(config.channels))
        })
        .collect()
}

fn read(config: Config, input: &[f32]) -> Vec<Band> {
    let mut analyzer = Analyzer::new(config).unwrap();
    analyzer.push_interleaved(input).unwrap();
    analyzer.update().to_vec()
}

fn strongest(bands: &[Band]) -> Band {
    *bands
        .iter()
        .max_by(|a, b| a.amplitude.total_cmp(&b.amplitude))
        .unwrap()
}

fn assert_zero(bands: &[Band], floor: f32) {
    for band in bands {
        assert_eq!(
            (band.amplitude, band.dbfs, band.level, band.peak_hz),
            (0.0, floor, 0.0, None)
        );
    }
}

fn assert_finite(bands: &[Band], floor: f32) {
    for band in bands {
        assert!(band.amplitude.is_finite() && (0.0..=1.0).contains(&band.amplitude));
        assert!(band.dbfs.is_finite() && (floor..=0.0).contains(&band.dbfs));
        assert!(band.level.is_finite() && (0.0..=1.0).contains(&band.level));
        if let Some(hz) = band.peak_hz {
            assert!((band.low_hz..=band.high_hz).contains(&hz));
        }
    }
}

#[test]
fn starts_empty_and_read_only_observations_do_not_advance() {
    let mut a = Analyzer::new(Config::default()).unwrap();
    assert_eq!(a.state(), State::Running);
    assert!(!a.is_ready());
    assert_eq!(a.buffered_frames(), 0);
    assert_zero(a.bands(), -80.0);
    assert_zero(a.update(), -80.0);
    assert_eq!(a.push_interleaved(&[]), Ok(PushReport::default()));
    assert!(!a.is_ready());
}

#[test]
fn common_rates_and_all_channel_counts_have_valid_disjoint_bands() {
    for rate in [
        8_000, 11_025, 16_000, 22_050, 32_000, 44_100, 48_000, 88_200, 96_000, 176_400, 192_000,
    ] {
        for channels in 1..=8 {
            let c = Config {
                sample_rate: rate,
                channels,
                ..immediate()
            };
            let mut a = Analyzer::new(c).unwrap();
            for band in a.bands() {
                assert!(band.first_bin >= 1 && band.end_bin > band.first_bin);
                assert!(band.high_hz <= rate as f32 / 2.0);
            }
            for pair in a.bands().windows(2) {
                assert_eq!(pair[0].end_bin, pair[1].first_bin);
            }
            let input = tone(c, rate as f64 * 64.0 / c.fft_size as f64, 0.5, 0.2);
            a.push_interleaved(&input).unwrap();
            let peak = strongest(a.update());
            assert!(
                (peak.amplitude - 0.5).abs() < 2e-6,
                "rate={rate}, channels={channels}: {peak:?}"
            );
            assert_finite(a.bands(), c.floor_db);
        }
    }
}

#[test]
fn every_supported_fft_size_analyzes_the_same_exact_bin_amplitude() {
    for n in [256, 512, 1024, 2048, 4096, 8192] {
        let c = Config {
            fft_size: n,
            ..immediate()
        };
        let hz = 16.0 * f64::from(c.sample_rate) / n as f64;
        let peak = strongest(&read(c, &tone(c, hz, 0.3, 1.1)));
        assert!((peak.amplitude - 0.3).abs() < 2e-6, "N={n}: {peak:?}");
    }
}

#[test]
fn bin_centered_tones_match_calibrated_amplitude_and_db_across_phases() {
    let c = immediate();
    let mut max_amp_error = 0.0_f32;
    let mut max_db_error = 0.0_f32;
    for bin in [8, 64, 256, 1024] {
        let hz = bin as f64 * f64::from(c.sample_rate) / c.fft_size as f64;
        for amplitude in [0.01_f64, 0.25, 0.5, 1.0] {
            for phase in [0.0, 0.4, 1.7, 3.0] {
                let peak = strongest(&read(c, &tone(c, hz, amplitude, phase)));
                let amp_error = (peak.amplitude - amplitude as f32).abs();
                let db_error = (peak.dbfs - (20.0 * amplitude.log10()) as f32).abs();
                max_amp_error = max_amp_error.max(amp_error);
                max_db_error = max_db_error.max(db_error);
                assert!(amp_error < 2e-6);
                assert!(db_error < 0.001);
                assert_eq!(peak.peak_hz, Some(hz as f32));
            }
        }
    }
    println!(
        "BENCH exact_bin: max_amplitude_error={max_amp_error:.9}, max_db_error={max_db_error:.9}"
    );
}

#[test]
fn off_bin_1000_hz_is_within_half_bin_and_hann_scalloping_bound() {
    let mut max_hz_error = 0.0_f32;
    let mut max_db_loss = 0.0_f32;
    for rate in [8_000, 44_100, 48_000, 96_000, 192_000] {
        let c = Config {
            sample_rate: rate,
            ..immediate()
        };
        let peak = strongest(&read(c, &tone(c, 1000.0, 0.5, 0.3)));
        let hz_error = (peak.peak_hz.unwrap() - 1000.0).abs();
        let loss = (peak.dbfs - (20.0 * 0.5_f32.log10())).abs();
        assert!(hz_error <= rate as f32 / c.fft_size as f32 / 2.0 + 0.001);
        assert!(loss < 1.5, "rate={rate}: {peak:?}");
        max_hz_error = max_hz_error.max(hz_error);
        max_db_loss = max_db_loss.max(loss);
    }
    println!("BENCH off_bin_1000: max_hz_error={max_hz_error:.6}, max_db_loss={max_db_loss:.6}");
}

#[test]
fn half_bin_tone_respects_the_worst_case_hann_loss() {
    let c = immediate();
    let hz = 85.5 * f64::from(c.sample_rate) / c.fft_size as f64;
    let mut max_loss = 0.0_f32;
    for phase in [0.0, 0.7, 1.5, 2.9] {
        let peak = strongest(&read(c, &tone(c, hz, 0.5, phase)));
        let loss = 20.0 * 0.5_f32.log10() - peak.dbfs;
        assert!(
            (peak.peak_hz.unwrap() - hz as f32).abs()
                <= c.sample_rate as f32 / c.fft_size as f32 / 2.0 + 0.001
        );
        assert!((1.42..1.43).contains(&loss));
        max_loss = max_loss.max(loss);
    }
    println!("BENCH half_bin: max_db_loss={max_loss:.6}");
}

#[test]
fn separated_dual_tones_keep_both_frequencies_and_relative_amplitudes() {
    let c = immediate();
    let low = tone(c, 750.0, 0.5, 0.2);
    let high = tone(c, 3000.0, 0.25, 0.7);
    let input: Vec<_> = low.iter().zip(high).map(|(a, b)| a + b).collect();
    let bands = read(c, &input);
    let a = bands.iter().find(|b| b.peak_hz == Some(750.0)).unwrap();
    let b = bands.iter().find(|b| b.peak_hz == Some(3000.0)).unwrap();
    assert!((a.amplitude - 0.5).abs() < 2e-6);
    assert!((b.amplitude - 0.25).abs() < 2e-6);
    assert!((b.dbfs - a.dbfs + 6.0206).abs() < 0.001);
    assert_ne!(a.first_bin, b.first_bin);
    println!(
        "BENCH dual_750_3000: amplitudes={:.9},{:.9}, delta_db={:.9}",
        a.amplitude,
        b.amplitude,
        b.dbfs - a.dbfs
    );
}

#[test]
fn silence_is_exactly_zero_in_all_channels() {
    for channels in [1, 2, 6, 8] {
        let c = Config {
            channels,
            ..immediate()
        };
        assert_zero(
            &read(c, &vec![0.0; c.fft_size * usize::from(channels)]),
            c.floor_db,
        );
    }
}

#[test]
fn silence_after_sound_has_zero_raw_energy_and_settles_without_a_gain_floor() {
    let c = Config {
        release_ms: 80.0,
        ..immediate()
    };
    let mut a = Analyzer::new(c).unwrap();
    a.push_interleaved(&tone(c, 750.0, 0.5, 0.0)).unwrap();
    let before = strongest(a.update()).level;
    assert!(before > 0.9);
    let zero = vec![0.0; c.fft_size];
    a.push_interleaved(&zero).unwrap();
    a.update();
    assert!(a
        .bands()
        .iter()
        .all(|b| b.amplitude == 0.0 && b.dbfs == c.floor_db));
    let mut last = before;
    for _ in 0..16 {
        a.push_interleaved(&zero).unwrap();
        a.update();
        let level = a.bands().iter().map(|b| b.level).fold(0.0, f32::max);
        assert!(level < last);
        last = level;
    }
    assert!(last < 1e-6);
}

#[test]
fn constant_dc_is_removed_even_at_full_scale() {
    let c = Config {
        min_hz: 0.1,
        ..immediate()
    };
    for value in [-1.0, -0.25, 0.5, 1.0] {
        assert_zero(&read(c, &vec![value; c.fft_size]), c.floor_db);
    }
}

#[test]
fn stereo_in_phase_and_antiphase_have_identical_power() {
    let c = Config {
        channels: 2,
        ..immediate()
    };
    let in_phase = tone(c, 750.0, 0.5, 0.0);
    let mut anti_phase = in_phase.clone();
    for frame in anti_phase.chunks_exact_mut(2) {
        frame[1] = -frame[0];
    }
    assert_eq!(read(c, &in_phase), read(c, &anti_phase));
    assert!((strongest(&read(c, &anti_phase)).amplitude - 0.5).abs() < 2e-6);
}

#[test]
fn independent_left_right_tones_keep_equal_mean_channel_power() {
    let c = Config {
        channels: 2,
        ..immediate()
    };
    let left = tone(immediate(), 750.0, 0.5, 0.0);
    let right = tone(immediate(), 3000.0, 0.5, 0.0);
    let input: Vec<_> = left.iter().zip(right).flat_map(|(&a, b)| [a, b]).collect();
    let bands = read(c, &input);
    for hz in [750.0, 3000.0] {
        let band = bands.iter().find(|b| b.peak_hz == Some(hz)).unwrap();
        assert!((band.amplitude - 0.5 / 2.0_f32.sqrt()).abs() < 2e-6);
    }
}

#[test]
fn every_channel_including_last_of_eight_contributes() {
    let c = Config {
        channels: 8,
        ..immediate()
    };
    let mono = tone(immediate(), 750.0, 0.8, 0.0);
    for active in 0..8 {
        let mut input = vec![0.0; c.fft_size * 8];
        for (i, value) in mono.iter().enumerate() {
            input[i * 8 + active] = *value;
        }
        let peak = strongest(&read(c, &input));
        assert!((peak.amplitude - 0.8 / 8.0_f32.sqrt()).abs() < 2e-6);
    }
}

#[test]
fn nyquist_is_included_without_doubled_amplitude() {
    let c = Config {
        max_hz: 100_000.0,
        ..immediate()
    };
    let input: Vec<_> = (0..c.fft_size)
        .map(|i| if i % 2 == 0 { 0.5 } else { -0.5 })
        .collect();
    let bands = read(c, &input);
    assert_eq!(bands.last().unwrap().end_bin, c.fft_size / 2 + 1);
    let nyquist = bands.last().unwrap();
    assert!((nyquist.amplitude - 0.5).abs() < 2e-6);
    assert_eq!(nyquist.peak_hz, Some(c.sample_rate as f32 / 2.0));
}

#[test]
fn non_finite_and_clipped_samples_have_precise_counts_and_recover() {
    let c = immediate();
    let mut a = Analyzer::new(c).unwrap();
    let mut input = vec![0.0; c.fft_size];
    input[..7].copy_from_slice(&[
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        2.0,
        -2.0,
        f32::MAX,
        -1.0,
    ]);
    let report = a.push_interleaved(&input).unwrap();
    assert_eq!((report.non_finite_samples, report.clipped_samples), (3, 3));
    assert_finite(a.update(), c.floor_db);
    a.push_interleaved(&tone(c, 750.0, 0.5, 0.0)).unwrap();
    assert!((strongest(a.update()).amplitude - 0.5).abs() < 2e-6);
}

#[test]
fn all_non_finite_input_becomes_exact_silence() {
    let c = immediate();
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut a = Analyzer::new(c).unwrap();
        assert_eq!(
            a.push_interleaved(&vec![value; c.fft_size])
                .unwrap()
                .non_finite_samples,
            c.fft_size
        );
        assert_zero(a.update(), c.floor_db);
    }
}

#[test]
fn clipping_matches_explicitly_sanitized_pcm() {
    let c = immediate();
    let input: Vec<_> = tone(c, 750.0, 1.0, 0.0)
        .into_iter()
        .map(|v| v * 8.0)
        .collect();
    let clean: Vec<_> = input.iter().map(|v| v.clamp(-1.0, 1.0)).collect();
    let output = read(c, &input);
    assert_eq!(output, read(c, &clean));
    assert_finite(&output, c.floor_db);
}

#[test]
fn sub_floor_tone_does_not_create_a_visible_or_adaptively_amplified_bar() {
    let c = immediate();
    let bands = read(c, &tone(c, 750.0, 1e-6, 0.0));
    assert!(bands
        .iter()
        .all(|b| b.level == 0.0 && b.dbfs == c.floor_db && b.peak_hz.is_none()));
}

#[test]
fn irregular_frame_aligned_packets_equal_one_full_packet() {
    let c = Config {
        channels: 6,
        ..immediate()
    };
    let input = tone(c, 750.0, 0.5, 0.2);
    let expected = read(c, &input);
    let mut a = Analyzer::new(c).unwrap();
    for packet in input.chunks(37 * 6) {
        a.push_interleaved(packet).unwrap();
        if !a.is_ready() {
            assert_zero(a.update(), c.floor_db);
        }
    }
    assert_eq!(a.update(), expected);
}

#[test]
fn warmup_requires_a_complete_window() {
    let c = immediate();
    let input = tone(c, 750.0, 0.5, 0.0);
    let mut a = Analyzer::new(c).unwrap();
    a.push_interleaved(&input[..c.fft_size - 1]).unwrap();
    assert!(!a.is_ready());
    assert_zero(a.update(), c.floor_db);
    a.push_interleaved(&input[c.fft_size - 1..]).unwrap();
    assert!(a.is_ready());
    assert!((strongest(a.update()).amplitude - 0.5).abs() < 2e-6);
}

#[test]
fn latest_window_wins_after_ring_wrap_and_packet_overflow() {
    let c = immediate();
    let mut a = Analyzer::new(c).unwrap();
    let first = tone(c, 750.0, 0.5, 0.0);
    a.push_interleaved(&first[..137]).unwrap();
    let mut huge = vec![0.0; MAX_INPUT_FRAMES - c.fft_size];
    let latest = tone(c, 3000.0, 0.25, 0.0);
    huge.extend_from_slice(&latest);
    let report = a.push_interleaved(&huge).unwrap();
    assert_eq!(
        report.overwritten_frames,
        137 + MAX_INPUT_FRAMES - c.fft_size
    );
    assert_eq!(a.buffered_frames(), c.fft_size);
    assert_eq!(a.update(), read(c, &latest));
}

#[test]
fn malformed_or_oversized_packets_leave_history_and_display_unchanged() {
    let c = Config {
        channels: 2,
        ..immediate()
    };
    let mut a = Analyzer::new(c).unwrap();
    a.push_interleaved(&tone(c, 750.0, 0.5, 0.0)).unwrap();
    let before = a.update().to_vec();
    assert_eq!(a.push_interleaved(&[0.1]), Err(Error::IncompleteFrame));
    assert_eq!(
        a.push_interleaved(&vec![0.0; (MAX_INPUT_FRAMES + 1) * 2]),
        Err(Error::PacketTooLarge)
    );
    assert_eq!(a.buffered_frames(), c.fft_size);
    assert_eq!(a.update(), before);
    a.push_interleaved(&vec![0.0; c.fft_size * 2]).unwrap();
    assert_zero(a.update(), c.floor_db);
}

#[test]
fn repeated_update_without_frames_is_idempotent_and_empty_input_does_not_age_it() {
    let c = Config::default();
    let mut a = Analyzer::new(c).unwrap();
    a.push_interleaved(&tone(c, 750.0, 0.5, 0.0)).unwrap();
    let before = a.update().to_vec();
    for _ in 0..100 {
        a.push_interleaved(&[]).unwrap();
        assert_eq!(a.update(), before);
    }
}

#[test]
fn envelope_uses_elapsed_audio_time_and_has_a_known_time_constant() {
    let c = Config {
        attack_ms: 100.0,
        ..immediate()
    };
    let mut a = Analyzer::new(c).unwrap();
    let input = tone(c, 750.0, 0.5, 0.0);
    a.push_interleaved(&input).unwrap();
    let band = strongest(a.update());
    let target = (band.dbfs - c.floor_db) / -c.floor_db;
    let alpha = 1.0 - (-(c.fft_size as f64 / c.sample_rate as f64) / 0.1).exp();
    assert!((f64::from(band.level) - f64::from(target) * alpha).abs() < 2e-6);
    let first = band.level;
    a.push_interleaved(&input).unwrap();
    let second = strongest(a.update()).level;
    assert!((f64::from(second) - f64::from(target) * (1.0 - (1.0 - alpha).powi(2))).abs() < 2e-6);
    assert!(second > first && second < target);
}

#[test]
fn pause_erases_partial_and_complete_audio_then_resume_needs_fresh_window() {
    let c = immediate();
    let mut a = Analyzer::new(c).unwrap();
    a.push_interleaved(&tone(c, 750.0, 0.5, 0.0)).unwrap();
    a.update();
    a.pause();
    a.pause();
    assert_eq!(a.state(), State::Paused);
    assert_eq!(a.buffered_frames(), 0);
    assert_zero(a.update(), c.floor_db);
    assert_eq!(a.push_interleaved(&[0.5]), Err(Error::Paused));
    assert!(a.ring.iter().all(|v| *v == 0.0));
    assert!(a.work.iter().all(|v| v.re == 0.0 && v.im == 0.0));
    assert!(a.powers.iter().all(|v| *v == 0.0));
    a.resume().unwrap();
    a.push_interleaved(&vec![0.0; c.fft_size - 1]).unwrap();
    assert!(!a.is_ready());
    assert_zero(a.update(), c.floor_db);
    a.push_interleaved(&[0.0]).unwrap();
    assert!(a.is_ready());
    assert_zero(a.update(), c.floor_db);
    a.pause();
    a.resume().unwrap();
    a.push_interleaved(&tone(c, 3000.0, 0.25, 0.0)).unwrap();
    assert_eq!(strongest(a.update()).peak_hz, Some(3000.0));
}

#[test]
fn close_is_permanent_idempotent_and_releases_audio_buffers() {
    let c = immediate();
    let mut a = Analyzer::new(c).unwrap();
    a.push_interleaved(&tone(c, 750.0, 0.5, 0.0)).unwrap();
    a.update();
    a.close();
    a.close();
    a.pause();
    assert_eq!(a.state(), State::Closed);
    assert_eq!(a.resume(), Err(Error::Closed));
    assert_eq!(a.push_interleaved(&[0.1]), Err(Error::Closed));
    assert!(!a.is_ready());
    assert_eq!(a.buffered_frames(), 0);
    assert_zero(a.update(), c.floor_db);
    assert_eq!(
        (a.ring.capacity(), a.work.capacity(), a.powers.capacity()),
        (0, 0, 0)
    );
}

#[test]
fn hot_path_capacity_and_addresses_stay_bounded_under_a_long_stream() {
    let c = Config {
        channels: 8,
        fft_size: 8192,
        band_count: 128,
        ..immediate()
    };
    let mut a = Analyzer::new(c).unwrap();
    let pointers = (
        a.ring.as_ptr(),
        a.work.as_ptr(),
        a.powers.as_ptr(),
        a.bands.as_ptr(),
    );
    let lengths = (a.ring.len(), a.work.len(), a.powers.len(), a.bands.len());
    let input = tone(c, 750.0, 0.5, 0.0);
    for _ in 0..24 {
        a.push_interleaved(&input).unwrap();
        assert_eq!(a.buffered_frames(), c.fft_size);
        assert_finite(a.update(), c.floor_db);
        assert_eq!(
            pointers,
            (
                a.ring.as_ptr(),
                a.work.as_ptr(),
                a.powers.as_ptr(),
                a.bands.as_ptr()
            )
        );
        assert_eq!(
            lengths,
            (a.ring.len(), a.work.len(), a.powers.len(), a.bands.len())
        );
    }
    let bytes = a.ring.capacity() * size_of::<f32>()
        + a.window.capacity() * size_of::<f64>()
        + a.reversed.capacity() * size_of::<usize>()
        + a.twiddles.capacity() * size_of::<Complex>()
        + a.work.capacity() * size_of::<Complex>()
        + a.powers.capacity() * size_of::<f64>()
        + a.bands.capacity() * size_of::<Band>();
    assert!(bytes < 640 * 1024);
    println!(
        "BENCH bounded_buffers: bytes={bytes}, pcm_bytes={}, stream_frames={}",
        a.ring.capacity() * size_of::<f32>(),
        c.fft_size * 24
    );
}

#[test]
fn radix_fft_matches_independent_quadratic_dft_not_a_second_fft() {
    let c = Config {
        sample_rate: 8192,
        fft_size: 256,
        band_count: 128,
        min_hz: 32.0,
        max_hz: 4096.0,
        floor_db: -160.0,
        ..immediate()
    };
    let input: Vec<_> = (0..c.fft_size)
        .map(|i| {
            // Nonperiodic, asymmetric deterministic data with DC and mixed tones.
            (0.17
                + 0.25 * (i as f64 * 0.37).sin()
                + (((i * 37 + 11) % 101) as f64 / 101.0 - 0.5) * 0.3) as f32
        })
        .collect();
    let bands = read(c, &input);
    let mean = input.iter().map(|&v| f64::from(v)).sum::<f64>() / c.fft_size as f64;
    let mut max_error = 0.0_f64;
    for (j, band) in bands.iter().enumerate() {
        let k = j + 1;
        assert_eq!((band.first_bin, band.end_bin), (k, k + 1));
        let mut re = 0.0;
        let mut im = 0.0;
        for (i, &sample) in input.iter().enumerate() {
            let angle = TAU * i as f64 / c.fft_size as f64;
            let windowed = (f64::from(sample) - mean) * (0.5 - 0.5 * angle.cos());
            re += windowed * (angle * k as f64).cos();
            im -= windowed * (angle * k as f64).sin();
        }
        let factor = if k == c.fft_size / 2 { 1.0 } else { 2.0 };
        let expected = re.hypot(im) * factor / (c.fft_size as f64 / 2.0);
        let error = (f64::from(band.amplitude) - expected).abs();
        max_error = max_error.max(error);
        assert!(
            error < 2e-7,
            "bin={k}: actual={}, expected={expected}",
            band.amplitude
        );
    }
    println!("BENCH dft_256_all_128_bins: max_amplitude_error={max_error:.12}");
}

#[test]
fn invalid_configs_are_rejected_before_allocating_a_plan() {
    let d = immediate();
    for c in [
        Config {
            sample_rate: 0,
            ..d
        },
        Config {
            sample_rate: 7999,
            ..d
        },
        Config {
            sample_rate: 192001,
            ..d
        },
        Config {
            sample_rate: u32::MAX,
            ..d
        },
    ] {
        assert_eq!(Analyzer::new(c).unwrap_err(), Error::SampleRate);
    }
    for channels in [0, 9, u16::MAX] {
        assert_eq!(
            Analyzer::new(Config { channels, ..d }).unwrap_err(),
            Error::Channels
        );
    }
    for fft_size in [0, 1, 128, 255, 257, 16384, usize::MAX] {
        assert_eq!(
            Analyzer::new(Config { fft_size, ..d }).unwrap_err(),
            Error::FftSize
        );
    }
    for band_count in [0, 129, usize::MAX] {
        assert_eq!(
            Analyzer::new(Config { band_count, ..d }).unwrap_err(),
            Error::BandCount
        );
    }
}

#[test]
fn non_finite_config_and_impossible_frequency_ranges_are_errors() {
    let d = immediate();
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for c in [Config { min_hz: value, ..d }, Config { max_hz: value, ..d }] {
            assert_eq!(Analyzer::new(c).unwrap_err(), Error::FrequencyRange);
        }
        assert_eq!(
            Analyzer::new(Config {
                floor_db: value,
                ..d
            })
            .unwrap_err(),
            Error::DisplayRange
        );
        for c in [
            Config {
                attack_ms: value,
                ..d
            },
            Config {
                release_ms: value,
                ..d
            },
        ] {
            assert_eq!(Analyzer::new(c).unwrap_err(), Error::Smoothing);
        }
    }
    for c in [
        Config { min_hz: 0.0, ..d },
        Config { min_hz: -1.0, ..d },
        Config {
            min_hz: 24_000.0,
            max_hz: 30_000.0,
            ..d
        },
        Config {
            min_hz: 1000.0,
            max_hz: 1000.0,
            ..d
        },
    ] {
        assert_eq!(Analyzer::new(c).unwrap_err(), Error::FrequencyRange);
    }
    assert_eq!(
        Analyzer::new(Config {
            min_hz: 1000.0,
            max_hz: 1001.0,
            ..d
        })
        .unwrap_err(),
        Error::InsufficientBins
    );
    for floor_db in [-161.0, -19.0, 0.0] {
        assert_eq!(
            Analyzer::new(Config { floor_db, ..d }).unwrap_err(),
            Error::DisplayRange
        );
    }
    for time in [-1.0, 10001.0] {
        assert_eq!(
            Analyzer::new(Config {
                attack_ms: time,
                ..d
            })
            .unwrap_err(),
            Error::Smoothing
        );
        assert_eq!(
            Analyzer::new(Config {
                release_ms: time,
                ..d
            })
            .unwrap_err(),
            Error::Smoothing
        );
    }
}

#[test]
fn smallest_and_largest_legal_frequency_plans_cover_every_bin_once() {
    for (n, count) in [(256, 1), (256, 128), (8192, 128)] {
        let c = Config {
            fft_size: n,
            band_count: count,
            min_hz: 0.001,
            max_hz: f32::MAX,
            ..immediate()
        };
        let a = Analyzer::new(c).unwrap();
        let bins: Vec<_> = a
            .bands()
            .iter()
            .flat_map(|b| b.first_bin..b.end_bin)
            .collect();
        assert_eq!(bins, (1..=n / 2).collect::<Vec<_>>());
        assert!(a.bands().iter().all(|b| b.first_bin < b.end_bin));
    }
}

#[test]
fn diagnostics_do_not_dump_pcm_or_scratch() {
    let mut a = Analyzer::new(immediate()).unwrap();
    a.push_interleaved(&[0.12345679]).unwrap();
    let text = format!("{a:?}");
    assert!(!text.contains("0.12345679"));
    assert!(!text.contains("ring") && !text.contains("work"));
    assert!(text.contains("buffered_frames: 1"));
}
