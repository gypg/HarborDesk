use super::*;
use crate::scene::smooth::StatusKind;

pub(super) unsafe fn query(dock: HWND, selector: usize, index: isize) -> isize {
    if !telemetry::content::active() {
        return -2;
    }
    let viewport = view(dock);
    with(|ui| match selector {
        0 => 0x53345031,
        1 if ui.scene.smooth.is_some() => 2,
        1 => isize::from(ui.macos_style),
        2 => ui.scene.hot.map_or(-1, |slot| slot as isize),
        3 => isize::from(ui.scene.capsule.open()),
        4 => (ui.scene.capsule.phase() * 1000.).round() as isize,
        5 => (ui.scene.width * 100.).round() as isize,
        6 => {
            let widest = ui.scene.slots.iter().map(|slot| slot.width).fold(0., f32::max);
            (widest * 100.).round() as isize
        }
        7 => ui.scene.smooth.as_ref().map_or(0, |status| match status.kind {
            StatusKind::Media => 1,
            StatusKind::Download => 2,
            _ => 0,
        }),
        8 => isize::from(ui.reduced),
        9 => ui.scene.order.len() as isize,
        10 => usize::try_from(index)
            .ok()
            .and_then(|position| ui.scene.order.get(position))
            .and_then(|slot| ui.scene.slots.get(*slot))
            .map_or(-1, |slot| {
                let horizontal = viewport.ox + viewport.px(slot.x + slot.width * 0.5);
                let vertical = viewport.oy + viewport.px(slot.y + slot.height * 0.5);
                horizontal as u16 as isize | ((vertical as u16 as isize) << 16)
            }),
        11 => viewport.dpi as isize,
        #[cfg(feature = "content-qa")]
        12..=18 => smooth::owned_query(ui, selector),
        19 | 20 if ui.scene.smooth.is_some() => {
            let areas = if selector == 19 {
                ui.scene.smooth_paint_areas()
            } else {
                ui.scene.smooth_areas()
            };
            areas.map_or(-2, |layout| (layout.islands[0].x * 100.).round() as isize)
        }
        21 if ui.scene.smooth.is_some() => isize::from(ui.scene.smooth_layout_tween.moving()),
        22 if ui.scene.smooth.is_some() => {
            use harbor_app_preferences::smooth_layout::Section::*;
            match ui.scene.section_order {
                [Tools, Apps, Status] => 0,
                [Status, Apps, Tools] => 1,
                _ => -2,
            }
        }
        _ => -2,
    })
    .unwrap_or(-2)
}
