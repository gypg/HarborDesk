use harbor_app_preferences::{default_data_root, resolve_data_root, validate_local_path};
use harbor_update_installer::{hash_bytes, nonce, regular_read, safe_directory};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

const FILES: &[&str] = &[
    "Preferences/application.json",
    "shell-state.json",
    "Appearance/dock-v1.json",
    "Appearance/Alternate/dock-v1.json",
    "Appearance/Smooth/dock-v1.json",
    "Theme/dock-theme-v1.json",
    "Theme/Alternate/dock-theme-v1.json",
    "Theme/Smooth/dock-theme-v1.json",
    "Dock/dock-startup-v1.json",
    "InteractiveDock/dock-pins-v3.json",
    "Layout/smooth-layout.json",
    "Studio/studio_theme.json",
    "glass-widgets-state.json",
    "Todo/tasks-v1.json",
    "Todo/subtasks-v1.json",
];
const MAX_FILE: usize = 8 * 1024 * 1024;
const MAX_PACKAGE: usize = 36 * 1024 * 1024;
type Files = BTreeMap<String, String>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Package {
    format: u32,
    version: String,
    sha256: String,
    files: Files,
}

fn read(path: &Path, limit: usize) -> Result<String, String> {
    let mut content = String::new();
    regular_read(path)?
        .take(limit as u64 + 1)
        .read_to_string(&mut content)
        .map_err(io_error)?;
    if content.len() > limit {
        return Err(format!("文件过大：{}", path.display()));
    }
    Ok(content)
}

fn io_error(error: std::io::Error) -> String {
    error.to_string()
}

fn check(name: &str, content: &str) -> Result<(), String> {
    if !FILES.contains(&name) || content.len() > MAX_FILE {
        return Err("备份包含不支持的文件或大小".into());
    }
    match name {
        "Preferences/application.json" => {
            harbor_app_preferences::decode(content.as_bytes())?;
        }
        "shell-state.json" => {
            if content.len() > 32768 {
                return Err("桌面配置过大".into());
            }
            serde_json::from_str::<harbor_app_preferences::ShellState>(content)
                .map_err(|err| err.to_string())?;
        }
        "glass-widgets-state.json" => {
            crate::widget_store::decode_snapshot(content.as_bytes())?;
        }
        "Layout/smooth-layout.json" => {
            harbor_app_preferences::smooth_layout::validate_backup(content)
                .map_err(|_| "Smooth 分区布局版本或内容无效")?;
        }
        "InteractiveDock/dock-pins-v3.json" => {
            serde_json::from_str::<harbor_dock_pins::Layout>(content)
                .map_err(|err| err.to_string())?
                .validate()?;
        }
        _ => {
            serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(content)
                .map_err(|err| err.to_string())?;
        }
    }
    Ok(())
}

fn validate_stores(root: &Path, active: &Path) -> Result<(), String> {
    harbor_todo_core::Store::open(active.join("Todo"))
        .and_then(|store| store.verify_snapshot())
        .map_err(|_| "任务或子任务存档无效")?;
    for suffix in ["", "Alternate", "Smooth"] {
        harbor_dock_appearance::Store::open_in(root.join("Appearance").join(suffix))
            .map_err(|_| "Dock 外观存档无效")?;
        harbor_dock_theme::Store::open_in(root.join("Theme").join(suffix))
            .map_err(|_| "Dock 配色存档无效")?;
    }
    harbor_dock_startup::Store::open_in(root.join("Dock"))
        .and_then(|store| store.read())
        .map_err(|_| "Dock 启动配置无效")?;
    Ok(())
}

fn digest(files: &Files) -> Result<String, String> {
    serde_json::to_vec(files)
        .map(|bytes| hash_bytes(&bytes))
        .map_err(|err| err.to_string())
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut file = fs::File::create_new(path).map_err(io_error)?;
    if let Err(error) = file.write_all(bytes).and_then(|_| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(io_error(error));
    }
    Ok(())
}

