//! Window adapter for durable layout edits and captured gestures. No filesystem work in frame updates.
use super::*;
use harbor_dock_pins::{gesture::End, store, Key, Layout, Program};
use std::path::PathBuf;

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
fn install(layout: Layout, selected: Option<Key>) {
    let cache=with(|u|u.scene.artwork_for(&u.layout)).unwrap_or_default();
    let scene = Scene::from_cached_layout(&layout,&cache);
    let pick = selected.and_then(|k| scene.handle(k));
    with(|u| {
        u.layout = layout;
        u.scene = scene;
        u.selected = pick;
    });
}
fn edit(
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
                install(next, selected.or(pick));
            }
            Ok(note)
        }
        Err(e) => {
            if let Ok(current) = store::load(&dir) {
                if current != previous {
                    install(current, pick);
                    return Err("布局已被其他窗口修改。已加载新布局，请重试。".into());
                }
            }
            Err(e)
        }
    }
}
pub(super) fn pin(path: &Path, at: usize) -> Result<String, String> {
    let item = Program::resolve(path)?;
    let label = item.title();
    edit(|l| {
        let k = l.pin(item, at)?;
        Ok((Some(k), format!("已固定：{label}")))
    })
}
pub(super) fn remove(k: Key) -> Result<String, String> {
    edit(|l| {
        let label = l.program(k).ok_or("应用已移除")?.title();
        l.remove(k);
        Ok((None, format!("已移除：{label}")))
    })
}
fn reorder(k: Key, to: usize) -> Result<String, String> {
    edit(|l| {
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
    with(|u| {
        if let Some(k) = u.scene.key(handle) {
            u.gesture.begin(k, xy(l), slop);
        }
    });
}
pub(super) unsafe fn moved(h: HWND, l: LPARAM) -> bool {
    let pt = xy(l);
    let Some((key, first)) = with(|u| {
        let first = u.gesture.dragging().is_none();
        u.gesture.moved(pt).map(|key| (key, first))
    })
    .flatten() else {
        return false;
    };
    let (x, y) = view(h).pos(pt[0], pt[1]);
    let changed = with(|u| {
        let skip = u.scene.handle(key);
        let to = u.scene.insertion(x, y, skip);
        let marker = to.map(|index| {
            let mut order = u.scene.order.iter().copied().filter(|id| Some(*id) != skip);
            if let Some(id) = order.nth(index) {
                u.scene.slots[id].x - harbor_dock_core::GAP / 2.
            } else {
                u.scene
                    .order
                    .iter()
                    .rev()
                    .copied()
                    .find(|id| Some(*id) != skip)
                    .map(|id| {
                        let r = u.scene.slots[id];
                        r.x + r.width + harbor_dock_core::GAP / 2.
                    })
                    .unwrap_or(u.scene.left)
            }
        });
        let old = u.scene.drag_marker;
        u.scene.drag_marker = marker;
        if first {
            u.scene.pointer(None);
            u.ticking = false;
            if let Some(c) = &u.clock {
                c.pause();
            }
            u.selected = skip;
        }
        if first || marker != old {
            u.notice = Some(
                if marker.is_some() {
                    "松开以放到竖线处  ·  Esc 取消"
                } else {
                    "松开取消排序"
                }
                .into(),
            );
            true
        } else {
            false
        }
    })
    .unwrap_or(false);
    if first {
        KillTimer(h, TICK);
    }
    if changed {
        refresh(h);
    }
    true
}
pub(super) unsafe fn cancel(h: HWND) -> bool {
    let (was, drag) = with(|u| {
        let drag = u.gesture.dragging().is_some();
        let g = u.gesture.cancel();
        let p = u.pressed.take();
        u.scene.drag_marker = None;
        if drag {
            u.notice = Some("已取消排序".into());
        }
        (g || p.is_some(), drag)
    })
    .unwrap_or_default();
    if drag {
        refresh(h);
        animate(h);
    }
    was
}
pub(super) unsafe fn finish(h: HWND, l: LPARAM, hit: Option<usize>) -> End {
    let pt = xy(l);
    let (x, y) = view(h).pos(pt[0], pt[1]);
    with(|u| {
        let drag = u.gesture.dragging();
        let at = drag.and_then(|k| u.scene.insertion(x, y, u.scene.handle(k)));
        let outcome = u.gesture.release(hit.and_then(|id| u.scene.key(id)), at);
        u.scene.drag_marker = None;
        if drag.is_some() && outcome == End::Cancel {
            u.notice = Some("已取消排序".into());
        }
        outcome
    })
    .unwrap_or(End::Cancel)
}
pub(super) unsafe fn apply_move(h: HWND, k: Key, to: usize) {
    let note = reorder(k, to).unwrap_or_else(|e| e);
    with(|u| u.notice = Some(note));
    refresh(h);
    animate(h);
}
