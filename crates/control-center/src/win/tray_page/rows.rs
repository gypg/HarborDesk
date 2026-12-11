//! Native ListBox indices are transient. Keep duplicate occurrences separate on refresh/filter.
#[cfg(test)]
use super::shortlist;
use super::shortlist::Item;
#[derive(Default)]
pub(in crate::win) struct Rows {
    pub(super) visible: Vec<Item>,
}
pub(super) struct Update {
    pub labels: Vec<String>,
    pub selected: Option<usize>,
    pub top: usize,
}
impl Rows {
    #[cfg(test)]
    fn project(
        &mut self,
        source: &[String],
        query: &str,
        selected: Option<usize>,
        top: usize,
    ) -> Option<Update> {
        self.update(shortlist::project(source, &[], query, false), selected, top)
    }
    pub(super) fn update(
        &mut self,
        next: Vec<Item>,
        selected: Option<usize>,
        top: usize,
    ) -> Option<Update> {
        if next == self.visible {
            return None;
        }
        let relocated = |old: usize| {
            self.visible
                .get(old)
                .and_then(|r| next.iter().position(|v| v.same_key(r)))
        };
        let selection = selected
            .and_then(relocated)
            .or_else(|| (!next.is_empty()).then_some(0));
        let top = relocated(top).unwrap_or(0);
        let labels = next.iter().map(Item::accessible_name).collect();
        self.visible = next;
        Some(Update {
            labels,
            selected: selection,
            top,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn words(s: &[&str]) -> Vec<String> {
        s.iter().map(|v| v.to_string()).collect()
    }
    #[test]
    fn duplicate_selection_and_scroll_survive_reorder() {
        let mut r = Rows::default();
        let a = words(&["网盘", "音量", "网盘", "更新"]);
        r.project(&a, "", None, 0).unwrap();
        let b = words(&["更新", "网盘", "音量", "网盘"]);
        let p = r.project(&b, "", Some(2), 1).unwrap();
        assert_eq!(p.selected, Some(3));
        assert_eq!(p.top, 2);
        assert!(r.project(&b, "", Some(3), 2).is_none());
    }
    #[test]
    fn typing_filters_without_changing_the_source_order_or_fabricating_rows() {
        let a = words(&["Audio MIX", "Cloud", "Mixer", "云端"]);
        let mut r = Rows::default();
        let p = r.project(&a, "  mIx ", None, 0).unwrap();
        assert_eq!(p.labels, ["Audio MIX", "Mixer"]);
        assert_eq!(r.project(&a, "无", Some(1), 0).unwrap().selected, None);
        assert_eq!(r.project(&a, "云", None, 0).unwrap().labels, ["云端"]);
        assert_eq!(a.len(), 4);
    }
}
