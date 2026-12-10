//! Exercise the reader on a toolbar created by this thread. Never discover Explorer here.
use super::*;
use std::mem::{size_of, zeroed};
use windows_sys::Win32::{System::LibraryLoader::GetModuleHandleW, UI::Controls::*};
struct Parent(HWND);
impl Drop for Parent {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}
pub(super) fn check() -> Result<(), String> {
    unsafe {
        let cc = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES,
        };
        if InitCommonControlsEx(&cc) == 0 {
            return Err("初始化自测工具栏失败".into());
        }
        let inst = GetModuleHandleW(null());
        let h = CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            null(),
            WS_OVERLAPPED,
            0,
            0,
            340,
            100,
            0,
            0,
            inst,
            null(),
        );
        if h == 0 {
            return Err("创建自测父窗口失败".into());
        }
        let _parent = Parent(h);
        let b = CreateWindowExW(
            0,
            wide("ToolbarWindow32").as_ptr(),
            null(),
            WS_CHILD | WS_VISIBLE | TBSTYLE_LIST,
            0,
            0,
            320,
            40,
            h,
            0,
            inst,
            null(),
        );
        if b == 0 {
            return Err("创建自测经典工具栏失败".into());
        }
        if !read_toolbar(b)?.is_empty() {
            return Err("空自测工具栏被误报".into());
        }
        SendMessageW(b, TB_BUTTONSTRUCTSIZE, size_of::<TBBUTTON>(), 0);
        for (i, name) in ["Harbor fixture one", "Harbor fixture two"]
            .iter()
            .enumerate()
        {
            let text = wide(&format!("{name}\0"));
            let index = SendMessageW(b, TB_ADDSTRINGW, 0, text.as_ptr() as isize);
            if index < 0 {
                return Err("创建自测工具栏字符串失败".into());
            }
            let mut btn: TBBUTTON = zeroed();
            btn.idCommand = 100 + i as i32;
            btn.fsStyle = BTNS_SHOWTEXT as u8;
            btn.fsState = TBSTATE_ENABLED as u8;
            btn.iBitmap = -2;
            btn.iString = index;
            if SendMessageW(b, TB_ADDBUTTONSW, 1, (&btn as *const TBBUTTON) as isize) == 0 {
                return Err("创建自测按钮失败".into());
            }
        }
        let names = read_toolbar(b)?;
        if names != ["Harbor fixture one", "Harbor fixture two"] {
            return Err(format!("自建可访问按钮的名称未往返：{names:?}"));
        }
        if IsWindowVisible(h) != 0 {
            return Err("自测窗口意外可见".into());
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn reads_only_our_two_hidden_fixture_buttons() {
        super::check().unwrap()
    }
}
