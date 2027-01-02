use super::*;
use crate::actions;
use harbor_dock_pins::Program;
use std::path::PathBuf;
use windows::Win32::System::Ole::{
    DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE, DROPEFFECT_NONE,
};

mod ole;
pub(super) use ole::{detach, register};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Zone {
    Pin(usize),
    Edge,
    Folder(usize, PathBuf),
    Trash(usize),
    Outside,
}

#[derive(Clone)]
pub(super) struct Hint {
    zone: Zone,
    allowed: DROPEFFECT,
    effect: DROPEFFECT,
    pub item: Option<usize>,
    pub anchor: RECT,
    pub title: String,
    pub color: u32,
}

unsafe fn destination(dock: HWND, point: POINT) -> (Option<usize>, Zone) {
    let item = match input::target(dock, point.x, point.y) {
        Some(input::Target::Item(id)) => Some(id),
        _ => None,
    };
    if let Some(id) = item {
        if with(|ui| ui.scene.is_trash(id)) == Some(true) {
            return (item, Zone::Trash(id));
        }
        if let Some(root) = folder_stack::path(id) {
            return (item, Zone::Folder(id, root));
        }
        if id == 2 {
            return (item, Zone::Edge);
        }
    }
    let (left, top) = view(dock).pos(point.x, point.y);
    let position = with(|ui| ui.scene.insertion(left, top, None)).flatten();
    (item, position.map_or(Zone::Outside, Zone::Pin))
}

impl Zone {
    fn effect(&self, files: &[PathBuf], allowed: DROPEFFECT) -> DROPEFFECT {
        let requested = match self {
            Self::Trash(_) => DROPEFFECT_MOVE,
            Self::Pin(_) | Self::Edge if allowed.contains(DROPEFFECT_LINK) => DROPEFFECT_LINK,
            _ => DROPEFFECT_COPY,
        };
        if files.is_empty() || !allowed.contains(requested) {
            return DROPEFFECT_NONE;
        }
        let valid = match (self, files) {
            (Self::Folder(_, root), _) => folder_stack::copy_sources(root, files).is_ok(),
            (Self::Trash(_), _) => !harbor_app_preferences::trial::active() && files.iter().all(|file| {
                file.file_name().is_some()
                    && harbor_dock_pins::checked_item(file, file.is_dir()).is_ok()
            }),
            (Self::Edge, [file]) => matches!(harbor_browser_pin::resolve_drop(file), Ok((0, _))),
            (Self::Pin(at), [file]) => {
                with(|ui| ui.persist_dir.as_ref().map(|_| (ui.layout.clone(), ui.pin_limit)))
                    .flatten()
                    .is_some_and(|(mut layout, limit)| {
                        if file.is_dir() {
                            layout.pin_folder(file, *at).is_ok()
                        } else {
                            Program::resolve(file)
                                .and_then(|program| layout.pin_with_limit(program, *at, limit))
                                .is_ok()
                        }
                    })
            }
            _ => false,
        };
        if valid {
            requested
        } else {
            DROPEFFECT_NONE
        }
    }

