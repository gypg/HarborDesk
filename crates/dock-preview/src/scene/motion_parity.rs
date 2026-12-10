use super::Scene;

// Reference: pinned upstream C++ methods compiled by tools/p7_motion/generate.py.
const FRAMES: &str = include_str!("../../tests/fixtures/lume-motion.tsv");

#[test]
fn sweep_reverse_and_leave_match_lume_at_two_time_steps() {
    for hz in [60usize, 120] {
        let mut s = Scene::default();
        assert_eq!(
            s.slots.len(),
            7,
            "reference trajectory uses the default seven slots"
        );
        let (mut frame, mut phases) = (0, [0; 5]);
        let (mut bar, mut slot, mut peak) = (0f32, 0f32, 0f32);
        for line in FRAMES.lines().skip(1) {
            let v: Vec<&str> = line.split('\t').collect();
            assert_eq!(v.len(), 20);
            if v[0].parse::<usize>().unwrap() != hz {
                continue;
            }
            assert_eq!(v[1].parse::<usize>().unwrap(), frame);
            let value = |i: usize| v[i].parse::<f32>().unwrap();
            let x = value(3);
            let phase = ["rest", "sweep", "reverse", "hold", "leave"]
                .iter()
                .position(|p| *p == v[2])
                .unwrap();
            phases[phase] += 1;
            s.pointer((x >= 0.).then_some((x, 120.)));
            s.step(1. / hz as f32, false);
            let err = |actual: f32, i| {
                let e = (actual - value(i)).abs();
                assert!(e <= 0.02, "{hz}Hz frame={frame}, column={i}, delta={e} DIP");
                e
            };
            bar = bar.max(err(s.left, 4)).max(err(s.width, 5));
            for (i, r) in s.slots.iter().enumerate() {
                slot = slot.max(err(r.x, 6 + 2 * i)).max(err(r.width, 7 + 2 * i));
            }
            peak = peak.max(s.width);
            frame += 1;
        }
        assert_eq!(phases, [12, 36, 30, 20, 46].map(|n| n * hz / 60));
        assert!(peak > 500. && (s.width - 457.).abs() <= 0.02);
        println!("LUME_MOTION hz={hz} frames={frame} max_bar_dip={bar:.6} max_slot_dip={slot:.6}");
    }
}
