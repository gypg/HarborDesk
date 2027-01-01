use super::*;
use harbor_studio::bridge::PREVIEW_DOCK_SIZE;

unsafe fn handle_center(dock: HWND, target: Grip) -> POINT {
    let viewport = view(dock);
    let area = with(|ui| {
        ui.scene
            .grips()
            .find(|(grip, _)| *grip == target)
            .unwrap()
            .1
    })
    .unwrap();
    let bounds = viewport.rect(area.x, area.y, area.x + area.width, area.y + area.height);
    assert!(bounds.left >= 0 && bounds.top >= 0);
    assert!(bounds.right <= viewport.w && bounds.bottom <= viewport.h);
    let mut center = POINT {
        x: (bounds.left + bounds.right) / 2,
        y: (bounds.top + bounds.bottom) / 2,
    };
    assert_ne!(ClientToScreen(dock, &mut center), 0);
    center
}

unsafe fn mouse(dock: HWND, message: u32, mut screen: POINT) {
    assert_ne!(ScreenToClient(dock, &mut screen), 0);
    let position = screen.x as u16 as LPARAM | (screen.y as u16 as LPARAM) << 16;
    SendMessageW(dock, message, 0, position);
}

unsafe fn stretch(dock: HWND, grip: Grip, pixels: i32) -> POINT {
    let mut cursor = handle_center(dock, grip);
    mouse(dock, WM_LBUTTONDOWN, cursor);
    assert_eq!(GetCapture(), dock);
    let delta = if grip == Grip::Start { -pixels } else { pixels };
    match (edge_host::current_edge(), grip.along()) {
        (Edge::Left | Edge::Right, true) | (Edge::Top, false) => cursor.y += delta,
        (Edge::Top | Edge::Bottom, true) | (Edge::Left, false) => cursor.x += delta,
        (Edge::Bottom, false) => cursor.y -= delta,
        (Edge::Right, false) => cursor.x -= delta,
    }
    mouse(dock, WM_MOUSEMOVE, cursor);
    cursor
}

fn saved() -> DockSize {
    with(|ui| ui.dock_size).unwrap()
}

fn displayed() -> DockSize {
    with(|ui| ui.scene.strip.size).unwrap()
}

unsafe fn resize_check(dock: HWND) -> Result<(), String> {
    assert_eq!(GetShellWindow(), 0);
    with(|ui| ui.reduced = true);
    edge_host::toggle(dock)?;
    ShowWindow(dock, SW_SHOWNOACTIVATE);
    for classic in [false, true] {
        for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
            SendMessageW(dock, WM_COMMAND, if classic { 188 } else { 187 }, 0);
            edge_host::set_edge(dock, edge);
            let start = saved();
            assert_eq!(displayed(), start);
            let draft = DockSize {
                scale: 82,
                length: 100,
                thickness: 120,
            };
            let preview = |profile| draft.preview_code(profile) as LPARAM;
            SendMessageW(dock, WM_COMMAND, PREVIEW_DOCK_SIZE, preview(!classic));
            assert_eq!(displayed(), start);
            SendMessageW(dock, WM_COMMAND, PREVIEW_DOCK_SIZE, preview(classic));
            assert_eq!(displayed(), draft);
            assert_eq!(saved(), start);
            SendMessageW(dock, WM_COMMAND, PREVIEW_DOCK_SIZE, 0);
            assert_eq!(displayed(), start);
            SendMessageW(dock, WM_COMMAND, EDIT_DOCK_SCALE, 0);
            let finish = stretch(dock, Grip::Scale, 13);
            assert!(displayed().scale > start.scale);
            assert_eq!(saved(), start);
            let scaled = displayed();
            mouse(dock, WM_LBUTTONUP, finish);
            assert_eq!(saved(), scaled);
            assert_ne!(GetCapture(), dock);
            mouse(dock, WM_LBUTTONDBLCLK, handle_center(dock, Grip::Scale));
            assert_eq!(saved(), start);
            SendMessageW(dock, WM_COMMAND, EDIT_DOCK_PLATE, 0);
            let width = with(|ui| ui.scene.slots[2].width);
            for end in [Grip::Start, Grip::End] {
                let finish = stretch(dock, end, 50);
                mouse(dock, WM_LBUTTONUP, finish);
                assert!(saved().length > 0);
                assert_eq!(saved().scale, start.scale);
                assert_eq!(with(|ui| ui.scene.slots[2].width), width);
                mouse(dock, WM_LBUTTONDBLCLK, handle_center(dock, end));
                assert_eq!(saved(), start);
            }
            stretch(dock, Grip::Thickness, 20);
            assert!(displayed().thickness > start.thickness);
            ReleaseCapture();
            assert!(!active());
            assert_eq!(displayed(), start);
            SendMessageW(dock, WM_COMMAND, EDIT_DOCK_PLATE, 0);
            stretch(dock, Grip::Thickness, 16);
            SendMessageW(dock, WM_KEYDOWN, 27, 0);
            assert!(!active());
            assert_eq!(displayed(), start);
            SendMessageW(dock, WM_COMMAND, EDIT_DOCK_PLATE, 0);
            let finish = stretch(dock, Grip::Thickness, 10);
            mouse(dock, WM_LBUTTONUP, finish);
            assert!(saved().thickness > start.thickness);
            SendMessageW(dock, WM_TIMER, TIMEOUT, 0);
            assert_eq!(displayed(), saved());
            assert_eq!(with(|ui| ui.scene.grips().count()), Some(0));
            assert!(GetPropW(dock, DOCK_MIN_LENGTH) > 0);
            let slot = input::item_screen_rect(dock, 2).unwrap();
            let center = POINT {
                x: (slot.left + slot.right) / 2,
                y: (slot.top + slot.bottom) / 2,
            };
            mouse(dock, WM_MOUSEMOVE, center);
            assert_eq!(with(|ui| ui.scene.hot), Some(Some(2)));
            println!(
                "native grips classic={classic} edge={edge:?} size={:?}",
                saved()
            );
        }
    }
    edge_host::toggle(dock)?;
    assert_eq!(GetPropW(dock, DOCK_MIN_LENGTH), 0);
    assert_eq!(displayed(), DockSize::default());
    Ok(())
}

