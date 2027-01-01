use super::{is_system_noise_name, LiveTrayEntry, TrayCatalog};
use harbor_tray_bridge::{Identity, TrayItem};
use harbor_tray_favorites::{Error, Key, Store};
use std::{
    collections::HashMap,
    sync::atomic::{AtomicUsize, Ordering},
    thread::{Builder, JoinHandle},
    time::{Duration, Instant},
};

static REVISION: AtomicUsize = AtomicUsize::new(0);

pub fn revision() -> usize {
    REVISION.load(Ordering::Acquire)
}

fn store() -> Result<Store, String> {
    let local = harbor_app_preferences::local_app_data_from_env().ok_or("未找到本地配置目录。")?;
    Store::open_in(local.join("HarborDesk").join("Tray")).map_err(store_error)
}

fn store_error(error: Error) -> String {
    match error {
        Error::LimitExceeded => "常用托盘最多 24 项，请先取消一项。".into(),
        Error::CorruptConfig | Error::UnsupportedVersion(_) => "常用托盘配置无法读取，已保留原文件。".into(),
        _ => "常用托盘读写失败，请刷新后重试。".into(),
    }
}

pub(super) fn read_keys() -> Result<Vec<Key>, String> {
    store()?.read().map_err(store_error)
}

fn label(name: &str) -> &str {
    name.lines().next().unwrap_or_default().trim()
}

pub(super) fn keys(entries: &[(usize, LiveTrayEntry)]) -> Vec<Option<Key>> {
    let mut counts = HashMap::new();
    for (_, entry) in entries {
        *counts.entry(label(&entry.name)).or_insert(0usize) += 1;
    }
    entries.iter().map(|(_, entry)| {
        let name = label(&entry.name);
        if counts[name] == 1 { Key::new(name, 1).ok() } else { None }
    }).collect()
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    id: Option<usize>,
    key: Key,
    enabled: bool,
}

#[derive(Default)]
pub(crate) struct Editor {
    pub(crate) saved: Vec<Key>,
    pub(crate) error: Option<String>,
    writing: Option<JoinHandle<Result<Vec<Key>, String>>>,
}

