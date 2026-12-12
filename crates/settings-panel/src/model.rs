use crate::{
    profile::{snapshot, PanelLock, Snapshot},
    Component, Mode, Prefs, Preset, Profile, SCALES,
};
use harbor_dock_appearance::{Preferences, Store as Appearance};
use harbor_dock_startup::Store as Startup;
use harbor_widget_layout::Store as Layout;
use std::path::{Path, PathBuf};

/// `None` at the outer level means unreadable, never a writable default.
/// Appearance uses `Group<Option<Preset>>`: `Some(None)` means product default.
#[derive(Clone, Debug)]
pub struct Group<T> {
    pub saved: Option<T>,
    pub draft: Option<T>,
    pub read_only: bool,
    pub notice: String,
}
impl<T: Copy + Eq> Group<T> {
    fn unavailable(error: String) -> Self {
        Self {
            saved: None,
            draft: None,
            read_only: true,
            notice: format!("只读：{error} 刷新可重新读取。"),
        }
    }
    fn loaded(value: T, read_only: bool) -> Self {
        Self {
            saved: Some(value),
            draft: Some(value),
            read_only,
            notice: if read_only {
                "配置文件只读；保留原文件。"
            } else {
                "已读取；更改后请保存本组。"
            }
            .into(),
        }
    }
    pub fn dirty(&self) -> bool {
        self.draft != self.saved
    }
    fn edit(&mut self, value: T) -> Result<(), String> {
        if self.read_only {
            return Err(self.notice.clone());
        }
        self.draft = Some(value);
        self.notice = if self.dirty() {
            "草稿尚未保存。"
        } else {
            "与已保存值一致。"
        }
        .into();
        Ok(())
    }
    fn cancel(&mut self) {
        self.draft = self.saved;
        if !self.read_only {
            self.notice = "已取消本组草稿；文件保持原样。".into();
        }
    }
}
struct Slot<T, S> {
    view: Group<T>,
    store: Option<S>,
    path: PathBuf,
    snapshot: Option<Snapshot>,
}
impl<T: Copy + Eq, S> Slot<T, S> {
    fn load(path: PathBuf, open: impl FnOnce() -> Result<(S, T), String>) -> Self {
        let result = (|| {
            let before = snapshot(&path)?;
            let (store, value) = open()?;
            let after = snapshot(&path)?;
            if before != after {
                return Err("读取期间配置已更改，请刷新。".into());
            }
            Ok((store, value, after))
        })();
        match result {
            Ok((store, value, snap)) => Self {
                view: Group::loaded(value, snap.read_only),
                store: Some(store),
                path,
                snapshot: Some(snap),
            },
            Err(e) => Self {
                view: Group::unavailable(e),
                store: None,
                path,
                snapshot: None,
            },
        }
    }
    fn preflight(&self) -> Result<T, String> {
        if self.view.read_only {
            return Err(self.view.notice.clone());
        }
        let current = snapshot(&self.path)?;
        if Some(&current) != self.snapshot.as_ref() {
            return Err("配置已被外部更改；本次未保存。".into());
        }
        self.view.draft.ok_or_else(|| "本组没有可保存的值。".into())
    }
}

