use super::*;
use crate::scene::sizing::{EditMode, Grip};
use harbor_app_preferences::shell_state::{self, DockSize};
use harbor_studio::bridge::{DOCK_MIN_LENGTH, EDIT_DOCK_PLATE, EDIT_DOCK_SCALE};

#[cfg(test)]
mod tests;

pub(super) const TIMEOUT: usize = 0x4853;

#[derive(Default)]
pub(super) struct Editor {
    pub draft: Option<DockSize>,
    drag: Option<Drag>,
    error: Option<String>,
}

impl Editor {
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }
}

#[derive(Clone, Copy)]
struct Drag {
    grip: Grip,
    edge: Edge,
    origin: POINT,
    initial: DockSize,
    classic: bool,
    depth_px: f32,
    length_px: f32,
    span_px: f32,
    minimum: u8,
}

impl Drag {
    fn new(grip: Grip, origin: POINT, viewport: View, scene: &Scene) -> Self {
        let plate = scene.plate();
        let scale = viewport.dpi as f32 / 96.;
        let extra = match grip {
            Grip::Scale if scene.macos_style => 16.,
            Grip::Scale => 18.,
            _ => 0.,
        };
        Self {
            grip,
            edge: viewport.dock_edge,
            origin,
            initial: scene.strip.size,
            classic: scene.macos_style,
            depth_px: (plate.height + extra) * scale,
            length_px: plate.width * scale,
            span_px: scene.strip.span * scale,
            minimum: scene.minimum_length(),
        }
    }

    fn at(self, cursor: POINT) -> DockSize {
        let horizontal = cursor.x - self.origin.x;
        let vertical = cursor.y - self.origin.y;
        let (along, inward) = match self.edge {
            Edge::Bottom => (horizontal, -vertical),
            Edge::Top => (horizontal, vertical),
            Edge::Left => (vertical, horizontal),
            Edge::Right => (vertical, -horizontal),
        };
        let mut size = self.initial;
        let ratio = 1. + inward as f32 / self.depth_px.max(1.);
        match self.grip {
            Grip::Scale => size.scale = (size.scale as f32 * ratio).round() as u8,
            Grip::Thickness => size.thickness = (size.thickness as f32 * ratio).round() as u8,
            Grip::Start | Grip::End => {
                if along.abs() < 2 {
                    return size;
                }
                let direction = if self.grip == Grip::Start { -2. } else { 2. };
                let length = self.length_px + direction * along as f32;
                let percent = (length * 100. / self.span_px.max(1.)).round() as u8;
                size.length = if percent < self.minimum { 0 } else { percent };
            }
        }
        size.constrained(self.classic)
    }
}

pub(super) unsafe fn publish_minimum(dock: HWND, scene: &Scene) {
    SetPropW(dock, DOCK_MIN_LENGTH, scene.minimum_length() as isize);
}

pub(super) fn active() -> bool {
    with(|ui| ui.scene.edit.is_some()).unwrap_or(false)
}

pub(super) fn hint(ui: &Ui) -> Option<String> {
    let mode = ui.scene.edit?;
    if let Some(error) = &ui.sizing.error {
        return Some(error.clone());
    }
    let size = ui.scene.strip.size;
    let language = ui.prefs.language;
    let message = match mode {
        EditMode::Overall => format!(
            "{} {}%",
            tr(language, "整体大小", "整體大小", "Scale"),
            size.scale
        ),
        EditMode::Plate => {
            let length = if size.length == 0 {
                tr(language, "随内容", "隨內容", "Auto").to_owned()
            } else {
                format!("{}%", size.length.max(ui.scene.minimum_length()))
            };
            format!(
                "{} {} · {} {}%",
                tr(language, "长度", "長度", "Length"),
                length,
                tr(language, "厚度", "厚度", "Depth"),
                size.thickness
            )
        }
    };
    Some(format!("{message} · Esc"))
}

unsafe fn redraw(dock: HWND) {
    if !edge_host::active() {
        return;
    }
    if let Err(error) = edge_host::position(dock, true) {
        with(|ui| ui.notice = Some(error));
    }
    refresh(dock);
    if active() {
        hover_label::sync(dock);
    }
}

unsafe fn arm(dock: HWND) {
    if SetTimer(dock, TIMEOUT, 15000, None) == 0 {
        cancel(dock);
    }
}

pub(super) unsafe fn cancel(dock: HWND) -> bool {
    let Some(dragging) = with(|ui| {
        if ui.scene.edit.is_none() && ui.sizing.draft.is_none() {
            return None;
        }
        ui.scene.edit = None;
        Some(std::mem::take(&mut ui.sizing).dragging())
    })
    .flatten() else {
        return false;
    };
    KillTimer(dock, TIMEOUT);
    if dragging && GetCapture() == dock {
        ReleaseCapture();
    }
    hover_label::hide();
    redraw(dock);
    true
}

