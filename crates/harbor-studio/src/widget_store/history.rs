use super::{
    canonical_widget_key, organizer_box_id, persistence, store_path, widget_min_size,
    GlassWidgetStoreData, WidgetPlacement,
};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

const CAPACITY: usize = 40;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Edit {
    key: String,
    before: WidgetPlacement,
    after: WidgetPlacement,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct LayoutHistory {
    undo: VecDeque<Edit>,
    redo: VecDeque<Edit>,
}

impl LayoutHistory {
    pub(super) fn empty(&self) -> bool {
        self.undo.is_empty() && self.redo.is_empty()
    }
}

impl WidgetPlacement {
    pub(crate) fn set_bounds(&mut self, kind: &str, [left, top, width, height]: [i32; 4]) {
        let (min_width, min_height) = widget_min_size(kind);
        self.x = Some(left);
        self.y = Some(top);
        self.width = Some(width.clamp(min_width, 1280));
        self.height = Some(height.clamp(min_height, 960));
        self.remember_display();
    }
}

impl GlassWidgetStoreData {
    pub(crate) fn layout_steps(&self) -> (usize, usize) {
        (
            self.layout_history.undo.len(),
            self.layout_history.redo.len(),
        )
    }

    pub(crate) fn forget_layout(&mut self, key: &str) {
        self.layout_history.undo.retain(|edit| edit.key != key);
        self.layout_history.redo.retain(|edit| edit.key != key);
    }

    fn sync_box_height(&mut self, key: &str, height: Option<i32>) {
        if let (Some(id), Some(height)) =
            (organizer_box_id(key), height.filter(|size| *size >= 160))
        {
            if let Some(item) = self
                .organizer_boxes
                .iter_mut()
                .find(|item| item.id == id && !item.collapsed)
            {
                item.expanded_height = Some(height);
            }
        }
    }

    fn edit(
        &mut self,
        key: String,
        origin: Option<[i32; 4]>,
        apply: impl FnOnce(&mut WidgetPlacement),
    ) {
        let placement = self.placements.entry(key.clone()).or_default();
        let mut before = placement.clone();
        if let Some(bounds) = origin.filter(|_| before.display_anchor.is_none()) {
            before.set_bounds(&key, bounds);
        }
        let mut after = before.clone();
        apply(&mut after);
        if before == after {
            return;
        }
        *placement = after.clone();
        if before.height != after.height {
            self.sync_box_height(&key, after.height);
        }
        let history = &mut self.layout_history;
        history.redo.clear();
        history.undo.push_back(Edit { key, before, after });
        while history.undo.len() > CAPACITY {
            history.undo.pop_front();
        }
    }

    fn replay(&mut self, redo: bool) -> Result<String, String> {
        let history = &mut self.layout_history;
        let (source, destination) = if redo {
            (&mut history.redo, &mut history.undo)
        } else {
            (&mut history.undo, &mut history.redo)
        };
        let edit = source.pop_back().ok_or("没有可恢复的布局操作")?;
        let key = edit.key.clone();
        let (from, to) = if redo {
            (&edit.before, &edit.after)
        } else {
            (&edit.after, &edit.before)
        };
        let placement = self.placements.entry(key.clone()).or_default();
        if from.topmost != to.topmost {
            placement.topmost = to.topmost;
        }
        if from.locked != to.locked {
            placement.locked = to.locked;
        }
        if from.material_override != to.material_override {
            placement.material_override = to.material_override.clone();
        }
        if from.x != to.x {
            placement.x = to.x;
        }
        if from.y != to.y {
            placement.y = to.y;
        }
        if from.display_anchor != to.display_anchor {
            placement.display_anchor = to.display_anchor.clone();
        }
        if from.width != to.width {
            placement.width = to.width;
        }
        if from.height != to.height {
            placement.height = to.height;
        }
        if from.scale_percent != to.scale_percent {
            placement.scale_percent = to.scale_percent;
        }
        let height = (from.height != to.height).then_some(to.height).flatten();
        destination.push_back(edit);
        self.sync_box_height(&key, height);
        Ok(key)
    }
}

pub(crate) fn edit_placement(
    kind: &str,
    origin: Option<[i32; 4]>,
    apply: impl FnOnce(&mut WidgetPlacement),
) -> Result<WidgetPlacement, String> {
    let key = canonical_widget_key(kind);
    let data = super::update(|data| data.edit(key.clone(), origin, apply))?;
    Ok(data.placements[&key].clone())
}

pub(crate) fn replay_placement(redo: bool) -> Result<String, String> {
    let mut key = String::new();
    persistence::update_in(&store_path().ok_or("LOCALAPPDATA 未设置")?, |data| {
        key = data.replay(redo)?;
        Ok(())
    })?;
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn first_drag_and_other_widget_scale_replay_in_order_across_writers() {
        persistence::tests::isolated(|path| {
            persistence::update_in(path, |data| {
                data.edit("clock".into(), Some([-400, 32, 260, 184]), |entry| {
                    entry.x = Some(-320)
                });
                Ok(())
            })
            .unwrap();
            persistence::update_in(path, |data| {
                data.edit("weather".into(), Some([80, 70, 312, 270]), |entry| {
                    entry.set_bounds("weather", [80, 70, 358, 310]);
                    entry.scale_percent = 115;
                });
                data.todos = json!([{"text":"keep"}]);
                Ok(())
            })
            .unwrap();
            for (redo, expected) in [
                (false, "weather"),
                (false, "clock"),
                (true, "clock"),
                (true, "weather"),
            ] {
                let data = persistence::update_in(path, |data| {
                    assert_eq!(data.replay(redo)?, expected);
                    Ok(())
                })
                .unwrap();
                assert_eq!(data.todos, json!([{"text":"keep"}]));
                if expected == "clock" {
                    assert_eq!(
                        data.placements[expected].x,
                        Some(if redo { -320 } else { -400 })
                    );
                } else {
                    assert_eq!(
                        data.placements[expected].width,
                        Some(if redo { 358 } else { 312 })
                    );
                    assert_eq!(
                        data.placements[expected].scale_percent,
                        if redo { 115 } else { 100 }
                    );
                }
            }
        });
    }

    #[test]
    fn no_op_keeps_redo_new_branch_drops_it_and_history_is_bounded() {
        let mut data = GlassWidgetStoreData::default();
        assert!(data.replay(false).is_err());
        for _ in 0..55 {
            data.edit("clock".into(), None, |entry| entry.topmost = !entry.topmost);
        }
        assert_eq!(data.layout_steps(), (40, 0));
        data.replay(false).unwrap();
        data.edit("clock".into(), None, |entry| entry.locked = false);
        assert_eq!(data.layout_steps(), (39, 1));
        data.edit("todo".into(), None, |entry| entry.locked = true);
        assert!(data.replay(true).is_err());
        data.placements.get_mut("todo").unwrap().x = Some(18);
        data.replay(false).unwrap();
        assert_eq!(data.placements["todo"].x, Some(18));
        assert!(!data.placements["todo"].locked);
    }

    #[test]
    fn box_history_keeps_contents_and_is_pruned_on_delete() {
        let mut data = GlassWidgetStoreData::default();
        let key = "organizer:box-apps";
        data.organizer_boxes.push(Default::default());
        data.edit(key.into(), Some([0, 0, 400, 360]), |entry| {
            entry.height = Some(290)
        });
        data.organizer_boxes[0].paths.push("item".into());
        data.replay(false).unwrap();
        assert_eq!(data.organizer_boxes[0].expanded_height, Some(360));
        assert_eq!(data.organizer_boxes[0].paths, ["item"]);
        data.forget_layout(key);
        assert!(data.layout_history.empty());
    }
}
