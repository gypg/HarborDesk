//! Offline behavior tests. Every network source is a fixture-backed fake
//! [`crate::Transport`]; nothing here resolves DNS, opens a socket, calls
//! `harbor_location_provider::locate`, reads `LOCALAPPDATA`, or shows a window.

use crate::geocode;
use crate::http::{fetch_json, Transport, TransportError, USER_AGENT};
use crate::model::{
    local_search, parent_label, parse_coordinates, Place, PlaceSource, SearchKind, SystemFix,
    WeatherNow, WeatherPhase, WeatherView,
};
use crate::store::{decode, encode, LoadState, Store};
use crate::weather;
use crate::{execute_one, FetchError, Reply, Request, Session};
use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static ENV_LOCK: Mutex<()> = Mutex::new(());

// ---------------------------------------------------------------- fixtures

struct Fixture {
    body: Result<&'static str, TransportError>,
    calls: Mutex<Vec<String>>,
}

impl Fixture {
    fn ok(body: &'static str) -> Self {
        Self {
            body: Ok(body),
            calls: Mutex::new(Vec::new()),
        }
    }

    fn err(error: TransportError) -> Self {
        Self {
            body: Err(error),
            calls: Mutex::new(Vec::new()),
        }
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

impl Transport for Fixture {
    fn get(
        &self,
        url: &str,
        _limit: usize,
        _deadline: Duration,
    ) -> Result<Vec<u8>, TransportError> {
        self.calls.lock().unwrap().push(url.to_owned());
        match self.body {
            Ok(body) => Ok(body.as_bytes().to_vec()),
            Err(error) => Err(error),
        }
    }
}

const WEATHER_REPLY: &str = r#"{"current":{
  "temperature_2m": 9.2, "apparent_temperature": 6.5,
  "relative_humidity_2m": 79, "weather_code": 3,
  "wind_speed_10m": 11.2, "is_day": 0
}}"#;

const NOMINATIM_REPLY: &str = r#"[
  {"name":"朝阳区","lat":"39.9219","lon":"116.4436",
   "display_name":"朝阳区, 北京市, 中国"},
  {"name":"朝阳区","lat":"43.8214","lon":"125.2884",
   "display_name":"朝阳区, 长春市, 吉林省, 中国"}
]"#;

#[test]
fn provider_probe_uses_one_forecast_for_the_documented_public_coordinates() {
    let transport = Fixture::ok(WEATHER_REPLY);
    assert_eq!(
        crate::weather_provider_check_with(&transport)
            .unwrap()
            .temperature_c,
        9.2
    );
    assert_eq!(
        transport.calls(),
        [weather::forecast_url(39.9042, 116.4074)]
    );
    let down = Fixture::err(TransportError::Status(429));
    assert_eq!(
        crate::weather_provider_check_with(&down),
        Err(FetchError::Http(429))
    );
    assert_eq!(down.calls().len(), 1);
}

fn east_xing() -> Place {
    let batch = local_search("内江市 东兴区", 8);
    batch
        .places
        .into_iter()
        .find(|p| p.name == "东兴区" && p.parent.contains("内江"))
        .expect("bundled index contains 东兴区")
}

fn haidian() -> Place {
    let batch = local_search("北京市 海淀区", 8);
    batch
        .places
        .into_iter()
        .find(|p| p.name.contains("海淀"))
        .expect("bundled index contains 海淀区")
}

