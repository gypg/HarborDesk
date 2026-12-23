//! The Dock's explicit next-launch placement preference.
//!
//! Reading the preference is side-effect-free.  The only write is the direct
//! response to command 114, so F8 and an explicit `--edge-dock` launch never
//! alter the saved choice.
use harbor_dock_startup::{Mode, Store};
use std::{env, path::PathBuf};

pub(super) struct State {
    store: Option<Store>,
    mode: Option<Mode>,
    has_saved_file: bool,
    file_path: Option<PathBuf>,
    error: Option<String>,
}

impl State {
    pub(super) fn unavailable(message: impl Into<String>) -> Self {
        Self {
            store: None,
            mode: None,
            has_saved_file: false,
            file_path: None,
            error: Some(message.into()),
        }
    }
}

pub(super) fn open() -> State {
    let directory = match data_directory() {
        Ok(directory) => directory,
        Err(error) => return State::unavailable(error),
    };
    let file_path = directory.join(harbor_dock_startup::FILE_NAME);
    let store = match Store::open_in(directory) {
        Ok(store) => store,
        Err(error) => return State::unavailable(error.to_string()),
    };
    let mut state = State {
        store: Some(store),
        mode: None,
        has_saved_file: file_path.is_file(),
        file_path: Some(file_path),
        error: None,
    };
    refresh(&mut state);
    state
}

fn data_directory() -> Result<PathBuf, String> {
    let root = env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or_else(|| "找不到 LOCALAPPDATA，无法读取 Dock 启动偏好".to_owned())?;
    if !root.is_absolute() {
        return Err("LOCALAPPDATA 不是绝对路径，无法读取 Dock 启动偏好".into());
    }
    Ok(harbor_app_preferences::resolve_data_root(&root).join("Dock"))
}

pub(super) fn refresh(state: &mut State) {
    let Some(store) = state.store.as_ref() else {
        return;
    };
    state.has_saved_file = state.file_path.as_ref().is_some_and(|p| p.is_file());
    match store.read() {
        Ok(mode) => {
            state.mode = Some(mode);
            state.error = None;
        }
        Err(error) => {
            state.mode = None;
            state.error = Some(error.to_string());
        }
    }
}

pub(super) fn wants_edge(state: &State) -> bool {
    if !state.has_saved_file && state.error.is_none() {
        return true;
    }
    state.mode == Some(Mode::Edge)
}

pub(super) fn menu_item(state: &State) -> (String, u32) {
    let Some(mode) = state.mode else {
        let detail = state
            .error
            .as_deref()
            .unwrap_or("启动偏好不可读取")
            .replace('\n', " ");
        return (
            format!("下次启动时贴边（不可读取：{detail}）"),
            windows_sys::Win32::UI::WindowsAndMessaging::MF_GRAYED,
        );
    };
    let effective_edge = (!state.has_saved_file && state.error.is_none()) || mode == Mode::Edge;
    let flags = if effective_edge {
        windows_sys::Win32::UI::WindowsAndMessaging::MF_CHECKED
    } else {
        windows_sys::Win32::UI::WindowsAndMessaging::MF_UNCHECKED
    };
    ("下次启动时贴边".into(), flags)
}

pub(super) fn toggle(state: &mut State) -> Result<String, String> {
    refresh(state);
    let current = state.mode.ok_or_else(|| {
        state
            .error
            .clone()
            .unwrap_or_else(|| "启动偏好不可读取".into())
    })?;
    let effective_edge = (!state.has_saved_file && state.error.is_none()) || current == Mode::Edge;
    let next = if effective_edge {
        Mode::Window
    } else {
        Mode::Edge
    };
    let store = state
        .store
        .as_ref()
        .ok_or_else(|| "启动偏好存储不可用".to_owned())?;
    store.set(next).map_err(|error| error.to_string())?;
    state.has_saved_file = true;
    state.mode = Some(next);
    state.error = None;
    Ok(if next == Mode::Edge {
        "已保存：下次启动时贴边"
    } else {
        "已取消：下次启动时贴边"
    }
    .into())
}
