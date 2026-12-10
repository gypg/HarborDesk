//! Pure place, selection and weather state. Nothing here touches disks or sockets.

use std::fmt;

pub const MAX_NAME_CHARS: usize = 80;
pub const MAX_PARENT_CHARS: usize = 160;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceSource {
    LocalIndex,
    OnlineGeocode,
    ManualCoordinates,
    WindowsLocation,
}

impl PlaceSource {
    pub fn code(self) -> &'static str {
        match self {
            Self::LocalIndex => "geonames-cn",
            Self::OnlineGeocode => "openstreetmap-online",
            Self::ManualCoordinates => "manual-coordinates",
            Self::WindowsLocation => "windows-location",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Some(match code {
            "geonames-cn" => Self::LocalIndex,
            "openstreetmap-online" => Self::OnlineGeocode,
            "manual-coordinates" => Self::ManualCoordinates,
            "windows-location" => Self::WindowsLocation,
            _ => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::LocalIndex => "离线 GeoNames · 中国",
            Self::OnlineGeocode => "在线 OpenStreetMap",
            Self::ManualCoordinates => "手动坐标",
            Self::WindowsLocation => "Windows 位置服务",
        }
    }

    pub fn badge(self) -> &'static str {
        match self {
            Self::LocalIndex => "GeoNames · CN",
            Self::OnlineGeocode => "OSM · 在线",
            Self::ManualCoordinates => "手动坐标",
            Self::WindowsLocation => "Windows",
        }
    }

    pub fn is_local_data(self) -> bool {
        matches!(self, Self::LocalIndex | Self::ManualCoordinates)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub id: u64,
    pub name: String,
    pub parent: String,
    pub latitude: f64,
    pub longitude: f64,
    pub source: PlaceSource,
    pub accuracy_m: Option<f64>,
}

impl Place {
    pub fn local(
        id: u64,
        name: &str,
        province: &str,
        city: &str,
        latitude: f64,
        longitude: f64,
    ) -> Self {
        Self {
            id,
            name: name.trim().to_owned(),
            parent: parent_label(province, city, name),
            latitude,
            longitude,
            source: PlaceSource::LocalIndex,
            accuracy_m: None,
        }
    }

    pub fn online(name: &str, parent: &str, latitude: f64, longitude: f64) -> Self {
        Self {
            id: 0,
            name: name.trim().to_owned(),
            parent: shorten(parent.trim(), MAX_PARENT_CHARS),
            latitude,
            longitude,
            source: PlaceSource::OnlineGeocode,
            accuracy_m: None,
        }
    }

    pub fn manual(latitude: f64, longitude: f64) -> Self {
        Self {
            id: 0,
            name: "手动坐标".to_owned(),
            parent: format!("WGS84 · {latitude:.5}, {longitude:.5}"),
            latitude,
            longitude,
            source: PlaceSource::ManualCoordinates,
            accuracy_m: None,
        }
    }

    pub fn windows(latitude: f64, longitude: f64, accuracy_m: f64) -> Result<Self, String> {
        let accuracy_text = if accuracy_m > 0.0 {
            format!("精度 ±{} 米", fmt_accuracy(accuracy_m))
        } else {
            "精度未知".to_owned()
        };
        let place = Self {
            id: 0,
            name: "Windows 系统位置".to_owned(),
            parent: format!("Windows 位置服务 · {accuracy_text} · 未反查地名"),
            latitude,
            longitude,
            source: PlaceSource::WindowsLocation,
            accuracy_m: Some(accuracy_m),
        };
        place.validate()?;
        Ok(place)
    }

