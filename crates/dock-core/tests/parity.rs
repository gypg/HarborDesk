use harbor_dock_core::*;

#[test]
fn original_cpp_recording() {
    let mut count = [0usize; 5];
    for (n, line) in include_str!("fixtures/lume-1.1.6.tsv").lines().enumerate() {
        let p: Vec<_> = line.split('\t').collect();
        let f = |i: usize| p[i].parse::<f32>().unwrap();
        let u = |i: usize| p[i].parse::<usize>().unwrap();
        let close = |a: f32, b: f32| {
            assert!(
                (a - b).abs() <= 0.00002 * (1.0 + b.abs()),
                "row {}: {a} != {b}: {line}",
                n + 1
            )
        };
        let layout = || {
            (0..u(2))
                .map(|i| {
                    if (u(1) >> i) & 1 != 0 {
                        Tile::Separator
                    } else {
                        Tile::Icon
                    }
                })
                .collect::<Vec<_>>()
        };
        match p[0] {
            "m" => {
                count[0] += 1;
                close(magnification(f(1), f(2)), f(3));
            }
            "w" => {
                count[1] += 1;
                assert_eq!(width(&layout(), f(3)), f(4));
            }
            "r" => {
                count[2] += 1;
                let r = slot(&layout(), u(3), f(4));
                assert_eq!([r.x, r.y, r.width, r.height], [f(5), f(6), f(7), f(8)]);
            }
            "h" => {
                count[3] += 1;
                assert_eq!(
                    hit(&layout(), f(3), f(4)).map_or(-1, |x| x as i32),
                    p[5].parse::<i32>().unwrap()
                );
            }
            "s" => {
                count[4] += 1;
                let mut spring = Spring {
                    value: f(2),
                    velocity: f(3),
                };
                let moving = spring.step(
                    f(4),
                    f(5),
                    if u(1) == 0 {
                        Motion::Scale
                    } else {
                        Motion::Slide
                    },
                    u(6) != 0,
                );
                close(spring.value, f(7));
                close(spring.velocity, f(8));
                assert_eq!(moving, u(9) != 0, "row {}", n + 1);
            }
            other => panic!("unknown oracle result {other}"),
        }
    }
    assert_eq!(count, [964, 36, 132, 600, 1200]);
}
