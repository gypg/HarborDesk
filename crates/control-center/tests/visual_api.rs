//! Public contract for the new visual entry point.  The tests never show a
//! window and never read the real radios or notification area.

use std::{
    fs,
    path::{Path, PathBuf},
};

use harbor_control_center::{run_visual, snapshot_visual, Bounds};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "harbor-control-center-visual-{}-{name}",
        std::process::id()
    ));
    let _ = fs::remove_file(&dir);
    dir
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

#[test]
fn visual_snapshot_contains_the_dock_palette_and_card_fill() {
    let path = scratch("palette.bmp");
    snapshot_visual(&path).expect("visual snapshot");
    let bmp = fs::read(&path).expect("read snapshot");
    let offset = u32_at(&bmp, 10) as usize;
    let pixels = &bmp[offset..];
    let has = |rgb: [u8; 3]| {
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[0] == rgb[2] && p[1] == rgb[1] && p[2] == rgb[0])
    };
    let prefs = harbor_app_preferences::load_from_env();
    let palette = harbor_app_preferences::runtime::resolve_theme_palette(prefs.ui_theme);
    let tokens = harbor_app_preferences::ui_kit::UiTokens::from_palette(palette);
    let (cr, cg, cb) = harbor_app_preferences::ui_kit::unpack_rgb(tokens.canvas);
    let (kr, kg, kb) = harbor_app_preferences::ui_kit::unpack_rgb(tokens.card);
    assert!(has([cr, cg, cb]), "missing overview canvas surface");
    assert!(has([kr, kg, kb]), "missing elevated card surface");
    let _ = fs::remove_file(path);
}

#[test]
fn visual_api_signatures_are_public() {
    let _: fn(Option<Bounds>) -> Result<(), String> = run_visual;
    let _: fn(&Path) -> Result<(), String> = snapshot_visual;
}

#[test]
#[ignore]
fn writes_preview_for_manual_inspection() {
    let path = scratch("preview.bmp");
    let _ = fs::remove_file(&path);
    snapshot_visual(&path).expect("visual snapshot");
    println!("{}", path.display());
}

#[test]
fn snapshot_visual_is_a_deterministic_hidden_window_bmp() {
    let first = scratch("first.bmp");
    let second = scratch("second.bmp");
    snapshot_visual(&first).expect("first visual snapshot");
    snapshot_visual(&second).expect("second visual snapshot");
    let a = fs::read(&first).expect("read first snapshot");
    let b = fs::read(&second).expect("read second snapshot");
    assert_eq!(a, b, "the hidden-window render must be deterministic");
    assert_eq!(&a[..2], b"BM");
    assert!(u32_at(&a, 18) >= 360, "snapshot should have a panel width");
    assert!(u32_at(&a, 22) >= 400, "snapshot should have a panel height");
    assert!(a.len() > 100_000, "snapshot should not be a blank stub");
    let _ = fs::remove_file(first);
    let _ = fs::remove_file(second);
}