    pub fn validate(&self) -> Result<(), String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err("地点名称为空".to_owned());
        }
        if name.chars().count() > MAX_NAME_CHARS {
            return Err("地点名称过长".to_owned());
        }
        if name.chars().any(|c| c.is_control()) {
            return Err("地点名称包含控制字符".to_owned());
        }
        if self.parent.chars().count() > MAX_PARENT_CHARS {
            return Err("上级行政区文本过长".to_owned());
        }
        if !self.latitude.is_finite() || !(-90.0..=90.0).contains(&self.latitude) {
            return Err("纬度必须在 -90 到 90 之间".to_owned());
        }
        if !self.longitude.is_finite() || !(-180.0..=180.0).contains(&self.longitude) {
            return Err("经度必须在 -180 到 180 之间".to_owned());
        }
        if !(self.latitude != 0.0 || self.longitude != 0.0) {
            return Err("坐标不能是 0,0".to_owned());
        }
        if let Some(accuracy) = self.accuracy_m {
            if !accuracy.is_finite() || accuracy < 0.0 || accuracy > 100_000.0 {
                return Err("位置精度无效".to_owned());
            }
        }
        match self.source {
            PlaceSource::WindowsLocation if self.accuracy_m.is_none() => {
                Err("Windows 位置缺少精度".to_owned())
            }
            _ => Ok(()),
        }
    }

    pub fn from_local(p: harbor_places::Place) -> Self {
        Self::local(p.id, p.name, p.province, p.city, p.latitude, p.longitude)
    }

    pub fn source_note(&self) -> String {
        match self.source {
            PlaceSource::WindowsLocation => match self.accuracy_m {
                Some(a) if a > 0.0 => {
                    format!(
                        "Windows 位置服务 · 精度 ±{} 米 · 未反查地名",
                        fmt_accuracy(a)
                    )
                }
                Some(_) => "Windows 位置服务 · 精度未知 · 未反查地名".to_owned(),
                None => "Windows 位置服务 · 未反查地名".to_owned(),
            },
            _ => self.source.label().to_owned(),
        }
    }

    pub fn full_label(&self) -> String {
        if self.parent.is_empty() {
            self.name.clone()
        } else {
            format!("{} · {}", self.name, self.parent)
        }
    }

    pub fn key(&self) -> String {
        format!(
            "{}|{}|{:.5}|{:.5}",
            self.source.code(),
            self.id,
            self.latitude,
            self.longitude
        )
    }
}

pub fn parent_label(province: &str, city: &str, name: &str) -> String {
    let name = name.trim();
    let mut parts: Vec<&str> = Vec::new();
    for part in [province.trim(), city.trim()] {
        if part.is_empty() || part == name {
            continue;
        }
        if !parts.contains(&part) {
            parts.push(part);
        }
    }
    if parts.is_empty() {
        "上级行政区未提供".to_owned()
    } else {
        shorten(&parts.join(" · "), MAX_PARENT_CHARS)
    }
}

