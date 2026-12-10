//! HarborDesk weather panel: offline-first place selection plus a small
//! Win32 window. `run` blocks until the user closes the window; `self_check`
//! exercises the pure state machine and a hidden window without networking,
//! system location, saved user choices, or visible UI.

mod fixflow;
mod geocode;
mod http;
mod model;
mod store;
mod weather;

#[cfg(windows)]
mod ui;
#[cfg(windows)]
mod inactive;

pub use model::{
    describe_code, fmt_accuracy, parent_label, parse_coordinates, FetchError, Place, PlaceSource,
    SearchBatch, SearchKind, SystemFix, WeatherNow, WeatherPhase, WeatherView,
};
pub use store::{encode, LoadState, Loaded, Store};

use std::sync::mpsc::{Receiver, Sender};
use std::thread;

/// One panel session. Only an explicitly chosen [`Place`] can hold a forecast
/// target; no state ever derives a place from the network address.
#[derive(Clone, Debug, Default)]
pub struct Session {
    pub place: Option<Place>,
    pub load: Option<LoadState>,
    pub load_detail: String,
    pub weather: WeatherView,
}

impl Session {
    pub fn from_store(store: &Store) -> Self {
        let loaded = store.load();
        Self {
            place: loaded.place,
            load: Some(loaded.state),
            load_detail: loaded.detail,
            weather: WeatherView::default(),
        }
    }

    /// Explicit confirmation. A failed save keeps the current place and data.
    pub fn confirm(&mut self, place: Place, store: &Store) -> Result<(), String> {
        store.save(&place)?;
        self.select(place)?;
        self.load = Some(LoadState::Loaded);
        self.load_detail = LoadState::Loaded.note().to_owned();
        Ok(())
    }

    pub fn select(&mut self, place: Place) -> Result<(), String> {
        place.validate()?;
        self.place = Some(place);
        self.weather.clear();
        Ok(())
    }

    pub fn begin_refresh(&mut self) -> Option<Place> {
        let place = self.place.clone()?;
        self.weather.begin();
        Some(place)
    }

    /// Returns false when the reply belongs to a place that is no longer
    /// selected, so a late response can never change the shown city.
    pub fn apply_forecast(
        &mut self,
        place: &Place,
        result: Result<WeatherNow, FetchError>,
    ) -> bool {
        if self.place.as_ref() != Some(place) {
            return false;
        }
        match result {
            Ok(now) => self.weather.success(now),
            Err(error) => self.weather.failure(&error),
        }
        true
    }

    pub fn forget(&mut self) {
        self.place = None;
        self.weather.clear();
        self.load = Some(LoadState::Fresh);
        self.load_detail = LoadState::Fresh.note().to_owned();
    }
}

#[derive(Debug)]
pub enum Request {
    /// Local index only. `ticket` lets a stale worker result be dropped.
    SearchLocal { ticket: u64, query: String },
    /// Online fallback, dispatched only after a local miss.
    SearchOnline { ticket: u64, query: String },
    /// Forecast for one chosen place. The place is carried so a late result can
    /// be compared against the current selection before it is displayed.
    Forecast { ticket: u64, place: Place },
    /// Explicit user request for a Windows location fix on a background thread.
    /// Retained for the injected test transport; the window no longer routes
    /// this through the worker because consent must run on its own UI thread.
    SystemFix,
}

#[derive(Debug)]
pub enum Reply {
    Local {
        ticket: u64,
        batch: SearchBatch,
    },
    Online {
        ticket: u64,
        result: Result<SearchBatch, FetchError>,
    },
    Forecast {
        ticket: u64,
        place: Place,
        result: Result<WeatherNow, FetchError>,
    },
    SystemFix(Result<SystemFix, String>),
}

fn process(request: Request) -> Reply {
    match request {
        Request::SearchLocal { ticket, query } => Reply::Local {
            ticket,
            batch: model::local_search(&query, 12),
        },
        Request::SearchOnline { ticket, query } => Reply::Online {
            ticket,
            result: geocode::search(&query, 8, &http::WinHttp),
        },
        Request::Forecast { ticket, place } => {
            let result = weather::fetch(place.latitude, place.longitude, &http::WinHttp);
            Reply::Forecast {
                ticket,
                place,
                result,
            }
        }
        Request::SystemFix => {
            // A worker thread has no foreground window, so it cannot be the
            // entry point for the first consent request. Callers that need a
            // real fix use `harbor_location_provider::start` from the window.
            Reply::SystemFix(Err("系统定位必须从天气面板前台窗口发起".to_owned()))
        }
    }
}

/// Background dispatcher. The local index is answered inline (microseconds);
/// network and platform-location requests each get their own thread so a slow
/// online lookup can never delay a forecast, and a permission prompt can never
/// delay anything at all. Replies carry tickets; the window drops stale ones.
pub fn spawn_worker(requests: Receiver<Request>, replies: Sender<Reply>) {
    thread::spawn(move || {
        while let Ok(request) = requests.recv() {
            if matches!(request, Request::SearchLocal { .. }) {
                if replies.send(process(request)).is_err() {
                    break;
                }
                continue;
            }
            let replies = replies.clone();
            thread::spawn(move || {
                let _ = replies.send(process(request));
            });
        }
    });
}

