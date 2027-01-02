//! Window adapter for durable layout edits and captured gestures. No filesystem work in frame updates.
use super::*;
use harbor_dock_pins::{gesture::End, store, Key, Layout, Program};
use std::path::PathBuf;

pub(super) struct RunningDrag {
    pub handle: usize,
    pub path: PathBuf,
    pub key: Option<String>,
    pub origin: [i32; 2],
    pub slop: [i32; 2],
    pub active: bool,
}

pub(super) enum FinishOutcome {
    Pinned(End),
    PinRunning { path: PathBuf, at: usize },
    MoveRunning { key: String, at: usize },
    RemovePinned(Key),
    RunningCancelled,
}

const UNPIN_DISTANCE: f32 = 36.0;
const PIN_FULL: &str = "固定应用已满，右键打开「固定设置」调整上限，或先取消固定。";

fn is_drag_remove_zone(scene: &Scene, key: Key, x: f32, y: f32) -> bool {
    if !matches!(key, Key::App(_) | Key::Folder(_)) {
        return false;
    }
    let plate = scene.plate();
    y < plate.y - UNPIN_DISTANCE
        || y > plate.y + plate.height + UNPIN_DISTANCE
        || x < plate.x - UNPIN_DISTANCE
        || x > plate.x + plate.width + UNPIN_DISTANCE
}

