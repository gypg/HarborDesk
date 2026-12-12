//! Sixteen independently durable clocks. Reused slots use a fresh generation.
use crate::persistence::{Journal, Validate};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
pub const LIMIT: usize = 16;
pub(crate) const NAME: &str = "clock-instances-v1.json";
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Life {
    Closed,
    Active,
    Paused,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slot {
    pub generation: u32,
    pub life: Life,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Registry {
    pub version: u32,
    pub slots: [Slot; LIMIT],
}
impl Default for Registry {
    fn default() -> Self {
        let mut slots = [Slot {
            generation: 0,
            life: Life::Closed,
        }; LIMIT];
        slots[0].life = Life::Active;
        Self { version: 1, slots }
    }
}
impl Validate for Registry {
    fn validate(&self) -> Result<(), String> {
        if self.version != 1
            || self.slots[0].generation != 0
            || self
                .slots
                .iter()
                .enumerate()
                .any(|(i, s)| i > 0 && s.life != Life::Closed && s.generation == 0)
        {
            Err("实例目录版本或槽位不正确".into())
        } else {
            Ok(())
        }
    }
}
impl Registry {
    pub fn create(&mut self) -> Result<usize, String> {
        self.create_available(&[])
    }
    pub(crate) fn create_available(&mut self, busy: &[usize]) -> Result<usize, String> {
        let i = (1..LIMIT)
            .find(|&i| self.slots[i].life == Life::Closed && !busy.contains(&i))
            .ok_or("已达到 16 个时钟实例上限，或槽位正在关闭")?;
        let generation = self.slots[i]
            .generation
            .checked_add(1)
            .ok_or("实例代数已用尽")?;
        self.slots[i] = Slot {
            generation,
            life: Life::Active,
        };
        Ok(i)
    }
    pub fn launch(&mut self) {
        self.slots[0].life = Life::Active;
        for s in &mut self.slots {
            if s.life == Life::Paused {
                s.life = Life::Active
            }
        }
    }
    pub fn pause_all(&mut self) {
        for s in &mut self.slots {
            if s.life == Life::Active {
                s.life = Life::Paused
            }
        }
    }
    pub fn directory(&self, root: &Path, index: usize) -> PathBuf {
        if index == 0 {
            root.to_owned()
        } else {
            root.join("instances")
                .join(format!("slot-{}", index + 1))
                .join(format!("generation-{}", self.slots[index].generation))
        }
    }
}
pub(crate) type InstanceStore = Journal<Registry>;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sixteen_independent_slots_and_pause_restart() {
        let mut r = Registry::default();
        for i in 1..16 {
            assert_eq!(r.create().unwrap(), i);
        }
        assert!(r.create().is_err());
        r.pause_all();
        assert!(r.slots.iter().all(|s| s.life == Life::Paused));
        let mut q: Registry = serde_json::from_slice(&serde_json::to_vec(&r).unwrap()).unwrap();
        q.launch();
        assert!(q.slots.iter().all(|s| s.life == Life::Active));
        q.validate().unwrap();
    }
    #[test]
    fn closed_slot_is_reused_without_deleting_old_data() {
        let mut r = Registry::default();
        let i = r.create().unwrap();
        let a = r.directory(Path::new("root"), i);
        r.slots[i].life = Life::Closed;
        assert_eq!(r.create().unwrap(), i);
        assert_ne!(a, r.directory(Path::new("root"), i));
    }
    #[test]
    fn a_closing_thread_keeps_its_slot_reserved_until_end() {
        let mut r = Registry::default();
        assert_eq!(r.create().unwrap(), 1);
        r.slots[1].life = Life::Closed;
        assert_eq!(r.create_available(&[0, 1]).unwrap(), 2);
        assert_eq!(r.create_available(&[0, 2]).unwrap(), 1);
    }
    #[test]
    fn future_invalid_and_exhausted_registry_rejected() {
        let mut r = Registry {
            version: 2,
            ..Registry::default()
        };
        assert!(r.validate().is_err());
        r.version = 1;
        r.slots[2].life = Life::Active;
        assert!(r.validate().is_err());
        r.slots[2].life = Life::Closed;
        r.slots[1].generation = u32::MAX;
        assert!(r.create().is_err());
    }
}
