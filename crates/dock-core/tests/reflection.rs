use harbor_dock_core::reflection::{reflect, Edge};

#[test]
fn mirrored_edges_and_partial_alpha() {
    let p = [0xff202010, 0xff404020, 0xff606030, 0x80402010];
    for (edge, expect) in [
        (Edge::Bottom, [p[2], p[3], 0, 0]),
        (Edge::Top, [0, 0, p[0], p[1]]),
        (Edge::Left, [0, p[0], 0, p[2]]),
        (Edge::Right, [p[1], 0, p[3], 0]),
    ] {
        assert_eq!(reflect(2, 2, &p, 50, edge).unwrap(), expect);
    }
    let rows = [0xff0000ff, 0xff00ff00, 0xffff0000, 0x80402010];
    let r = reflect(1, 4, &rows, 100, Edge::Bottom).unwrap();
    assert_eq!(r, [rows[3], 0xbdbd0000, 0x42004200, 0]);
    assert_eq!(reflect(1, 4, &rows, 150, Edge::Bottom).unwrap(), r);
}
#[test]
fn full_width_smooth_premultiplied_fade() {
    let r = reflect(8, 64, &[0xffc06030; 512], 50, Edge::Bottom).unwrap();
    assert_eq!(r.len(), 512);
    assert_eq!(r[7], 0xffc06030);
    assert!((111..132).contains(&(r[128] >> 24)));
    assert_ne!(r[30 * 8], 0);
    assert!(r[31 * 8..].iter().all(|&p| p == 0));
    assert!(r
        .chunks_exact(8)
        .all(|row| row.iter().all(|&p| p == row[0])));
    assert!(r
        .chunks(8)
        .map(|row| row[0] >> 24)
        .collect::<Vec<_>>()
        .windows(2)
        .all(|w| w[0] >= w[1]));
    for p in r {
        let [b, g, r, a] = p.to_le_bytes();
        assert!(b <= a && g <= a && r <= a);
        if a > 20 {
            assert!((i16::from(r) - 2 * i16::from(g)).abs() <= 1);
            assert!((i16::from(g) - 2 * i16::from(b)).abs() <= 1);
        }
    }
}
#[test]
fn invalid_dimensions_ratio_and_single_pixel() {
    for (w, h, r) in [
        (0, 1, 50),
        (2, 2, 50),
        (1, 1, 0),
        (1, 1, -2),
        (usize::MAX, 2, 1),
    ] {
        assert!(reflect(w, h, &[1], r, Edge::Bottom).is_none());
    }
    assert_eq!(
        reflect(1, 1, &[0x80302010], 1, Edge::Left).unwrap(),
        [0x80302010]
    );
}
