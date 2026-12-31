//! 启动材质与当前会话预览分开保存。只有交互窗口打开用户配置，只有
//! 166 / 167 提交；菜单刷新不会改变当前材质或自动重试冲突写入。

use harbor_dock_appearance::{Error, Preferences, Preset, Store};
use harbor_dock_optics::Mode;
use windows_sys::Win32::UI::WindowsAndMessaging::MF_GRAYED;

pub(super) const SAVE: u32 = 166;
pub(super) const CLEAR: u32 = 167;
const SAVE_LABEL: &str = "将当前材质用于下次启动";
const CLEAR_LABEL: &str = "清除启动材质";

enum Source {
    Profile(harbor_app_preferences::shell_state::DockProfile),
    #[cfg(test)]
    Isolated(std::path::PathBuf),
}

impl Source {
    fn open(&self) -> Result<Store, Error> {
        match self {
            Self::Profile(alternate) => Store::open_profile(*alternate),
            #[cfg(test)]
            Self::Isolated(directory) => Store::open_in(directory),
        }
    }
}

pub(super) struct State {
    source: Option<Source>,
    store: Option<Store>,
    saved: Option<Preferences>,
    error: Option<Error>,
}

impl State {
    /// QA、截图和导出路径没有存储来源，刷新及命令也不会访问用户配置。
    pub(super) fn disabled() -> Self {
        Self {
            source: None,
            store: None,
            saved: None,
            error: None,
        }
    }

    fn from_source(source: Source) -> Self {
        let mut state = Self {
            source: Some(source),
            ..Self::disabled()
        };
        refresh(&mut state);
        state
    }

    pub(super) fn initial_mode(&self, default: Mode) -> Mode {
        self.saved.map(|prefs| to_mode(prefs.0)).unwrap_or(default)
    }

    pub(super) fn notice(&self) -> Option<String> {
        self.error
            .as_ref()
            .map(|error| format!("启动材质配置不可读取：{error}"))
    }
}

pub(super) fn open(profile: harbor_app_preferences::shell_state::DockProfile) -> State {
    State::from_source(Source::Profile(profile))
}

pub(super) fn refresh(state: &mut State) {
    let Some(source) = state.source.as_ref() else {
        return;
    };
    let result = if let Some(store) = state.store.as_mut() {
        store.read()
    } else {
        source.open().map(|store| {
            let prefs = store.prefs();
            state.store = Some(store);
            prefs
        })
    };
    match result {
        Ok(prefs) => {
            state.saved = prefs;
            state.error = None;
        }
        Err(error) => {
            state.saved = None;
            state.error = Some(error);
        }
    }
}

pub(super) fn preview_mode(command: u32) -> Option<Mode> {
    match command {
        101 => Some(Mode::Transparent),
        102 => Some(Mode::Frosted),
        103 => Some(Mode::Liquid),
        104 => Some(Mode::Solid),
        _ => None,
    }
}

fn to_mode(preset: Preset) -> Mode {
    match preset {
        Preset::Transparent => Mode::Transparent,
        Preset::Frosted => Mode::Frosted,
        Preset::Liquid => Mode::Liquid,
        Preset::Solid => Mode::Solid,
    }
}

fn to_preset(mode: Mode) -> Preset {
    match mode {
        Mode::Transparent => Preset::Transparent,
        Mode::Frosted => Preset::Frosted,
        Mode::Liquid => Preset::Liquid,
        Mode::Solid => Preset::Solid,
    }
}

fn name(preset: Preset) -> &'static str {
    match preset {
        Preset::Transparent => "透明",
        Preset::Frosted => "磨砂",
        Preset::Liquid => "液态",
        Preset::Solid => "实心",
    }
}

pub(super) fn menu_items(state: &State) -> [(u32, String, u32); 2] {
    let unavailable = if state.source.is_none() {
        Some("当前自检不保存启动材质".to_owned())
    } else {
        state.error.as_ref().map(ToString::to_string)
    };
    if let Some(reason) = unavailable {
        let reason = reason.replace(['\r', '\n', '\0'], " ").replace('&', "&&");
        return [
            (SAVE, format!("{SAVE_LABEL}（不可用：{reason}）"), MF_GRAYED),
            (
                CLEAR,
                format!("{CLEAR_LABEL}（不可用：{reason}）"),
                MF_GRAYED,
            ),
        ];
    }
    [
        (SAVE, SAVE_LABEL.to_owned(), 0),
        (
            CLEAR,
            if state.saved.is_none() {
                format!("{CLEAR_LABEL}（尚未保存）")
            } else {
                CLEAR_LABEL.to_owned()
            },
            0,
        ),
    ]
}

