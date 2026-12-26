use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default)]
pub struct Target {
    pub key: String,
    pub name: String,
    pub handle: isize,
    pub primary: bool,
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

fn legacy_index(mode: &str) -> Option<usize> {
    mode.strip_prefix("monitor:")?.parse::<usize>().ok().filter(|index| *index < 8)
}

pub fn normalize_mode(mode: &str, alternate: &str) -> String {
    let mode = mode.trim().to_ascii_lowercase();
    if mode == alternate || mode.strip_prefix("display:").is_some_and(|id| {
        id.len() == 16 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
    }) {
        mode
    } else if let Some(index) = legacy_index(&mode) {
        format!("monitor:{index}")
    } else {
        "primary".into()
    }
}

fn persistent_key(paths: &BTreeSet<String>) -> String {
    if paths.is_empty() {
        return String::new();
    }
    let mut hash = 0xcbf29ce484222325u64;
    for path in paths {
        for byte in path.bytes().chain([0]) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
    }
    format!("display:{hash:016x}")
}

fn order_targets(targets: &mut [Target]) {
    targets.sort_by_key(|target| (!target.primary, target.left, target.top));
    let mut seen = BTreeSet::new();
    let mut ambiguous = BTreeSet::new();
    for target in targets.iter() {
        if !seen.insert(target.key.clone()) {
            ambiguous.insert(target.key.clone());
        }
    }
    for (index, target) in targets.iter_mut().enumerate() {
        if target.key.is_empty() || ambiguous.contains(&target.key) {
            target.key = format!("monitor:{index}");
        }
    }
}

pub fn upgrade_mode(mode: &str, targets: &[Target]) -> String {
    legacy_index(mode).and_then(|index| targets.get(index))
        .map(|target| target.key.clone()).unwrap_or_else(|| mode.to_owned())
}

pub fn selected<'a>(mode: &str, targets: &'a [Target]) -> Option<&'a Target> {
    legacy_index(mode).and_then(|index| targets.get(index))
        .or_else(|| targets.iter().find(|target| target.key == mode))
        .or_else(|| targets.iter().find(|target| target.primary))
}

static TARGETS: Mutex<Option<(Instant, Arc<[Target]>)>> = Mutex::new(None);

pub fn invalidate() {
    *TARGETS.lock().unwrap_or_else(|err| err.into_inner()) = None;
}

pub fn connected() -> Arc<[Target]> {
    let mut cache = TARGETS.lock().unwrap_or_else(|err| err.into_inner());
    if let Some((updated, targets)) = cache.as_ref() {
        if updated.elapsed() < Duration::from_secs(10) {
            return targets.clone();
        }
    }
    #[cfg(windows)]
    let mut targets = native::enumerate();
    #[cfg(not(windows))]
    let mut targets = Vec::new();
    order_targets(&mut targets);
    let targets: Arc<[Target]> = targets.into();
    if !targets.is_empty() {
        *cache = Some((Instant::now(), targets.clone()));
    }
    targets
}

pub fn monitor_for_mode(mode: &str) -> Option<isize> {
    if !mode.starts_with("display:") && legacy_index(mode).is_none() {
        return None;
    }
    selected(mode, &connected()).map(|target| target.handle)
}