pub(super) fn initial(read: bool) -> (Layout, Option<PathBuf>, Option<String>) {
    if !read {
        return (Layout::default(), None, None);
    }
    match store::directory() {
        Ok(dir) => match store::load(&dir) {
            Ok(layout) => (layout, Some(dir), None),
            Err(e) => (Layout::default(), Some(dir), Some(e)),
        },
        Err(e) => (Layout::default(), None, Some(e)),
    }
}
unsafe fn install(h: HWND, layout: Layout, selected: Option<Key>) {
    let (cache, prev_canvas, style) =
        with(|ui| (ui.scene.artwork_for(&ui.layout), ui.scene.canvas_width, ui.scene.style()))
            .unwrap_or_else(|| (Vec::new(), crate::scene::WIDTH as f32, DockStyle::Fusion));
    let mut scene = Scene::from_cached_layout(&layout, &cache);
    scene.set_style(style);
    let pick = selected.and_then(|k| scene.handle(k));
    with(|u| {
        u.layout = layout;
        scene.set_smooth_layout(
            u.scene.section_order,
            std::mem::take(&mut u.scene.hidden_modules),
            std::mem::take(&mut u.scene.smooth_items),
        );
        scene.fit_strip(u.scene.strip);
        scene.smooth = u.scene.smooth.take();
        scene.smooth_progress = std::mem::take(&mut u.scene.smooth_progress);
        scene.smooth_layout_tween = std::mem::take(&mut u.scene.smooth_layout_tween);
        scene.smooth_layout_tween.reflow();
        scene.smooth_joined = u.scene.smooth_joined;
        scene.readings = std::mem::take(&mut u.scene.readings);
        scene.smooth_pins = std::mem::take(&mut u.scene.smooth_pins);
        scene.pin_revision = u.scene.pin_revision.wrapping_add(1);
        u.scene = scene;
        u.selected = pick.filter(|_| u.scene.apps_visible());
        u.running_signature.clear();
    });
    if h != 0 {
        super::sync_running_apps(h);
        let next_canvas = with(|u| u.scene.canvas_width).unwrap_or(prev_canvas);
        if (next_canvas - prev_canvas).abs() > 1.0 && edge_host::active() {
            let _ = edge_host::anchor(h);
        }
    }
}
unsafe fn edit(
    h: HWND,
    f: impl FnOnce(&mut Layout) -> Result<(Option<Key>, String), String>,
) -> Result<String, String> {
    let (previous, dir, pick) = with(|u| {
        (
            u.layout.clone(),
            u.persist_dir.clone(),
            u.selected.and_then(|i| u.scene.key(i)),
        )
    })
    .ok_or("窗口已关闭")?;
    let dir = dir.ok_or("没有可写的固定项配置目录。")?;
    let mut next = previous.clone();
    let (selected, note) = f(&mut next)?;
    match store::commit(&dir, &previous, &next) {
        Ok(()) => {
            if next != previous {
                let count_changed = next.pin_count() != previous.pin_count();
                install(h, next, selected.or(pick));
                if count_changed {
                    harbor_studio::notify_studio_state_changed();
                }
            }
            Ok(note)
        }
        Err(e) => {
            if let Ok(current) = store::load(&dir) {
                if current != previous {
                    install(h, current, pick);
                    return Err("布局已被其他窗口修改。已加载新布局，请重试。".into());
                }
            }
            Err(e)
        }
    }
}
pub(super) unsafe fn pin(h: HWND, path: &Path, at: usize) -> Result<String, String> {
    if path.is_dir() {
        return edit(h, |layout| {
            let key = layout.pin_folder(path, at)?;
            let label = layout.title(key).ok_or("文件夹已移除")?;
            Ok((Some(key), format!("已固定文件夹堆栈：{label}")))
        });
    }
    let item = Program::resolve(path)?;
    let label = item.title();
    let limit = with(|ui| ui.pin_limit).ok_or("窗口已关闭")?;
    edit(h, |layout| {
        let key = layout.pin_with_limit(item, at, limit)?;
        Ok((Some(key), format!("已固定：{label}")))
    })
}
pub(super) unsafe fn remove(h: HWND, k: Key) -> Result<String, String> {
    edit(h, |l| {
        let label = l.title(k).ok_or("固定项已移除")?;
        l.remove(k);
        Ok((None, format!("已移除：{label}")))
    })
}
unsafe fn reorder(h: HWND, k: Key, to: usize) -> Result<String, String> {
    edit(h, |l| {
        if l.position(k).is_none() {
            return Err("该图标已不在布局中。".into());
        }
        let changed = l.move_to(k, to);
        Ok((
            Some(k),
            if changed {
                "图标顺序已保存"
            } else {
                "图标位置未变"
            }
            .into(),
        ))
    })
}
fn xy(l: LPARAM) -> [i32; 2] {
    [l as i16 as i32, (l >> 16) as i16 as i32]
}
pub(super) unsafe fn arm(h: HWND, handle: usize, l: LPARAM) {
    let dpi = GetDpiForWindow(h).max(96);
    let slop = [SM_CXDRAG, SM_CYDRAG].map(|m| GetSystemMetricsForDpi(m, dpi));
    let pt = xy(l);
    with(|u| {
        if let Some(k) = u.scene.key(handle) {
            u.gesture.begin(k, pt, slop);
            u.running_drag = None;
        } else if let Some(path) = u.scene.app_path(handle).cloned() {
            u.running_drag = Some(RunningDrag {
                handle,
                path,
                key: u.scene.running_key(handle).map(str::to_owned),
                origin: pt,
                slop,
                active: false,
            });
        }
    });
}
pub(super) unsafe fn moved(h: HWND, l: LPARAM) -> bool {
    let pt = xy(l);
    if let Some((first, active)) = with(|u| {
        let rd = u.running_drag.as_mut()?;
        let was_active = rd.active;
        if !rd.active {
            let dx = (pt[0] - rd.origin[0]).abs();
            let dy = (pt[1] - rd.origin[1]).abs();
            if dx >= rd.slop[0].max(4) || dy >= rd.slop[1].max(4) {
                rd.active = true;
            }
        }
        Some((!was_active && rd.active, rd.active))
    })
    .flatten()
    {
        if !active {
            return false;
        }
        let (x, y) = view(h).pos(pt[0], pt[1]);
        let (changed, ghost_info) = with(|u| {
            let insertion = u.scene.left_segment_insertion(x, y);
            let handle = u.running_drag.as_ref().map(|r| r.handle);
            let running = handle.and_then(|id| u.scene.running_insertion(x, y, id));
            let full = running.is_none() && u.pin_limit_reached();
            let gap_pos = insertion.filter(|_| !full).map(|(idx, _)| u.scene.left_segment_gap_order_pos(idx))
                .or(running.map(|(_, _, pos)| pos));
            let gap_changed = u.scene.set_drag_gap(handle, gap_pos);
            if first {
                u.scene.pointer(None);
            }
            let next_notice = if full {
                PIN_FULL
            } else if insertion.is_some() {
                "松开以固定到 Dock  ·  Esc 取消"
            } else if running.is_some() {
                "松开以调整应用顺序  ·  Esc 取消"
            } else if handle.is_some_and(|slot| u.scene.is_recent(slot)) {
                "拖到固定区  ·  Esc 取消"
            } else {
                "拖动排序，或拖到左侧固定  ·  Esc 取消"
            };
            let notice_changed = u.notice.as_deref() != Some(next_notice);
            let changed = if first || gap_changed || notice_changed {
                u.notice = Some(next_notice.into());
                true
            } else {
                false
            };
            let title = handle.map(|id| u.scene.name(id).to_owned()).unwrap_or_default();
            let art = handle.and_then(|id| u.scene.pin_art(id).cloned());
            let state = if full {
                drag_ghost::GhostState::PinFull
            } else if insertion.is_some() {
                drag_ghost::GhostState::PinReady
            } else if running.is_some() {
                drag_ghost::GhostState::ReorderReady
            } else {
                drag_ghost::GhostState::PinHint
            };
            (changed, Some((title, art, state)))
        })
        .unwrap_or((false, None));
        if let Some((title, art, state)) = ghost_info {
            drag_ghost::show_or_move(h, pt, &title, art.as_ref(), state);
        }
        if changed {
            animate(h);
            refresh(h);
        }
        return true;
    }
    let Some((key, first)) = with(|u| {
        let first = u.gesture.dragging().is_none();
        u.gesture.moved(pt).map(|key| (key, first))
    })
    .flatten() else {
        return false;
    };
    let (x, y) = view(h).pos(pt[0], pt[1]);
    let (changed, ghost_info) = with(|u| {
        let skip = u.scene.handle(key);
        let removing = is_drag_remove_zone(&u.scene, key, x, y);
        let to = if removing {
            None
        } else {
            u.scene.insertion(x, y, skip)
        };
        let gap_pos = to.map(|idx| u.scene.layout_gap_order_pos(idx, skip));
        let gap_changed = u.scene.set_drag_gap(skip, gap_pos);
        if first {
            u.scene.pointer(None);
            u.selected = skip;
        }
        let has_marker = u.scene.drag_marker.is_some();
        let removable = matches!(key, Key::App(_) | Key::Folder(_));
        let next_notice = if removing {
            "松开取消固定  ·  Esc 取消拖动"
        } else if removable && has_marker {
            "松开换位，保持固定  ·  拖离 Dock 可取消固定"
        } else if removable {
            "继续拖出可取消固定，松开则保留原位"
        } else if has_marker {
            "松开以放到竖线处  ·  Esc 取消"
        } else {
            "松开取消排序"
        };
        let notice_changed = u.notice.as_deref() != Some(next_notice);
        let changed = if first || gap_changed || notice_changed {
            u.notice = Some(next_notice.into());
            true
        } else {
            false
        };
        let title = skip.map(|id| u.scene.name(id).to_owned()).unwrap_or_default();
        let art = skip.and_then(|id| u.scene.pin_art(id).cloned());
        let state = if removing {
            drag_ghost::GhostState::RemoveReady
        } else if removable && has_marker {
            drag_ghost::GhostState::MovePinned
        } else if removable {
            drag_ghost::GhostState::RemoveHint
        } else if has_marker {
            drag_ghost::GhostState::ReorderReady
        } else {
            drag_ghost::GhostState::Cancel
        };
        (changed, Some((title, art, state)))
    })
    .unwrap_or((false, None));
    if let Some((title, art, state)) = ghost_info {
        drag_ghost::show_or_move(h, pt, &title, art.as_ref(), state);
    }
    if changed {
        animate(h);
        refresh(h);
    }
    true
}
pub(super) unsafe fn cancel(h: HWND) -> bool {
    drag_ghost::hide();
    let (was, drag) = with(|u| {
        let run_drag = u.running_drag.take();
        let run_active = run_drag.as_ref().is_some_and(|r| r.active);
        let drag = u.gesture.dragging().is_some() || run_active;
        let g = u.gesture.cancel();
        let p = u.pressed.take();
        u.scene.set_drag_gap(None, None);
        u.scene.drag_marker = None;
        if drag {
            u.notice = Some(if run_active { "已取消拖动" } else { "已取消排序" }.into());
        }
        (g || run_drag.is_some() || p.is_some(), drag)
    })
    .unwrap_or_default();
    if drag {
        refresh(h);
        animate(h);
    }
    was
}
pub(super) unsafe fn finish(h: HWND, l: LPARAM, hit: Option<usize>) -> FinishOutcome {
    drag_ghost::hide();
    let pt = xy(l);
    let (x, y) = view(h).pos(pt[0], pt[1]);
    with(|u| {
        if let Some(rd) = u.running_drag.take() {
            u.scene.set_drag_gap(None, None);
            u.scene.drag_marker = None;
            if rd.active {
                return if let Some((at, _)) = u.scene.left_segment_insertion(x, y) {
                    if u.pin_limit_reached() {
                        u.notice = Some(PIN_FULL.into());
                        FinishOutcome::RunningCancelled
                    } else {
                        FinishOutcome::PinRunning { path: rd.path, at }
                    }
                } else if let (Some(key), Some((at, _, _))) = (rd.key, u.scene.running_insertion(x, y, rd.handle)) {
                    FinishOutcome::MoveRunning { key, at }
                } else {
                    u.notice = Some("已取消拖动".into());
                    FinishOutcome::RunningCancelled
                };
            }
            return FinishOutcome::Pinned(End::Cancel);
        }
        let drag = u.gesture.dragging();
        let removing_key = drag.filter(|&k| is_drag_remove_zone(&u.scene, k, x, y));
        let at = if removing_key.is_some() {
            None
        } else {
            drag.and_then(|k| u.scene.insertion(x, y, u.scene.handle(k)))
        };
        let outcome = u.gesture.release(hit.and_then(|id| u.scene.key(id)), at);
        u.scene.set_drag_gap(None, None);
        u.scene.drag_marker = None;
        if let Some(rm_key) = removing_key {
            return FinishOutcome::RemovePinned(rm_key);
        }
        if drag.is_some() && outcome == End::Cancel {
            u.notice = Some("已取消排序".into());
        }
        FinishOutcome::Pinned(outcome)
    })
    .unwrap_or(FinishOutcome::Pinned(End::Cancel))
}
pub(super) unsafe fn apply_move(h: HWND, k: Key, to: usize) {
    let note = reorder(h, k, to).unwrap_or_else(|e| e);
    with(|u| u.notice = Some(note));
    refresh(h);
    animate(h);
}
pub(super) unsafe fn apply_remove(h: HWND, k: Key) {
    let note = remove(h, k).unwrap_or_else(|e| e);
    with(|u| u.notice = Some(note));
    refresh(h);
    animate(h);
}
pub(super) unsafe fn apply_pin_running(h: HWND, path: &Path, at: usize) {
    let note = pin(h, path, at).unwrap_or_else(|e| e);
    with(|u| u.notice = Some(note));
    refresh(h);
    animate(h);
}
pub(super) unsafe fn apply_running_move(h: HWND, key: &str, at: usize) {
    let moved = with(|u| {
        let visible = u.scene.visible_running_keys();
        let changed = crate::running_apps::move_in_visible_order(
            &mut u.running_order,
            &visible,
            key,
            at,
        );
        if changed {
            if let Some(dir) = u.persist_dir.as_deref() {
                let _ = crate::running_apps::save_order(dir, &u.running_order);
            }
            u.running_signature.clear();
            u.notice = Some("应用顺序已调整".into());
        }
        changed
    })
    .unwrap_or(false);
    if moved {
        super::sync_running_apps(h);
    }
    refresh(h);
    animate(h);
}
pub(super) unsafe fn reload_from_disk(h: HWND) {
    let dir = with(|u| u.persist_dir.clone()).flatten();
    let Some(dir) = dir else {
        return;
    };
    if let Ok(next) = store::load(&dir) {
        let changed = with(|u| u.layout != next).unwrap_or(false);
        if changed {
            let pick = with(|u| u.selected.and_then(|i| u.scene.key(i))).flatten();
            install(h, next, pick);
            refresh(h);
            animate(h);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use harbor_dock_pins::Builtin;

    #[test]
    fn unpin_uses_the_plate_edge_and_leaves_a_buffer_for_reordering() {
        let scene = Scene::default();
        let plate = scene.plate();
        let center = plate.x + plate.width / 2.0;
        for key in [Key::App(1), Key::Folder(1)] {
            assert!(!is_drag_remove_zone(&scene, key, plate.x + plate.width, 120.0));
            assert!(!is_drag_remove_zone(&scene, key, center, plate.y - 24.0));
            assert!(is_drag_remove_zone(&scene, key, center, plate.y - 44.0));
            assert!(is_drag_remove_zone(&scene, key, plate.x - 44.0, 120.0));
        }
        assert!(!is_drag_remove_zone(&scene, Key::Builtin(Builtin::Edge), center, -40.0));
    }
}
