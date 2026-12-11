use harbor_edge_destinations::{
    ClosedTabsAvailability, Destination, EdgeDestinationSnapshot, ListResult,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Section {
    Recent,
    Frequent,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Pane {
    Items(Vec<Destination>),
    Empty,
    Unavailable(String),
}

impl Pane {
    fn from_result(result: ListResult) -> Self {
        match result {
            ListResult::Items(items) => Self::Items(items),
            ListResult::Empty => Self::Empty,
            ListResult::Unavailable { reason } => Self::Unavailable(reason),
        }
    }

    pub(crate) fn selectable(&self, index: usize) -> Option<&Destination> {
        match self {
            Self::Items(items) => items.get(index),
            Self::Empty | Self::Unavailable(_) => None,
        }
    }

    pub(crate) fn display_state(&self) -> String {
        match self {
            Self::Items(items) if items.is_empty() => "空列表".to_owned(),
            Self::Items(_) => String::new(),
            Self::Empty => "空列表".to_owned(),
            Self::Unavailable { .. } => "不可用：列表读取失败".to_owned(),
        }
    }

    pub(crate) fn count(&self) -> usize {
        match self {
            Self::Items(items) => items.len(),
            Self::Empty | Self::Unavailable(_) => 0,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ViewModel {
    pub(crate) recent: Pane,
    pub(crate) frequent: Pane,
    pub(crate) closed_tabs: String,
}

impl ViewModel {
    pub(crate) fn from_snapshot(snapshot: EdgeDestinationSnapshot) -> Self {
        let closed_tabs = match snapshot.closed_tabs {
            ClosedTabsAvailability::NotExposedByApplicationDocumentLists => {
                "关闭标签页：应用文档列表未提供".to_owned()
            }
        };
        Self {
            recent: Pane::from_result(snapshot.recent),
            frequent: Pane::from_result(snapshot.frequent),
            closed_tabs,
        }
    }

    pub(crate) fn selected(&self, section: Section, index: usize) -> Option<&Destination> {
        match section {
            Section::Recent => self.recent.selectable(index),
            Section::Frequent => self.frequent.selectable(index),
        }
    }
}

pub(crate) fn self_check() -> Result<(), String> {
    let model = ViewModel::from_snapshot(EdgeDestinationSnapshot {
        recent: ListResult::Items(vec![Destination {
            name: "合成最近项目".to_owned(),
            target: r"C:\Synthetic\recent.txt".to_owned(),
        }]),
        frequent: ListResult::Unavailable {
            reason: "合成失败".to_owned(),
        },
        closed_tabs: ClosedTabsAvailability::NotExposedByApplicationDocumentLists,
    });

    if model.recent.count() != 1
        || model.frequent.count() != 0
        || model
            .selected(Section::Recent, 0)
            .map(|item| item.name.as_str())
            != Some("合成最近项目")
        || model.selected(Section::Frequent, 0).is_some()
        || !model.closed_tabs.contains("未提供")
    {
        return Err("合成 Edge 文档状态分类失败".to_owned());
    }

    let empty = ViewModel::from_snapshot(EdgeDestinationSnapshot {
        recent: ListResult::Empty,
        frequent: ListResult::Items(Vec::new()),
        closed_tabs: ClosedTabsAvailability::NotExposedByApplicationDocumentLists,
    });
    if empty.recent.display_state() != "空列表"
        || empty.frequent.display_state() != "空列表"
        || empty.recent.selectable(0).is_some()
    {
        return Err("空 Edge 文档列表状态失败".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(recent: ListResult, frequent: ListResult) -> EdgeDestinationSnapshot {
        EdgeDestinationSnapshot {
            recent,
            frequent,
            closed_tabs: ClosedTabsAvailability::NotExposedByApplicationDocumentLists,
        }
    }

    #[test]
    fn categories_and_statuses_stay_distinct() {
        let model = ViewModel::from_snapshot(snapshot(
            ListResult::Items(vec![Destination {
                name: "一项".into(),
                target: "synthetic:one".into(),
            }]),
            ListResult::Unavailable {
                reason: "权限状态".into(),
            },
        ));
        assert_eq!(model.recent.count(), 1);
        assert_eq!(model.frequent.count(), 0);
        assert_eq!(model.frequent.display_state(), "不可用：列表读取失败");
        assert_eq!(
            model.selected(Section::Recent, 0).unwrap().target,
            "synthetic:one"
        );
    }

    #[test]
    fn empty_list_is_not_an_unavailable_list() {
        let model = ViewModel::from_snapshot(snapshot(ListResult::Empty, ListResult::Empty));
        assert_eq!(model.recent, Pane::Empty);
        assert_eq!(model.frequent, Pane::Empty);
        assert_eq!(model.recent.display_state(), "空列表");
        assert_ne!(model.recent, Pane::Unavailable("reason".into()));
    }

    #[test]
    fn duplicate_names_keep_distinct_targets_and_order() {
        let model = ViewModel::from_snapshot(snapshot(
            ListResult::Items(vec![
                Destination {
                    name: "同名".into(),
                    target: "synthetic:first".into(),
                },
                Destination {
                    name: "同名".into(),
                    target: "synthetic:second".into(),
                },
            ]),
            ListResult::Empty,
        ));
        assert_eq!(
            model.selected(Section::Recent, 0).unwrap().target,
            "synthetic:first"
        );
        assert_eq!(
            model.selected(Section::Recent, 1).unwrap().target,
            "synthetic:second"
        );
    }
}
