//! Display identities are exact Shell names plus their 1-based occurrence in
//! the *unfiltered* snapshot. They are local bookmarks, not Shell icon IDs.

use std::collections::HashMap;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Item {
    pub name: String,
    pub ordinal: usize,
    pub favorite: bool,
    pub in_snapshot: bool,
}

impl Item {
    pub(super) fn same_key(&self, other: &Self) -> bool {
        self.name == other.name && self.ordinal == other.ordinal
    }
    pub(super) fn accessible_name(&self) -> String {
        let mut text = self.name.clone();
        if self.favorite {
            if self.ordinal > 1 {
                text.push_str(&format!(" · 同名第 {} 项", self.ordinal));
            }
            text.push_str(" · 常用");
        }
        if !self.in_snapshot {
            text.push_str(" · 不在当前列表");
        }
        text
    }
}

pub(super) fn project(
    source: &[String],
    saved: &[(String, usize)],
    query: &str,
    favorites: bool,
) -> Vec<Item> {
    let query = query.trim().to_lowercase();
    let matches = |text: &str| query.is_empty() || text.to_lowercase().contains(&query);
    let mut counts: HashMap<&str, usize> = HashMap::new();
    let mut rows = Vec::new();
    for name in source {
        let ordinal = counts.entry(name.as_str()).or_default();
        *ordinal += 1;
        if !favorites && matches(name) {
            rows.push(Item {
                name: name.clone(),
                ordinal: *ordinal,
                favorite: saved
                    .iter()
                    .any(|(label, n)| label == name && *n == *ordinal),
                in_snapshot: true,
            });
        }
    }
    if favorites {
        // Only this explicitly chosen bookmark view can show retained names
        // that aren't in the current Shell data. They can always be removed.
        for (name, ordinal) in saved {
            if matches(name) {
                rows.push(Item {
                    name: name.clone(),
                    ordinal: *ordinal,
                    favorite: true,
                    in_snapshot: counts.get(name.as_str()).is_some_and(|n| *n >= *ordinal),
                });
            }
        }
    }
    rows
}

/// An initial badge is deliberately not an application icon. Its position and
/// color remain stable as rows are reordered/filtered, including duplicate names.
pub(super) fn badge(name: &str) -> (char, usize) {
    let c = name.chars().find(|c| c.is_alphanumeric()).unwrap_or('·');
    let glyph = if c.is_ascii_lowercase() {
        c.to_ascii_uppercase()
    } else {
        c
    };
    let hash = name.as_bytes().iter().fold(2166136261u32, |h, &b| {
        (h ^ u32::from(b)).wrapping_mul(16777619)
    });
    (glyph, (hash % 5) as usize)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn strings(xs: &[&str]) -> Vec<String> {
        xs.iter().copied().map(str::to_owned).collect()
    }
    #[test]
    fn all_retains_shell_order_filter_reuses_unfiltered_ordinal() {
        let source = strings(&["网盘", "Cloud", "网盘", "Cloud Beta"]);
        let fav = vec![("网盘".into(), 2)];
        let all = project(&source, &fav, "", false);
        assert_eq!(
            all.iter().map(|i| &i.name).collect::<Vec<_>>(),
            source.iter().collect::<Vec<_>>()
        );
        let chinese = project(&source, &fav, " 网盘 ", false);
        assert_eq!(
            chinese
                .iter()
                .map(|r| (r.ordinal, r.favorite))
                .collect::<Vec<_>>(),
            [(1, false), (2, true)]
        );
        assert!(chinese[1].same_key(&all[2]));
        assert!(!chinese[0].same_key(&all[2]));
        assert_eq!(project(&source, &fav, "CLOud", false).len(), 2);
    }
    #[test]
    fn saved_view_preserves_its_order_and_identifies_missing_occurrences() {
        let saved = vec![("服务".into(), 2), ("单项".into(), 1), ("A".into(), 1)];
        let rows = project(&strings(&["A", "服务"]), &saved, "", true);
        assert_eq!(
            rows.iter().map(|r| r.in_snapshot).collect::<Vec<_>>(),
            [false, false, true]
        );
        assert!(rows[0].accessible_name().ends_with("不在当前列表"));
        assert_eq!(project(&[], &saved, "", false), []);
        assert_eq!(project(&[], &saved, "a", true)[0].ordinal, 1);
        let back = project(&strings(&["服务", "A", "服务"]), &saved, "", true);
        assert!(back[0].in_snapshot && back[0].same_key(&rows[0]));
    }
    #[test]
    fn initial_badges_and_accessible_empty_state_are_not_fabricated_icons() {
        assert_eq!(badge("—音乐").0, '音');
        assert_eq!(badge("  cloud sync").0, 'C');
        assert_eq!(badge("☁").0, '·');
        assert_eq!(badge("桌面"), badge("桌面"));
        assert!(badge("A").1 < 5);
        assert!(project(&[], &[], "", true).is_empty());
    }
}
