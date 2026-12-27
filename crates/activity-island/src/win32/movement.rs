use super::*;

#[derive(Clone, Copy)]
pub(super) struct Press {
    start: POINT,
    center: i32,
    top: i32,
    can_toggle: bool,
    pub(super) moved: bool,
}

fn default_top(state: &State, area: RECT) -> i32 {
    if state.shape == IslandShape::Notch {
        area.top
    } else {
        area.top + (8.0 * state.scale).round() as i32
    }
}

pub(super) unsafe fn begin(hwnd: HWND, cell: &Slot, left: i32, top: i32, can_toggle: bool) {
    let mut start = POINT { x: left, y: top };
    let mut bounds: RECT = zeroed();
    if ClientToScreen(hwnd, &mut start) == 0 || GetWindowRect(hwnd, &mut bounds) == 0 {
        return;
    }
    SetCapture(hwnd);
    if GetCapture() == hwnd {
        let mut state = cell.borrow_mut();
        state.movement = Some(Press {
            start,
            center: bounds.left + (bounds.right - bounds.left) / 2,
            top: bounds.top + (PAD_TOP * state.scale).round() as i32,
            can_toggle,
            moved: false,
        });
    }
}

pub(super) unsafe fn update(hwnd: HWND, cell: &Slot, left: i32, top: i32) {
    let mut cursor = POINT { x: left, y: top };
    if ClientToScreen(hwnd, &mut cursor) == 0 {
        return;
    }
    let Some(press) = cell.borrow().movement else {
        return;
    };
    if !press.moved
        && cursor.x.abs_diff(press.start.x) < GetSystemMetrics(SM_CXDRAG).max(1) as u32
        && cursor.y.abs_diff(press.start.y) < GetSystemMetrics(SM_CYDRAG).max(1) as u32
    {
        return;
    }
    let area = monitor_work_area(hwnd);
    {
        let mut state = cell.borrow_mut();
        state.movement = Some(Press {
            moved: true,
            ..press
        });
        let scale = state.scale.max(0.25);
        let center = area.left + (area.right - area.left) / 2;
        let preferred_top = default_top(&state, area);
        let next_center = press.center + (cursor.x - press.start.x);
        let next_top = press.top + (cursor.y - press.start.y);
        state.snap_center_guide = next_center.abs_diff(center) <= (18.0 * scale).round() as u32;
        state.anchor_center_x = if state.snap_center_guide {
            center
        } else {
            next_center
        };
        state.anchor_top_y = if next_top.abs_diff(preferred_top) <= (14.0 * scale).round() as u32 {
            preferred_top
        } else {
            next_top.max(area.top)
        };
    }
    present_now(hwnd);
}

pub(super) unsafe fn finish(hwnd: HWND, cell: &Slot, left: i32, top: i32) {
    if GetCapture() != hwnd {
        SendMessageW(hwnd, WM_CANCELMODE, 0, 0);
        return;
    }
    update(hwnd, cell, left, top);
    let Some(press) = cell.borrow_mut().movement.take() else {
        return;
    };
    ReleaseCapture();
    if !press.moved {
        if press.can_toggle {
            toggle(hwnd);
        }
        return;
    }
    let (offset, top, persist) = {
        let mut state = cell.borrow_mut();
        let area = state.last_monitor_area;
        let scale = state.scale.max(0.25);
        let center = area.left + (area.right - area.left) / 2;
        state.saved_offset_x = ((state.anchor_center_x - center) as f32 / scale).round() as i32;
        state.saved_top_y = (state.anchor_top_y.abs_diff(default_top(&state, area)) > 2)
            .then(|| ((state.anchor_top_y - area.top).max(0) as f32 / scale).round() as i32);
        if state.snap_center_guide && !state.expanded {
            state.notices.push(
                ToastKind::Confirmation,
                "已磁吸居中".into(),
                0x38BDF8,
                false,
                1600,
            );
        }
        state.snap_center_guide = false;
        (
            state.saved_offset_x,
            state.saved_top_y,
            state.is_default_profile,
        )
    };
    if persist {
        if let Err(error) = harbor_app_preferences::shell_state::update_in_env(|saved| {
            saved.island_offset_x = offset;
            saved.island_top_y = top;
        }) {
            harbor_app_preferences::runtime_log::error("island-position", error);
        }
    }
    sync_targets(hwnd, false);
}