pub fn export(local: &Path, target: &Path) -> Result<(), String> {
    validate_local_path(target)?;
    safe_directory(target.parent().ok_or("请选择备份位置")?)?;
    let root = default_data_root(local);
    let active = resolve_data_root(local);
    let mut files = Files::new();
    let mut size = 0;
    for &name in FILES {
        let path = match name {
            "glass-widgets-state.json" => crate::widget_store::widget_path(&active, &root),
            entry if entry.starts_with("Todo/") || entry.starts_with("Layout/") => active.join(entry),
            _ => root.join(name),
        };
        if matches!(path.symlink_metadata(), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
        {
            continue;
        }
        let mut content = read(&path, MAX_FILE)?;
        check(name, &content)?;
        if name == "shell-state.json" {
            let mut shell: harbor_app_preferences::ShellState =
                serde_json::from_str(&content).map_err(|err| err.to_string())?;
            shell.owned_desktop_icons_original_hidden = None;
            shell.owned_desktop_icons_system_hidden = None;
            shell.owned_taskbar_original_auto_hide = None;
            shell.taskbar_release_space = false;
            shell.taskbar_preference.expand = shell.taskbar_preference.expand.map(|_| false);
            shell.desktop_icons_hide_source = Default::default();
            content = serde_json::to_string(&shell).map_err(|err| err.to_string())?;
        }
        size += content.len();
        if size > MAX_PACKAGE {
            return Err("备份内容过大".into());
        }
        files.insert(name.to_owned(), content);
    }
    if files.is_empty() {
        return Err("当前还没有可备份的配置或数据".into());
    }
    validate_stores(&root, &active)?;
    let package = Package {
        format: 1,
        version: crate::app_version().into(),
        sha256: digest(&files)?,
        files,
    };
    let bytes = serde_json::to_vec(&package).map_err(|err| err.to_string())?;
    if bytes.len() > MAX_PACKAGE {
        return Err("备份文件超过 36 MiB".into());
    }
    write_new(target, &bytes)
}

pub fn restore(source: &Path, empty: &Path) -> Result<PathBuf, String> {
    validate_local_path(source)?;
    validate_local_path(empty)?;
    let package: Package =
        serde_json::from_str(&read(source, MAX_PACKAGE)?).map_err(|_| "备份格式错误")?;
    if package.format != 1 || package.files.is_empty() || digest(&package.files)? != package.sha256
    {
        return Err("备份版本或 SHA-256 校验失败".into());
    }
    for (name, content) in &package.files {
        check(name, content)?;
    }
    if !empty.try_exists().map_err(io_error)? {
        safe_directory(empty.parent().ok_or("缺少目标目录")?)?;
        fs::create_dir(empty).map_err(io_error)?;
    }
    safe_directory(empty)?;
    if fs::read_dir(empty).map_err(io_error)?.next().is_some() {
        return Err("只能恢复到空目录，已有数据已保留".into());
    }
    let stage = empty.join(format!(".restore-{}", nonce()));
    fs::create_dir(&stage).map_err(io_error)?;
    let target = default_data_root(empty);
    let result = (|| {
        for (name, content) in &package.files {
            let path = stage.join(name);
            let parent = path.parent().ok_or("备份路径无效")?;
            fs::create_dir_all(parent).map_err(io_error)?;
            safe_directory(parent)?;
            write_new(&path, content.as_bytes())?;
        }
        validate_stores(&stage, &stage)?;
        fs::rename(&stage, &target).map_err(io_error)?;
        Ok(target)
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(stage);
    }
    result
}

pub(crate) fn from_studio(import: bool) -> Result<Option<String>, String> {
    let local = harbor_app_preferences::local_app_data_from_env().ok_or("缺少本地数据目录")?;
    safe_directory(&local)?;
    let directory = local.join("HarborDock Backups");
    fs::create_dir_all(&directory).map_err(io_error)?;
    safe_directory(&directory)?;
    let path = if import {
        let Some(source) = crate::desktop_tools::pick_backup_file_dialog()? else {
            return Ok(None);
        };
        restore(
            Path::new(&source),
            &directory.join(format!("Recovered-{}", nonce())),
        )?
    } else {
        let target = directory.join(format!("HarborDock-{}.hdbak", nonce()));
        export(&local, &target)?;
        target
    };
    let path = path.display().to_string();
    let _ = crate::desktop_tools::reveal_in_explorer(&path);
    Ok(Some(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daily_profiles_keep_shared_pins_and_widgets_but_independent_materials() {
        use crate::widget_store::{decode_snapshot, GlassWidgetStoreData, WidgetPlacement};
        use harbor_app_preferences::shell_state::{self, DesktopScene};
        use harbor_dock_appearance::{Preferences, Preset, Store};
        use harbor_dock_pins::{store, Layout, Program};
        let local = std::env::temp_dir().join(format!("harbor-daily-{}", nonce()));
        let root = default_data_root(&local);
        let folder = local.join("常用文件夹");
        fs::create_dir_all(&folder).unwrap();
        let mut layout = Layout::default();
        let program = Program::resolve(&std::env::current_exe().unwrap()).unwrap();
        layout.pin(program, 1).unwrap();
        layout.pin_folder(&folder, 2).unwrap();
        store::commit(&root.join("InteractiveDock"), &Layout::default(), &layout).unwrap();
        let mut widgets = GlassWidgetStoreData::default();
        widgets.open_widgets = vec!["clock".into(), "weather".into()];
        let placement = WidgetPlacement {
            x: Some(-650),
            y: Some(125),
            scale_percent: 125,
            ..Default::default()
        };
        widgets.placements.insert("clock".into(), placement.clone());
        fs::write(
            root.join("glass-widgets-state.json"),
            serde_json::to_vec(&widgets).unwrap(),
        )
        .unwrap();
        let profiles = [
            (false, "", Preset::Liquid),
            (true, "Alternate", Preset::Frosted),
        ];
        for (classic, suffix, preset) in profiles {
            shell_state::update_in(&local, |state| {
                state.set_desktop_style(classic);
                state.desktop_scene = DesktopScene::Work;
                state.owned_desktop_icons_original_hidden = Some(false);
                state.owned_desktop_icons_system_hidden = Some(false);
                state.taskbar_enabled = true;
                state.taskbar_fully_hidden = true;
                state.taskbar_release_space = true;
                state.owned_taskbar_original_auto_hide = Some(true);
            })
            .unwrap();
            Store::open_in(root.join("Appearance").join(suffix))
                .unwrap()
                .save(Preferences(preset))
                .unwrap();
        }
        let sections = r#"{"version":1,"order":["apps","status","tools"],"future":{"value":123}}"#;
        let name = "Layout/smooth-layout.json";
        assert!(check(name, &sections.replace("status", "apps")).is_err());
        assert!(check(name, &sections.replace(":1,", ":2,")).is_err());
        let custom = r#"{"version":2,"order":["status","tools","apps"],"hidden":[],"items":[{"module":"builtin.clock","section":"apps","width":80,"compact":true}]}"#;
        assert!(check(name, custom).is_ok());
        assert!(check(name, &custom.replace(":80,", ":10,")).is_err());
        fs::create_dir(root.join("Layout")).unwrap();
        fs::write(root.join(name), sections).unwrap();
        let archive = local.join("日常备份.hdbak");
        export(&local, &archive).unwrap();
        assert!(shell_state::load_in(&local).taskbar_release_space);
        let package: Package = serde_json::from_slice(&fs::read(&archive).unwrap()).unwrap();
        assert!(!package.files["shell-state.json"].contains("ownedDesktopIconsSystemHidden"));
        let copy = local.join("recovered");
        let recovered = restore(&archive, &copy).unwrap();
        assert_eq!(fs::read_to_string(recovered.join(name)).unwrap(), sections);
        for (classic, suffix, preset) in profiles.into_iter().rev() {
            shell_state::update_in(&copy, |state| state.set_desktop_style(classic)).unwrap();
            let saved = shell_state::load_in(&copy);
            assert_eq!(saved.alternate_dock_profile(), classic);
            assert_eq!(
                (saved.menubar_enabled, saved.island_enabled),
                (classic, !classic)
            );
            assert_eq!(saved.desktop_scene, DesktopScene::Work);
            assert_eq!(saved.owned_desktop_icons_original_hidden, None);
            assert_eq!(saved.owned_desktop_icons_system_hidden, None);
            assert_eq!(saved.owned_taskbar_original_auto_hide, None);
            assert!(saved.taskbar_fully_hidden && !saved.taskbar_release_space);
            assert_eq!(saved.taskbar_preference.expand, Some(false));
            let appearance = Store::open_in(recovered.join("Appearance").join(suffix)).unwrap();
            assert_eq!(appearance.prefs(), Some(Preferences(preset)));
            assert_eq!(
                store::load(&recovered.join("InteractiveDock")).unwrap(),
                layout
            );
            let data =
                decode_snapshot(&fs::read(recovered.join("glass-widgets-state.json")).unwrap())
                    .unwrap();
            assert_eq!(data.open_widgets, widgets.open_widgets);
            assert_eq!(data.placements["clock"], placement);
        }
        fs::remove_dir_all(local).unwrap();
    }

    #[test]
    fn recover_real_profile_and_reject_modified_packages() {
        let local = std::env::temp_dir().join(format!("harbor-backup-{}", nonce()));
        let root = default_data_root(&local);
        fs::create_dir_all(root.join("Preferences")).unwrap();
        let prefs = harbor_app_preferences::Preferences {
            interface_scale: 125,
            ..Default::default()
        };
        fs::write(
            root.join(FILES[0]),
            harbor_app_preferences::encode(&prefs).unwrap(),
        )
        .unwrap();
        harbor_app_preferences::shell_state::update_in(&local, |state| state.dock_topmost = true)
            .unwrap();
        let tasks = harbor_todo_core::Store::open(root.join("Todo")).unwrap();
        let task = tasks
            .create(harbor_todo_core::TaskFields::new("整理笔记", "", None, None).unwrap())
            .unwrap();
        tasks.subtasks().create(&task.id, "核对").unwrap();
        let widgets = crate::widget_store::GlassWidgetStoreData::default();
        fs::write(
            root.join("glass-widgets-state.json"),
            serde_json::to_vec(&widgets).unwrap(),
        )
        .unwrap();
        fs::write(root.join("account.json"), b"private").unwrap();
        let source = local.join("test.hdbak");
        export(&local, &source).unwrap();
        assert!(export(&local, &source).is_err());
        let empty = local.join("restored");
        fs::create_dir(&empty).unwrap();
        let recovered = restore(&source, &empty).unwrap();
        assert_eq!(
            harbor_app_preferences::load_for_consumer(&empty).unwrap(),
            prefs
        );
        assert!(harbor_app_preferences::shell_state::load_in(&empty).dock_topmost);
        assert!(!recovered.join("account.json").exists());
        let restored = harbor_todo_core::Store::open(recovered.join("Todo")).unwrap();
        assert_eq!(
            restored.list(harbor_todo_core::Query::All).unwrap(),
            [task.clone()]
        );
        assert_eq!(restored.subtasks().list(&task.id).unwrap().len(), 1);
        assert!(restore(&source, &empty).is_err());
        let mut package: Package = serde_json::from_slice(&fs::read(&source).unwrap()).unwrap();
        let damaged = local.join("bad.hdbak");
        let target = local.join("damaged");
        package
            .files
            .insert("Todo/tasks-v1.json".into(), "{}".into());
        for attempt in 0..3 {
            if attempt == 2 {
                package.files.insert("../escape".into(), "{}".into());
            }
            if attempt != 0 {
                package.sha256 = digest(&package.files).unwrap();
            }
            fs::write(&damaged, serde_json::to_vec(&package).unwrap()).unwrap();
            assert!(restore(&damaged, &target).is_err());
            assert!(!default_data_root(&target).exists());
            assert!(restore(&damaged, &empty).is_err());
        }
        assert!(!local.join("escape").exists());
        assert_eq!(restored.list(harbor_todo_core::Query::All).unwrap(), [task]);
        fs::remove_dir_all(local).unwrap();
    }
}