#[cfg(windows)]
mod native {
    use super::*;
    use std::collections::BTreeMap;
    use std::mem::{size_of, zeroed};
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Devices::Display::*,
        Foundation::{BOOL, ERROR_INSUFFICIENT_BUFFER, LPARAM, RECT},
        Graphics::Gdi::{EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, DISPLAY_DEVICEW,
            HDC, HMONITOR, MONITORINFOEXW},
        UI::WindowsAndMessaging::EDD_GET_DEVICE_INTERFACE_NAME,
    };

    #[derive(Default)]
    struct Identity {
        paths: BTreeSet<String>,
        name: String,
    }

    fn text(buffer: &[u16]) -> String {
        let len = buffer.iter().position(|unit| *unit == 0).unwrap_or(buffer.len());
        String::from_utf16_lossy(&buffer[..len])
    }

    unsafe fn active_identities() -> BTreeMap<String, Identity> {
        let mut identities = BTreeMap::<String, Identity>::new();
        for _ in 0..3 {
            let mut count = 0;
            let mut mode_count = 0;
            if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut count, &mut mode_count) != 0
                || count == 0 || mode_count == 0 {
                break;
            }
            let mut paths = vec![zeroed::<DISPLAYCONFIG_PATH_INFO>(); count as usize];
            let mut modes = vec![zeroed::<DISPLAYCONFIG_MODE_INFO>(); mode_count as usize];
            let status = QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut count, paths.as_mut_ptr(),
                &mut mode_count, modes.as_mut_ptr(), null_mut());
            if status == ERROR_INSUFFICIENT_BUFFER {
                continue;
            }
            if status != 0 {
                break;
            }
            for path in paths.iter().take(count as usize) {
                let mut source: DISPLAYCONFIG_SOURCE_DEVICE_NAME = zeroed();
                source.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                    adapterId: path.sourceInfo.adapterId,
                    id: path.sourceInfo.id,
                };
                let mut target: DISPLAYCONFIG_TARGET_DEVICE_NAME = zeroed();
                target.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                    size: size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
                    adapterId: path.targetInfo.adapterId,
                    id: path.targetInfo.id,
                };
                if DisplayConfigGetDeviceInfo(&mut source.header) != 0
                    || DisplayConfigGetDeviceInfo(&mut target.header) != 0
                    || source.viewGdiDeviceName[0] == 0 || target.monitorDevicePath[0] == 0 {
                    continue;
                }
                let identity = identities.entry(text(&source.viewGdiDeviceName).to_uppercase()).or_default();
                identity.paths.insert(text(&target.monitorDevicePath).to_uppercase());
                if identity.name.is_empty() {
                    identity.name = text(&target.monitorFriendlyDeviceName);
                }
            }
            break;
        }
        identities
    }

    unsafe fn fallback_identity(device: &[u16; 32]) -> Identity {
        let mut identity = Identity::default();
        for index in 0..32 {
            let mut monitor: DISPLAY_DEVICEW = zeroed();
            monitor.cb = size_of::<DISPLAY_DEVICEW>() as u32;
            if EnumDisplayDevicesW(device.as_ptr(), index, &mut monitor, EDD_GET_DEVICE_INTERFACE_NAME) == 0 {
                break;
            }
            if monitor.DeviceID[0] != 0 {
                identity.paths.insert(text(&monitor.DeviceID).to_uppercase());
            }
        }
        identity
    }

    struct Enumeration {
        identities: BTreeMap<String, Identity>,
        targets: Vec<Target>,
    }

    unsafe extern "system" fn collect(handle: HMONITOR, _dc: HDC, _rect: *mut RECT, data: LPARAM) -> BOOL {
        let result = &mut *(data as *mut Enumeration);
        let mut info: MONITORINFOEXW = zeroed();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(handle, &mut info.monitorInfo) == 0 {
            return 1;
        }
        let area = info.monitorInfo.rcMonitor;
        let identity = result.identities.remove(&text(&info.szDevice).to_uppercase())
            .unwrap_or_else(|| fallback_identity(&info.szDevice));
        result.targets.push(Target {
            handle,
            key: persistent_key(&identity.paths),
            name: identity.name,
            primary: info.monitorInfo.dwFlags & 1 != 0,
            left: area.left,
            top: area.top,
            width: area.right - area.left,
            height: area.bottom - area.top,
        });
        1
    }

    pub fn enumerate() -> Vec<Target> {
        unsafe {
            let mut result = Enumeration { identities: active_identities(), targets: Vec::new() };
            EnumDisplayMonitors(0, null(), Some(collect), &mut result as *mut Enumeration as LPARAM);
            result.targets
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(path: &str, primary: bool, left: i32) -> Target {
        Target { key: persistent_key(&BTreeSet::from([path.into()])), primary, left, ..Default::default() }
    }

    #[test]
    fn old_selection_uses_studio_order_then_tracks_device_not_coordinates() {
        let mut targets = vec![screen("left", false, -1920), screen("main", true, 0)];
        order_targets(&mut targets);
        let saved = upgrade_mode("monitor:1", &targets);
        assert_eq!(saved, targets[1].key);
        assert_eq!(selected("monitor:0", &targets).unwrap().left, 0);
        let mut changed = vec![screen("left", true, 0), screen("main", false, 1920)];
        order_targets(&mut changed);
        assert_eq!(selected(&saved, &changed).unwrap().left, 0);
        assert_eq!(selected(&saved, &targets[..1]).unwrap().key, targets[0].key);
        assert_eq!(upgrade_mode(&saved, &targets[..1]), saved);
        assert_eq!(selected(&saved, &targets).unwrap().left, -1920);
    }

    #[test]
    fn missing_and_duplicate_identities_remain_legacy_choices() {
        let mut targets = vec![screen("clone", true, 0), screen("clone", false, 1280), Target::default()];
        order_targets(&mut targets);
        for (index, target) in targets.iter().enumerate() {
            assert_eq!(target.key, format!("monitor:{index}"));
        }
        assert_eq!(upgrade_mode("monitor:5", &targets), "monitor:5");
    }

    #[test]
    fn validate_saved_display_keys_and_keep_shell_and_wallpaper_modes_separate() {
        let key = screen("external", true, 0).key;
        assert_eq!(normalize_mode(&key.to_uppercase(), "span"), key);
        assert_eq!(normalize_mode(&key, "cursor"), key);
        for invalid in ["display:xyz", "display:123456789abcdefg", "monitor:8", "span"] {
            assert_eq!(normalize_mode(invalid, "cursor"), "primary");
        }
        assert_eq!(normalize_mode("cursor", "span"), "primary");
    }

    #[cfg(windows)]
    #[test]
    fn desktop_enumeration_round_trips_display_keys() {
        invalidate();
        let targets = connected();
        assert!(targets.first().is_some_and(|target| target.primary));
        for target in targets.iter() {
            assert_eq!(monitor_for_mode(&target.key), Some(target.handle));
            assert!(target.width > 0 && target.height > 0);
        }
        println!("{} monitors; {} persistent", targets.len(), targets.iter().filter(|target| target.key.starts_with("display:")).count());
    }
}
