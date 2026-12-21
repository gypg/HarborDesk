//! One control center, four views. Navigation does not imply a device request.
mod model;
pub use harbor_dock_core::popup::Bounds;
/// Only bounded screen coordinates cross the process boundary (never an HWND).
pub fn parse_anchor(s: &str) -> Option<Bounds> {
    let rest = s.strip_prefix("--anchor=")?;
    let mut parts = rest.split(',');
    let mut next = || {
        parts
            .next()?
            .parse::<i32>()
            .ok()
            .filter(|v| (-1_048_576..=1_048_576).contains(v))
    };
    let r = Bounds {
        left: next()?,
        top: next()?,
        right: next()?,
        bottom: next()?,
    };
    (!r.empty() && parts.next().is_none()).then_some(r)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn anchors_require_exactly_four_bounded_coordinates() {
        assert_eq!(
            parse_anchor("--anchor=-300,-5,-250,35").unwrap().width(),
            50
        );
        for bad in [
            "1,2,3,4",
            "--anchor=1,2,0,4",
            "--anchor=0,0,0,0",
            "--anchor=0,0,50,50,",
            "--anchor=0,0,1048577,55",
            "--anchor=file,0,5,6",
        ] {
            assert!(parse_anchor(bad).is_none(), "{bad}")
        }
    }
}
#[cfg(windows)]
mod win;
#[cfg(windows)]
pub mod devices;
#[cfg(windows)]
pub use win::{
    run, run_visual, self_check, snapshot, snapshot_visual, tray_display_frames, tray_frames,
    run_visual_with_facade,
};
#[cfg(all(windows, any(test, feature = "d07-qa")))]
pub use win::{device_self_check, native_device_self_check, native_input_self_check, observe_devices, production_self_check};
