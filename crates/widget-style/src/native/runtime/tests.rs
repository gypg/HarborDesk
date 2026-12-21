use super::*;
use crate::runtime::tests::Fixture;
use std::fs;

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if let Some(result) = dispatch(hwnd, msg, w, l) {
        return result;
    }
    DefWindowProcW(hwnd, msg, w, l)
}
struct Window(HWND);
impl Window {
    fn new() -> Self {
        unsafe {
            let name = wide("HarborDesk.D08.Owned.Style");
            let class = WNDCLASSW {
                lpfnWndProc: Some(proc),
                lpszClassName: name.as_ptr(),
                hInstance: windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(null()),
                ..zeroed()
            };
            RegisterClassW(&class);
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE,
                name.as_ptr(),
                wide("D08 owned fixture").as_ptr(),
                WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
                30,
                40,
                360,
                220,
                0,
                CreateMenu(),
                class.hInstance,
                null(),
            );
            assert_ne!(hwnd, 0, "{}", std::io::Error::last_os_error());
            Self(hwnd)
        }
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}
fn apply(hwnd: HWND, prefs: Prefs) -> Result<(), String> {
    layout::rescale(
        hwnd,
        [320, 160],
        prefs,
        None,
        unsafe { GetDpiForWindow(hwnd) }.max(96),
    )
}
fn bind(hwnd: HWND, identity: Identity) {
    attach(
        hwnd,
        identity,
        Seed::default(),
        Consumer {
            layout: apply,
            paint: PaintMode::Background,
        },
    )
    .unwrap();
    fixture_source(hwnd, true);
}

#[test]
fn own_hwnd_material_theme_lock_scale_cross_thread_monitor_and_cleanup() {
    let f = Fixture::new();
    let id = Identity::new(&f.0, Kind::Pomodoro, "one").unwrap();
    let window = Window::new();
    let hwnd = window.0;
    bind(hwnd, id.clone());
    verify_materials(hwnd, "d08-runtime").unwrap();
    set_theme(hwnd, 1).unwrap();
    select_color(hwnd, PANEL_COLOR, 0x123456).unwrap();
    set_layout(
        hwnd,
        Prefs {
            locked: true,
            scale: 150,
        },
    )
    .unwrap();
    assert_eq!(
        dispatch(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0),
        Some(0)
    );
    assert_eq!(dispatch(hwnd, WM_SYSCOMMAND, SC_MOVE as usize, 0), Some(0));
    let monitor = std::thread::spawn(move || monitor(hwnd).unwrap())
        .join()
        .unwrap();
    assert_eq!(monitor.identity, id);
    assert!(!monitor.visible);
    assert_eq!(monitor.applied, monitor.persisted.unwrap());
    assert_eq!(
        (
            monitor.applied.theme,
            monitor.applied.locked,
            monitor.applied.scale
        ),
        (1, true, 150)
    );
    assert!(monitor.bounds.width > 360);
    assert_eq!(
        readback(hwnd, 192, 128).unwrap().pixels,
        vec![0x123456; 192 * 128]
    );
    if let Some(output) = std::env::var_os("HARBOR_D08_EVIDENCE") {
        fs::write(
            Path::new(&output).join("own-window-monitor.json"),
            serde_json::to_vec_pretty(&self::monitor(hwnd).unwrap()).unwrap(),
        )
        .unwrap();
    }
    drop(window);
    assert!(self::monitor(hwnd).is_err());
    assert!(super::super::snapshot(hwnd).is_none());
    assert!(should_restore(&id).unwrap());
}

