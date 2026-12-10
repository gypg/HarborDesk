//! Search public administrative areas, not the location of the computer.
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub id: u64,
    pub name: &'static str,
    pub province: &'static str,
    pub city: &'static str,
    pub latitude: f64,
    pub longitude: f64,
}

struct Entry {
    place: Place,
    names: Vec<String>,
    address: String,
    short_address: String,
}
fn compact(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}
fn short(s: &str) -> &str {
    for tail in [
        "特别行政区",
        "自治区",
        "自治州",
        "自治县",
        "地区",
        "省",
        "市",
        "区",
        "县",
        "旗",
    ] {
        if let Some(prefix) = s.strip_suffix(tail) {
            return prefix;
        }
    }
    s
}
fn rows() -> &'static [Entry] {
    static ROWS: OnceLock<Vec<Entry>> = OnceLock::new();
    ROWS.get_or_init(|| {
        include_str!("../data/china.tsv")
            .lines()
            .filter_map(|line| {
                let mut cols = line.split('\t');
                let p = Place {
                    id: cols.next()?.parse().ok()?,
                    name: cols.next()?,
                    province: cols.next()?,
                    city: cols.next()?,
                    latitude: cols.next()?.parse().ok()?,
                    longitude: cols.next()?.parse().ok()?,
                };
                let names = std::iter::once(p.name)
                    .chain(cols.next().unwrap_or("").split('|'))
                    .filter(|s| !s.is_empty())
                    .map(compact)
                    .collect();
                let mut path = Vec::new();
                for field in [p.province, p.city, p.name] {
                    if !field.is_empty() && path.last() != Some(&field) {
                        path.push(field);
                    }
                }
                let address = compact(&path.concat());
                let short_address = compact(&path.into_iter().map(short).collect::<String>());
                Some(Entry {
                    place: p,
                    names,
                    address,
                    short_address,
                })
            })
            .collect()
    })
}

/// Exact names precede fragments. Do not use search results as automatic location fixes.
/// Scan O(N × aliases); sort only matching districts. All operations are local.
pub fn search(query: &str, limit: usize) -> Vec<Place> {
    if limit == 0 || query.len() > 320 {
        return vec![];
    }
    let q = compact(query);
    if q.chars().count() < 2 {
        return vec![];
    }
    let words: Vec<_> = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(compact)
        .collect();
    let mut hits: Vec<_> = rows()
        .iter()
        .filter_map(|e| {
            let n = &e.names;
            let rank = if n.first() == Some(&q) {
                0
            } else if n.contains(&q) {
                1
            } else if e.address == q || e.short_address == q {
                2
            } else if n.iter().any(|s| s.starts_with(&q)) {
                3
            } else if n.iter().any(|s| s.contains(&q)) {
                4
            } else if e.address.contains(&q)
                || e.short_address.contains(&q)
                || (words.len() > 1
                    && words
                        .iter()
                        .all(|w| e.address.contains(w) || n.iter().any(|s| s.contains(w))))
            {
                5
            } else {
                return None;
            };
            Some((rank, e.place))
        })
        .collect();
    hits.sort_by_key(|(rank, p)| (*rank, p.name.chars().count(), p.province, p.city, p.id));
    hits.into_iter()
        .take(limit.min(50))
        .map(|(_, p)| p)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_snapshot_rows_have_distinct_ids_a_province_and_valid_coordinates() {
        let rows = rows();
        assert_eq!(rows.len(), 3329);
        let mut ids = std::collections::HashSet::new();
        for e in rows {
            let p = e.place;
            assert!(ids.insert(p.id) && !p.province.is_empty() && !p.name.is_empty());
            assert!(
                (-90.0..=90.0).contains(&p.latitude) && (-180.0..=180.0).contains(&p.longitude)
            );
        }
    }

    #[test]
    fn district_is_searchable_by_chinese_name_without_network() {
        let results = search("海淀区", 6);
        assert!(results.iter().any(|p| p.name.contains("海淀")
            && p.province.contains("北京")
            && (39.8..40.25).contains(&p.latitude)));
        assert!(search("北京市 海淀区", 5)
            .iter()
            .any(|p| p.name.contains("海淀")));
    }
    #[test]
    fn namesakes_are_candidates_not_a_default_city() {
        let rows = search("朝阳区", 12);
        assert!(rows.iter().any(|p| p.province.contains("北京")));
        assert!(rows.iter().any(|p| p.province.contains("吉林")));
        assert!(search("", 10).is_empty());
        assert!(search("区", 0).is_empty());
        assert!(search("not-a-real-district-999", 10).is_empty());
        assert_eq!(search("朝阳区", 1).len(), 1);
    }
}
