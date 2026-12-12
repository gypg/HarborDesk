//! The v1 timer wire schema stays readable by S36. Appearance lives separately.
use crate::{
    persistence::{Journal, Validate},
    rules::{SavedTimer, TimerState},
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
const NAME: &str = "clock-v1.json";
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Record {
    pub version: u32,
    pub timer: SavedTimer,
    pub last_seconds: f64,
    pub position: Option<(i32, i32)>,
}
impl Validate for Record {
    fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err(format!("尚不支持时钟配置版本 {}", self.version));
        }
        if !(1.0..=86_400.0).contains(&self.last_seconds) {
            return Err("默认时长超出范围".into());
        }
        TimerState::restore(&self.timer)?;
        Ok(())
    }
}
pub(crate) fn directory() -> Result<PathBuf, String> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map(|p| p.join("HarborDesk/Clock"))
        .ok_or_else(|| "找不到时钟配置目录".into())
}
pub(crate) struct Store {
    inner: Journal<Record>,
    pub saved: Option<Record>,
}
impl Store {
    pub fn open(dir: &Path) -> Result<Self, String> {
        let inner = Journal::open(dir, NAME)?;
        let saved = inner.value.clone();
        Ok(Self { inner, saved })
    }
    pub fn save(&mut self, record: Record) -> Result<(), String> {
        self.inner.save(record.clone())?;
        self.saved = Some(record);
        Ok(())
    }
}
#[cfg(test)]
mod tests;