fn temp_store(tag: &str) -> (PathBuf, Store) {
    let dir = std::env::temp_dir().join(format!(
        "harbor-weather-panel-test-{tag}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    let store = Store::at(&dir);
    (dir, store)
}

// ------------------------------------------------------- offline candidates

#[test]
fn same_named_districts_stay_separate_candidates() {
    let batch = local_search("朝阳区", 12);
    assert_eq!(batch.kind, SearchKind::Local);
    let beijing = batch
        .places
        .iter()
        .find(|p| p.parent.contains("北京"))
        .expect("北京 朝阳区");
    let jilin = batch
        .places
        .iter()
        .find(|p| p.parent.contains("吉林"))
        .expect("吉林 朝阳区");
    assert_ne!(beijing.id, jilin.id);
    assert!((beijing.latitude - jilin.latitude).abs() > 1.0);
    assert!(beijing.source == PlaceSource::LocalIndex);
    assert!(batch.note.contains("离线"));
    // Selecting one must not silently drag the other along.
    let mut session = Session::default();
    session.select(beijing.clone()).unwrap();
    assert_eq!(session.place.as_ref().unwrap().id, beijing.id);
    assert_ne!(session.place.as_ref().unwrap().id, jilin.id);
}

#[test]
fn offline_entry_has_real_parent_and_coordinates() {
    let place = east_xing();
    assert_eq!(place.id, 1_799_489);
    assert_eq!(place.source, PlaceSource::LocalIndex);
    assert_eq!(place.parent, "四川省 · 内江市");
    assert!((place.latitude - 29.62419).abs() < 1e-5);
    assert!((place.longitude - 105.13662).abs() < 1e-5);
    place.validate().unwrap();
}

#[test]
fn empty_city_is_empty_string_not_a_dangling_separator() {
    assert_eq!(parent_label("四川省", "", "东兴区"), "四川省");
    assert_eq!(parent_label("北京市", "北京市", "海淀区"), "北京市");
    assert_eq!(parent_label("", "", "未知区"), "上级行政区未提供");
    let place = Place::local(7, "某区", "某省", "", 30.0, 106.0);
    assert!(!place.full_label().contains("· ·"));
}

#[test]
fn local_miss_is_an_empty_batch_not_an_error() {
    let batch = local_search("not-a-real-district-999", 8);
    assert!(batch.places.is_empty());
    assert_eq!(batch.kind, SearchKind::Local);
}

// ---------------------------------------------------------------- selection

#[test]
fn refresh_keeps_the_same_city_and_never_uses_ip() {
    let mut session = Session::default();
    session.select(east_xing()).unwrap();
    for _ in 0..3 {
        let target = session.begin_refresh().expect("a place is selected");
        assert_eq!(target.id, 1_799_489);
        assert_eq!(target.name, "东兴区");
        assert_eq!(session.place.as_ref().unwrap().id, target.id);
    }
    let empty = Session::default();
    assert!(empty.place.is_none());
}

#[test]
fn late_forecast_for_another_place_is_rejected() {
    let mut session = Session::default();
    session.select(haidian()).unwrap();
    let stale = east_xing();
    let accepted = session.apply_forecast(
        &stale,
        Ok(WeatherNow {
            temperature_c: 1.0,
            apparent_c: 1.0,
            humidity_pct: 50,
            wind_kmh: 1.0,
            code: 0,
            is_day: true,
        }),
    );
    assert!(!accepted);
    assert!(session.weather.data.is_none());
    assert_eq!(session.place.as_ref().unwrap().name, haidian().name);
}

#[test]
fn timeout_no_result_and_stale_data_are_distinct() {
    let mut view = WeatherView::default();
    view.begin();
    view.failure(&FetchError::Timeout);
    assert_eq!(view.phase, WeatherPhase::Timeout);
    assert_eq!(view.headline(), "查询超时");
    assert!(view.data.is_none());

    let mut fresh = WeatherView::default();
    fresh.begin();
    fresh.success(weather::parse(&serde_json::from_str(WEATHER_REPLY).unwrap()).unwrap());
    fresh.begin();
    fresh.failure(&FetchError::NoResult);
    assert_eq!(fresh.headline(), "上次数据 · 天气服务无结果");
    assert!(fresh.is_stale());
    assert!(fresh.data.is_some());
}

#[test]
fn manual_coordinates_are_validated_locally() {
    assert_eq!(
        parse_coordinates("29.62419, 105.13662").unwrap(),
        Some((29.62419, 105.13662))
    );
    assert_eq!(
        parse_coordinates("29.62419 105.13662").unwrap(),
        Some((29.62419, 105.13662))
    );
    assert_eq!(parse_coordinates("内江市 东兴区").unwrap(), None);
    assert!(parse_coordinates("91,105").is_err());
    assert!(parse_coordinates("29.6,181").is_err());
    assert!(parse_coordinates("0,0").is_err());
    assert!(parse_coordinates("29.6").is_ok());
}

// ------------------------------------------------------------ persistence

#[test]
fn selection_survives_a_roundtrip_and_reload() {
    let (dir, store) = temp_store("roundtrip");
    let saved = east_xing();
    store.save(&saved).unwrap();
    let loaded = store.load();
    assert_eq!(loaded.state, LoadState::Loaded);
    let restored = loaded.place.expect("saved place");
    assert_eq!(restored, saved);
    assert!(restored.latitude != 0.0);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn from_env_uses_only_a_temporary_localappdata_root() {
    let _lock = ENV_LOCK.lock().unwrap();
    let base = std::env::temp_dir().join(format!(
        "harbor-weather-panel-localappdata-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&base).unwrap();
    let previous = std::env::var_os("LOCALAPPDATA");
    unsafe { std::env::set_var("LOCALAPPDATA", &base) };
    let result = (|| {
        let store = Store::from_env().unwrap();
        assert_eq!(store.dir(), base.join("HarborDesk"));
        let place = east_xing();
        store.save(&place).unwrap();
        assert_eq!(store.load().place.unwrap(), place);
    })();
    match previous {
        Some(value) => unsafe { std::env::set_var("LOCALAPPDATA", value) },
        None => unsafe { std::env::remove_var("LOCALAPPDATA") },
    }
    fs::remove_dir_all(base).unwrap();
    result
}

#[test]
fn damaged_main_uses_backup_and_both_damaged_stays_empty() {
    let (dir, store) = temp_store("recover");
    store.save(&east_xing()).unwrap();
    store.save(&haidian()).unwrap();
    fs::write(store.file(), b"{ truncated").unwrap();
    let recovered = store.load();
    assert_eq!(recovered.state, LoadState::Recovered);
    assert_eq!(recovered.place.unwrap(), east_xing());

    fs::write(store.file(), b"still broken").unwrap();
    fs::write(dir.join("weather-selection.json.bak"), b"{}").unwrap();
    let broken = store.load();
    assert_eq!(broken.state, LoadState::Corrupt);
    assert!(broken.place.is_none());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn unknown_sources_and_extra_fields_are_rejected() {
    let text = encode(&east_xing()).unwrap();
    assert!(decode(&text).is_ok());
    assert!(decode(&text.replace("geonames-cn", "ip-guess")).is_err());
    let extra = text.replacen("\"version\"", "\"ip\":\"1.2.3.4\",\"version\"", 1);
    assert!(decode(&extra).is_err());
    assert!(decode("{not json}").is_err());
}

// ---------------------------------------------------- online, through fakes

#[test]
fn forecast_url_uses_only_the_selected_coordinates() {
    let url = weather::forecast_url(29.62419, 105.13662);
    assert!(url.starts_with("https://api.open-meteo.com/"));
    assert!(url.contains("latitude=29.62419"));
    assert!(url.contains("longitude=105.13662"));
    for forbidden in ["ip=", "auto=", "city=", "address=", "locate"] {
        assert!(!url.contains(forbidden));
    }
}

#[test]
fn forecast_reply_is_parsed_from_a_fixture_only() {
    let fixture = Fixture::ok(WEATHER_REPLY);
    let now = weather::fetch(29.62419, 105.13662, &fixture).unwrap();
    assert_eq!(now.humidity_pct, 79);
    assert_eq!(now.description(), "阴");
    let calls = fixture.calls();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].contains("105.13662"));
}

#[test]
fn online_geocode_lists_every_candidate_without_auto_pick() {
    let fixture = Fixture::ok(NOMINATIM_REPLY);
    let batch = geocode::search("朝阳区", 8, &fixture).unwrap();
    assert_eq!(batch.places.len(), 2);
    assert_eq!(batch.kind, SearchKind::Online);
    assert!(batch.places.iter().any(|p| p.parent.contains("北京")));
    assert!(batch.places.iter().any(|p| p.parent.contains("吉林")));
    assert!(batch.note.contains("手动选择"));
    assert!(batch.note.contains("2 个候选"), "{}", batch.note);
}

#[test]
fn online_miss_reports_no_result_not_a_placeholder_city() {
    let empty = Fixture::ok(r#"[]"#);
    let error = geocode::search("海淀区", 8, &empty).unwrap_err();
    assert_eq!(error, FetchError::NoResult);
    assert_eq!(error.user_message(), "服务没有返回可用结果");
}

#[test]
fn network_errors_are_classified_without_retrying() {
    let timeout = Fixture::err(TransportError::Timeout);
    assert_eq!(
        fetch_json(
            &timeout,
            "https://example.invalid",
            1024,
            Duration::from_secs(1)
        )
        .unwrap_err(),
        FetchError::Timeout
    );
    assert_eq!(timeout.calls().len(), 1);

    let http = Fixture::err(TransportError::Status(503));
    assert_eq!(
        fetch_json(
            &http,
            "https://example.invalid",
            1024,
            Duration::from_secs(1)
        )
        .unwrap_err(),
        FetchError::Http(503)
    );
    let down = Fixture::err(TransportError::Unavailable);
    assert!(matches!(
        fetch_json(
            &down,
            "https://example.invalid",
            1024,
            Duration::from_secs(1)
        ),
        Err(FetchError::Network(_))
    ));
}

#[test]
fn oversized_and_malformed_payloads_are_bounded() {
    let huge = Fixture::ok(r#"["aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"]"#);
    assert_eq!(
        fetch_json(&huge, "https://example.invalid", 8, Duration::from_secs(1)).unwrap_err(),
        FetchError::TooLarge
    );
    let broken = Fixture::ok("{ nope");
    assert!(matches!(
        fetch_json(
            &broken,
            "https://example.invalid",
            1024,
            Duration::from_secs(1)
        ),
        Err(FetchError::BadData(_))
    ));
}

// ---------------------------------------------------------- request routing

#[test]
fn execute_one_routes_local_search_without_touching_the_network() {
    let fixture = Fixture::ok("[]");
    let reply = execute_one(
        Request::SearchLocal {
            ticket: 1,
            query: "内江市 东兴区".to_owned(),
        },
        &fixture,
        &|| unreachable!("location must not run for a search"),
    );
    match reply {
        Reply::Local { ticket, batch } => {
            assert_eq!(ticket, 1);
            assert!(!batch.places.is_empty());
        }
        other => panic!("unexpected reply: {other:?}"),
    }
    assert!(fixture.calls().is_empty());
}

#[test]
fn execute_one_forecast_carries_the_place_for_stale_rejection() {
    let fixture = Fixture::ok(WEATHER_REPLY);
    let place = east_xing();
    let reply = execute_one(
        Request::Forecast {
            ticket: 9,
            place: place.clone(),
        },
        &fixture,
        &|| unreachable!("location must not run for a forecast"),
    );
    match reply {
        Reply::Forecast {
            ticket,
            place: echoed,
            result,
        } => {
            assert_eq!(ticket, 9);
            assert_eq!(echoed, place);
            assert!(result.is_ok());
        }
        other => panic!("unexpected reply: {other:?}"),
    }
}

#[test]
fn execute_one_system_fix_uses_the_injected_stub() {
    let calls = RefCell::new(0);
    let fixture = Fixture::ok("[]");
    let reply = execute_one(Request::SystemFix, &fixture, &|| {
        *calls.borrow_mut() += 1;
        Ok(SystemFix {
            latitude: 29.6,
            longitude: 105.1,
            accuracy_m: 25.0,
        })
    });
    assert_eq!(*calls.borrow(), 1);
    match reply {
        Reply::SystemFix(Ok(fix)) => {
            let place = fix.to_place().unwrap();
            assert_eq!(place.source, PlaceSource::WindowsLocation);
            assert!(place.parent.contains("±25.0"));
            assert!(place.parent.contains("未反查地名"));
        }
        other => panic!("unexpected reply: {other:?}"),
    }
    assert!(fixture.calls().is_empty());
}

#[test]
fn system_fix_without_accuracy_is_reported_as_unknown() {
    let place = SystemFix {
        latitude: 29.6,
        longitude: 105.1,
        accuracy_m: 0.0,
    }
    .to_place()
    .expect("zero accuracy is usable");
    assert!(place.parent.contains("精度未知"));
    assert!(SystemFix {
        latitude: 91.0,
        longitude: 105.1,
        accuracy_m: 10.0
    }
    .to_place()
    .is_err());
}

#[test]
fn agent_string_has_no_identity_or_secret() {
    assert!(USER_AGENT.starts_with("HarborDesk-Weather-Panel/"));
    assert!(!USER_AGENT.contains('@'));
}
