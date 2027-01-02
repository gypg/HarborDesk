use super::*;
use std::{
    path::{Component, Prefix},
    rc::Rc,
};
use windows::{
    core::{implement, Ref, Result as ComResult},
    Win32::{
        Foundation::{HWND as WinHwnd, POINTL},
        System::{
            Com::{IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL},
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
            Ole::{
                IDropTarget, IDropTarget_Impl, OleInitialize, OleUninitialize, RegisterDragDrop,
                ReleaseStgMedium, RevokeDragDrop, CF_HDROP,
            },
            SystemServices::MODIFIERKEYS_FLAGS,
        },
    },
};

pub(crate) struct Lease(HWND);

impl Drop for Lease {
    fn drop(&mut self) {
        unsafe {
            detach(self.0);
            OleUninitialize();
        }
    }
}

pub(crate) unsafe fn register(dock: HWND) -> Option<Lease> {
    if OleInitialize(None).is_ok() {
        let receiver = target(dock);
        if RegisterDragDrop(WinHwnd(dock as _), &receiver).is_ok() {
            with(|ui| ui.drop_registered = true);
            return Some(Lease(dock));
        }
        OleUninitialize();
    }
    windows_sys::Win32::UI::Shell::DragAcceptFiles(dock, 1);
    None
}

pub(crate) unsafe fn detach(dock: HWND) {
    if with(|ui| std::mem::take(&mut ui.drop_registered)) == Some(true) {
        clear();
        let _ = RevokeDragDrop(WinHwnd(dock as _));
    }
}

fn terminated(block: &[u8]) -> bool {
    let header = size_of::<windows_sys::Win32::UI::Shell::DROPFILES>();
    if block.len() < header {
        return false;
    }
    let start = u32::from_le_bytes(block[..4].try_into().unwrap()) as usize;
    if !(header..block.len()).contains(&start) {
        return false;
    }
    let paths = &block[start..];
    if block[header - 4..header] == [0; 4] {
        paths.windows(2).any(|pair| pair == [0; 2])
    } else {
        start % 2 == 0 && paths.windows(4).step_by(2).any(|pair| pair == [0; 4])
    }
}

unsafe fn payload(data: Ref<IDataObject>) -> Option<Vec<PathBuf>> {
    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    };
    let mut medium = data.as_ref()?.GetData(&format).ok()?;
    let mut paths = None;
    if medium.tymed == format.tymed {
        let memory = medium.u.hGlobal;
        let size = GlobalSize(memory);
        if (1..=5 * 1024 * 1024).contains(&size) {
            let raw = GlobalLock(memory);
            if !raw.is_null() {
                let valid = terminated(std::slice::from_raw_parts(raw.cast(), size));
                let _ = GlobalUnlock(memory);
                if valid {
                    paths = actions::read_files(memory.0 as isize).ok();
                }
            }
        }
    }
    ReleaseStgMedium(&mut medium);
    paths.filter(|files| files.iter().all(|path| {
        path.is_absolute() && matches!(path.components().next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_)))
    }))
}

#[implement(IDropTarget)]
struct Receiver {
    dock: HWND,
    files: RefCell<Option<Rc<Vec<PathBuf>>>>,
}

pub(super) fn target(dock: HWND) -> IDropTarget {
    Receiver {
        dock,
        files: RefCell::new(None),
    }
    .into()
}

unsafe fn client(dock: HWND, screen: &POINTL) -> Option<POINT> {
    if with(|ui| ui.drop_registered && ui.pressed.is_none() && ui.scene.edit.is_none())
        != Some(true)
        || IsWindowVisible(dock) == 0
        || IsWindowEnabled(dock) == 0
        || modern_menu::is_open()
    {
        return None;
    }
    let mut point = POINT {
        x: screen.x,
        y: screen.y,
    };
    let mut bounds = zeroed();
    (ScreenToClient(dock, &mut point) != 0
        && GetClientRect(dock, &mut bounds) != 0
        && PtInRect(&bounds, point) != 0)
        .then_some(point)
}

impl IDropTarget_Impl for Receiver_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        screen: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> ComResult<()> {
        unsafe {
            self.DragLeave()?;
            let files = payload(data).unwrap_or_default();
            self.files.replace(Some(Rc::new(files)));
            window_preview::hide();
            hover_label::hide();
            with(|ui| ui.scene.pointer(None));
            self.DragOver(keys, screen, effect)
        }
    }

    fn DragOver(
        &self,
        _: MODIFIERKEYS_FLAGS,
        screen: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> ComResult<()> {
        unsafe {
            let Some(output) = effect.as_mut() else {
                return self.DragLeave();
            };
            let allowed = std::mem::replace(output, DROPEFFECT_NONE);
            let files = self.files.borrow().clone();
            let (Some(files), Some(point)) = (files, client(self.dock, screen)) else {
                clear();
                return Ok(());
            };
            let (item, zone) = destination(self.dock, point);
            if let Some(cached) = with(|ui| {
                let hint = ui.drop_hint.as_ref()?;
                (hint.zone == zone && hint.item == item && hint.allowed == allowed)
                    .then_some(hint.effect)
            })
            .flatten()
            {
                *output = cached;
                return Ok(());
            }
            let selected = zone.effect(&files, allowed);
            let (title, color) = zone.caption(selected, &files);
            let anchor = RECT {
                left: screen.x,
                right: screen.x,
                top: screen.y,
                bottom: screen.y,
            };
            if with(|ui| ui.drop_registered) == Some(true)
                && self
                    .files
                    .borrow()
                    .as_ref()
                    .is_some_and(|current| Rc::ptr_eq(current, &files))
            {
                with(|ui| {
                    ui.drop_hint = Some(Hint {
                        zone,
                        allowed,
                        effect: selected,
                        item,
                        anchor,
                        title,
                        color,
                    })
                });
                hover_label::sync(self.dock);
                *output = selected;
            }
            Ok(())
        }
    }

    fn DragLeave(&self) -> ComResult<()> {
        self.files.take();
        unsafe { clear() };
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        screen: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> ComResult<()> {
        unsafe {
            let previous = self.files.take();
            let hint = with(|ui| ui.drop_hint.clone()).flatten();
            clear();
            let Some(output) = effect.as_mut() else {
                return Ok(());
            };
            let allowed = std::mem::replace(output, DROPEFFECT_NONE);
            let (Some(previous), Some(hint)) = (previous, hint) else {
                return Ok(());
            };
            if hint.effect == DROPEFFECT_NONE
                || !allowed.contains(hint.effect)
                || payload(data).as_ref() != Some(previous.as_ref())
            {
                return Ok(());
            }
            if let Some(point) = client(self.dock, screen) {
                let (_, zone) = destination(self.dock, point);
                if zone == hint.zone
                    && zone.effect(&previous, allowed) == hint.effect
                    && client(self.dock, screen)
                        .is_some_and(|point| destination(self.dock, point).1 == zone)
                {
                    let handled = commit(self.dock, zone, &previous);
                    let recycled_here = hint.effect == DROPEFFECT_MOVE;
                    if handled && !recycled_here {
                        *output = hint.effect;
                    }
                }
            }
            Ok(())
        }
    }
}

#[cfg(test)]
#[test]
fn reject_unbounded_shell_lists() {
    let mut bytes = vec![0u8; 28];
    bytes[0] = 20;
    bytes[16] = 1;
    bytes[20] = b'a';
    assert!(terminated(&bytes));
    assert!(!terminated(&bytes[..25]));
    bytes[0] = 21;
    assert!(!terminated(&bytes));
    bytes[0] = 250;
    assert!(!terminated(&bytes));
}
