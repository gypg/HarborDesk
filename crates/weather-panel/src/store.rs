//! Selection persistence under `%LOCALAPPDATA%\HarborDesk`.
//! Saves are temp-file writes followed by a Windows replace; a damaged main file
//! falls back to the previous backup instead of silently selecting a new place.

use crate::model::{Place, PlaceSource};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub const FILE_NAME: &str = "weather-selection.json";
const SUMMARY: &str = "weather-summary-v1.json";
const MAX_AGE: u64 = 90 * 60;
const MAX_BYTES: u64 = 16 * 1024;
const VERSION: u64 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadState {
    Fresh,
    Loaded,
    Recovered,
    Corrupt,
    Unavailable,
}

impl LoadState {
    pub fn note(self) -> &'static str {
        match self {
            Self::Fresh => "尚未选择地点",
            Self::Loaded => "已载入保存的地点",
            Self::Recovered => "主配置损坏，已从备份恢复",
            Self::Corrupt => "保存的地点无法读取，需要重新选择",
            Self::Unavailable => "无法访问本地配置目录",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Loaded {
    pub place: Option<Place>,
    pub state: LoadState,
    pub detail: String,
}

impl Loaded {
    fn empty(state: LoadState, detail: impl Into<String>) -> Self {
        Self {
            place: None,
            state,
            detail: detail.into(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn from_env() -> Result<Self, String> {
        let base = std::env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .ok_or_else(|| "LOCALAPPDATA 未设置，无法定位配置目录".to_owned())?;
        Ok(Self::at(harbor_app_preferences::resolve_data_root(
            &PathBuf::from(base),
        )))
    }

    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn file(&self) -> PathBuf {
        self.dir.join(FILE_NAME)
    }

    #[cfg(windows)]
    pub fn change_event_name(&self) -> Vec<u16> {
        let directory = self.dir.to_string_lossy().to_lowercase();
        let identity = Sha256::digest(directory.as_bytes());
        format!("Local\\HarborDesk.Weather.v1.{identity:x}.changed\0").encode_utf16().collect()
    }

    fn changed(&self) {
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::{OpenEventW, SetEvent, EVENT_MODIFY_STATE}};
            let event = OpenEventW(EVENT_MODIFY_STATE, 0, self.change_event_name().as_ptr());
            if event != 0 {
                SetEvent(event);
                CloseHandle(event);
            }
        }
    }

    fn backup(&self) -> PathBuf {
        self.dir.join(format!("{FILE_NAME}.bak"))
    }

    pub fn load(&self) -> Loaded {
        let main = self.file();
        let backup = self.backup();
        if !main.exists() && !backup.exists() {
            return Loaded::empty(LoadState::Fresh, LoadState::Fresh.note());
        }
        match read_place(&main) {
            Ok(Some(place)) => Loaded {
                place: Some(place),
                state: LoadState::Loaded,
                detail: LoadState::Loaded.note().to_owned(),
            },
            Ok(None) => Loaded::empty(LoadState::Fresh, LoadState::Fresh.note()),
            Err(main_error) => match read_place(&backup) {
                Ok(Some(place)) => Loaded {
                    place: Some(place),
                    state: LoadState::Recovered,
                    detail: format!("{}（{}）", LoadState::Recovered.note(), main_error),
                },
                _ => Loaded::empty(
                    LoadState::Corrupt,
                    format!("{}：{}", LoadState::Corrupt.note(), main_error),
                ),
            },
        }
    }

    pub fn save(&self, place: &Place) -> Result<(), String> {
        place.validate()?;
        fs::create_dir_all(&self.dir).map_err(|e| format!("创建配置目录失败：{e}"))?;
        let target = self.file();
        if target.exists() && read_place(&target).is_err() {
            let quarantine = self.quarantine_path();
            let _ = rename_replace(&target, &quarantine);
        }
        let text = encode(place)?;
        let temporary = self.temporary_path();
        write_new(&temporary, text.as_bytes())?;
        if let Err(error) = replace_file(&temporary, &target, &self.backup()) {
            let _ = fs::remove_file(&temporary);
            return Err(format!("保存选择失败：{error}"));
        }
        self.changed();
        Ok(())
    }

    pub fn clear(&self) -> Result<(), String> {
        for path in [self.file(), self.backup()] {
            if path.exists() {
                fs::remove_file(&path).map_err(|e| format!("删除配置失败：{e}"))?;
            }
        }
        let _ = fs::remove_file(self.dir.join(SUMMARY));
        self.changed();
        Ok(())
    }

    fn selection(&self) -> Option<(Place, String)> {
        let mut text = String::new();
        File::open(self.file()).ok()?.take(MAX_BYTES + 1).read_to_string(&mut text).ok()?;
        Some((decode(&text).ok()?, format!("{:x}", Sha256::digest(text.as_bytes()))))
    }

    pub(crate) fn share(&self, place: &Place, weather: &crate::WeatherNow, now: u64) -> Result<(), String> {
        self.share_forecast(place, &json!({"current":{
            "temperature_2m":weather.temperature_c, "weather_code":weather.code,
            "apparent_temperature":weather.apparent_c, "relative_humidity_2m":weather.humidity_pct,
            "wind_speed_10m":weather.wind_kmh, "is_day":u8::from(weather.is_day),
        }}), now)
    }

    pub fn share_forecast(&self, place: &Place, forecast: &Value, now: u64) -> Result<(), String> {
        let (saved, identity) = self.selection().ok_or("地点尚未确认")?;
        if &saved != place {
            return Err("已切换地点".into());
        }
        let measure = |value: &Value, low: f64, high: f64| value.as_f64().filter(|number| (low..=high).contains(number));
        let code = |value: &Value| value.as_u64().filter(|number| *number <= 999);
        let current = &forecast["current"];
        let temperature = measure(&current["temperature_2m"], -90., 60.).ok_or("缺少有效的实况温度")?;
        let forecast_days = &forecast["daily"];
        let mut daily = Vec::new();
        for index in 0..4 {
            let Some(date) = forecast_days["time"][index].as_str() else { continue };
            if date.len() != 10 || !date.bytes().enumerate().all(|(position, byte)| {
                if matches!(position, 4 | 7) { byte == b'-' } else { byte.is_ascii_digit() }
            }) { continue; }
            daily.push(json!({
                "date":date, "code":code(&forecast_days["weather_code"][index]),
                "high":measure(&forecast_days["temperature_2m_max"][index], -90., 60.),
                "low":measure(&forecast_days["temperature_2m_min"][index], -90., 60.),
            }));
        }
        let data = json!({
            "selection":identity,"received":now,"temperature":temperature,"code":code(&current["weather_code"]),
            "feels":measure(&current["apparent_temperature"], -100., 70.),
            "humidity":measure(&current["relative_humidity_2m"], 0., 100.),
            "wind":measure(&current["wind_speed_10m"], 0., 500.),
            "pressure":measure(&current["surface_pressure"], 100., 1200.),
            "isDay":current["is_day"].as_u64().filter(|value| *value <= 1),
            "daily":daily,
        });
        let temporary = self.temporary_path();
        write_new(&temporary, data.to_string().as_bytes())?;
        let result = rename_replace(&temporary, &self.dir.join(SUMMARY));
        if result.is_err() {
            let _ = fs::remove_file(temporary);
        } else {
            self.changed();
        }
        result
    }

    pub fn cached_weather(&self, now: u64) -> Option<Value> {
        let mut bytes = Vec::new();
        File::open(self.dir.join(SUMMARY)).ok()?.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 > MAX_BYTES {
            return None;
        }
        let data: Value = serde_json::from_slice(&bytes).ok()?;
        let temperature = data["temperature"].as_f64()?;
        if data["received"].as_u64()? > now || !(-90.0..=60.0).contains(&temperature)
            || data["selection"].as_str()? != self.selection()?.1
        {
            return None;
        }
        Some(data)
    }

    pub fn compact_weather(&self, now: u64) -> Option<String> {
        let data = self.cached_weather(now)?;
        let temperature = data["temperature"].as_f64()?;
        let code = data["code"].as_u64()?;
        if now.checked_sub(data["received"].as_u64()?)? > MAX_AGE || code > 999 {
            return None;
        }
        Some(format!("{temperature:.0}°  {}", crate::describe_code(code as u32)))
    }

    fn quarantine_path(&self) -> PathBuf {
        self.dir.join(format!("{FILE_NAME}.corrupt"))
    }

    fn temporary_path(&self) -> PathBuf {
        static SERIAL: AtomicU64 = AtomicU64::new(1);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        self.dir.join(format!(
            ".{FILE_NAME}.{}.{}.{}.tmp",
            std::process::id(),
            nanos,
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ))
    }
}

pub fn encode(place: &Place) -> Result<String, String> {
    place.validate()?;
    let saved_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let value = json!({
        "version": VERSION,
        "saved_at_unix": saved_at,
        "place": {
            "source": place.source.code(),
            "id": place.id,
            "name": place.name,
            "parent": place.parent,
            "latitude": place.latitude,
            "longitude": place.longitude,
            "accuracy_m": place.accuracy_m,
        }
    });
    serde_json::to_string_pretty(&value).map_err(|e| format!("编码配置失败：{e}"))
}

pub fn decode(text: &str) -> Result<Place, String> {
    if text.len() as u64 > MAX_BYTES {
        return Err("配置超过大小上限".to_owned());
    }
    let value: Value = serde_json::from_str(text).map_err(|e| format!("配置不是有效 JSON：{e}"))?;
    let obj = value.as_object().ok_or("配置顶层不是对象")?;
    expect_keys(obj, &["version", "saved_at_unix", "place"])?;
    if obj.get("version").and_then(Value::as_u64) != Some(VERSION) {
        return Err("配置版本不受支持".to_owned());
    }
    if obj.get("saved_at_unix").and_then(Value::as_u64).is_none() {
        return Err("配置缺少保存时间".to_owned());
    }
    let place = obj
        .get("place")
        .and_then(Value::as_object)
        .ok_or("配置缺少 place 对象")?;
    expect_keys(
        place,
        &[
            "source",
            "id",
            "name",
            "parent",
            "latitude",
            "longitude",
            "accuracy_m",
        ],
    )?;
    let source = place
        .get("source")
        .and_then(Value::as_str)
        .and_then(PlaceSource::from_code)
        .ok_or("配置中的地点来源未知")?;
    let id = place
        .get("id")
        .and_then(Value::as_u64)
        .ok_or("配置中的地点 ID 无效")?;
    let name = place
        .get("name")
        .and_then(Value::as_str)
        .ok_or("配置中的地点名称无效")?;
    let parent = place
        .get("parent")
        .and_then(Value::as_str)
        .ok_or("配置中的上级行政区无效")?;
    let latitude = number(place, "latitude")?;
    let longitude = number(place, "longitude")?;
    let accuracy_m = match place.get("accuracy_m") {
        Some(Value::Null) => None,
        Some(v) => Some(v.as_f64().ok_or("配置中的精度无效")?),
        None => return Err("配置缺少精度字段".to_owned()),
    };
    let p = Place {
        id,
        name: name.to_owned(),
        parent: parent.to_owned(),
        latitude,
        longitude,
        source,
        accuracy_m,
    };
    p.validate()?;
    if source != PlaceSource::WindowsLocation && accuracy_m.is_some() {
        return Err("非系统位置不应带精度".to_owned());
    }
    Ok(p)
}

fn number(obj: &Map<String, Value>, key: &str) -> Result<f64, String> {
    obj.get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| format!("配置中的 {key} 无效"))
}

fn expect_keys(obj: &Map<String, Value>, expected: &[&str]) -> Result<(), String> {
    if obj.len() != expected.len() || !expected.iter().all(|k| obj.contains_key(*k)) {
        return Err("配置字段与当前版本不匹配".to_owned());
    }
    Ok(())
}

fn read_place(path: &Path) -> Result<Option<Place>, String> {
    let metadata = fs::metadata(path).map_err(|e| format!("读取配置失败：{e}"))?;
    if metadata.len() == 0 {
        return Err("配置为空".to_owned());
    }
    if metadata.len() > MAX_BYTES {
        return Err("配置超过大小上限".to_owned());
    }
    let file = File::open(path).map_err(|e| format!("打开配置失败：{e}"))?;
    let mut text = String::new();
    file.take(MAX_BYTES + 1)
        .read_to_string(&mut text)
        .map_err(|e| format!("读取配置文本失败：{e}"))?;
    decode(&text).map(Some)
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .map_err(|e| format!("创建临时文件失败：{e}"))?;
    file.write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(|e| format!("写入临时文件失败：{e}"))
}

#[cfg(windows)]
fn replace_file(temp: &Path, target: &Path, backup: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, ReplaceFileW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
        REPLACEFILE_WRITE_THROUGH,
    };
    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain([0]).collect()
    }
    let temp_w = wide(temp);
    let target_w = wide(target);
    let backup_w = wide(backup);
    unsafe {
        // ReplaceFileW preserves the previous good file as the backup and swaps
        // the new content in one operation, so a crash leaves either the old or
        // the new selection, never a truncated main file.
        if target.exists() {
            if ReplaceFileW(
                target_w.as_ptr(),
                temp_w.as_ptr(),
                backup_w.as_ptr(),
                REPLACEFILE_WRITE_THROUGH,
                std::ptr::null(),
                std::ptr::null(),
            ) != 0
            {
                return Ok(());
            }
            let code = std::io::Error::last_os_error();
            // 1176 ERROR_FILE_NOT_FOUND / 2 ERROR_FILE_NOT_FOUND race with the target disappearing.
            if !matches!(code.raw_os_error(), Some(2) | Some(1176)) {
                return Err(code.to_string());
            }
        }
        if MoveFileExW(
            temp_w.as_ptr(),
            target_w.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        ) != 0
        {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error().to_string())
        }
    }
}