/// 返回窗口内的反馈，不返回新渲染材质：清除只改变下次启动。
pub(super) fn command(state: &mut State, current: Mode, command: u32) -> String {
    if !matches!(command, SAVE | CLEAR) {
        return "未识别的启动材质命令".into();
    }
    if state.source.is_none() {
        return "当前自检不保存启动材质".into();
    }
    if let Some(error) = state.error.as_ref() {
        return format!("启动材质未更改：{error}");
    }
    let Some(store) = state.store.as_mut() else {
        return "启动材质存储不可用".into();
    };
    let previous = state.saved;
    let preset = to_preset(current);
    let result = if command == SAVE {
        store.save(Preferences(preset))
    } else {
        store.clear()
    };
    match result {
        Ok(()) => {
            state.saved = store.prefs();
            if command == SAVE {
                format!("已保存：下次启动使用{}材质", name(preset))
            } else if previous.is_none() {
                "尚未保存启动材质；下次启动沿用默认液态，当前材质保持不变".into()
            } else {
                "已清除启动材质；下次启动沿用默认液态，当前材质保持不变".into()
            }
        }
        Err(error) => {
            // 失败后刷新显示快照，但不重试用户这一次提交。尤其不能用刷新
            // 后的新 CAS 快照覆盖另一窗口刚保存的选择。
            refresh(state);
            if error == Error::Conflict {
                if let Some(refresh_error) = state.error.as_ref() {
                    format!("启动材质发生并发冲突，本次未写入；刷新失败：{refresh_error}")
                } else {
                    let saved = state.saved.map_or_else(
                        || "默认液态（未保存）".to_owned(),
                        |prefs| name(prefs.0).to_owned(),
                    );
                    format!("启动材质发生并发冲突，已刷新为{saved}；本次未写入，请再次保存或清除")
                }
            } else {
                format!("启动材质未更改：{error}")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicU32, Ordering},
        time::SystemTime,
    };

    static NEXT: AtomicU32 = AtomicU32::new(0);

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "harbor-appearance-ui-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn state(&self) -> State {
            State::from_source(Source::Isolated(self.0.join("Appearance")))
        }

        fn file(&self) -> PathBuf {
            self.0
                .join("Appearance")
                .join(harbor_dock_appearance::FILE_NAME)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            // 删除范围为本用例新建的绝对目录，所有内容均由本测试产生。
            assert!(self.0.is_absolute());
            assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
            assert!(self
                .0
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("harbor-appearance-ui-"));
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    fn stamp(path: &std::path::Path) -> (Vec<u8>, SystemTime) {
        (
            fs::read(path).unwrap(),
            fs::metadata(path).unwrap().modified().unwrap(),
        )
    }

    #[test]
    fn all_preview_ids_and_preset_mappings_roundtrip() {
        for (id, mode, preset) in [
            (101, Mode::Transparent, Preset::Transparent),
            (102, Mode::Frosted, Preset::Frosted),
            (103, Mode::Liquid, Preset::Liquid),
            (104, Mode::Solid, Preset::Solid),
        ] {
            assert_eq!(preview_mode(id), Some(mode));
            assert_eq!(to_preset(mode), preset);
            assert_eq!(to_mode(preset), mode);
        }
        assert_eq!(preview_mode(SAVE), None);
        assert_eq!(preview_mode(CLEAR), None);
    }

    #[test]
    fn noninteractive_state_is_inert_for_refresh_and_all_commands() {
        let mut state = State::disabled();
        refresh(&mut state);
        assert_eq!(state.initial_mode(Mode::Liquid), Mode::Liquid);
        assert!(state.notice().is_none());
        assert!(state.store.is_none());
        for (_, _, flags) in menu_items(&state) {
            assert_eq!(flags, MF_GRAYED);
        }
        for id in [SAVE, CLEAR, 101, 102, 103, 104] {
            command(&mut state, Mode::Frosted, id);
            assert!(state.store.is_none());
        }
    }

    #[test]
    fn missing_and_preview_and_clear_remain_read_only_until_explicit_save() {
        let root = Scratch::new();
        let mut state = root.state();
        assert_eq!(state.initial_mode(Mode::Liquid), Mode::Liquid);
        assert!(state.notice().is_none());
        assert!(menu_items(&state)[1].1.contains("尚未保存"));
        for id in [101, 102, 103, 104] {
            assert!(preview_mode(id).is_some());
            refresh(&mut state);
        }
        assert!(command(&mut state, Mode::Transparent, CLEAR).contains("尚未保存"));
        assert!(!root.file().parent().unwrap().exists());
        command(&mut state, Mode::Frosted, SAVE);
        assert_eq!(root.state().initial_mode(Mode::Liquid), Mode::Frosted);
        let before = stamp(&root.file());
        command(&mut state, Mode::Frosted, SAVE);
        assert_eq!(stamp(&root.file()), before);
        assert!(command(&mut state, Mode::Frosted, CLEAR).contains("当前材质保持不变"));
        assert_eq!(root.state().initial_mode(Mode::Liquid), Mode::Liquid);
        let cleared = stamp(&root.file());
        command(&mut state, Mode::Frosted, CLEAR);
        assert_eq!(stamp(&root.file()), cleared);
    }

    #[test]
    fn damaged_and_future_startup_are_visible_and_preserved_then_can_refresh() {
        for bytes in [
            b"{damaged".as_slice(),
            b"{\"version\":9,\"preset\":\"transparent\"}",
        ] {
            let root = Scratch::new();
            fs::create_dir(root.file().parent().unwrap()).unwrap();
            fs::write(root.file(), bytes).unwrap();
            let before = stamp(&root.file());
            let mut state = root.state();
            assert_eq!(state.initial_mode(Mode::Liquid), Mode::Liquid);
            assert!(state.notice().unwrap().contains("不可读取"));
            assert!(menu_items(&state)
                .iter()
                .all(|(_, label, flags)| label.contains("不可用") && *flags == MF_GRAYED));
            for id in [SAVE, CLEAR] {
                assert!(command(&mut state, Mode::Transparent, id).contains("未更改"));
                assert_eq!(stamp(&root.file()), before);
            }
            fs::write(root.file(), b"{\"version\":1,\"preset\":\"frosted\"}").unwrap();
            refresh(&mut state);
            assert!(state.notice().is_none());
            assert_eq!(state.initial_mode(Mode::Liquid), Mode::Frosted);
            assert!(menu_items(&state).iter().all(|(_, _, flags)| *flags == 0));
        }
    }

    #[test]
    fn stale_writer_reports_conflict_and_refreshes_without_retrying() {
        for id in [SAVE, CLEAR] {
            let root = Scratch::new();
            let mut state = root.state();
            command(&mut state, Mode::Transparent, SAVE);
            let mut other = root.state();
            command(&mut other, Mode::Frosted, SAVE);
            let external = stamp(&root.file());
            let note = command(&mut state, Mode::Liquid, id);
            assert!(
                note.contains("并发冲突") && note.contains("已刷新为磨砂"),
                "{note}"
            );
            assert_eq!(stamp(&root.file()), external);
            assert_eq!(state.initial_mode(Mode::Liquid), Mode::Frosted);
            command(&mut state, Mode::Liquid, id);
            assert_eq!(
                root.state().saved,
                if id == SAVE {
                    Some(Preferences(Preset::Liquid))
                } else {
                    None
                }
            );
        }
    }

    #[test]
    fn valid_to_bad_or_future_after_open_cannot_be_overwritten() {
        for bytes in [b"{damaged".as_slice(), b"{\"version\":9}"] {
            for id in [SAVE, CLEAR] {
                let root = Scratch::new();
                let mut state = root.state();
                command(&mut state, Mode::Frosted, SAVE);
                fs::write(root.file(), bytes).unwrap();
                let external = stamp(&root.file());
                assert!(command(&mut state, Mode::Transparent, id).contains("未更改"));
                assert_eq!(stamp(&root.file()), external);
                assert!(state.notice().is_some());
                assert!(menu_items(&state)
                    .iter()
                    .all(|(_, _, flags)| *flags == MF_GRAYED));
            }
        }
    }

    #[test]
    fn profiles_and_refresh_do_not_change_other_preferences() {
        let a = Scratch::new();
        let b = Scratch::new();
        command(&mut a.state(), Mode::Transparent, SAVE);
        command(&mut b.state(), Mode::Frosted, SAVE);
        let before = stamp(&a.file());
        let mut state = b.state();
        refresh(&mut state);
        command(&mut state, Mode::Liquid, SAVE);
        assert_eq!(stamp(&a.file()), before);
        assert_eq!(a.state().initial_mode(Mode::Liquid), Mode::Transparent);
        assert_eq!(b.state().initial_mode(Mode::Liquid), Mode::Liquid);
    }
}
