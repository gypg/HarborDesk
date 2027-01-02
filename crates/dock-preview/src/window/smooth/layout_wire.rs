use super::super::Ui;
use crate::chrome::View;
use crate::scene::smooth::layout_tween::Map;
use harbor_dock_core::reflection::Edge;

pub(in crate::window) fn prepare(ui: &mut Ui, view: View, client_origin: [f32; 2]) -> bool {
    if ui.live.is_none() || ui.scene.smooth.is_none() {
        ui.scene.smooth_layout_tween = Default::default();
        return false;
    }
    let immediate = ui.reduced
        || ui.policy.pause_background_effects
        || ui.display.suspended
        || ui.palette.is_some_and(|palette| palette.high_contrast);
    if immediate {
        ui.scene.capsule.step(0.0, true);
    }
    let Some(targets) = ui.scene.smooth_layout_targets(view) else {
        ui.scene.smooth_layout_tween = Default::default();
        return false;
    };
    ui.scene.smooth_layout_tween.prepare(
        Map {
            scale: view.dpi as f32 / 96.0,
            origin: [
                client_origin[0] + view.ox as f32,
                client_origin[1] + view.oy as f32,
            ],
            edge: if view.edge {
                view.dock_edge
            } else {
                Edge::Bottom
            },
            edge_dock: view.edge,
        },
        targets,
        ui.scene.pin_revision,
        ui.scene.smooth_joined,
        immediate,
    )
}
