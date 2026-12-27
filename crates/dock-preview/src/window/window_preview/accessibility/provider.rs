#![allow(non_upper_case_globals)]

use super::{layout, Request, Snapshot, Tree, WinHwnd, WinRect};
use std::{ptr::null_mut, sync::Arc};
use windows::{
    core::{implement, Error, IUnknown, IUnknownImpl, Interface, Result, HRESULT},
    Win32::{
        Foundation::{E_OUTOFMEMORY, LPARAM, WPARAM},
        System::{
            Com::SAFEARRAY,
            Ole::{SafeArrayCreateVector, SafeArrayDestroy, SafeArrayPutElement},
            Variant::{VARIANT, VT_I4},
        },
        UI::Accessibility::*,
    },
};

fn unavailable() -> Error {
    Error::from_hresult(HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32))
}

fn invalid_operation() -> Error {
    Error::from_hresult(HRESULT(UIA_E_INVALIDOPERATION as i32))
}

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IRawElementProviderFragmentRoot
)]
struct Root {
    tree: Arc<Tree>,
}

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IInvokeProvider
)]
struct Button {
    tree: Arc<Tree>,
    generation: u32,
    index: usize,
}

impl Tree {
    fn page(&self) -> Result<Arc<Snapshot>> {
        self.snapshot().ok_or_else(unavailable)
    }

    fn origin(&self) -> Result<WinRect> {
        let mut bounds = unsafe { std::mem::zeroed() };
        if unsafe { super::GetWindowRect(self.hwnd, &mut bounds) } == 0 {
            return Err(unavailable());
        }
        Ok(super::rect(bounds))
    }

    fn button(self: &Arc<Self>, page: &Snapshot, index: usize) -> Result<Button> {
        page.controls.get(index).ok_or_else(Error::empty)?;
        Ok(Button {
            tree: self.clone(),
            generation: page.generation,
            index,
        })
    }

    fn request(&self, page: &Snapshot, index: Option<usize>, focus: bool) -> Result<()> {
        if focus && !page.interactive {
            return Err(invalid_operation());
        }
        if let Some(index) = index {
            let control = page.controls.get(index).ok_or_else(unavailable)?;
            if !control.available() {
                return Err(unavailable());
            }
            if focus && control.focus_target().is_none() {
                return Err(invalid_operation());
            }
        }
        self.post(Request {
            generation: page.generation,
            index,
            focus,
        })
        .then_some(())
        .ok_or_else(unavailable)
    }
}

fn bounds(rect: WinRect, left: i32, top: i32) -> UiaRect {
    UiaRect {
        left: f64::from(rect.left + left),
        top: f64::from(rect.top + top),
        width: f64::from(rect.right - rect.left),
        height: f64::from(rect.bottom - rect.top),
    }
}

impl IRawElementProviderSimple_Impl for Root_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, _: UIA_PATTERN_ID) -> Result<IUnknown> {
        Err(Error::empty())
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let page = self.tree.page()?;
        Ok(match property {
            UIA_NamePropertyId => page.name.as_str().into(),
            UIA_ControlTypePropertyId => UIA_PaneControlTypeId.0.into(),
            UIA_IsControlElementPropertyId
            | UIA_IsContentElementPropertyId
            | UIA_IsEnabledPropertyId => true.into(),
            UIA_IsKeyboardFocusablePropertyId => page.interactive.into(),
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        self.tree.page()?;
        unsafe { UiaHostProviderFromHwnd(WinHwnd(self.tree.hwnd as _)) }
    }
}

impl IRawElementProviderFragment_Impl for Root_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let page = self.tree.page()?;
        let index = match direction {
            NavigateDirection_FirstChild => 0,
            NavigateDirection_LastChild => page.controls.len().saturating_sub(1),
            _ => return Err(Error::empty()),
        };
        Ok(self.tree.button(&page, index)?.into())
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        Ok(null_mut())
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        self.tree.page()?;
        Ok(bounds(self.tree.origin()?, 0, 0))
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        let page = self.tree.page()?;
        self.tree.request(&page, None, true)
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(self.to_interface())
    }
}

impl IRawElementProviderFragmentRoot_Impl for Root_Impl {
    fn ElementProviderFromPoint(
        &self,
        horizontal: f64,
        vertical: f64,
    ) -> Result<IRawElementProviderFragment> {
        let page = self.tree.page()?;
        let screen = self.tree.origin()?;
        let horizontal = horizontal.floor() as i32;
        let vertical = vertical.floor() as i32;
        if !layout::contains(screen, horizontal, vertical) {
            return Err(Error::empty());
        }
        let index = page.controls.iter().rposition(|control| {
            layout::contains(
                control.bounds,
                horizontal - screen.left,
                vertical - screen.top,
            )
        });
        match index {
            Some(index) => Ok(self.tree.button(&page, index)?.into()),
            None => Ok(self.to_interface()),
        }
    }

    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        let page = self.tree.page()?;
        Ok(self
            .tree
            .button(&page, page.focus.ok_or_else(Error::empty)?)?
            .into())
    }
}

