//! Online fallback for place names absent from the offline Chinese index.
//! Uses Nominatim only after a local miss, and lists every result so the user
//! must pick one; never returns the first match as an automatic choice.

use crate::http::{fetch_json, Transport};
use crate::model::{dedupe_places, FetchError, Place, SearchBatch, SearchKind};
use std::time::Duration;

pub const SEARCH_URL: &str = "https://nominatim.openstreetmap.org/search";
pub const MAX_BYTES: usize = 256 * 1024;
pub const DEADLINE: Duration = Duration::from_secs(12);

pub fn search_url(query: &str, limit: usize) -> String {
    format!(
        "{SEARCH_URL}?format=jsonv2&addressdetails=1&accept-language=zh&limit={}\
         &q={}",
        limit.clamp(1, 20),
        percent_encode(query)
    )
}

pub fn search(
    query: &str,
    limit: usize,
    transport: &dyn Transport,
) -> Result<SearchBatch, FetchError> {
    let url = search_url(query, limit);
    let value = fetch_json(transport, &url, MAX_BYTES, DEADLINE)?;
    let places = parse(&value)?;
    if places.is_empty() {
        return Err(FetchError::NoResult);
    }
    let count = places.len();
    Ok(SearchBatch {
        kind: SearchKind::Online,
        places,
        note: format!("在线 OpenStreetMap · {count} 个候选（需手动选择）"),
    })
}

pub fn parse(value: &serde_json::Value) -> Result<Vec<Place>, FetchError> {
    let array = value
        .as_array()
        .ok_or_else(|| FetchError::BadData("搜索结果不是数组".to_owned()))?;
    let mut places = Vec::new();
    for item in array {
        let obj = match item.as_object() {
            Some(obj) => obj,
            None => continue,
        };
        let name = obj
            .get("name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .trim();
        if name.is_empty() || name.chars().count() > crate::model::MAX_NAME_CHARS {
            continue;
        }
        let latitude = obj
            .get("lat")
            .and_then(serde_json::Value::as_str)
            .and_then(|s| s.parse::<f64>().ok());
        let longitude = obj
            .get("lon")
            .and_then(serde_json::Value::as_str)
            .and_then(|s| s.parse::<f64>().ok());
        let (Some(latitude), Some(longitude)) = (latitude, longitude) else {
            continue;
        };
        let parent = obj
            .get("display_name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .split(',')
            .skip(1)
            .map(str::trim)
            .filter(|part| !part.is_empty() && *part != name)
            .take(3)
            .collect::<Vec<_>>()
            .join(" · ");
        let place = Place::online(name, &parent, latitude, longitude);
        if place.validate().is_ok() {
            places.push(place);
        }
    }
    Ok(dedupe_places(places))
}

fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 3);
    for byte in text.as_bytes() {
        match *byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn two_same_named_districts_stay_separate() {
        let reply = json!([
            {"name": "朝阳区", "lat": "39.9219", "lon": "116.4436", "display_name": "朝阳区, 北京市, 中国"},
            {"name": "朝阳区", "lat": "43.8214", "lon": "125.2884", "display_name": "朝阳区, 长春市, 吉林省, 中国"}
        ]);
        let places = parse(&reply).unwrap();
        assert_eq!(places.len(), 2);
        assert!(places.iter().any(|p| p.parent.contains("北京")));
        assert!(places.iter().any(|p| p.parent.contains("吉林")));
        assert!(places
            .iter()
            .all(|p| p.source == crate::model::PlaceSource::OnlineGeocode));
    }

    #[test]
    fn malformed_rows_are_skipped_not_counted() {
        let reply = json!([
            {"name": "", "lat": "1", "lon": "2"},
            {"name": "某区", "lat": "nope", "lon": "2"},
            {"name": "某区", "lat": "91", "lon": "2"},
            {"name": "有效区", "lat": "29.6", "lon": "105.1", "display_name": "有效区, 内江市, 四川省, 中国"}
        ]);
        let places = parse(&reply).unwrap();
        assert_eq!(places.len(), 1);
        assert_eq!(places[0].name, "有效区");
    }

    #[test]
    fn empty_reply_is_bad_data_and_url_encodes_chinese() {
        assert!(parse(&json!({})).is_err());
        let url = search_url("海淀区", 8);
        assert!(url.contains("%E6%B5%B7%E6%B7%80%E5%8C%BA"));
        assert!(!url.contains("海淀区"));
    }
}