#[test]
fn native_grips_use_screen_space_and_cancel_without_writes() {
    preview_qa::isolated_desktop(|| run(Run::HoverCheck(resize_check)).unwrap());
}

unsafe fn bridge_check(dock: HWND) -> Result<(), String> {
    use serde_json::json;
    assert_eq!(GetShellWindow(), 0);
    with(|ui| ui.reduced = true);
    edge_host::toggle(dock)?;
    ShowWindow(dock, SW_SHOWNOACTIVATE);
    let mut studio = harbor_studio::bridge::StudioBridge::new("appearance");
    let mut request = |action: &str, payload: serde_json::Value| {
        let packet = json!({"id":"resize", "action":action, "payload":payload});
        let (_, response) = studio.handle_message(&packet.to_string());
        let mut message: MSG = zeroed();
        while PeekMessageW(&mut message, dock, WM_COMMAND, WM_COMMAND, PM_REMOVE) != 0 {
            DispatchMessageW(&message);
        }
        response
    };
    for (style, command, scale) in [
        (DockStyle::Fusion, 187, 82),
        (DockStyle::Classic, 188, 110),
        (DockStyle::Smooth, smooth::STYLE as usize, 50),
    ] {
        shell_state::update_in_env(|shell| shell.set_dock_style(style))?;
        SendMessageW(dock, WM_COMMAND, command, 0);
        let size = DockSize {
            scale,
            length: 90,
            thickness: 125,
        };
        let payload = json!({"style":style.name(), "size":size});
        let response = request("previewDockSize", payload.clone());
        assert_eq!(response["ok"], true);
        assert_eq!(displayed(), size);
        assert_eq!(
            shell_state::load_from_env().dock_size(),
            DockSize::default()
        );
        request("previewDockSize", json!({"cancel":true}));
        assert_eq!(displayed(), DockSize::default());
        let response = request("setDockSize", payload);
        assert_eq!(response["ok"], true);
        assert_eq!(response["state"]["dock"]["size"], json!(size));
        assert_eq!(saved(), size);
        assert_eq!(displayed(), size);
        assert_eq!(shell_state::load_from_env().dock_size(), size);
        let stale = if style == DockStyle::Classic { "fusion" } else { "macos" };
        let response = request(
            "setDockSize",
            json!({"style":stale,"size":DockSize::default()}),
        );
        assert_eq!(response["ok"], false);
        assert_eq!(displayed(), size);
        assert_eq!(request("editDockSize", json!({"plate":true}))["ok"], true);
        assert!(active());
        assert_eq!(with(|ui| ui.scene.grips().count()), Some(3));
        cancel(dock);
        if style == DockStyle::Smooth {
            smooth::check_capsule(dock)?;
            smooth::pins::check(dock)?;
        }
    }
    Ok(())
}

#[test]
fn studio_preview_save_and_reopen_all_profiles() {
    const CHILD: &str = "HARBOR_PRIVATE_SIZE_CHECK";
    if let Some(root) = std::env::var_os(CHILD) {
        assert_eq!(Some(root), std::env::var_os("LOCALAPPDATA"));
        preview_qa::isolated_desktop(|| run(Run::HoverCheck(bridge_check)).unwrap());
        return;
    }
    let temp = std::env::temp_dir();
    let root = temp.join(format!("HarborDock-Size-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "window::sizing::tests::studio_preview_save_and_reopen_all_profiles",
            "--nocapture",
        ])
        .env(CHILD, &root)
        .env("LOCALAPPDATA", &root)
        .env("APPDATA", root.join("roaming"))
        .env("HARBORDOCK_WALLPAPER_LIBRARY", root.join("wallpapers"))
        .status()
        .unwrap();
    assert!(result.success());
    let saved = shell_state::load_in(&root);
    assert_eq!(saved.classic_dock_size.scale, 110);
    assert_eq!(saved.fusion_dock_size.scale, 82);
    assert_eq!(saved.smooth_dock_size.scale, 50);
    assert_eq!(
        root.canonicalize().unwrap().parent(),
        Some(temp.canonicalize().unwrap().as_path())
    );
    std::fs::remove_dir_all(root).unwrap();
}
