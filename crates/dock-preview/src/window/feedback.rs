use super::*;
use crate::running_apps::WindowTarget;

pub(super) const CLEAR_LAUNCH: usize = 0x484c;

pub(super) unsafe fn register(hwnd: HWND) {
    let message = RegisterWindowMessageW(wide("SHELLHOOK").as_ptr());
    if message != 0 && RegisterShellHookWindow(hwnd) != 0 {
        with(|ui| ui.shell_message = message);
    }
}

pub(super) unsafe fn release(hwnd: HWND) {
    KillTimer(hwnd, CLEAR_LAUNCH);
    if with(|ui| ui.shell_message != 0) == Some(true) {
        DeregisterShellHookWindow(hwnd);
    }
}

pub(super) unsafe fn launch(hwnd: HWND, slot: usize) {
    let Some(moving) = with(|ui| {
        let moving = ui.motion.launch && !ui.reduced && !ui.policy.pause_background_effects;
        ui.scene.mark_launch(slot, moving).then_some(moving)
    })
    .flatten() else {
        return;
    };
    if SetTimer(hwnd, CLEAR_LAUNCH, 620, None) == 0 {
        with(|ui| ui.scene.clear_launch());
    }
    if moving {
        animate(hwnd);
    } else {
        refresh(hwnd);
    }
}

pub(super) unsafe fn clear_launch(hwnd: HWND) {
    KillTimer(hwnd, CLEAR_LAUNCH);
    if with(|ui| ui.scene.clear_launch()) == Some(true) {
        refresh(hwnd);
    }
}

pub(super) unsafe fn shell_event(hwnd: HWND, event: u32, source: HWND) {
    if source == 0 || !edge_host::active() {
        return;
    }
    if matches!(
        event & !HSHELL_HIGHBIT,
        HSHELL_WINDOWACTIVATED | HSHELL_WINDOWDESTROYED
    ) {
        if with(|ui| ui.scene.acknowledge_window(source)) == Some(true) {
            refresh(hwnd);
        }
        return;
    }
    if event != (HSHELL_REDRAW | HSHELL_HIGHBIT) || source == GetForegroundWindow() {
        return;
    }
    let mut pid = 0;
    GetWindowThreadProcessId(source, &mut pid);
    let target = WindowTarget { hwnd: source, pid };
    if !target.is_current() {
        return;
    }
    let visible = IsWindowVisible(hwnd) != 0;
    let changed = with(|ui| {
        let moving =
            visible && ui.motion.attention && !ui.reduced && !ui.policy.pause_background_effects;
        ui.scene.notify_window(target, moving).then_some(moving)
    })
    .flatten();
    match changed {
        Some(true) => animate(hwnd),
        Some(false) if visible => refresh(hwnd),
        _ => {}
    }
}
