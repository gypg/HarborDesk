//! One durable style identity per production widget instance.
use crate::{Appearance, Kind, Preferences, Store};
use harbor_widget_layout::Prefs;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Identity {
    directory: PathBuf,
    kind: Kind,
    key: String,
}

impl Identity {
    pub fn new(directory: &Path, kind: Kind, key: &str) -> Result<Self, String> {
        if !directory.is_absolute()
            || key.is_empty()
            || key.len() > 80
            || !key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
            || directory
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err("组件样式需要绝对实例目录和稳定的 ASCII 身份".into());
        }
        Ok(Self {
            directory: directory.to_owned(),
            kind,
            key: key.to_owned(),
        })
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }
    pub fn key(&self) -> &str {
        &self.key
    }
    pub fn directory(&self) -> &Path {
        &self.directory
    }
    pub fn style_directory(&self) -> PathBuf {
        self.directory
            .join("WidgetStyles")
            .join(self.kind.directory())
            .join(&self.key)
    }
    pub fn open(&self) -> Result<Store, String> {
        // Revalidate deserialized identities before accessing the filesystem.
        Self::new(&self.directory, self.kind, &self.key)?;
        Store::open_in(self.style_directory(), self.kind)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Seed {
    pub layout: Prefs,
    pub appearance: Appearance,
}

impl Seed {
    pub fn preferences(self, kind: Kind) -> Result<Preferences, String> {
        let mut p = Preferences::defaults(kind);
        p.locked = self.layout.locked;
        p.scale = self.layout.scale;
        p.appearances[0] = self.appearance;
        if kind.profiles() == 3 {
            p.appearances[1] = Appearance {
                text_color: 0x202124,
                panel_color: 0xf4f5f7,
                ..self.appearance
            };
            p.appearances[2] = Appearance {
                text_color: 0xfff5df,
                highlight_color: 0xff9f0a,
                panel_color: 0x30271f,
                ..self.appearance
            };
        }
        p.validate(kind)?;
        Ok(p)
    }
}

pub fn valid_scale(scale: u16) -> bool {
    harbor_widget_layout::SCALES.contains(&scale) || (50..=300).contains(&scale) && scale % 10 == 0
}

pub fn should_restore(identity: &Identity) -> Result<bool, String> {
    Ok(identity.open()?.preferences().enabled)
}

#[cfg(test)]
pub(crate) mod tests;
