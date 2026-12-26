use harbor_app_preferences::{
    bar_layout::{BarAction, BarLayout},
    quick_layout::{QuickAction, QuickLayout},
    Language, ShellState,
};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};

pub fn menu_bar(state: &ShellState, language: Language) -> Value {
    let layout = &state.menubar_layout;
    let catalog = BarAction::ITEMS.map(|item| json!({"key":item,"label":item.caption(language)}));
    json!({
        "layout": layout, "catalog":catalog, "canUndo":state.menubar_before_edit.is_some(),
        "samples":([1.0, 1.25, 1.5].map(|scale| layout.sample(1280.0 / scale)))
    })
}

pub fn quick_center(state: &ShellState, language: Language) -> Value {
    let classic = state.desktop_style == "macos";
    let catalog: Vec<_> = QuickAction::TILES
        .into_iter()
        .chain(QuickAction::SHORTCUTS)
        .map(|item| {
            let group = if QuickAction::TILES.contains(&item) {
                "tiles"
            } else {
                "shortcuts"
            };
            json!({"key":item,"label":item.caption(language, classic),"group":group})
        })
        .collect();
    json!({"layout":state.quick_center_layout,"catalog":catalog,
        "canUndo":state.quick_center_before_edit.is_some()})
}

enum Change<Layout> {
    Preview(Layout),
    Undo,
    Keep,
}

impl<Layout: Default + Serialize + DeserializeOwned + PartialEq> Change<Layout> {
    fn parse(payload: &Value, normalize: fn(&mut Layout)) -> Result<Self, &'static str> {
        match payload["operation"].as_str() {
            Some("preview") => {
                let proposed = &payload["layout"];
                let mut layout =
                    serde_json::from_value(proposed.clone()).map_err(|_| "布局不完整")?;
                normalize(&mut layout);
                if json!(layout) != *proposed {
                    return Err("请检查重复项目、未知按钮和分区");
                }
                Ok(Self::Preview(layout))
            }
            Some("defaults") => Ok(Self::Preview(Layout::default())),
            Some("undo") => Ok(Self::Undo),
            Some("keep") => Ok(Self::Keep),
            _ => Err("不支持的布局操作"),
        }
    }

    fn apply(self, current: &mut Layout, original: &mut Option<Layout>) {
        match self {
            Self::Preview(next) => {
                let previous = std::mem::replace(current, next);
                if original.get_or_insert(previous) == current {
                    *original = None;
                }
            }
            Self::Undo => {
                if let Some(previous) = original.take() {
                    *current = previous;
                }
            }
            Self::Keep => *original = None,
        }
    }
}

pub fn parse(payload: &Value) -> Result<impl FnOnce(&mut ShellState), &'static str> {
    enum Edit {
        Bar(Change<BarLayout>),
        Quick(Change<QuickLayout>),
    }
    let edit = match payload["surface"].as_str() {
        Some("menuBar") => {
            let change = Change::parse(payload, BarLayout::normalize)?;
            if let Change::Preview(layout) = &change {
                if layout.left.is_empty() && layout.center.is_empty() && layout.right.is_empty() {
                    return Err("请至少保留一个顶栏项目，或关闭整条顶栏");
                }
            }
            Edit::Bar(change)
        }
        Some("quickCenter") => Edit::Quick(Change::parse(payload, QuickLayout::normalize)?),
        _ => return Err("未知布局"),
    };
    Ok(move |state: &mut ShellState| match edit {
        Edit::Bar(change) => {
            change.apply(&mut state.menubar_layout, &mut state.menubar_before_edit)
        }
        Edit::Quick(change) => change.apply(
            &mut state.quick_center_layout,
            &mut state.quick_center_before_edit,
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_rejects_missing_invalid_duplicate_transient_and_misplaced_actions() {
        for layout in [
            json!({"left":["clock"]}),
            json!({"left":[],"center":[],"right":[]}),
            json!({"left":["clock"],"center":["clock"],"right":[]}),
            json!({"left":["brand"],"center":["more"],"right":[]}),
            json!({"left":["reminder"],"center":[],"right":[]}),
            json!({"left":["other"],"center":[],"right":[]}),
        ] {
            assert!(
                parse(&json!({"surface":"menuBar","operation":"preview","layout":layout})).is_err()
            );
        }
        for layout in [
            json!({"tiles":["wifi","wifi"],"shortcuts":[]}),
            json!({"tiles":["snip"],"shortcuts":["wifi"]}),
            json!({"tiles":[],"shortcuts":["future"]}),
        ] {
            assert!(
                parse(&json!({"surface":"quickCenter","operation":"preview","layout":layout}))
                    .is_err()
            );
        }
        assert!(parse(&json!({"surface":"quickCenter","operation":"delete"})).is_err());
    }

    #[test]
    fn one_undo_across_many_changes_and_restart_restores_only_the_top_bar() {
        let mut state = ShellState::default();
        for right in [json!(["volume", "clock"]), json!(["clock", "volume"])] {
            parse(&json!({"surface":"menuBar","operation":"preview","layout":{
                "left":[],"center":["brand"],"right":right
            }}))
            .unwrap()(&mut state);
        }
        let quick = json!({"tiles":["icons","wifi"],"shortcuts":[]});
        parse(&json!({"surface":"quickCenter","operation":"preview","layout":quick})).unwrap()(
            &mut state,
        );
        state.dock_edge = "left".into();
        state.set_desktop_style(true);
        let mut reopened: ShellState = serde_json::from_value(json!(state)).unwrap();
        let language = Language::SimplifiedChinese;
        let info = menu_bar(&reopened, language);
        assert_eq!(info["samples"][2]["slots"][0]["action"], "brand");
        assert_eq!(info["layout"]["right"], json!(["clock", "volume"]));
        assert_eq!(info["canUndo"], true);
        parse(&json!({"surface":"menuBar","operation":"undo"})).unwrap()(&mut reopened);
        assert_eq!(reopened.menubar_layout, BarLayout::default());
        assert_eq!(reopened.dock_edge, "left");
        assert!(reopened.menubar_before_edit.is_none());
        for operation in ["keep", "defaults", "undo", "undo"] {
            parse(&json!({"surface":"quickCenter","operation":operation})).unwrap()(&mut reopened);
        }
        assert_eq!(quick_center(&reopened, language)["layout"], quick);
        assert!(reopened.quick_center_before_edit.is_none());
    }
}