    fn caption(&self, effect: DROPEFFECT, files: &[PathBuf]) -> (String, u32) {
        let lang = folder_stack::language();
        if effect == DROPEFFECT_NONE {
            let message = match self {
                Self::Trash(_) if harbor_app_preferences::trial::active() => tr(
                    lang, "共存试用只能打开回收站", "共存試用只能開啟資源回收筒", "Recycle Bin is read-only in trial mode",
                ),
                Self::Edge => tr(lang, "这里只接收 Edge", "這裡只接收 Edge", "Edge only"),
                Self::Folder(..) => tr(
                    lang,
                    "无法复制到此文件夹",
                    "無法複製到此資料夾",
                    "Cannot copy here",
                ),
                Self::Pin(_) if matches!(files, [file] if file.extension().and_then(|ext| ext.to_str()).is_some_and(|ext|
                    ext.eq_ignore_ascii_case("exe") || ext.eq_ignore_ascii_case("lnk")))
                    && with(|ui| ui.pin_limit_reached()) == Some(true) => tr(
                    lang,
                    "固定已满 · 在「位置与行为」调整",
                    "固定已滿 · 在「位置與行為」調整",
                    "Pin limit reached · Position & behavior",
                ),
                Self::Pin(_) => tr(
                    lang,
                    "请拖入单个应用或文件夹",
                    "請拖入單個應用或資料夾",
                    "One app or folder only",
                ),
                _ => tr(lang, "这里无法放入", "這裡無法放入", "Cannot drop here"),
            };
            return (message.to_owned(), 0xe5484d);
        }
        let message = match self {
            Self::Folder(_, root) => format!(
                "{} · {}",
                tr(lang, "确认后复制", "確認後複製", "Confirm copy"),
                root.file_name().unwrap_or_default().to_string_lossy()
            ),
            Self::Trash(_) => {
                return (
                    tr(
                        lang,
                        "确认后移入回收站",
                        "確認後移入資源回收筒",
                        "Confirm move to Recycle Bin",
                    )
                    .into(),
                    0xf28721,
                )
            }
            Self::Edge => tr(lang, "绑定 Edge", "綁定 Edge", "Bind Edge").into(),
            _ => tr(lang, "固定到 Dock", "固定到 Dock", "Pin to Dock").into(),
        };
        (message, 0x17b581)
    }

    unsafe fn execute(&self, dock: HWND, files: &[PathBuf]) -> Result<(String, bool), String> {
        match (self, files) {
            (Self::Trash(id), _) => {
                if self.effect(files, DROPEFFECT_MOVE) != DROPEFFECT_MOVE {
                    return Err(self.caption(DROPEFFECT_NONE, files).0);
                }
                let prompt = tr(folder_stack::language(), "将所选项目移入回收站？", "將所選項目移入資源回收筒？", "Move selected items to the Recycle Bin?");
                let message = format!("{prompt}  × {}\n\n{}", files.len(), files[0].display());
                if with(|ui| ui.action_log.is_none()) != Some(true)
                    || MessageBoxW(
                        dock, wide(&message).as_ptr(), wide("HarborDock").as_ptr(),
                        MB_OKCANCEL | MB_ICONWARNING | MB_DEFBUTTON2,
                    ) != IDOK
                    || with(|ui| ui.show_recycle_bin && ui.scene.is_trash(*id)) != Some(true)
                {
                    return Ok(("已取消移入回收站。".into(), false));
                }
                let moved = actions::recycle_files(dock, files)?;
                feedback::launch(dock, *id);
                with(|ui| ui.recycle_bin.invalidate());
                super::sync_running_apps(dock);
                Ok((format!("已将 {moved} 个项目移入回收站。"), true))
            }
            (Self::Folder(id, root), _) => folder_stack::drop_onto(dock, *id, root, files),
            (Self::Edge, [file]) => crate::edge::bind(file)
                .map(|message| (message, true))
                .map_err(|error| format!("{error} 普通应用请放到其他图标或间隙。")),
            (Self::Pin(at), [file]) => pin_ui::pin(dock, file, *at).map(|message| (message, true)),
            (Self::Outside, _) => Err("请把应用或文件夹放到 Dock 图标或间隙上。".into()),
            _ => Err("每次固定一个本地文件夹、应用程序（.exe）或快捷方式（.lnk）。".into()),
        }
    }
}

pub(super) unsafe fn apply(dock: HWND, point: POINT, files: &[PathBuf]) -> bool {
    let (_, zone) = destination(dock, point);
    commit(dock, zone, files)
}

unsafe fn commit(dock: HWND, zone: Zone, files: &[PathBuf]) -> bool {
    let (message, completed) = zone
        .execute(dock, files)
        .unwrap_or_else(|error| (error, false));
    with(|ui| ui.notice = Some(message));
    refresh(dock);
    completed
}

pub(super) unsafe fn clear() {
    if with(|ui| ui.drop_hint.take()).flatten().is_some() {
        hover_label::hide();
    }
}

#[cfg(test)]
mod tests;
