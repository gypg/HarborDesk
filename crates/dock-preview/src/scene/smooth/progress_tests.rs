use super::*;

#[test]
fn painted_fill_follows_intermediate_width_and_falls_back_to_current_percent() {
    let rail = Rail::card([0., 0., 232., 140.]);
    assert_eq!(rail.fill(0, None), 0.);
    assert_eq!(rail.fill(50, None), 100.);
    assert_eq!(rail.fill(150, None), 200.);
    assert_eq!(rail.fill(100, Some(43.25)), 43.25);
    assert_eq!(rail.fill(25, Some(210.)), 200.);
}

fn media(identity: u64) -> Option<(Surface, Source)> {
    Some((
        Surface::Compact,
        Source::Media {
            target: identity,
            provider: "Player".into(),
            origin: 0,
        },
    ))
}

fn settle(progress: &mut Progress, rate: f32) {
    for _ in 0..1200 {
        if !progress.step(1. / rate, false) {
            assert_eq!(progress.motion.value, progress.target_px);
            assert_eq!(progress.motion.velocity, 0.);
            return;
        }
    }
    panic!("progress did not settle");
}

#[test]
fn reversal_preserves_current_pixels_and_velocity_before_the_next_frame() {
    let mut progress = Progress::default();
    progress.retarget(media(7), Some(0), 200., false, false);
    assert!(progress.retarget(media(7), Some(100), 200., false, false));
    progress.step(1. / 60., false);
    let before = progress.motion;
    assert!(before.velocity > 0.);
    assert!(progress.retarget(media(7), Some(0), 200., false, false));
    assert_eq!(progress.motion.value, before.value);
    assert_eq!(progress.motion.velocity, before.velocity);
    progress.step(1. / 144., false);
    assert!(progress.motion.value > before.value);
    settle(&mut progress, 144.);
}

#[test]
fn rail_growth_and_dpi_interruptions_keep_pixels_not_the_old_ratio() {
    let mut progress = Progress::default();
    progress.retarget(media(7), Some(50), 100., false, false);
    assert!(progress.retarget(media(7), Some(50), 200., false, false));
    assert_eq!(progress.value_dip(96), Some(50.));
    progress.step(1. / 60., false);
    let before = progress.motion;
    assert!(progress.retarget(media(7), Some(50), 300., false, false));
    assert_eq!(progress.motion.value, before.value);
    assert_eq!(progress.motion.velocity, before.velocity);
    let pixels = progress.value_dip(144).unwrap() * 1.5;
    assert!((pixels - before.value).abs() < 0.0001);
    settle(&mut progress, 60.);
    assert_eq!(progress.value_dip(144), Some(100.));
}

#[test]
fn shrinking_the_rail_projects_visible_pixels_and_removes_outward_velocity() {
    let mut progress = Progress::default();
    progress.retarget(media(7), Some(100), 200., false, false);
    progress.retarget(media(7), Some(0), 200., false, false);
    progress.step(1. / 60., false);
    assert!(progress.motion.value > 40.);
    assert!(progress.retarget(media(7), Some(50), 40., false, false));
    assert_eq!(progress.motion.value, 40.);
    assert_eq!(progress.motion.velocity, 0.);
    settle(&mut progress, 60.);
    assert_eq!(progress.motion.value, 20.);
}

#[test]
fn a_new_track_starts_at_its_own_value_without_the_previous_tracks_tail() {
    let mut progress = Progress::default();
    progress.retarget(media(7), Some(0), 200., false, false);
    progress.retarget(media(7), Some(100), 200., false, false);
    progress.step(1. / 60., false);
    assert!(!progress.retarget(media(8), Some(50), 200., false, false));
    assert_eq!(progress.motion.value, 100.);
    assert_eq!(progress.motion.velocity, 0.);
    assert!(!progress.step(1. / 60., false));
}

#[test]
fn unknown_progress_is_absent_and_recovery_does_not_invent_a_zero_origin() {
    let mut progress = Progress::default();
    progress.retarget(media(7), Some(50), 200., false, false);
    assert!(!progress.retarget(media(7), None, 200., false, false));
    assert_eq!(progress.value_dip(96), None);
    assert!(!progress.step(1. / 60., false));
    assert!(!progress.retarget(media(7), Some(100), 200., false, false));
    assert_eq!(progress.value_dip(96), Some(200.));
    progress.retarget(media(7), Some(0), 200., false, false);
    assert_eq!(progress.value_dip(96), Some(200.));
    assert!(progress.moving());
}