fn shorten(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

pub fn fmt_accuracy(meters: f64) -> String {
    if meters >= 10_000.0 {
        format!("{:.0} 千米", meters / 1000.0)
    } else if meters >= 100.0 {
        format!("{meters:.0}")
    } else {
        format!("{meters:.1}")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SystemFix {
    pub latitude: f64,
    pub longitude: f64,
    pub accuracy_m: f64,
}

impl SystemFix {
    pub fn validate(&self) -> Result<(), String> {
        if !self.latitude.is_finite() || !(-90.0..=90.0).contains(&self.latitude) {
            return Err("Windows 位置返回了无效纬度".to_owned());
        }
        if !self.longitude.is_finite() || !(-180.0..=180.0).contains(&self.longitude) {
            return Err("Windows 位置返回了无效经度".to_owned());
        }
        if !self.latitude.is_finite() || !self.longitude.is_finite() {
            return Err("Windows 位置返回了非数字坐标".to_owned());
        }
        if !self.accuracy_m.is_finite() || self.accuracy_m < 0.0 || self.accuracy_m > 100_000.0 {
            return Err("Windows 位置精度无效".to_owned());
        }
        Ok(())
    }

    pub fn to_place(&self) -> Result<Place, String> {
        self.validate()?;
        Place::windows(self.latitude, self.longitude, self.accuracy_m)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct WeatherNow {
    pub temperature_c: f64,
    pub apparent_c: f64,
    pub humidity_pct: u32,
    pub wind_kmh: f64,
    pub code: u32,
    pub is_day: bool,
}

impl WeatherNow {
    pub fn description(&self) -> &'static str {
        describe_code(self.code)
    }
}

pub fn describe_code(code: u32) -> &'static str {
    match code {
        0 => "晴",
        1 => "大部晴朗",
        2 => "局部多云",
        3 => "阴",
        45 | 48 => "雾",
        51 | 53 | 55 => "毛毛雨",
        56 | 57 => "冻毛毛雨",
        61 => "小雨",
        63 => "中雨",
        65 => "大雨",
        66 | 67 => "冻雨",
        71 => "小雪",
        73 => "中雪",
        75 => "大雪",
        77 => "米雪",
        80 => "阵雨",
        81 => "较强阵雨",
        82 => "强阵雨",
        85 | 86 => "阵雪",
        95 => "雷暴",
        96 | 99 => "雷暴伴冰雹",
        _ => "天气代码未知",
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum FetchError {
    Timeout,
    NoResult,
    Http(u16),
    Network(String),
    BadData(String),
    TooLarge,
}

impl FetchError {
    pub fn user_message(&self) -> String {
        match self {
            Self::Timeout => "请求超时".to_owned(),
            Self::NoResult => "服务没有返回可用结果".to_owned(),
            Self::Http(429) => "请求过多（HTTP 429）".to_owned(),
            Self::Http(code) => format!("服务返回 HTTP {code}"),
            Self::Network(detail) => format!("网络连接失败：{detail}"),
            Self::BadData(detail) => format!("返回数据无法解析：{detail}"),
            Self::TooLarge => "返回数据超过大小限制".to_owned(),
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Timeout => "超时",
            Self::NoResult => "无结果",
            Self::Http(_) => "服务错误",
            Self::Network(_) => "网络错误",
            Self::BadData(_) => "数据错误",
            Self::TooLarge => "数据过大",
        }
    }
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.user_message())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WeatherPhase {
    Idle,
    Loading,
    Ready,
    Timeout,
    NoResult,
    Network,
    BadData,
}

#[derive(Clone, Debug)]
pub struct WeatherView {
    pub data: Option<WeatherNow>,
    pub phase: WeatherPhase,
    pub detail: String,
}

impl Default for WeatherView {
    fn default() -> Self {
        Self {
            data: None,
            phase: WeatherPhase::Idle,
            detail: String::new(),
        }
    }
}

impl WeatherView {
    pub fn begin(&mut self) {
        self.phase = WeatherPhase::Loading;
        self.detail.clear();
    }

    pub fn success(&mut self, data: WeatherNow) {
        self.data = Some(data);
        self.phase = WeatherPhase::Ready;
        self.detail.clear();
    }

    pub fn failure(&mut self, error: &FetchError) {
        self.phase = match error {
            FetchError::Timeout => WeatherPhase::Timeout,
            FetchError::NoResult => WeatherPhase::NoResult,
            FetchError::Network(_) => WeatherPhase::Network,
            FetchError::BadData(_) | FetchError::TooLarge => WeatherPhase::BadData,
            FetchError::Http(_) => WeatherPhase::Network,
        };
        self.detail = error.user_message();
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn is_stale(&self) -> bool {
        self.data.is_some()
            && matches!(
                self.phase,
                WeatherPhase::Timeout
                    | WeatherPhase::NoResult
                    | WeatherPhase::Network
                    | WeatherPhase::BadData
            )
    }

    pub fn headline(&self) -> &'static str {
        match self.phase {
            WeatherPhase::Idle => "尚未查询",
            WeatherPhase::Loading => {
                if self.data.is_some() {
                    "正在刷新 · 保留上次数据"
                } else {
                    "正在查询天气…"
                }
            }
            WeatherPhase::Ready => "已更新",
            WeatherPhase::Timeout => {
                if self.data.is_some() {
                    "上次数据 · 查询超时"
                } else {
                    "查询超时"
                }
            }
            WeatherPhase::NoResult => {
                if self.data.is_some() {
                    "上次数据 · 天气服务无结果"
                } else {
                    "无结果"
                }
            }
            WeatherPhase::Network => {
                if self.data.is_some() {
                    "上次数据 · 网络错误"
                } else {
                    "网络错误"
                }
            }
            WeatherPhase::BadData => {
                if self.data.is_some() {
                    "上次数据 · 数据异常"
                } else {
                    "数据异常"
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchKind {
    Local,
    Online,
    Manual,
    System,
}

#[derive(Clone, Debug)]
pub struct SearchBatch {
    pub kind: SearchKind,
    pub places: Vec<Place>,
    pub note: String,
}

pub fn parse_coordinates(query: &str) -> Result<Option<(f64, f64)>, String> {
    let q = query.trim();
    if q.is_empty() {
        return Ok(None);
    }
    let pieces: Vec<&str> = q
        .split(|c: char| c == ',' || c == '，' || c == ';' || c == '；' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .collect();
    if pieces.len() != 2 {
        return Ok(None);
    }
    let (Ok(lat), Ok(lon)) = (pieces[0].parse::<f64>(), pieces[1].parse::<f64>()) else {
        return Ok(None);
    };
    let place = Place::manual(lat, lon);
    place.validate()?;
    Ok(Some((lat, lon)))
}

pub fn dedupe_places(mut places: Vec<Place>) -> Vec<Place> {
    let mut seen: Vec<String> = Vec::new();
    places.retain(|p| {
        let key = format!("{}|{:.4}|{:.4}", p.name, p.latitude, p.longitude);
        if seen.contains(&key) {
            false
        } else {
            seen.push(key);
            true
        }
    });
    places
}

pub fn local_search(query: &str, limit: usize) -> SearchBatch {
    let places: Vec<Place> = harbor_places::search(query, limit)
        .into_iter()
        .map(Place::from_local)
        .collect();
    let places = dedupe_places(places);
    let note = if places.is_empty() {
        "本地 GeoNames 中国索引未命中".to_owned()
    } else {
        format!("离线 GeoNames 中国索引 · {} 个候选", places.len())
    };
    SearchBatch {
        kind: SearchKind::Local,
        places,
        note,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_city_does_not_create_a_dangling_separator() {
        assert_eq!(parent_label("四川省", "", "东兴区"), "四川省");
        assert_eq!(parent_label("北京市", "北京市", "海淀区"), "北京市");
        assert_eq!(parent_label("", "", "某区"), "上级行政区未提供");
    }

    #[test]
    fn coordinates_are_explicit_and_validated() {
        assert_eq!(
            parse_coordinates("29.624,105.137").unwrap(),
            Some((29.624, 105.137))
        );
        assert_eq!(
            parse_coordinates("29.624 105.137").unwrap(),
            Some((29.624, 105.137))
        );
        assert!(parse_coordinates("91,105").is_err());
        assert!(parse_coordinates("0,0").is_err());
        assert_eq!(parse_coordinates("内江市 东兴区").unwrap(), None);
    }

    #[test]
    fn local_search_lists_east_xing_with_parent_and_coordinates() {
        let batch = local_search("内江市 东兴区", 8);
        assert_eq!(batch.kind, SearchKind::Local);
        let hit = batch
            .places
            .iter()
            .find(|p| p.name.contains("东兴") && p.parent.contains("内江"))
            .expect("the offline entry exists");
        assert!(hit.parent.contains("四川省"));
        assert!((28.0..32.0).contains(&hit.latitude));
        assert!((104.0..107.0).contains(&hit.longitude));
        assert_eq!(hit.source, PlaceSource::LocalIndex);
    }

    #[test]
    fn namesakes_are_not_collapsed_to_one() {
        let batch = local_search("朝阳区", 12);
        assert!(batch.places.iter().any(|p| p.parent.contains("北京")));
        assert!(batch.places.iter().any(|p| p.parent.contains("吉林")));
    }

    #[test]
    fn weather_failure_keeps_last_data_and_changes_headline() {
        let mut view = WeatherView::default();
        view.begin();
        assert_eq!(view.phase, WeatherPhase::Loading);
        view.success(WeatherNow {
            temperature_c: 9.2,
            apparent_c: 6.5,
            humidity_pct: 79,
            wind_kmh: 11.2,
            code: 3,
            is_day: false,
        });
        view.begin();
        view.failure(&FetchError::Timeout);
        assert!(view.data.is_some());
        assert!(view.is_stale());
        assert!(view.headline().contains("上次数据"));
        assert!(view.headline().contains("超时"));
        view.failure(&FetchError::NoResult);
        assert_eq!(view.phase, WeatherPhase::NoResult);
        assert!(view.data.is_some());
    }

    #[test]
    fn first_timeout_is_distinct_from_no_result() {
        let mut view = WeatherView::default();
        view.begin();
        view.failure(&FetchError::Timeout);
        assert_eq!(view.headline(), "查询超时");
        assert!(view.data.is_none());
        view.begin();
        view.failure(&FetchError::NoResult);
        assert_eq!(view.headline(), "无结果");
        assert!(view.data.is_none());
    }

    #[test]
    fn windows_fix_accepts_unknown_accuracy() {
        assert!(SystemFix {
            latitude: 29.6,
            longitude: 105.1,
            accuracy_m: 35.0
        }
        .to_place()
        .is_ok());
        let unknown = SystemFix {
            latitude: 29.6,
            longitude: 105.1,
            accuracy_m: 0.0,
        }
        .to_place()
        .expect("zero accuracy is reported as unknown, not fatal");
        assert!(unknown.parent.contains("精度未知"));
        let place = Place::windows(29.6, 105.1, 12.5).unwrap();
        assert!(place.parent.contains("±12.5"));
        assert_eq!(place.source, PlaceSource::WindowsLocation);
    }

    #[test]
    fn code_descriptions_are_stable() {
        assert_eq!(describe_code(0), "晴");
        assert_eq!(describe_code(61), "小雨");
        assert_eq!(describe_code(95), "雷暴");
        assert_eq!(describe_code(1234), "天气代码未知");
    }
}