#[test]
fn own_instances_duplicate_guard_stale_write_rolls_back_exact_native_state() {
    let f = Fixture::new();
    let id_a = Identity::new(&f.0, Kind::Almanac, "one").unwrap();
    let id_b = Identity::new(&f.0, Kind::Almanac, "two").unwrap();
    let a = Window::new();
    let b = Window::new();
    bind(a.0, id_a.clone());
    bind(b.0, id_b.clone());
    let duplicate = Window::new();
    assert!(attach(
        duplicate.0,
        id_a.clone(),
        Seed::default(),
        Consumer {
            layout: apply,
            paint: PaintMode::Background
        }
    )
    .is_err());
    set_layout(
        a.0,
        Prefs {
            locked: true,
            scale: 150,
        },
    )
    .unwrap();
    assert_eq!(monitor(b.0).unwrap().applied.scale, 100);
    select_material(a.0, Material::None).unwrap();
    let before = monitor(a.0).unwrap();
    let ex = unsafe { GetWindowLongPtrW(a.0, GWL_EXSTYLE) };
    let mut other = id_a.open().unwrap();
    let mut next = other.preferences().clone();
    next.appearances[next.theme].text_color = 0x987654;
    other.save(&next).unwrap();
    let disk = fs::read(id_a.style_directory().join(crate::FILE_NAME)).unwrap();
    assert!(set_layout(
        a.0,
        Prefs {
            locked: false,
            scale: 200
        }
    )
    .is_err());
    let after = monitor(a.0).unwrap();
    assert_eq!(after.applied, before.applied);
    assert_eq!(after.bounds, before.bounds);
    assert_eq!(unsafe { GetWindowLongPtrW(a.0, GWL_EXSTYLE) }, ex);
    assert_eq!(
        fs::read(id_a.style_directory().join(crate::FILE_NAME)).unwrap(),
        disk
    );
    reload(a.0).unwrap();
    assert_eq!(monitor(a.0).unwrap().applied, next);
    assert!(
        dispatch(a.0, WM_COMMAND, MATERIAL_FIRST as usize, 123).is_none(),
        "forged control notification must not mutate material"
    );
}

#[test]
fn own_window_close_disables_shutdown_preserves_enable_and_restart_layout() {
    let f = Fixture::new();
    let id = Identity::new(&f.0, Kind::TaskSeries, "one").unwrap();
    let a = Window::new();
    bind(a.0, id.clone());
    set_layout(
        a.0,
        Prefs {
            locked: true,
            scale: 125,
        },
    )
    .unwrap();
    set_theme(a.0, 2).unwrap();
    unsafe {
        SendMessageW(a.0, SHUTDOWN_MESSAGE, 0, 0);
    }
    assert_eq!(unsafe { IsWindow(a.0) }, 0);
    assert!(should_restore(&id).unwrap());
    let b = Window::new();
    bind(b.0, id.clone());
    let restored = monitor(b.0).unwrap();
    assert_eq!(
        (
            restored.applied.locked,
            restored.applied.scale,
            restored.applied.theme
        ),
        (true, 125, 2)
    );
    unsafe {
        SendMessageW(b.0, WM_CLOSE, 0, 0);
    }
    assert_eq!(unsafe { IsWindow(b.0) }, 0);
    assert!(!should_restore(&id).unwrap());
}

#[test]
fn corrupt_style_keeps_bytes_and_monitor_reports_actual_readonly_window() {
    let f = Fixture::new();
    let id = Identity::new(&f.0, Kind::Moments, "one").unwrap();
    fs::create_dir_all(id.style_directory()).unwrap();
    let file = id.style_directory().join(crate::FILE_NAME);
    fs::write(&file, b"{future-corrupt").unwrap();
    let window = Window::new();
    bind(window.0, id);
    let actual = monitor(window.0).unwrap();
    assert!(!actual.writable);
    assert!(actual.storage_error.is_some());
    assert!(set_theme(window.0, 1).is_err());
    assert_eq!(fs::read(file).unwrap(), b"{future-corrupt");
}

#[test]
fn external_disable_reloads_the_same_identity_then_retires_own_window() {
    assert!(RELOAD >= SCALE_FIRST + SCALES.len() as u32);
    let f = Fixture::new();
    let id = Identity::new(&f.0, Kind::TodoDate, "one").unwrap();
    let window = Window::new();
    bind(window.0, id.clone());
    let mut external = id.open().unwrap();
    let mut prefs = external.preferences().clone();
    prefs.enabled = false;
    external.save(&prefs).unwrap();
    unsafe {
        SendMessageW(window.0, WM_COMMAND, RELOAD as usize, 0);
    }
    assert_eq!(unsafe { IsWindow(window.0) }, 0);
    assert!(monitor(window.0).is_err());
    assert!(!should_restore(&id).unwrap());
}
