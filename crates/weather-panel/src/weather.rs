//! Weather parsing and validation. Only the chosen coordinates are sent.

use crate::http::{fetch_json, Transport};
use crate::model::{FetchError, WeatherNow};
use std::time::Duration;

pub const FORECAST_URL: &str = "https://api.open-meteo.com/v1/forecast";
pub const MAX_BYTES: usize = 64 * 1024;
pub const DEADLINE: Duration = Duration::from_secs(12);

pub fn forecast_url(latitude: f64, longitude: f64) -> String {
    format!(
        "{FORECAST_URL}?latitude={latitude:.5}&longitude={longitude:.5}\
         &current=temperature_2m,apparent_temperature,relative_humidity_2m,weather_code,wind_speed_10m,is_day\
         &timezone=auto"
    )
}

pub fn fetch(
    latitude: f64,
    longitude: f64,
    transport: &dyn Transport,
) -> Result<WeatherNow, FetchError> {
    let url = forecast_url(latitude, longitude);
    let value = fetch_json(transport, &url, MAX_BYTES, DEADLINE)?;
    parse(&value)
}

pub fn parse(value: &serde_json::Value) -> Result<WeatherNow, FetchError> {
    let current = value
        .get("current")
        .and_then(serde_json::Value::as_object)
        .ok_or_else(|| FetchError::BadData("缺少 current 对象".to_owned()))?;
    let temperature_c = finite(current.get("temperature_2m"), "temperature_2m", -90.0, 60.0)?;
    let apparent_c = finite(
        current.get("apparent_temperature"),
        "apparent_temperature",
        -100.0,
        70.0,
    )?;
    let humidity_pct = finite(
        current.get("relative_humidity_2m"),
        "relative_humidity_2m",
        0.0,
        100.0,
    )?
    .round() as u32;
    let wind_kmh = finite(current.get("wind_speed_10m"), "wind_speed_10m", 0.0, 500.0)?;
    let code_value = finite(current.get("weather_code"), "weather_code", 0.0, 999.0)?;
    if code_value.fract() != 0.0 {
        return Err(FetchError::BadData("weather_code 不是整数".to_owned()));
    }
    let code = code_value as u32;
    let is_day = match current.get("is_day").and_then(serde_json::Value::as_i64) {
        Some(0) => false,
        Some(1) => true,
        Some(v) => return Err(FetchError::BadData(format!("is_day 取值 {v}"))),
        None => return Err(FetchError::BadData("缺少 is_day".to_owned())),
    };
    Ok(WeatherNow {
        temperature_c,
        apparent_c,
        humidity_pct,
        wind_kmh,
        code,
        is_day,
    })
}

fn finite(
    value: Option<&serde_json::Value>,
    field: &str,
    low: f64,
    high: f64,
) -> Result<f64, FetchError> {
    let number = value
        .and_then(serde_json::Value::as_f64)
        .ok_or_else(|| FetchError::BadData(format!("缺少数值 {field}")))?;
    if !number.is_finite() || number < low || number > high {
        return Err(FetchError::BadData(format!("{field} 超出范围")));
    }
    Ok(number)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn good() -> serde_json::Value {
        json!({"current": {
            "temperature_2m": 9.2,
            "apparent_temperature": 6.5,
            "relative_humidity_2m": 79,
            "weather_code": 3,
            "wind_speed_10m": 11.2,
            "is_day": 0
        }})
    }

    #[test]
    fn parses_a_complete_reply() {
        let now = parse(&good()).unwrap();
        assert_eq!(now.temperature_c, 9.2);
        assert_eq!(now.humidity_pct, 79);
        assert_eq!(now.code, 3);
        assert!(!now.is_day);
    }

    #[test]
    fn rejects_missing_or_absurd_values() {
        let mut v = good();
        v["current"]["temperature_2m"] = json!(null);
        assert!(parse(&v).is_err());
        let mut v = good();
        v["current"]["wind_speed_10m"] = json!(-1.0);
        assert!(parse(&v).is_err());
        let mut v = good();
        v["current"]["weather_code"] = json!(3.5);
        assert!(parse(&v).is_err());
        let mut v = good();
        v["current"]["is_day"] = json!(7);
        assert!(parse(&v).is_err());
        assert!(parse(&json!({})).is_err());
    }

    #[test]
    fn url_contains_only_coordinates_and_fields() {
        let url = forecast_url(29.62419, 105.13662);
        assert!(url.contains("latitude=29.62419"));
        assert!(url.contains("longitude=105.13662"));
        assert!(!url.contains("city"));
        assert!(!url.contains("auto=true"));
    }
}
