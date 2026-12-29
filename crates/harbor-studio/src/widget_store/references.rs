use super::{check_organizer_count, organizer_path_key, GlassWidgetStoreData, OrganizerBox};
use harbor_update_installer::{hash_bytes, nonce};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct ReferenceUndo {
    token: String,
    action: String,
    changes: Vec<Change>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Change {
    id: String,
    expected: String,
    added: usize,
    removed: Vec<(usize, String)>,
}

fn fingerprint(paths: &[String]) -> String {
    hash_bytes(&serde_json::to_vec(paths).expect("string array"))
}

impl GlassWidgetStoreData {
    pub(crate) fn track_additions<Output>(
        &mut self,
        action: &str,
        append: impl FnOnce(&mut Vec<OrganizerBox>) -> Output,
    ) -> Output {
        let lengths: HashMap<_, _> = self.organizer_boxes.iter()
            .map(|entry| (entry.id.clone(), entry.paths.len())).collect();
        let result = append(&mut self.organizer_boxes);
        let changes: Vec<_> = self.organizer_boxes.iter().filter_map(|entry| {
            let added = entry.paths.len().saturating_sub(*lengths.get(&entry.id).unwrap_or(&0));
            (added > 0).then(|| Change {
                id: entry.id.clone(),
                expected: fingerprint(&entry.paths),
                added,
                removed: Vec::new(),
            })
        }).collect();
        if !changes.is_empty() {
            self.organizer_undo = Some(ReferenceUndo { token: nonce(), action: action.into(), changes });
        }
        result
    }

    pub(crate) fn remove_references(&mut self, id: &str, paths: &[String]) -> Result<usize, String> {
        check_organizer_count(paths.len())?;
        let selected: HashSet<_> = paths.iter().map(|path| organizer_path_key(path)).collect();
        let target = self.edit_box(id, None)?;
        let mut removed = Vec::new();
        let mut index = 0;
        target.paths.retain(|path| {
            let found = selected.contains(&organizer_path_key(path));
            if found { removed.push((index, path.clone())); }
            index += 1;
            !found
        });
        let count = removed.len();
        if count == 0 { return Err("此收纳盒中没有选中的项目".into()); }
        self.organizer_undo = Some(ReferenceUndo {
            token: nonce(),
            action: "移出".into(),
            changes: vec![Change { id: id.into(), expected: fingerprint(&target.paths), added: 0, removed }],
        });
        Ok(count)
    }

    pub(crate) fn reference_undo_summary(&self) -> Option<Value> {
        let undo = self.organizer_undo.as_ref()?;
        let count = undo.changes.iter().try_fold(0usize, |sum, change| {
            sum.checked_add(change.added)?.checked_add(change.removed.len())
        })?;
        Some(json!({"token":undo.token, "action":undo.action, "count":count}))
    }

    pub(crate) fn clear_reference_undo(&mut self, id: Option<&str>) {
        if id.is_none_or(|id| self.organizer_undo.as_ref()
            .is_some_and(|undo| undo.changes.iter().any(|change| change.id == id))) {
            self.organizer_undo = None;
        }
    }

    pub(crate) fn undo_references(&mut self, token: &str) -> Result<(), String> {
        let undo = self.organizer_undo.as_ref().filter(|undo| undo.token == token)
            .ok_or("上次操作已变化，请核对最新的撤销按钮")?;
        let stale = "收纳盒内容或顺序已变化，不能撤销这次操作";
        let mut restored = Vec::new();
        for change in &undo.changes {
            let index = self.organizer_boxes.iter().position(|entry| entry.id == change.id).ok_or(stale)?;
            let paths = &self.organizer_boxes[index].paths;
            if fingerprint(paths) != change.expected { return Err(stale.into()); }
            let mut previous = paths[..paths.len().checked_sub(change.added).ok_or(stale)?].to_vec();
            for (slot, path) in &change.removed {
                if *slot > previous.len() { return Err(stale.into()); }
                previous.insert(*slot, path.clone());
            }
            restored.push((index, previous));
        }
        for (index, paths) in restored {
            self.organizer_boxes[index].paths = paths;
        }
        self.organizer_undo = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widget_store::{merge_auto_organizer_boxes, persistence};

    fn category(id: &str, paths: &[&str]) -> OrganizerBox {
        OrganizerBox {
            id: id.into(), paths: paths.iter().map(|path| path.to_string()).collect(), ..Default::default()
        }
    }

    #[test]
    fn removal_undo_survives_reload_preserves_order_and_ignores_unrelated_rename() {
        persistence::tests::isolated(|store| {
            let result = persistence::update_in(store, |data| {
                data.organizer_boxes = vec![category("docs", &["a", "b", "c", "d"]), category("work", &["a"])];
                assert_eq!(data.remove_references("docs", &["B".into(), "d".into(), "missing".into()])?, 2);
                Ok(())
            }).unwrap();
            let token = result.organizer_undo.unwrap().token;
            assert_eq!(result.organizer_boxes[0].paths, ["a", "c"]);
            let saved = persistence::update_in(store, |data| {
                data.edit_box("docs", Some("我的笔记"))?;
                data.organizer_boxes[1].paths.push("new".into());
                data.undo_references(&token)
            }).unwrap();
            assert_eq!(saved.organizer_boxes[0].paths, ["a", "b", "c", "d"]);
            assert_eq!(saved.organizer_boxes[0].title, "我的笔记");
            assert_eq!(saved.organizer_boxes[1].paths, ["a", "new"]);
            assert!(persistence::update_in(store, |data| data.undo_references(&token)).is_err());
        });
    }

    #[test]
    fn batch_undo_rejects_conflicting_order_without_partial_changes() {
        let mut data = GlassWidgetStoreData::default();
        data.organizer_boxes.push(category("apps", &["existing"]));
        let apply = |boxes: &mut Vec<OrganizerBox>| merge_auto_organizer_boxes(boxes, vec![
            category("apps", &["existing", "new"]), category("docs", &["one", "two"]),
        ]);
        data.track_additions("自动收纳", apply);
        let token = data.organizer_undo.as_ref().unwrap().token.clone();
        data.track_additions("补充未分类", apply);
        assert_eq!(data.reference_undo_summary().unwrap()["count"], 3);
        assert!(data.undo_references("stale").is_err());
        data.organizer_boxes[1].paths.reverse();
        assert!(data.undo_references(&token).is_err());
        assert_eq!(data.organizer_boxes[0].paths, ["existing", "new"]);
        data.organizer_boxes[1].paths.reverse();
        data.undo_references(&token).unwrap();
        assert_eq!(data.organizer_boxes[0].paths, ["existing"]);
        assert!(data.organizer_boxes[1].paths.is_empty());
    }
}