impl Editor {
    pub(super) fn replace(&mut self, result: Result<Vec<Key>, String>) {
        if self.writing.is_some() { return; }
        match result {
            Ok(saved) => {
                self.saved = saved;
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub(crate) fn finish(&mut self) -> Result<bool, String> {
        let task = self.writing.as_ref().ok_or("没有待保存的常用项。")?;
        if !task.is_finished() { return Ok(false); }
        let saved = self.writing.take().unwrap().join().map_err(|_| "托盘保存线程已退出。")??;
        self.replace(Ok(saved));
        Ok(true)
    }
}

impl TrayCatalog {
    fn validate_change(&self, payload: &serde_json::Value) -> Result<Change, String> {
        if !self.smooth { return Err("请在 Smooth 后台托盘设置常用项。".into()); }
        if self.pins.writing.is_some() { return Err("正在保存常用项。".into()); }
        if let Some(error) = &self.pins.error { return Err(error.clone()); }
        let Change { id, key, enabled } = serde_json::from_value(payload.clone())
            .map_err(|_| "请选择有效的托盘项目。")?;
        let known = match id {
            Some(id) => self.entries.iter().zip(keys(&self.entries))
                .any(|((known, _), current)| *known == id && current.as_ref() == Some(&key)),
            None => !enabled && self.pins.saved.contains(&key),
        };
        if !known { return Err("托盘项目已变化，请刷新后重新选择。".into()); }
        Ok(Change { id, key, enabled })
    }

    pub(crate) fn set_favorite(&mut self, payload: &serde_json::Value) -> Result<(), String> {
        let Change { key, enabled, .. } = self.validate_change(payload)?;
        self.write_favorite(store()?, key, enabled)
    }

    fn write_favorite(&mut self, store: Store, key: Key, enabled: bool) -> Result<(), String> {
        self.pins.writing = Some(Builder::new().name("harbor-tray-pin".into()).spawn(move || {
            let saved = store.set(&key, enabled).map_err(store_error)?;
            REVISION.fetch_add(1, Ordering::Release);
            Ok(saved)
        }).map_err(|error| error.to_string())?);
        Ok(())
    }
}

#[cfg(windows)]
pub(super) fn published_entries() -> Result<Vec<LiveTrayEntry>, String> {
    let items = harbor_tray_bridge::read_items().map_err(|error| error.to_string())?;
    Ok(items.into_iter().filter_map(|item| {
        let identity = item.identity?;
        let name = label(&item.name);
        if is_system_noise_name(name) { return None; }
        let app = crate::apps::cached_tray_app(name);
        Some(LiveTrayEntry {
            name: item.name,
            exe_name: String::new(),
            icon: app.and_then(|entry| entry.icon_data_url),
            source: "uia".into(),
            uia_identity: Some(identity),
            raw_hwnd: 0,
            raw_uid: 0,
            raw_callback: 0,
            raw_pid: 0,
        })
    }).collect())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Favorite {
    key: Key,
    target: Option<Identity>,
}

impl Favorite {
    fn bind(key: Key, items: &[TrayItem]) -> Self {
        let mut matches = items.iter().filter(|item| label(&item.name) == key.name());
        let first = matches.next();
        let target = if key.ordinal() == 1 && matches.next().is_none() {
            first.and_then(|item| item.identity.clone())
        } else {
            None
        };
        Self { key, target }
    }

    pub fn name(&self) -> &str {
        self.key.name()
    }

    pub fn ordinal(&self) -> u32 {
        self.key.ordinal()
    }

    pub fn available(&self) -> bool {
        self.target.is_some()
    }

    pub fn artwork_source(&self) -> Option<harbor_dock_pins::Program> {
        crate::apps::cached_tray_app(self.name()).map(|app| app.program)
    }

    #[cfg(windows)]
    pub fn invoke(&self, menu: bool, started: Instant) -> Result<(), String> {
        if !self.available() { return Err("请在后台托盘选择项目。".into()); }
        let items = harbor_tray_bridge::read_items().map_err(|error| error.to_string())?;
        self.invoke_checked(menu, started, &items, &read_keys()?)
    }

    #[cfg(windows)]
    fn invoke_checked(&self, menu: bool, started: Instant, items: &[TrayItem], saved: &[Key]) -> Result<(), String> {
        let target = self.target.as_ref().ok_or("请在后台托盘选择项目。")?;
        if Self::bind(self.key.clone(), items) != *self || !saved.contains(&self.key)
            || started.elapsed() > Duration::from_secs(2) {
            return Err("托盘项目已变化，请重新选择。".into());
        }
        if menu {
            harbor_tray_bridge::operate(target, harbor_tray_bridge::Operation::ContextMenu)
        } else {
            harbor_tray_bridge::invoke_default(target)
        }.map_err(|error| error.to_string())
    }
}

#[cfg(windows)]
pub fn read() -> Result<Vec<Favorite>, String> {
    let saved = read_keys()?;
    if saved.is_empty() { return Ok(Vec::new()); }
    let items = harbor_tray_bridge::read_items().unwrap_or_default();
    Ok(saved.into_iter().map(|key| Favorite::bind(key, &items)).collect())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(name: &str, index: isize) -> LiveTrayEntry {
        LiveTrayEntry {
            name: name.into(), exe_name: String::new(), icon: None, source: "uia".into(),
            uia_identity: None, raw_hwnd: index, raw_uid: 0, raw_callback: 0, raw_pid: 0,
        }
    }

    #[test]
    fn changes_require_a_current_unique_tile_or_a_saved_removal() {
        let mut catalog = TrayCatalog::new(true);
        let current = catalog.update(vec![entry("云音乐\n播放中", 1), entry("同名", 2), entry("同名\n在线", 3)]);
        let key = Key::new("云音乐", 1).unwrap();
        assert_eq!(current[0].favorite_key.as_ref(), Some(&key));
        assert!(current[1..].iter().all(|item| item.favorite_key.is_none()));
        let valid = json!({"id":current[0].id,"key":key,"enabled":true});
        assert!(catalog.validate_change(&valid).is_ok());
        for payload in [
            json!({"id":current[1].id,"key":key,"enabled":true}),
            json!({"id":current[1].id,"key":{"name":"同名","ordinal":1},"enabled":true}),
            json!({"key":key,"enabled":false}),
            json!({"id":current[0].id,"key":key,"enabled":"yes"}),
            json!({"id":current[0].id,"key":key,"enabled":true,"extra":9}),
        ] {
            assert!(catalog.validate_change(&payload).is_err());
        }
        catalog.update(Vec::new());
        assert!(catalog.validate_change(&valid).is_err());
        catalog.pins.replace(Ok(vec![key.clone()]));
        assert!(catalog.validate_change(&json!({"id":null,"key":key,"enabled":false})).is_ok());
        assert!(catalog.validate_change(&json!({"id":null,"key":key,"enabled":true})).is_err());
        catalog.pins.replace(Err("配置损坏".into()));
        assert!(catalog.validate_change(&json!({"id":null,"key":key,"enabled":false})).is_err());
        assert_eq!(catalog.pins.saved, [key]);
    }

    #[test]
    fn asynchronous_save_survives_refresh_restart_and_offline_removal() {
        let directory = std::env::temp_dir().join(format!("harbor-stars-{}", harbor_update_installer::nonce()));
        std::fs::create_dir(&directory).unwrap();
        let open = || Store::open_in(&directory).unwrap();
        let key = Key::new("测试应用", 1).unwrap();
        let legacy = Key::new("控制中心应用", 1).unwrap();
        let starting = revision();
        open().set(&legacy, true).unwrap();
        for enabled in [true, false] {
            let mut catalog = TrayCatalog::new(true);
            catalog.pins.replace(Ok(open().read().unwrap()));
            catalog.write_favorite(open(), key.clone(), enabled).unwrap();
            catalog.pins.replace(Ok(Vec::new()));
            assert!(catalog.pins.saved.contains(&legacy));
            let until = Instant::now() + Duration::from_secs(5);
            while !catalog.pins.finish().unwrap() {
                assert!(Instant::now() < until);
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(open().read().unwrap(), catalog.pins.saved);
            assert_eq!(catalog.pins.saved.contains(&key), enabled);
            assert_eq!(catalog.pins.saved[0], legacy);
        }
        assert!(revision() >= starting + 2);
        for file in [harbor_tray_favorites::FILE_NAME, ".tray-favorites-v1.lock"] {
            let path = directory.join(file);
            if path.is_file() { std::fs::remove_file(path).unwrap(); }
        }
        std::fs::remove_dir(directory).unwrap();
    }

    #[test]
    fn private_uia_host_accepts_one_menu_only_for_the_exact_live_favorite() {
        harbor_tray_bridge::with_owned_items(|items| {
            let key = Key::new(&items[0].name, 1).unwrap();
            let saved = std::slice::from_ref(&key);
            let single = &items[..1];
            let selected = Favorite::bind(key.clone(), single);
            assert!(selected.available());
            assert!(!Favorite::bind(key.clone(), &items).available());
            assert!(!Favorite::bind(Key::new(key.name(), 2).unwrap(), single).available());
            assert!(selected.invoke_checked(true, Instant::now(), &items, saved).is_err());
            assert!(selected.invoke_checked(true, Instant::now(), &items[1..], saved).is_err());
            assert!(selected.invoke_checked(true, Instant::now(), single, &[]).is_err());
            assert!(selected.invoke_checked(true, Instant::now() - Duration::from_secs(3), single, saved).is_err());
            selected.invoke_checked(true, Instant::now(), single, saved)
        }).unwrap();
    }
}
