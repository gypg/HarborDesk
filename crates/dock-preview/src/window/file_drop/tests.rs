use super::*;
use std::fs;
use windows::{
    core::HSTRING,
    Win32::{
        Foundation::{HWND as WinHwnd, POINTL},
        System::{Com::IDataObject, Ole::*},
        UI::Shell::{BHID_DataObject, IShellItem, SHCreateItemFromParsingName},
    },
};

unsafe fn check_registration(dock: HWND) -> Result<(), String> {
    OleInitialize(None).unwrap();
    let lease = register(dock);
    let result = RevokeDragDrop(WinHwnd(dock as _));
    drop(lease);
    OleUninitialize();
    result.map_err(|error| format!("Dock cannot receive DragEnter or DragOver: {error}"))
}

#[test]
fn dock_receives_drag_before_release() {
    preview_qa::isolated_desktop(|| run(Run::HoverCheck(check_registration)).unwrap());
}

unsafe fn shell_file(path: &Path) -> IDataObject {
    let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None).unwrap();
    item.BindToHandler(None, &BHID_DataObject).unwrap()
}

unsafe fn center(dock: HWND, item: usize) -> POINTL {
    let bounds = input::item_screen_rect(dock, item).unwrap();
    POINTL {
        x: (bounds.left + bounds.right) / 2,
        y: (bounds.top + bounds.bottom) / 2,
    }
}

unsafe fn label_visible() -> bool {
    let window = FindWindowW(wide("HarborDesk.DockHoverLabel.v1").as_ptr(), null());
    IsWindowVisible(window) != 0
}