#[test]
fn endpoint_policy_matrix_snaps_and_never_resumes_old_momentum() {
    for reduced in [false, true] {
        for contrast in [false, true] {
            for initial in [0, 50, 100] {
                for target in [0, 50, 100] {
                    let mut progress = Progress::default();
                    progress.retarget(media(7), Some(initial), 200., false, false);
                    progress.retarget(media(7), Some(100 - initial), 200., false, false);
                    progress.step(1. / 144., false);
                    let before = progress.motion;
                    let moving = progress.retarget(media(7), Some(target), 200., reduced, contrast);
                    if reduced || contrast {
                        assert!(!moving);
                        assert_eq!(progress.motion.value, 2. * f32::from(target));
                        assert_eq!(progress.motion.velocity, 0.);
                        assert!(!progress.retarget(media(7), Some(target), 200., false, false));
                    } else {
                        assert_eq!(progress.motion.value, before.value);
                        assert_eq!(progress.motion.velocity, before.velocity);
                        settle(&mut progress, 144.);
                    }
                }
            }
        }
    }
}

#[test]
fn a_zero_time_query_at_the_target_keeps_existing_velocity_active() {
    let mut progress = Progress::default();
    progress.retarget(media(7), Some(50), 100., false, false);
    progress.motion.velocity = 120.;
    assert!(progress.step(0., false));
    assert!(progress.step(-1., false));
    assert_eq!(progress.motion.value, 50.);
    assert_eq!(progress.motion.velocity, 120.);
    assert!(!progress.step(0., true));
    assert_eq!(progress.motion.velocity, 0.);
}

#[test]
fn source_kind_and_painted_surface_never_share_an_animation_tail() {
    let mut progress = Progress::default();
    for key in [
        media(7).unwrap(),
        (Surface::Compact, Source::Download(7)),
        (Surface::Card, Source::Download(7)),
        (Surface::Card, Source::Focus(25)),
        (Surface::Card, Source::Complete(25)),
    ] {
        assert!(!progress.retarget(Some(key.clone()), Some(50), 200., false, false));
        assert_eq!(progress.motion.value, 100.);
        progress.retarget(Some(key), Some(0), 200., false, false);
        progress.step(1. / 60., false);
        assert_ne!(progress.motion.velocity, 0.);
    }
}

#[test]
fn invalid_geometry_or_missing_source_disables_the_frame_request() {
    for width in [0., -1., f32::NAN, f32::INFINITY] {
        let mut progress = Progress::default();
        progress.retarget(media(7), Some(50), 100., false, false);
        assert!(!progress.retarget(media(7), Some(100), width, false, false));
        assert_eq!(progress.value_dip(96), None);
    }
    let mut progress = Progress::default();
    progress.retarget(media(7), Some(50), 100., false, false);
    assert!(!progress.retarget(None, Some(100), 100., false, false));
    assert_eq!(progress.value_dip(96), None);
}

#[test]
fn repeated_preparation_is_not_a_frame_request_and_final_frame_is_available() {
    for rate in [60., 144.] {
        let mut progress = Progress::default();
        progress.retarget(media(7), Some(0), 200., false, false);
        assert!(progress.retarget(media(7), Some(100), 200., false, false));
        settle(&mut progress, rate);
        assert_eq!(progress.value_dip(96), Some(200.));
        for _ in 0..100 {
            assert!(!progress.retarget(media(7), Some(100), 200., false, false));
            assert!(!progress.step(1. / rate, false));
        }
    }
}

#[test]
fn every_endpoint_transition_is_bounded_at_both_frame_rates() {
    for rate in [60., 144.] {
        for initial in [0, 50, 100] {
            for target in [0, 50, 100] {
                let mut progress = Progress::default();
                progress.retarget(media(7), Some(initial), 173., false, false);
                progress.retarget(media(7), Some(target), 173., false, false);
                for _ in 0..300 {
                    progress.step(1. / rate, false);
                    assert!((0. ..=173.).contains(&progress.motion.value));
                    assert!(progress.motion.velocity.is_finite());
                }
                assert_eq!(progress.motion.value, 173. * f32::from(target) / 100.);
                assert!(!progress.moving());
            }
        }
    }
}

#[test]
fn shared_rails_match_the_existing_compact_and_card_insets() {
    let compact = Rail::compact([10., 20., 210., 80.], false);
    assert_eq!(compact.left, 24.);
    assert_eq!(compact.top, 66.5);
    assert_eq!(compact.width, 172.);
    let vertical = Rail::compact([10., 20., 110., 180.], true);
    assert_eq!(vertical.left, 25.);
    assert_eq!(vertical.top, 169.5);
    assert_eq!(vertical.width, 70.);
    let card = Rail::card([10., 20., 310., 180.]);
    assert_eq!(card.left, 26.);
    assert_eq!(card.top, 129.);
    assert_eq!(card.width, 268.);
    assert_eq!(card.width_px(144), 402.);
    assert_eq!(Rail::compact([0., 0., 20., 30.], false).width, 0.);
}
