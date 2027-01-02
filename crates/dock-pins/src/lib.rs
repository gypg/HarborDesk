#![cfg(windows)]
//! Visual position is ephemeral. A built-in key or persisted pin ID selects the action.
pub mod gesture;
mod program;
pub mod store;
pub use program::Program;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub use harbor_app_preferences::shell_state::MAX_DOCK_PINS as MAX_PINS;
pub const MAX_FOLDERS: usize = 3;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Builtin {
    Start,
    Appearance,
    Edge,
    Music,
    Divider,
    Apps,
    Center,
}
impl Builtin {
    pub const ALL: [Self; 7] = [
        Self::Start,
        Self::Appearance,
        Self::Edge,
        Self::Music,
        Self::Divider,
        Self::Apps,
        Self::Center,
    ];
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Key {
    Builtin(Builtin),
    App(u32),
    Folder(u32),
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Folder {
    id: u32,
    path: PathBuf,
}

pub fn checked_folder(path: &Path) -> Result<PathBuf, String> {
    checked_item(path, true)
}

pub fn checked_item(path: &Path, directory: bool) -> Result<PathBuf, String> {
    let current = program::local(path, directory)?;
    if !current.as_os_str().eq_ignore_ascii_case(path.as_os_str()) {
        return Err("项目位置已改变，请重新选择。".into());
    }
    Ok(current)
}

fn folder_key(path: &Path) -> String {
    path.to_string_lossy().replace('/', "\\").to_lowercase()
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pin {
    id: u32,
    program: Program,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    version: u32,
    next_id: u32,
    order: Vec<Key>,
    pins: Vec<Pin>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    folders: Vec<Folder>,
}
impl Default for Layout {
    fn default() -> Self {
        Self {
            version: 3,
            next_id: 1,
            order: Builtin::ALL.into_iter().map(Key::Builtin).collect(),
            pins: Vec::new(),
            folders: Vec::new(),
        }
    }
}
impl Layout {
    pub fn order(&self) -> &[Key] {
        &self.order
    }
    pub fn pin_count(&self) -> usize {
        self.pins.len()
    }
    pub fn pin_limit_reached(&self, limit: usize) -> bool {
        self.pin_count() >= limit.min(MAX_PINS)
    }
    pub fn program(&self, key: Key) -> Option<&Program> {
        let Key::App(id) = key else {
            return None;
        };
        self.pins.iter().find(|p| p.id == id).map(|p| &p.program)
    }
    pub fn folder(&self, key: Key) -> Option<&Path> {
        let Key::Folder(id) = key else { return None };
        self.folders.iter().find(|folder| folder.id == id).map(|folder| folder.path.as_path())
    }
    pub fn title(&self, key: Key) -> Option<String> {
        if let Some(path) = self.folder(key) {
            let label = path.file_name().unwrap_or_else(|| path.as_os_str());
            return Some(label.to_string_lossy().chars().take(96).collect());
        }
        self.program(key).map(Program::title)
    }
    pub fn position(&self, key: Key) -> Option<usize> {
        self.order.iter().position(|k| *k == key)
    }
    /// Position is the final visible index, even when moving toward the right.
    pub fn move_to(&mut self, key: Key, to: usize) -> bool {
        if key == Key::Builtin(Builtin::Divider) {
            return false;
        }
        let Some(from) = self.position(key) else {
            return false;
        };
        if from == to || to >= self.order.len() {
            return false;
        }
        // `to` denotes the final occupied position, not a pre-removal gap.
        let key = self.order.remove(from);
        self.order.insert(to, key);
        true
    }
    pub fn pin(&mut self, program: Program, at: usize) -> Result<Key, String> {
        self.pin_with_limit(program, at, MAX_PINS)
    }
    pub fn pin_with_limit(&mut self, program: Program, at: usize, limit: usize) -> Result<Key, String> {
        program.validate()?;
        if let Some(p) = self.pins.iter().find(|p| p.program.same_source(&program)) {
            if !p.program.same_launch(&program) {
                return Err("这个快捷方式的启动目标已改变，请先移除旧固定项。".into());
            }
            let key = Key::App(p.id);
            self.move_to(key, at.min(self.order.len() - 1));
            return Ok(key);
        }
        if self.pin_limit_reached(limit) {
            if self.pin_count() >= MAX_PINS {
                return Err(format!("已固定 {MAX_PINS} 个自选应用，请先取消一项固定。"));
            }
            return Err(format!(
                "已固定 {} 个应用，上限为 {limit}。请在「Dock 栏 → 位置与行为」提高上限，或先取消固定。",
                self.pin_count()
            ));
        }
        let id = self.next_id;
        self.next_id = id.checked_add(1).ok_or("应用 ID 已用尽")?;
        let key = Key::App(id);
        self.pins.push(Pin { id, program });
        self.order.insert(at.min(self.order.len()), key);
        Ok(key)
    }
    pub fn pin_folder(&mut self, path: &Path, at: usize) -> Result<Key, String> {
        let path = program::local(path, true)?;
        let identity = folder_key(&path);
        if let Some(found) = self.folders.iter().find(|folder| folder_key(&folder.path) == identity) {
            let key = Key::Folder(found.id);
            self.move_to(key, at.min(self.order.len() - 1));
            return Ok(key);
        }
        if self.folders.len() >= MAX_FOLDERS {
            return Err(format!("最多固定 {MAX_FOLDERS} 个文件夹堆栈，请先移除一项。"));
        }
        let id = self.next_id;
        self.next_id = id.checked_add(1).ok_or("固定项 ID 已用尽")?;
        let key = Key::Folder(id);
        self.folders.push(Folder { id, path });
        self.order.insert(at.min(self.order.len()), key);
        Ok(key)
    }
    pub fn remove(&mut self, key: Key) -> bool {
        let Some(at) = self.position(key) else {
            return false;
        };
        match key {
            Key::Builtin(_) => return false,
            Key::App(id) => self.pins.retain(|pin| pin.id != id),
            Key::Folder(id) => self.folders.retain(|folder| folder.id != id),
        }
        self.order.remove(at);
        true
    }
    /// Validate stored structure without touching any executable. Offline/missing pins remain removable.
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 3 {
            return Err(format!("不支持的固定项配置版本 {}。", self.version));
        }
        if self.next_id == 0
            || self.pins.len() > MAX_PINS
            || self.folders.len() > MAX_FOLDERS
            || self.order.len() != Builtin::ALL.len() + self.pins.len() + self.folders.len()
        {
            return Err("固定项配置数量或编号异常。".into());
        }
        let mut keys: HashSet<_> = Builtin::ALL.into_iter().map(Key::Builtin).collect();
        for (i, p) in self.pins.iter().enumerate() {
            p.program.validate()?;
            if p.id == 0
                || p.id >= self.next_id
                || !keys.insert(Key::App(p.id))
                || self.pins[..i]
                    .iter()
                    .any(|q| q.program.same_source(&p.program))
            {
                return Err("固定项配置中存在重复或无效的身份。".into());
            }
        }
        let mut paths = HashSet::new();
        for folder in &self.folders {
            program::local_syntax(&folder.path)?;
            if folder.id == 0 || folder.id >= self.next_id || keys.contains(&Key::App(folder.id))
                || !keys.insert(Key::Folder(folder.id)) || !paths.insert(folder_key(&folder.path))
            {
                return Err("文件夹堆栈包含重复或无效的身份。".into());
            }
        }
        if !self.order.iter().all(|k| keys.remove(k)) || !keys.is_empty() {
            return Err("固定项顺序与已保存的身份不一致。".into());
        }
        Ok(())
    }
}
