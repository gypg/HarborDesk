use super::{persistence, store_path, GlassWidgetStoreData};
use harbor_weather_panel::{LoadState, Place, Store};
use serde_json::{json, Value};
use std::{path::Path, time::{SystemTime, UNIX_EPOCH}};

pub(crate) fn run(action: &str, payload: &Value) -> Result<Value, String> {
    let store = Store::from_env()?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|_| "系统时间无效")?.as_secs();
    run_in(&store_path().ok_or("缺少组件目录")?, &store, action, payload, now)
}

fn run_in(path: &Path, store: &Store, action: &str, payload: &Value, now: u64) -> Result<Value, String> {
    let selection = || -> Result<Place, String> {
        let name = payload["city"].as_str().ok_or("请选择城市")?;
        let latitude = payload["lat"].as_f64().ok_or("缺少纬度")?;
        let longitude = payload["lon"].as_f64().ok_or("缺少经度")?;
        let place = Place::online(name, "", latitude, longitude);
        place.validate()?;
        Ok(place)
    };
    match action {
        "selectWidgetWeather" => store.save(&selection()?)?,
        "getWidgetWeather" => {
            let saved = persistence::read_status(path);
            if !saved.data.weather_location_imported && saved.warning.is_none() {
                persistence::update_in(path, |data| {
                    let defaults = GlassWidgetStoreData::default();
                    if !data.weather_location_imported && store.load().state == LoadState::Fresh
                        && (data.weather_city != defaults.weather_city || data.weather_lat != defaults.weather_lat || data.weather_lon != defaults.weather_lon) {
                        store.save(&Place::online(&data.weather_city, "", data.weather_lat, data.weather_lon))?;
                    }
                    data.weather_location_imported = true;
                    Ok(())
                })?;
            }
        }
        "shareWidgetWeather" => {
            let requested = selection()?;
            let current = store.load().place.ok_or("地点已清除")?;
            if (requested.name, requested.latitude, requested.longitude) != (current.name.clone(), current.latitude, current.longitude) {
                return Err("天气地点已切换，忽略旧响应".into());
            }
            store.share_forecast(&current, &payload["forecast"], now)?;
        }
        _ => return Err("未知天气操作".into()),
    }
    let loaded = store.load();
    if loaded.state == LoadState::Corrupt { return Err(loaded.detail); }
    Ok(match loaded.place {
        Some(place) => json!({
            "city":place.name,"lat":place.latitude,"lon":place.longitude,
            "cache":store.cached_weather(now),
        }),
        None => Value::Null,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chinese_search_selection_survives_reopening_with_the_right_district() {
        persistence::tests::isolated(|path| {
            let directory = path.parent().unwrap();
            for (query, province) in [("苏州", "江苏省"), ("南山", "广东省")] {
                let place = harbor_places::search(query, 12)
                    .into_iter()
                    .find(|place| place.province == province && place.name.contains(query))
                    .unwrap();
                let choice = json!({"city":place.name,"lat":place.latitude,"lon":place.longitude});
                run_in(path, &Store::at(directory), "selectWidgetWeather", &choice, 501).unwrap();
                let saved = run_in(path, &Store::at(directory), "getWidgetWeather", &Value::Null, 502).unwrap();
                assert_eq!(saved["city"], choice["city"]);
                assert_eq!(saved["lat"], choice["lat"]);
                assert_eq!(saved["lon"], choice["lon"]);
            }
        });
    }

    #[test]
    fn migrated_zero_longitude_is_shared_and_old_response_cannot_replace_new_city() {
        persistence::tests::isolated(|path| {
            let store = Store::at(path.parent().unwrap());
            let place = json!({"weatherCity":"伦敦","weatherLat":51.5,"weatherLon":0});
            std::fs::write(path, place.to_string()).unwrap();
            let run = |action: &str, request: Value| run_in(path, &store, action, &request, 501);
            let mut previous = run("getWidgetWeather", Value::Null).unwrap();
            assert_eq!(previous["lon"], 0.0);
            previous["forecast"] = json!({"current":{"temperature_2m":0.0,"weather_code":3}});
            run("shareWidgetWeather", previous.clone()).unwrap();
            assert_eq!(store.compact_weather(502).as_deref(), Some("0°  阴"));
            let next = run("selectWidgetWeather",json!({"city":"杭州","lat":30.27,"lon":120.15})).unwrap();
            assert!(next["cache"].is_null());
            assert!(run("shareWidgetWeather", previous).is_err());
            store.clear().unwrap();
            assert_eq!(run("getWidgetWeather", Value::Null).unwrap(), Value::Null);
        });
    }
}