/// Owns three independent editing groups; only `save_*` methods write files.
/// `open_in` takes a LOCALAPPDATA root, rather than a HarborDesk subdirectory.
pub struct Controller {
    profile: Profile,
    startup: Slot<Mode, Startup>,
    appearance: Slot<Option<Preset>, Appearance>,
    layout: Slot<Prefs, Layout>,
    component: Component,
    date: String,
}
impl Controller {
    pub fn open_in(local_app_data: &Path) -> Result<Self, String> {
        let profile = Profile::new(local_app_data)?;
        let startup = load_startup(&profile);
        let appearance = load_appearance(&profile);
        let layout = load_layout(&profile, Component::Clock, "")?;
        Ok(Self {
            profile,
            startup,
            appearance,
            layout,
            component: Component::Clock,
            date: String::new(),
        })
    }
    pub fn startup(&self) -> &Group<Mode> {
        &self.startup.view
    }
    pub fn local_app_data(&self) -> &std::path::Path {
        self.profile.local_app_data()
    }
    pub fn appearance(&self) -> &Group<Option<Preset>> {
        &self.appearance.view
    }
    pub fn layout(&self) -> &Group<Prefs> {
        &self.layout.view
    }
    pub fn component(&self) -> Component {
        self.component
    }
    pub fn date(&self) -> &str {
        &self.date
    }
    pub fn edit_startup(&mut self, value: Mode) -> Result<(), String> {
        self.startup.view.edit(value)
    }
    pub fn edit_appearance(&mut self, value: Option<Preset>) -> Result<(), String> {
        self.appearance.view.edit(value)
    }
    pub fn edit_layout(&mut self, value: Prefs) -> Result<(), String> {
        if !SCALES.contains(&value.scale) {
            return Err("缩放只支持 75/100/125/150/200%。".into());
        }
        self.layout.view.edit(value)
    }
    pub fn cancel_startup(&mut self) {
        self.startup.view.cancel();
    }
    pub fn cancel_appearance(&mut self) {
        self.appearance.view.cancel();
    }
    pub fn cancel_layout(&mut self) {
        self.layout.view.cancel();
    }
    pub fn refresh_startup(&mut self) {
        self.startup = load_startup(&self.profile);
    }
    pub fn refresh_appearance(&mut self) {
        self.appearance = load_appearance(&self.profile);
    }
    pub fn refresh_layout(&mut self) {
        if let Ok(slot) = load_layout(&self.profile, self.component, &self.date) {
            self.layout = slot;
        }
    }
    /// Explicitly reads another target, cancelling the previous layout draft.
    /// Invalid dates leave the previously loaded target and its draft intact.
    pub fn select_layout(&mut self, component: Component, date: &str) -> Result<(), String> {
        let slot = load_layout(&self.profile, component, date)?;
        self.layout = slot;
        self.component = component;
        self.date = if component.needs_date() {
            date.into()
        } else {
            String::new()
        };
        Ok(())
    }
    pub fn save_startup(&mut self) -> Result<(), String> {
        let result = (|| {
            let value = self.startup.preflight()?;
            if self.startup.view.saved == Some(value) {
                return Ok(());
            }
            let _lock = PanelLock::acquire(&self.profile.startup_directory())?;
            self.startup.preflight()?;
            self.startup
                .store
                .as_ref()
                .ok_or("启动设置只读。")?
                .set(value)
                .map_err(|e| e.to_string())
        })();
        self.refresh_startup();
        report(
            &mut self.startup.view,
            result,
            "已保存：下次启动 Dock 时生效。",
        )
    }
    pub fn save_appearance(&mut self) -> Result<(), String> {
        let result = (|| {
            let value = self.appearance.preflight()?;
            let store = self.appearance.store.as_mut().ok_or("材质设置只读。")?;
            match value {
                Some(preset) => store.save(Preferences(preset)),
                None => store.clear(),
            }
            .map_err(|e| e.to_string())
        })();
        self.refresh_appearance();
        report(
            &mut self.appearance.view,
            result,
            "已保存：下次启动 Dock 时生效；清除表示使用产品默认。",
        )
    }
    pub fn save_layout(&mut self) -> Result<(), String> {
        let result = (|| {
            let value = self.layout.preflight()?;
            self.layout
                .store
                .as_mut()
                .ok_or("组件布局只读。")?
                .save(value)
        })();
        self.refresh_layout();
        report(
            &mut self.layout.view,
            result,
            "已保存：关闭并重新打开这个组件窗口后生效。",
        )
    }
}

fn report<T: Copy + Eq>(
    group: &mut Group<T>,
    result: Result<(), String>,
    success: &str,
) -> Result<(), String> {
    match result {
        Ok(()) => {
            group.notice = if group.read_only {
                format!("{success}\r\n保存后再次读取失败：{}", group.notice)
            } else {
                success.into()
            };
            Ok(())
        }
        Err(error) => {
            let state = if group.read_only {
                group.notice.clone()
            } else {
                "已刷新本组外部值；请重新选择后再保存。".into()
            };
            group.notice = format!("保存失败：{error}\r\n{state}");
            Err(error)
        }
    }
}
fn load_startup(profile: &Profile) -> Slot<Mode, Startup> {
    let dir = profile.startup_directory();
    Slot::load(dir.join(harbor_dock_startup::FILE_NAME), || {
        let store = Startup::open_in(&dir).map_err(|e| e.to_string())?;
        let value = store.read().map_err(|e| e.to_string())?;
        Ok((store, value))
    })
}
fn load_appearance(profile: &Profile) -> Slot<Option<Preset>, Appearance> {
    let dir = profile.appearance_directory();
    Slot::load(dir.join(harbor_dock_appearance::FILE_NAME), || {
        let store = Appearance::open_in(&dir).map_err(|e| e.to_string())?;
        let value = store.prefs().map(|p| p.0);
        Ok((store, value))
    })
}
fn load_layout(
    profile: &Profile,
    component: Component,
    date: &str,
) -> Result<Slot<Prefs, Layout>, String> {
    let dir = profile.layout_directory(component, date)?;
    Ok(Slot::load(dir.join(component.file_name()), || {
        let store = Layout::open_in(&dir, component.kind())?;
        let value = store.prefs();
        Ok((store, value))
    }))
}