unsafe fn check_feedback(dock: HWND) -> Result<(), String> {
    assert_eq!(GetShellWindow(), 0);
    let root = std::env::temp_dir().join(format!("Harbor-Dock-Drop-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let folder = root.join("收集箱");
    let text = root.join("文件.txt");
    fs::create_dir(&folder).unwrap();
    fs::write(&text, "keep").unwrap();
    with(|ui| {
        ui.persist_dir = Some(root.clone());
        ui.reduced = true;
    });
    edge_host::toggle(dock)?;
    ShowWindow(dock, SW_SHOWNOACTIVATE);
    let lease = register(dock).unwrap();
    let receiver = ole::target(dock);
    let stack = shell_file(&folder);
    let document = shell_file(&text);
    let allowed = DROPEFFECT_COPY | DROPEFFECT_LINK;
    let mut effect = allowed;
    let start = center(dock, 0);
    receiver
        .DragEnter(&stack, Default::default(), start, &mut effect)
        .unwrap();
    assert_eq!(effect, DROPEFFECT_LINK);
    assert!(label_visible());
    receiver
        .Drop(&document, Default::default(), start, &mut effect)
        .unwrap();
    assert_eq!(effect, DROPEFFECT_NONE);
    assert!(!label_visible());
    effect = allowed;
    receiver
        .DragEnter(&stack, Default::default(), start, &mut effect)
        .unwrap();
    receiver
        .Drop(&stack, Default::default(), start, &mut effect)
        .unwrap();
    assert_eq!(effect, DROPEFFECT_LINK);
    assert!(!label_visible());
    let layout = harbor_dock_pins::store::load(&root)?;
    let key = *layout
        .order()
        .iter()
        .find(|key| layout.folder(**key).is_some())
        .unwrap();
    for classic in [false, true] {
        for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
            SendMessageW(dock, WM_COMMAND, if classic { 188 } else { 187 }, 0);
            let mut shell = harbor_app_preferences::ShellState::default();
            shell.set_desktop_style(classic);
            let style = if classic { "macos" } else { "fusion" };
            shell.set_dock_recycle_bin(style, true);
            with(|ui| ui.apply_behavior(&shell));
            sync_running_apps(dock);
            edge_host::set_edge(dock, edge);
            let bin = with(|ui| *ui.scene.order.last().unwrap()).unwrap();
            assert_eq!(with(|ui| ui.scene.is_trash(bin)), Some(true));
            let bin_center = center(dock, bin);
            effect = allowed;
            receiver.DragEnter(&document, Default::default(), bin_center, &mut effect).unwrap();
            assert_eq!(effect, DROPEFFECT_NONE);
            receiver.DragLeave().unwrap();
            effect = DROPEFFECT_MOVE;
            receiver.DragEnter(&document, Default::default(), bin_center, &mut effect).unwrap();
            assert_eq!(effect, DROPEFFECT_MOVE);
            assert_eq!(with(|ui| ui.drop_hint.as_ref().unwrap().color), Some(0xf28721));
            receiver.DragLeave().unwrap();
            assert!(!label_visible());
            shell.set_dock_recycle_bin(style, false);
            with(|ui| ui.apply_behavior(&shell));
            sync_running_apps(dock);
            assert_eq!(with(|ui| ui.scene.is_tray(*ui.scene.order.last().unwrap())), Some(true));
            let target = center(dock, with(|ui| ui.scene.handle(key)).flatten().unwrap());
            effect = allowed;
            receiver
                .DragEnter(&document, Default::default(), center(dock, 2), &mut effect)
                .unwrap();
            assert_eq!(effect, DROPEFFECT_NONE);
            assert!(label_visible());
            assert_eq!(
                with(|ui| ui.drop_hint.as_ref().unwrap().color),
                Some(0xe5484d)
            );
            effect = allowed;
            receiver
                .DragOver(Default::default(), target, &mut effect)
                .unwrap();
            assert_eq!(effect, DROPEFFECT_COPY);
            assert_eq!(
                with(|ui| ui.drop_hint.as_ref().unwrap().color),
                Some(0x17b581)
            );
            assert!(label_visible());
            receiver.DragLeave().unwrap();
            assert!(!label_visible());
            effect = DROPEFFECT_MOVE;
            receiver
                .DragEnter(&document, Default::default(), target, &mut effect)
                .unwrap();
            assert_eq!(effect, DROPEFFECT_NONE);
            SendMessageW(dock, WM_CANCELMODE, 0, 0);
            assert!(!label_visible());
            effect = allowed;
            receiver
                .DragEnter(&document, Default::default(), target, &mut effect)
                .unwrap();
            receiver
                .Drop(&document, Default::default(), target, &mut effect)
                .unwrap();
            assert_eq!(effect, DROPEFFECT_NONE);
            assert!(!label_visible());
            assert!(!folder.join("文件.txt").exists());
            assert_eq!(fs::read(&text).unwrap(), b"keep");
            println!("OLE classic={classic} edge={edge:?}: reject, copy, leave, cancel, release");
        }
    }
    let existing = root.join("pinned.exe");
    let extra = root.join("another.exe");
    fs::write(&existing, []).unwrap();
    fs::write(&extra, []).unwrap();
    with(|ui| ui.pin_limit = 1);
    pin_ui::pin(dock, &existing, 0)?;
    let zone = Zone::Pin(0);
    assert_eq!(zone.effect(&[existing], allowed), DROPEFFECT_LINK);
    assert_eq!(zone.effect(std::slice::from_ref(&extra), allowed), DROPEFFECT_NONE);
    assert!(pin_ui::pin(dock, &extra, 0).is_err());
    assert_eq!(harbor_dock_pins::store::load(&root)?.pin_count(), 1);
    with(|ui| ui.pin_limit = 2);
    assert_eq!(zone.effect(&[extra], allowed), DROPEFFECT_LINK);
    drop((document, stack, receiver, lease));
    assert_eq!(with(|ui| ui.drop_registered), Some(false));
    edge_host::toggle(dock)?;
    fs::remove_dir_all(root).unwrap();
    Ok(())
}

#[test]
fn native_drag_feedback_matches_target_and_clears_in_both_styles() {
    preview_qa::isolated_desktop(|| run(Run::HoverCheck(check_feedback)).unwrap());
}
