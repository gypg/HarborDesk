use super::*;
use crate::window::{input, run, sync_running_apps, Run};
use std::collections::HashSet;

unsafe fn open(dock: HWND, item: usize) -> POINT {
    let icon = input::item_screen_rect(dock, item).unwrap();
    let cursor = POINT {
        x: (icon.left + icon.right) / 2,
        y: (icon.top + icon.bottom) / 2,
    };
    let mut client = cursor;
    assert_ne!(ScreenToClient(dock, &mut client), 0);
    let position = client.x as u16 as LPARAM | (client.y as u16 as LPARAM) << 16;
    SendMessageW(dock, WM_MOUSEMOVE, 0, position);
    assert_eq!(with(|ui| ui.scene.hot), Some(Some(item)));
    tick_at(dock, cursor);
    STATE.with(|cell| cell.borrow_mut().pending.as_mut().unwrap().2 -= HOVER_OPEN_DELAY);
    tick_at(dock, cursor);
    cursor
}

unsafe fn check_cards(expected: &[HWND]) {
    let host = STATE.with(|cell| cell.borrow().hwnd);
    assert_ne!(IsWindowVisible(host), 0);
    UpdateWindow(host);
    STATE.with(|cell| {
        let state = cell.borrow();
        let gallery = state.gallery.as_ref().unwrap();
        let windows = &gallery.source.windows;
        let handles: HashSet<_> = windows.iter().map(|window| window.target.hwnd).collect();
        let live = gallery.thumbnails.iter().flatten().count();
        let minimized = windows.iter().filter(|window| window.minimized).count();
        println!(
            "classic={} expected={} grouped={} cards={} minimized={minimized} live={live}",
            gallery.layout.anchor.macos,
            expected.len(),
            windows.len(),
            gallery.layout.cards.len()
        );
        assert_eq!(handles, expected.iter().copied().collect());
        assert_eq!(windows.len(), expected.len());
        assert_eq!(gallery.layout.cards.len(), expected.len());
        if DwmIsCompositionEnabled().is_ok_and(|enabled| enabled.as_bool()) {
            assert_eq!(live, expected.len());
        }
    });
}

unsafe fn check_dynamic(dock: HWND) -> Result<(), String> {
    with(|ui| ui.reduced = true);
    edge_host::toggle(dock)?;
    ShowWindow(dock, SW_SHOWNOACTIVATE);
    for classic in [false, true] {
        with(|ui| ui.set_style(classic));
        let main = test_windows(1)[0];
        sync_running_apps(dock);
        let slot = with(|ui| {
            ui.scene
                .order
                .iter()
                .copied()
                .find(|&slot| ui.scene.running_hwnd(slot) == Some(main))
        })
        .flatten()
        .unwrap();
        let owner = test_windows(1)[0];
        ShowWindow(owner, SW_HIDE);
        let player = test_windows(1)[0];
        SetWindowLongPtrW(player, GWL_EXSTYLE, 0);
        SetWindowLongPtrW(player, GWLP_HWNDPARENT, owner);
        let cursor = open(dock, slot);
        check_cards(&[main, player]);
        DestroyWindow(player);
        STATE
            .with(|cell| cell.borrow_mut().gallery.as_mut().unwrap().last_scan -= REFRESH_INTERVAL);
        tick_at(dock, cursor);
        check_cards(&[main]);
        let second = test_windows(1)[0];
        STATE
            .with(|cell| cell.borrow_mut().gallery.as_mut().unwrap().last_scan -= REFRESH_INTERVAL);
        tick_at(dock, cursor);
        check_cards(&[main, second]);
        hide();
        DestroyWindow(second);
        DestroyWindow(main);
        DestroyWindow(owner);
    }
    Ok(())
}

#[test]
fn hover_opens_with_latest_windows_and_tracks_secondary_changes() {
    isolated_desktop(|| run(Run::HoverCheck(check_dynamic)).unwrap());
}

unsafe fn check_edge(dock: HWND) -> Result<(), String> {
    assert_eq!(GetShellWindow(), 0);
    let pid: u32 = std::env::var("HARBOR_QA_EDGE_PID")
        .unwrap()
        .parse()
        .unwrap();
    let handles: Vec<HWND> = std::env::var("HARBOR_QA_EDGE_WINDOWS")
        .unwrap()
        .split(',')
        .map(|value| value.parse().unwrap())
        .collect();
    assert_eq!(handles.len(), 2);
    let overview = running_apps::overview_windows();
    let edge: HashSet<_> = overview
        .iter()
        .filter(|window| window.program == "msedge.exe" && window.target.pid == pid)
        .map(|window| window.target.hwnd)
        .collect();
    println!(
        "Private Edge: native={} overview={}",
        handles.len(),
        edge.len()
    );
    assert_eq!(edge, handles.iter().copied().collect());
    with(|ui| ui.reduced = true);
    edge_host::toggle(dock)?;
    ShowWindow(dock, SW_SHOWNOACTIVATE);
    for classic in [false, true] {
        with(|ui| {
            ui.set_style(classic);
            ui.dock_size = harbor_app_preferences::shell_state::DockSize {
                scale: if classic { 125 } else { 85 }, length: 93, thickness: 119,
            };
        });
        edge_host::reanchor(dock);
        sync_running_apps(dock);
        open(dock, 2);
        check_cards(&handles);
        hide();
    }
    Ok(())
}

#[test]
#[ignore = "requires two isolated Edge windows on a private desktop"]
fn real_edge_windows_reach_builtin_dock_hover() {
    run(Run::HoverCheck(check_edge)).unwrap();
}