#[cfg(not(windows))]
fn replace_file(temp: &Path, target: &Path, backup: &Path) -> Result<(), String> {
    if target.exists() {
        fs::copy(target, backup).map_err(|e| e.to_string())?;
    }
    fs::rename(temp, target).map_err(|e| e.to_string())
}

#[cfg(windows)]
fn rename_replace(from: &Path, to: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };
    let wide = |path: &Path| -> Vec<u16> { path.as_os_str().encode_wide().chain([0]).collect() };
    let (a, b) = (wide(from), wide(to));
    let ok = unsafe {
        MoveFileExW(
            a.as_ptr(),
            b.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error().to_string())
    }
}

#[cfg(not(windows))]
fn rename_replace(from: &Path, to: &Path) -> Result<(), String> {
    fs::rename(from, to).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::PlaceSource;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "harbor-weather-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample() -> Place {
        Place::local(1799489, "东兴区", "四川省", "内江市", 29.62419, 105.13662)
    }

    #[test]
    fn partial_forecast_has_no_invented_numbers_and_survives_failed_refresh() {
        let dir = temp_dir("partial");
        let store = Store::at(&dir);
        store.save(&sample()).unwrap();
        let forecast = json!({"current":{"temperature_2m":12}, "daily":{"time":["2026-12-27"]}});
        store.share_forecast(&sample(), &forecast, 20).unwrap();
        let cached = store.cached_weather(20).unwrap();
        assert_eq!(cached["temperature"], 12.0);
        assert_eq!(cached["daily"][0]["date"], "2026-12-27");
        assert!(cached["daily"][0]["high"].is_null());
        assert!(cached["daily"][0]["low"].is_null());
        assert!(cached["humidity"].is_null());
        assert!(store.compact_weather(20).is_none());
        assert!(store.share_forecast(&sample(), &json!({"current":{}}), 21).is_err());
        assert_eq!(store.cached_weather(20 + MAX_AGE + 1).unwrap(), cached);
        store.save(&Place::manual(51.5, 0.)).unwrap();
        assert!(store.cached_weather(23).is_none());
        assert!(store.share_forecast(&sample(), &forecast, 24).is_err());
        store.clear().unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn compact_weather_requires_fresh_confirmed_selection() {
        let dir = temp_dir("compact");
        let store = Store::at(&dir);
        let weather = crate::WeatherNow {
            temperature_c: 0., apparent_c: -1., humidity_pct: 50,
            wind_kmh: 10., code: 3, is_day: true,
        };
        assert!(store.share(&sample(), &weather, 100).is_err());
        store.save(&sample()).unwrap();
        store.share(&sample(), &weather, 100).unwrap();
        assert_eq!(store.compact_weather(100 + MAX_AGE).as_deref(), Some("0°  阴"));
        assert!(store.compact_weather(99).is_none());
        assert!(store.compact_weather(101 + MAX_AGE).is_none());
        store.save(&Place::manual(30., 100.)).unwrap();
        assert!(store.compact_weather(101).is_none());
        assert!(store.share(&sample(), &weather, 101).is_err());
        store.clear().unwrap();
        assert!(!dir.join(SUMMARY).exists());
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn roundtrip_keeps_parent_and_source() {
        let text = encode(&sample()).unwrap();
        let decoded = decode(&text).unwrap();
        assert_eq!(decoded, sample());
        assert_eq!(decoded.parent, "四川省 · 内江市");
        assert_eq!(decoded.source, PlaceSource::LocalIndex);
    }

    #[test]
    fn empty_city_roundtrips_but_parent_uses_province() {
        let place = Place::local(1, "某区", "某省", "", 30.0, 106.0);
        let decoded = decode(&encode(&place).unwrap()).unwrap();
        assert_eq!(decoded.parent, "某省");
    }

    #[test]
    fn corrupt_main_recovers_previous_backup() {
        let dir = temp_dir("recover");
        let store = Store::at(&dir);
        store.save(&sample()).unwrap();
        let second = Place::local(2, "海淀区", "北京市", "北京市", 39.95807, 116.29241);
        store.save(&second).unwrap();
        assert_eq!(store.load().place.unwrap(), second);
        fs::write(store.file(), b"{ broken json").unwrap();
        let loaded = store.load();
        assert_eq!(loaded.state, LoadState::Recovered);
        assert_eq!(loaded.place.unwrap(), sample());
        assert!(loaded.detail.contains("备份"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn both_files_corrupt_is_reported_without_a_default_place() {
        let dir = temp_dir("corrupt");
        let store = Store::at(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(store.file(), b"not json").unwrap();
        fs::write(dir.join(format!("{FILE_NAME}.bak")), b"{}").unwrap();
        let loaded = store.load();
        assert_eq!(loaded.state, LoadState::Corrupt);
        assert!(loaded.place.is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn oversized_file_is_rejected() {
        let text = " ".repeat((MAX_BYTES + 1) as usize);
        assert!(decode(&text).is_err());
    }

    #[test]
    fn unknown_source_and_extra_fields_are_rejected() {
        let text = encode(&sample()).unwrap();
        let bad_source = text.replace("geonames-cn", "ip-guess");
        assert!(decode(&bad_source).is_err());
        // serde_json sorts object keys, so insert the extra key right after the
        // opening brace rather than assuming "version" comes first.
        let extra = text.replacen('{', "{\n  \"ip\": \"1.2.3.4\",", 1);
        assert!(decode(&extra).is_err());
    }

    #[test]
    fn save_isolates_damaged_main_and_keeps_working() {
        let dir = temp_dir("quarantine");
        let store = Store::at(&dir);
        store.save(&sample()).unwrap();
        fs::write(store.file(), b"garbage").unwrap();
        let replacement = Place::local(3, "朝阳区", "吉林省", "长春市", 43.8333, 125.3333);
        store.save(&replacement).unwrap();
        assert_eq!(store.load().place.unwrap(), replacement);
        assert!(dir.join(format!("{FILE_NAME}.corrupt")).exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
