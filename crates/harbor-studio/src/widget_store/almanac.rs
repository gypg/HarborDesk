use harbor_almanac_core::{lookup, Date};
use harbor_todo_core::CivilDate;
use serde_json::{json, Value};

pub(crate) fn dates(payload: &Value) -> Result<Value, String> {
    let keys = payload["days"].as_array().filter(|days| days.len() <= 42).ok_or("一次最多查询六周")?;
    let mut days = json!({});
    for key in keys {
        let text = key.as_str().ok_or("缺少公历日期")?;
        let Ok(date) = text.parse::<CivilDate>() else { continue };
        let Some(day) = Date::new(i32::from(date.year()), date.month(), date.day()).and_then(lookup) else { continue };
        days[text] = json!({
            "short":day.label,"lunar":day.lunar_date,"term":day.solar_term,"festivals":day.festivals,
            "year":day.ganzhi_year,"month":day.ganzhi_month,"day":day.ganzhi_day,
            "yi":day.yi,"ji":day.ji,
        });
    }
    Ok(days)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn festival_leap_month_and_year_boundaries_use_offline_dates() {
        let results = dates(&json!({"days":["1899-12-31","1900-01-01","2025-07-25","2026-02-17","2026-04-05","2100-12-31","2101-01-01"]})).unwrap();
        assert!(results["1899-12-31"].is_null());
        assert_eq!(results["1900-01-01"]["lunar"], "腊月初一");
        assert_eq!(results["2025-07-25"]["lunar"], "闰六月初一");
        assert_eq!(results["2026-02-17"]["short"], "春节");
        assert_eq!(results["2026-04-05"]["term"], "清明");
        assert!(results["2100-12-31"]["yi"].is_array());
        assert!(results["2101-01-01"].is_null());
    }
}