pub(super) unsafe fn reload(dock: HWND) {
    let shell = shell_state::load_from_env();
    let notify = with(|ui| {
        let old_scale = ui.dock_size.scale;
        if ui.scene.style() == shell.dock_style() {
            ui.dock_size = shell.dock_size();
        }
        ui.action_log.is_none() && old_scale != ui.dock_size.scale
    });
    if !cancel(dock) {
        redraw(dock);
    }
    if notify == Some(true) {
        harbor_studio::notify_studio_state_changed();
    }
}

pub(super) unsafe fn preview(dock: HWND, code: usize) {
    if code == 0 {
        cancel(dock);
        return;
    }
    let Some(first) = with(|ui| {
        if ui.edge.is_none() || ui.pressed.is_some() || ui.sizing.dragging() {
            return None;
        }
        let size = DockSize::from_preview(code, ui.scene.style())?;
        ui.scene.edit = None;
        Some(ui.sizing.draft.replace(size).is_none())
    })
    .flatten() else {
        return;
    };
    if first {
        settle(dock);
    }
    redraw(dock);
    arm(dock);
}

unsafe fn settle(dock: HWND) {
    window_preview::hide();
    hover_label::hide();
    with(|ui| {
        ui.scene.pointer(None);
        ui.scene.step(1. / 60., true);
    });
    edge_host::reveal_for_edit(dock);
}

pub(super) unsafe fn begin(dock: HWND, command: usize) {
    let mode = match command {
        EDIT_DOCK_SCALE => EditMode::Overall,
        EDIT_DOCK_PLATE => EditMode::Plate,
        _ => return,
    };
    if with(|ui| ui.edge.is_none() || ui.pressed.is_some() || ui.sizing.dragging()) != Some(false) {
        return;
    }
    with(|ui| {
        ui.sizing = Editor::default();
        ui.scene.capsule = Default::default();
        ui.scene.edit = Some(mode);
    });
    settle(dock);
    redraw(dock);
    arm(dock);
}

unsafe fn point(dock: HWND, param: LPARAM) -> (Option<Grip>, POINT) {
    let mut cursor = POINT {
        x: param as i16 as i32,
        y: (param >> 16) as i16 as i32,
    };
    let (along, depth) = view(dock).pos(cursor.x, cursor.y);
    let grip = with(|ui| ui.scene.grip_at(along, depth)).flatten();
    ClientToScreen(dock, &mut cursor);
    (grip, cursor)
}

unsafe fn commit(dock: HWND, size: DockSize) {
    let Some((style, interactive, before)) = with(|ui| {
        ui.sizing.draft = None;
        (ui.scene.style(), ui.action_log.is_none(), ui.dock_size)
    }) else {
        return;
    };
    if size != before {
        let result = if interactive {
            shell_state::save_dock_size(style, size)
        } else {
            Ok(())
        };
        match result {
            Ok(()) => {
                with(|ui| ui.dock_size = size);
                if interactive {
                    harbor_studio::notify_studio_state_changed();
                }
            }
            Err(error) => {
                with(|ui| ui.sizing.error = Some(error));
            }
        }
    }
    redraw(dock);
    arm(dock);
}

pub(super) unsafe fn down(dock: HWND, param: LPARAM, reset: bool) {
    let (grip, cursor) = point(dock, param);
    let Some(grip) = grip else {
        cancel(dock);
        return;
    };
    let viewport = view(dock);
    let Some(drag) = with(|ui| {
        ui.sizing.error = None;
        Drag::new(grip, cursor, viewport, &ui.scene)
    }) else {
        return;
    };
    if reset {
        let mut size = drag.initial;
        match grip {
            Grip::Scale => size.scale = 100,
            Grip::Thickness => size.thickness = 100,
            Grip::Start | Grip::End => size.length = 0,
        }
        commit(dock, size);
        return;
    }
    SetCapture(dock);
    if GetCapture() == dock {
        KillTimer(dock, TIMEOUT);
        with(|ui| ui.sizing.drag = Some(drag));
    }
}

pub(super) unsafe fn moved(dock: HWND, param: LPARAM) {
    let (hover, cursor) = point(dock, param);
    let drag = with(|ui| ui.sizing.drag).flatten();
    if let Some(grip) = drag.map(|drag| drag.grip).or(hover) {
        let vertical = matches!(edge_host::current_edge(), Edge::Left | Edge::Right);
        let shape = if grip.along() == vertical {
            IDC_SIZENS
        } else {
            IDC_SIZEWE
        };
        SetCursor(LoadCursorW(0, shape));
    }
    if let Some(drag) = drag {
        let draft = drag.at(cursor);
        if with(|ui| ui.sizing.draft.replace(draft)) != Some(Some(draft)) {
            redraw(dock);
        }
    }
}

pub(super) unsafe fn up(dock: HWND, param: LPARAM) {
    let Some(drag) = with(|ui| ui.sizing.drag.take()).flatten() else {
        return;
    };
    let (_, cursor) = point(dock, param);
    if GetCapture() != dock {
        cancel(dock);
        return;
    }
    ReleaseCapture();
    commit(dock, drag.at(cursor));
}

pub(super) unsafe fn lost_capture(dock: HWND) {
    if with(|ui| ui.sizing.dragging()) == Some(true) {
        cancel(dock);
    }
}