impl Button_Impl {
    fn page(&self) -> Result<Arc<Snapshot>> {
        self.tree
            .snapshot()
            .filter(|page| page.generation == self.generation && self.index < page.controls.len())
            .ok_or_else(unavailable)
    }
}

impl IRawElementProviderSimple_Impl for Button_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        self.page()?;
        if pattern == UIA_InvokePatternId {
            self.to_interface::<IInvokeProvider>().cast()
        } else {
            Err(Error::empty())
        }
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let page = self.page()?;
        let control = &page.controls[self.index];
        Ok(match property {
            UIA_NamePropertyId => control.name.as_str().into(),
            UIA_ControlTypePropertyId => UIA_ButtonControlTypeId.0.into(),
            UIA_IsControlElementPropertyId
            | UIA_IsContentElementPropertyId
            | UIA_IsInvokePatternAvailablePropertyId => true.into(),
            UIA_IsEnabledPropertyId => control.available().into(),
            UIA_HasKeyboardFocusPropertyId => (page.focus == Some(self.index)).into(),
            UIA_IsKeyboardFocusablePropertyId => {
                (page.interactive && control.focus_target().is_some()).into()
            }
            UIA_IsOffscreenPropertyId => false.into(),
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        Err(Error::empty())
    }
}

impl IRawElementProviderFragment_Impl for Button_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let page = self.page()?;
        let index = match direction {
            NavigateDirection_Parent => {
                return Ok(Root {
                    tree: self.tree.clone(),
                }
                .into())
            }
            NavigateDirection_NextSibling => self.index + 1,
            NavigateDirection_PreviousSibling => {
                self.index.checked_sub(1).ok_or_else(Error::empty)?
            }
            _ => return Err(Error::empty()),
        };
        Ok(self.tree.button(&page, index)?.into())
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        self.page()?;
        let parts = [
            UiaAppendRuntimeId as i32,
            self.generation as i32,
            self.index as i32,
        ];
        unsafe {
            let array = SafeArrayCreateVector(VT_I4, 0, parts.len() as u32);
            if array.is_null() {
                return Err(Error::from_hresult(E_OUTOFMEMORY));
            }
            for (slot, value) in parts.iter().enumerate() {
                if let Err(error) =
                    SafeArrayPutElement(array, &(slot as i32), std::ptr::from_ref(value).cast())
                {
                    let _ = SafeArrayDestroy(array);
                    return Err(error);
                }
            }
            Ok(array)
        }
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let page = self.page()?;
        let origin = self.tree.origin()?;
        Ok(bounds(
            page.controls[self.index].bounds,
            origin.left,
            origin.top,
        ))
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        let page = self.page()?;
        self.tree.request(&page, Some(self.index), true)
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        self.page()?;
        Ok(Root {
            tree: self.tree.clone(),
        }
        .into())
    }
}

impl IInvokeProvider_Impl for Button_Impl {
    fn Invoke(&self) -> Result<()> {
        let page = self.page()?;
        self.tree.request(&page, Some(self.index), false)
    }
}

pub(super) unsafe fn answer(tree: Arc<Tree>, param: usize, position: isize) -> isize {
    let host = WinHwnd(tree.hwnd as _);
    let root: IRawElementProviderSimple = Root { tree }.into();
    UiaReturnRawElementProvider(host, WPARAM(param), LPARAM(position), &root).0
}

pub(super) unsafe fn disconnect(hwnd: isize) {
    UiaReturnRawElementProvider(WinHwnd(hwnd as _), WPARAM(0), LPARAM(0), None);
}

pub(super) unsafe fn notify(tree: &Arc<Tree>, changed: bool, focus: Option<usize>) {
    if changed {
        let root: IRawElementProviderSimple = Root { tree: tree.clone() }.into();
        let _ = UiaRaiseStructureChangedEvent(
            &root,
            StructureChangeType_ChildrenInvalidated,
            null_mut(),
            0,
        );
    }
    if let (Some(index), Some(page)) = (focus, tree.snapshot()) {
        if let Ok(button) = tree.button(&page, index) {
            let child: IRawElementProviderSimple = button.into();
            let _ = UiaRaiseAutomationEvent(&child, UIA_AutomationFocusChangedEventId);
        }
    }
}
