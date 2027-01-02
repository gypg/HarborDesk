use harbor_dock_core::{Motion, Spring};

fn profiles() -> [(Motion, [f32; 3], f32); 2] {
    [
        (Motion::Scale, [1.0, 1.25, 1.5], 8.0),
        (Motion::Slide, [0.0, 50.0, 100.0], 120.0),
    ]
}

fn assert_same_state(actual: Spring, expected: Spring) {
    assert_eq!(actual.value.to_bits(), expected.value.to_bits());
    assert_eq!(actual.velocity.to_bits(), expected.velocity.to_bits());
}

fn assert_close(actual: f32, expected: f32) {
    assert!(
        (actual - expected).abs() <= 0.00002 * (1.0 + expected.abs()),
        "实际值 {actual}，预期值 {expected}"
    );
}

fn settle(spring: &mut Spring, target: f32, profile: Motion, elapsed: f32) {
    for _ in 0..2000 {
        let moving = spring.step(target, elapsed, profile, false);
        assert!(spring.value.is_finite() && spring.velocity.is_finite());
        if !moving {
            assert_same_state(*spring, Spring::at(target));
            assert!(!spring.step(target, 0.0, profile, false));
            return;
        }
    }
    panic!("弹簧未在限定模拟步数内收敛");
}

#[test]
fn stationary_values_are_idle_for_nonpositive_elapsed() {
    for (profile, points, _) in profiles() {
        for target in points {
            for elapsed in [0.0, -0.01] {
                let mut spring = Spring::at(target);
                assert!(!spring.step(target, elapsed, profile, false));
                assert_same_state(spring, Spring::at(target));
            }
        }
    }
}

#[test]
fn nonpositive_elapsed_keeps_velocity_active_at_the_current_value() {
    for (profile, points, speed) in profiles() {
        for velocity in [-speed, speed] {
            for elapsed in [0.0, -0.01] {
                let mut spring = Spring {
                    value: points[1],
                    velocity,
                };
                let displayed = spring;
                assert!(spring.step(displayed.value, elapsed, profile, false));
                assert_same_state(spring, displayed);
            }
        }
    }
}

#[test]
fn retargeting_keeps_the_displayed_value_and_momentum() {
    for (profile, points, speed) in profiles() {
        for velocity in [-speed, speed] {
            let mut spring = Spring {
                value: points[1],
                velocity,
            };
            let displayed = spring;
            for target in [points[2], points[0], points[2], points[0]] {
                assert!(spring.step(target, 0.0, profile, false));
                assert_same_state(spring, displayed);
            }
        }
    }
}

#[test]
fn reversing_a_spring_does_not_replace_its_in_flight_velocity() {
    for (profile, points, _) in profiles() {
        let mut spring = Spring::at(points[0]);
        assert!(spring.step(points[2], 0.04, profile, false));
        let displayed = spring;
        assert!(displayed.velocity > 0.0);
        assert!(spring.step(points[0], 0.0, profile, false));
        assert_same_state(spring, displayed);
        assert!(spring.step(points[0], 0.001, profile, false));
        assert!(spring.value > displayed.value && spring.velocity > 0.0);
        settle(&mut spring, points[0], profile, 1.0 / 144.0);
    }
}

#[test]
fn one_hundred_retargets_remain_finite_and_settle() {
    for (profile, points, _) in profiles() {
        for refresh_hz in [60.0, 144.0] {
            let elapsed = 1.0 / refresh_hz;
            let mut spring = Spring::at(points[0]);
            for reversal in 0..100 {
                let target = if reversal % 2 == 0 {
                    points[2]
                } else {
                    points[0]
                };
                let displayed = spring;
                spring.step(target, 0.0, profile, false);
                assert_same_state(spring, displayed);
                for _ in 0..3 {
                    spring.step(target, elapsed, profile, false);
                    assert!(spring.value.is_finite() && spring.velocity.is_finite());
                }
            }
            settle(&mut spring, points[0], profile, elapsed);
        }
    }
}

#[test]
fn reduced_motion_snaps_every_endpoint_and_halfway_state() {
    for (profile, points, speed) in profiles() {
        for value in points {
            for velocity in [-speed, 0.0, speed] {
                for target in points {
                    for elapsed in [-0.01, 0.0, 1.0 / 60.0] {
                        let mut spring = Spring { value, velocity };
                        assert!(!spring.step(target, elapsed, profile, true));
                        assert_same_state(spring, Spring::at(target));
                        assert!(!spring.step(target, 1.0 / 60.0, profile, false));
                        assert_same_state(spring, Spring::at(target));
                    }
                }
            }
        }
    }
}

#[test]
fn enabling_and_disabling_reduced_motion_does_not_replay_an_old_tail() {
    for (profile, points, _) in profiles() {
        let mut spring = Spring::at(points[0]);
        assert!(spring.step(points[2], 0.04, profile, false));
        assert!(!spring.step(points[1], 0.0, profile, true));
        assert_same_state(spring, Spring::at(points[1]));
        assert!(!spring.step(points[1], 0.0, profile, false));
        assert!(!spring.step(points[1], 1.0 / 60.0, profile, false));
        assert!(spring.step(points[0], 0.0, profile, false));
        assert_same_state(spring, Spring::at(points[1]));
        settle(&mut spring, points[0], profile, 1.0 / 144.0);
    }
}

#[test]
fn a_large_velocity_survives_a_target_crossing() {
    for (profile, points, speed) in profiles() {
        for velocity in [-speed, speed] {
            let mut spring = Spring {
                value: points[1],
                velocity,
            };
            assert!(spring.step(points[1], 0.001, profile, false));
            assert!(spring.velocity * velocity > 0.0);
            assert!((spring.value - points[1]) * velocity > 0.0);
            settle(&mut spring, points[1], profile, 1.0 / 144.0);
        }
    }
}

#[test]
fn splitting_elapsed_preserves_the_original_closed_form() {
    for (profile, points, speed) in profiles() {
        for velocity in [-speed, speed] {
            for target in [points[0], points[2]] {
                let mut combined = Spring {
                    value: points[1],
                    velocity,
                };
                let mut divided = combined;
                let combined_moving = combined.step(target, 0.028, profile, false);
                divided.step(target, 0.011, profile, false);
                let divided_moving = divided.step(target, 0.017, profile, false);
                assert_close(divided.value, combined.value);
                assert_close(divided.velocity, combined.velocity);
                assert_eq!(divided_moving, combined_moving);
            }
        }
    }
}