pub fn load_session() -> Session {
    match Store::from_env() {
        Ok(store) => Session::from_store(&store),
        Err(detail) => Session {
            place: None,
            load: Some(LoadState::Unavailable),
            load_detail: detail,
            weather: WeatherView::default(),
        },
    }
}

pub fn save_place(place: &Place) -> Result<(), String> {
    Store::from_env()?.save(place)
}

/// Performs exactly one forecast request for a fixed public city coordinate.
///
/// This is a provider-only probe: it does not read `LOCALAPPDATA`, query the
/// Windows location provider, perform geocoding, or mutate the saved place.
pub const PROVIDER_CHECK_COORDINATES: (f64, f64) = (39.9042, 116.4074);

pub fn weather_provider_check() -> Result<WeatherNow, FetchError> {
    weather_provider_check_with(&http::WinHttp)
}

/// Same fixed-coordinate probe with an injected transport for offline tests.
/// The transport is called once by `weather::fetch`.
pub fn weather_provider_check_with(
    transport: &dyn Transport,
) -> Result<WeatherNow, FetchError> {
    weather::fetch(
        PROVIDER_CHECK_COORDINATES.0,
        PROVIDER_CHECK_COORDINATES.1,
        transport,
    )
}

pub fn run() -> Result<(), String> {
    #[cfg(windows)]
    {
        ui::run()
    }
    #[cfg(not(windows))]
    {
        Err("天气面板窗口需要 Windows".to_owned())
    }
}

pub fn self_check() -> Result<(), String> {
    let mut session = Session::default();
    let local = model::local_search("内江市 东兴区", 8);
    if local.places.is_empty() {
        return Err("离线索引未找到东兴区".to_owned());
    }
    let chosen = local
        .places
        .iter()
        .find(|p| p.parent.contains("内江") && p.parent.contains("四川"))
        .ok_or("离线索引的东兴区缺少上级行政区")?
        .clone();
    chosen.validate()?;
    session.place = Some(chosen.clone());
    let encoded = store::encode(&chosen)?;
    let decoded = store::decode(&encoded)?;
    if decoded != chosen {
        return Err("选择未能往返保存".to_owned());
    }
    if store::decode("{bad}").is_ok() {
        return Err("损坏配置未被拒绝".to_owned());
    }
    let namesakes = model::local_search("朝阳区", 12);
    if !namesakes.places.iter().any(|p| p.parent.contains("北京"))
        || !namesakes.places.iter().any(|p| p.parent.contains("吉林"))
    {
        return Err("同名区县没有同时列出".to_owned());
    }
    let reply = serde_json::json!({"current": {
        "temperature_2m": 9.2, "apparent_temperature": 6.5,
        "relative_humidity_2m": 79, "weather_code": 3,
        "wind_speed_10m": 11.2, "is_day": 0
    }});
    let now = weather::parse(&reply).map_err(|e| e.user_message())?;
    session.weather.begin();
    session.weather.success(now);
    let before = session.weather.data.clone();
    session.weather.begin();
    session.weather.failure(&FetchError::Timeout);
    if session.weather.data != before || !session.weather.headline().contains("超时") {
        return Err("超时后没有保留上次天气".to_owned());
    }
    if model::parse_coordinates("91,105").is_ok() {
        return Err("越界坐标未被拒绝".to_owned());
    }
    let sample_fix = SystemFix {
        latitude: 29.6,
        longitude: 105.1,
        accuracy_m: 20.0,
    };
    if sample_fix.to_place().is_err() {
        return Err("系统位置样本没有生成地点".to_owned());
    }
    #[cfg(windows)]
    {
        ui::self_check()?;
    }
    Ok(())
}

pub fn report(error: &str) {
    #[cfg(windows)]
    ui::report(error);
}

/// One request/response pair is enough for tests; the UI owns the real worker.
pub fn execute_one(
    request: Request,
    transport: &dyn Transport,
    location: &dyn Fn() -> Result<SystemFix, String>,
) -> Reply {
    match request {
        Request::SearchLocal { ticket, query } => Reply::Local {
            ticket,
            batch: model::local_search(&query, 12),
        },
        Request::SearchOnline { ticket, query } => Reply::Online {
            ticket,
            result: geocode::search(&query, 8, transport),
        },
        Request::Forecast { ticket, place } => Reply::Forecast {
            ticket,
            place: place.clone(),
            result: weather::fetch(place.latitude, place.longitude, transport),
        },
        Request::SystemFix => Reply::SystemFix(location()),
    }
}

pub use http::{Transport, TransportError};

#[cfg(test)]
mod tests;
