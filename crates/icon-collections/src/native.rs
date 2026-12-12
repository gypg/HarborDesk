use crate::{Bounds, ItemKind, Layout, Mode, Session};
use std::{
    cell::RefCell,
    mem::{size_of, zeroed},
    path::{Path, PathBuf},
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::{
        GetMonitorInfoW, GetStockObject, MonitorFromRect, UpdateWindow, COLOR_WINDOW,
        DEFAULT_GUI_FONT, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::*,
        Shell::{
            SHGetFileInfoW, ShellExecuteW, SHFILEINFOW, SHGFI_SMALLICON, SHGFI_SYSICONINDEX,
            SHGFI_USEFILEATTRIBUTES,
        },
        WindowsAndMessaging::*,
    },
};
const CLASS: &str = "HarborDockIconCollections39";
const HOST: i32 = 100;
const TABS: i32 = 101;
const LIST: i32 = 102;
const NAME: i32 = 103;
const PATH: i32 = 104;
const TARGET: i32 = 105;
const SEARCH: i32 = 106;
const STATUS: i32 = 107;
const CREATE: i32 = 210;
const NEW_TAB: i32 = 211;
const RENAME: i32 = 212;
const RESET: i32 = 213;
const DELETE: i32 = 214;
const DETACH: i32 = 215;
const MERGE: i32 = 216;
const TAB_LEFT: i32 = 217;
const TAB_RIGHT: i32 = 218;
const IMPORT: i32 = 220;
const SYNC: i32 = 221;
const OPEN: i32 = 222;
const MOVE: i32 = 223;
const REMOVE: i32 = 224;
const UP: i32 = 225;
const DOWN: i32 = 226;
const ARCHIVE: i32 = 227;
const RESTORE: i32 = 228;
const FILE_RENAME: i32 = 229;
const SHORTCUT: i32 = 230;
const LAYOUT: i32 = 231;
const FOLD: i32 = 232;
#[derive(Default)]
struct Controls {
    host: HWND,
    tabs: HWND,
    list: HWND,
    name: HWND,
    path: HWND,
    target: HWND,
    search: HWND,
    status: HWND,
    labels: Vec<HWND>,
    buttons: Vec<HWND>,
}
struct Panel {
    session: Session,
    hwnd: HWND,
    controls: Controls,
    host: String,
    active: String,
    host_ids: Vec<String>,
    tab_ids: Vec<String>,
    target_ids: Vec<String>,
    item_ids: Vec<String>,
    shown: bool,
    notice: String,
    success: bool,
    close_error: Option<String>,
}
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}
unsafe fn text(hwnd: HWND) -> String {
    let len = GetWindowTextLengthW(hwnd).clamp(0, 32767) as usize;
    let mut value = vec![0u16; len + 1];
    let used = GetWindowTextW(hwnd, value.as_mut_ptr(), value.len() as i32).max(0) as usize;
    String::from_utf16_lossy(&value[..used])
}
unsafe fn control(
    parent: HWND,
    class: &str,
    label: &str,
    style: u32,
    id: i32,
) -> Result<HWND, String> {
    let h = CreateWindowExW(
        0,
        wide(class).as_ptr(),
        wide(label).as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | style,
        0,
        0,
        1,
        1,
        parent,
        id as isize,
        GetModuleHandleW(null()),
        null(),
    );
    if h == 0 {
        return Err(format!(
            "创建原生控件 {class}/{id} 失败：{}",
            GetLastError()
        ));
    }
    SendMessageW(h, WM_SETFONT, GetStockObject(DEFAULT_GUI_FONT) as usize, 0);
    Ok(h)
}
impl Panel {
    fn new(session: Session, shown: bool) -> Self {
        let host = session.state().selected_host.clone();
        let active = session
            .state()
            .active(&host)
            .map(|c| c.id.clone())
            .unwrap_or_else(|| "default".into());
        let notice = format!(
            "{}；先同步或添加测试根目录内的项目。归档与还原适用于普通文件和快捷方式。",
            session.detail()
        );
        Self {
            session,
            hwnd: 0,
            controls: Controls::default(),
            host,
            active,
            host_ids: Vec::new(),
            tab_ids: Vec::new(),
            target_ids: Vec::new(),
            item_ids: Vec::new(),
            shown,
            notice,
            success: true,
            close_error: None,
        }
    }
    unsafe fn create_controls(&mut self) -> Result<(), String> {
        let h = self.hwnd;
        self.controls.host = control(
            h,
            "COMBOBOX",
            "",
            CBS_DROPDOWNLIST as u32 | WS_VSCROLL,
            HOST,
        )?;
        self.controls.tabs = control(h, "SysTabControl32", "", TCS_SINGLELINE, TABS)?;
        self.controls.list = control(
            h,
            "SysListView32",
            "",
            LVS_REPORT | LVS_SINGLESEL | LVS_SHOWSELALWAYS | LVS_SHAREIMAGELISTS | WS_BORDER,
            LIST,
        )?;
        SendMessageW(
            self.controls.list,
            LVM_SETEXTENDEDLISTVIEWSTYLE,
            0,
            (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER | LVS_EX_LABELTIP) as isize,
        );
        for (i, (label, width)) in [("名称", 210), ("类型", 100), ("实际位置", 630)]
            .iter()
            .enumerate()
        {
            let mut name = wide(label);
            let mut col: LVCOLUMNW = zeroed();
            col.mask = LVCF_TEXT | LVCF_WIDTH | LVCF_SUBITEM;
            col.pszText = name.as_mut_ptr();
            col.cx = *width;
            col.iSubItem = i as i32;
            if SendMessageW(
                self.controls.list,
                LVM_INSERTCOLUMNW,
                i,
                &mut col as *mut _ as isize,
            ) == -1
            {
                return Err("创建文件列表列失败".into());
            }
        }
        let mut info: SHFILEINFOW = zeroed();
        for (small, slot) in [(0, LVSIL_NORMAL), (SHGFI_SMALLICON, LVSIL_SMALL)] {
            let images = SHGetFileInfoW(
                wide("file.txt").as_ptr(),
                0x80,
                &mut info,
                size_of::<SHFILEINFOW>() as u32,
                SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES | small,
            );
            if images != 0 {
                SendMessageW(
                    self.controls.list,
                    LVM_SETIMAGELIST,
                    slot as usize,
                    images as isize,
                );
            }
        }
        self.controls.name = control(
            h,
            "EDIT",
            "新建收纳",
            WS_BORDER | ES_AUTOHSCROLL as u32,
            NAME,
        )?;
        self.controls.path = control(h, "EDIT", "", WS_BORDER | ES_AUTOHSCROLL as u32, PATH)?;
        self.controls.target = control(
            h,
            "COMBOBOX",
            "",
            CBS_DROPDOWNLIST as u32 | WS_VSCROLL,
            TARGET,
        )?;
        self.controls.search = control(h, "EDIT", "", WS_BORDER | ES_AUTOHSCROLL as u32, SEARCH)?;
        self.controls.status = control(h, "STATIC", "", 0, STATUS)?;
        for label in [
            "集合窗口",
            "名称 / 新文件名",
            "根目录内项目绝对路径",
            "目标集合",
            "搜索名称与路径",
        ] {
            self.controls
                .labels
                .push(control(h, "STATIC", label, 0, 0)?);
        }
        for (label, id) in [
            ("同步目录", SYNC),
            ("添加路径", IMPORT),
            ("打开项目", OPEN),
            ("移动引用", MOVE),
            ("移出集合", REMOVE),
            ("归档文件", ARCHIVE),
            ("还原文件", RESTORE),
            ("图标 / 列表", LAYOUT),
            ("展开 / 折叠", FOLD),
        ] {
            self.controls
                .buttons
                .push(control(h, "BUTTON", label, BS_PUSHBUTTON as u32, id)?);
        }
        let menu = CreateMenu();
        if menu == 0 {
            return Err("创建集合菜单失败".into());
        }
        for (heading, commands) in [
            (
                "集合",
                vec![
                    ("新建独立集合", CREATE),
                    ("新建子标签页", NEW_TAB),
                    ("集合改名", RENAME),
                    ("重置外观与位置", RESET),
                    ("关闭当前集合（保留文件引用）", DELETE),
                    ("分离当前标签页", DETACH),
                    ("合并到目标集合宿主", MERGE),
                    ("标签页左移", TAB_LEFT),
                    ("标签页右移", TAB_RIGHT),
                ],
            ),
            (
                "文件与快捷方式",
                vec![
                    ("添加输入路径", IMPORT),
                    ("同步所选测试目录", SYNC),
                    ("通过 Windows Shell 打开", OPEN),
                    ("移到目标集合", MOVE),
                    ("移出集合引用", REMOVE),
                    ("项目上移", UP),
                    ("项目下移", DOWN),
                    ("归档到集合目录", ARCHIVE),
                    ("还原到原位置", RESTORE),
                    ("实际文件改名（保留扩展名）", FILE_RENAME),
                    ("为选中项目创建 .lnk", SHORTCUT),
                ],
            ),
        ] {
            let sub = CreatePopupMenu();
            if sub == 0 {
                DestroyMenu(menu);
                return Err("创建原生菜单失败".into());
            }
            for (label, id) in commands {
                AppendMenuW(sub, MF_STRING, id as usize, wide(label).as_ptr());
            }
            AppendMenuW(menu, MF_POPUP, sub as usize, wide(heading).as_ptr());
        }
        SetMenu(h, menu);
        self.refresh();
        Ok(())
    }
    unsafe fn layout(&self) {
        if self.controls.list == 0 {
            return;
        }
        let mut r: RECT = zeroed();
        GetClientRect(self.hwnd, &mut r);
        let w = r.right.max(620);
        let h = r.bottom.max(330);
        for (label, x, y, width) in [
            (0, 12, 10, 88),
            (1, 12, 58, 160),
            (2, 12, 108, 290),
            (3, w - 270, 58, 246),
            (4, w - 270, 108, 246),
        ] {
            MoveWindow(self.controls.labels[label], x, y, width, 18, 1);
        }
        MoveWindow(self.controls.host, 100, 6, 260, 300, 1);
        MoveWindow(self.controls.name, 12, 78, w - 294, 26, 1);
        MoveWindow(self.controls.path, 12, 128, w - 294, 26, 1);
        MoveWindow(self.controls.target, w - 270, 78, 246, 300, 1);
        MoveWindow(self.controls.search, w - 270, 128, 246, 26, 1);
        let button_width = (w - 24) / 5;
        for (index, button) in self.controls.buttons.iter().enumerate() {
            MoveWindow(
                *button,
                12 + (index % 5) as i32 * button_width,
                164 + (index / 5) as i32 * 34,
                button_width - 5,
                28,
                1,
            );
        }
        MoveWindow(self.controls.tabs, 12, 236, w - 24, 32, 1);
        MoveWindow(self.controls.list, 12, 274, w - 24, (h - 338).max(20), 1);
        MoveWindow(self.controls.status, 12, h - 58, w - 24, 50, 1);
        let collapsed = self
            .session
            .state()
            .collection(&self.active)
            .is_some_and(|c| c.mode == Mode::Collapsed);
        ShowWindow(
            self.controls.list,
            if collapsed { SW_HIDE } else { SW_SHOW },
        );
    }
    unsafe fn refresh(&mut self) {
        if self
            .session
            .state()
            .collection(&self.host)
            .is_none_or(|c| c.parent.is_some())
        {
            self.host = self.session.state().selected_host.clone();
        }
        if self.session.state().host_id(&self.active) != Some(&self.host) {
            self.active = self.session.state().active(&self.host).unwrap().id.clone();
        }
        let selected_item = self.selected_item();
        let previous_target = self.target().ok();
        SendMessageW(self.controls.host, CB_RESETCONTENT, 0, 0);
        self.host_ids.clear();
        SendMessageW(self.controls.target, CB_RESETCONTENT, 0, 0);
        self.target_ids.clear();
        for c in &self.session.state().collections {
            if c.parent.is_none() {
                SendMessageW(
                    self.controls.host,
                    CB_ADDSTRING,
                    0,
                    wide(&c.title).as_ptr() as isize,
                );
                self.host_ids.push(c.id.clone());
            }
            SendMessageW(
                self.controls.target,
                CB_ADDSTRING,
                0,
                wide(&c.title).as_ptr() as isize,
            );
            self.target_ids.push(c.id.clone());
        }
        SendMessageW(
            self.controls.host,
            CB_SETCURSEL,
            self.host_ids
                .iter()
                .position(|id| id == &self.host)
                .unwrap_or(0),
            0,
        );
        let target_index = previous_target
            .as_ref()
            .and_then(|old| self.target_ids.iter().position(|id| id == old))
            .unwrap_or(0);
        SendMessageW(self.controls.target, CB_SETCURSEL, target_index, 0);
        SendMessageW(self.controls.tabs, TCM_DELETEALLITEMS, 0, 0);
        self.tab_ids.clear();
        for (i, c) in self.session.state().tabs(&self.host).iter().enumerate() {
            let mut label = wide(&c.title);
            let mut tab: TCITEMW = zeroed();
            tab.mask = TCIF_TEXT;
            tab.pszText = label.as_mut_ptr();
            SendMessageW(
                self.controls.tabs,
                TCM_INSERTITEMW,
                i,
                &mut tab as *mut _ as isize,
            );
            self.tab_ids.push(c.id.clone());
        }
        SendMessageW(
            self.controls.tabs,
            TCM_SETCURSEL,
            self.tab_ids
                .iter()
                .position(|id| id == &self.active)
                .unwrap_or(0),
            0,
        );
        SendMessageW(self.controls.list, LVM_DELETEALLITEMS, 0, 0);
        self.item_ids.clear();
        let query = text(self.controls.search);
        for (i, item) in self
            .session
            .state()
            .search(&self.active, &query)
            .iter()
            .enumerate()
        {
            let mut label = wide(&item.name());
            let mut row: LVITEMW = zeroed();
            row.mask = LVIF_TEXT | LVIF_IMAGE;
            row.iItem = i as i32;
            row.pszText = label.as_mut_ptr();
            let mut info: SHFILEINFOW = zeroed();
            SHGetFileInfoW(
                wide(if item.kind == ItemKind::Folder {
                    "folder"
                } else {
                    &item.path
                })
                .as_ptr(),
                if item.kind == ItemKind::Folder {
                    0x10
                } else {
                    0x80
                },
                &mut info,
                size_of::<SHFILEINFOW>() as u32,
                SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES | SHGFI_SMALLICON,
            );
            row.iImage = info.iIcon;
            SendMessageW(
                self.controls.list,
                LVM_INSERTITEMW,
                0,
                &mut row as *mut _ as isize,
            );
            for (sub, value) in [
                (
                    1,
                    match item.kind {
                        ItemKind::File => "文件".into(),
                        ItemKind::Folder => "文件夹引用".into(),
                        ItemKind::Shortcut => "快捷方式".into(),
                    },
                ),
                (
                    2,
                    if item.original_path.is_some() {
                        format!("已归档：{}", item.path)
                    } else {
                        item.path.clone()
                    },
                ),
            ] {
                let mut value = wide(&value);
                row.iSubItem = sub;
                row.pszText = value.as_mut_ptr();
                SendMessageW(
                    self.controls.list,
                    LVM_SETITEMTEXTW,
                    i,
                    &mut row as *mut _ as isize,
                );
            }
            self.item_ids.push(item.id.clone());
        }
        if let Some(id) = selected_item {
            if let Some(index) = self.item_ids.iter().position(|item| item == &id) {
                self.select_item(index);
            }
        }
        let layout = self
            .session
            .state()
            .collection(&self.active)
            .map(|c| c.layout)
            .unwrap_or(Layout::List);
        let style = GetWindowLongPtrW(self.controls.list, GWL_STYLE) as u32;
        let view_style = if layout == Layout::List {
            LVS_REPORT
        } else {
            LVS_ICON
        };
        SetWindowLongPtrW(
            self.controls.list,
            GWL_STYLE,
            ((style & !LVS_TYPEMASK) | view_style) as isize,
        );
        SetWindowPos(
            self.controls.list,
            0,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
        let notice = format!(
            "{} 项 · {}\r\n{}",
            self.item_ids.len(),
            self.session.root().display(),
            self.notice
        );
        SetWindowTextW(self.controls.status, wide(&notice).as_ptr());
        self.layout();
    }
    unsafe fn select_item(&self, index: usize) {
        let mut row: LVITEMW = zeroed();
        row.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
        row.state = row.stateMask;
        SendMessageW(
            self.controls.list,
            LVM_SETITEMSTATE,
            index,
            &mut row as *mut _ as isize,
        );
    }
    fn selected_item(&self) -> Option<String> {
        if self.controls.list == 0 {
            return None;
        }
        let index = unsafe {
            SendMessageW(
                self.controls.list,
                LVM_GETNEXTITEM,
                usize::MAX,
                LVNI_SELECTED as isize,
            )
        };
        if index < 0 {
            None
        } else {
            self.item_ids.get(index as usize).cloned()
        }
    }
    fn target(&self) -> Result<String, String> {
        let index = unsafe { SendMessageW(self.controls.target, CB_GETCURSEL, 0, 0) };
        self.target_ids
            .get(index.max(0) as usize)
            .cloned()
            .ok_or_else(|| "请选择目标集合".into())
    }
    fn remember_bounds(&mut self) -> Result<(), String> {
        if !self.session.writable() || unsafe { IsIconic(self.hwnd) } != 0 {
            return Ok(());
        }
        let mut r: RECT = unsafe { zeroed() };
        if unsafe { GetWindowRect(self.hwnd, &mut r) } == 0 {
            return Err("读取集合宿主位置失败".into());
        }
        let bounds = Bounds {
            x: r.left,
            y: r.top,
            width: r.right - r.left,
            height: r.bottom - r.top,
        };
        let host = self.host.clone();
        self.session.edit(|state| {
            bounds.validate()?;
            state.collection_mut(&host).ok_or("宿主不存在")?.bounds = Some(bounds);
            Ok(())
        })
    }
    fn perform(&mut self, command: i32) -> Result<String, String> {
        let active = self.active.clone();
        let host = self.host.clone();
        let name = unsafe { text(self.controls.name) };
        match command {
            CREATE => {
                let id = self.session.edit(|state| {
                    let id = state.create_collection(&name)?;
                    state.selected_host = id.clone();
                    Ok(id)
                })?;
                self.host = id.clone();
                self.active = id;
            }
            NEW_TAB => {
                self.active = self.session.edit(|state| state.create_tab(&host, &name))?;
            }
            RENAME => self.session.edit(|state| state.rename(&active, &name))?,
            RESET => {
                self.session.edit(|state| {
                    state.reset(&active)?;
                    state.collection_mut(&host).ok_or("宿主不存在")?.bounds = None;
                    Ok(())
                })?;
                let bounds = visible_bounds(Bounds::default());
                unsafe {
                    SetWindowPos(
                        self.hwnd,
                        0,
                        bounds.x,
                        bounds.y,
                        bounds.width,
                        bounds.height,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            DELETE => {
                self.session
                    .edit(|state| state.delete_collection(&active))?;
                self.host = self.session.state().selected_host.clone();
                self.active = self.session.state().active(&self.host).unwrap().id.clone();
            }
            DETACH => {
                self.session.edit(|state| {
                    state.detach_tab(&active)?;
                    state.selected_host = state.host_id(&active).unwrap().into();
                    Ok(())
                })?;
                self.host = self.session.state().host_id(&active).unwrap().into();
            }
            MERGE => {
                let target = self.target()?;
                let target_host = self
                    .session
                    .state()
                    .host_id(&target)
                    .ok_or("目标宿主不存在")?
                    .to_owned();
                self.session
                    .edit(|state| state.merge_group(&host, &target_host))?;
                self.host = target_host;
            }
            TAB_LEFT | TAB_RIGHT => {
                let index = self
                    .tab_ids
                    .iter()
                    .position(|id| id == &active)
                    .unwrap_or(0);
                let to = if command == TAB_LEFT {
                    index.saturating_sub(1)
                } else {
                    index + 1
                };
                self.session
                    .edit(|state| state.move_tab(&host, &active, to))?;
                self.host = self.session.state().host_id(&active).unwrap().into();
            }
            IMPORT => {
                let path = PathBuf::from(unsafe { text(self.controls.path) });
                let count = self.session.import(&active, &path)?;
                return Ok(format!("实际路径已验证，新增 {count} 个引用"));
            }
            SYNC => {
                let count = self.session.sync_root()?;
                return Ok(format!(
                    "完整测试目录快照已同步，新增 {count} 项；保留顺序与 dismissed"
                ));
            }
            LAYOUT | FOLD => {
                self.session.edit(|state| {
                    let c = state.collection_mut(&active).ok_or("集合不存在")?;
                    if command == LAYOUT {
                        c.layout = if c.layout == Layout::List {
                            Layout::Icons
                        } else {
                            Layout::List
                        };
                    } else {
                        c.mode = if c.mode == Mode::Expanded {
                            Mode::Collapsed
                        } else {
                            Mode::Expanded
                        };
                    }
                    Ok(())
                })?;
            }
            OPEN | MOVE | REMOVE | UP | DOWN | ARCHIVE | RESTORE | FILE_RENAME | SHORTCUT => {
                let item = self.selected_item().ok_or("先选择文件或快捷方式")?;
                match command {
                    OPEN => {
                        let path = self.session.checked_item_path(&active, &item)?;
                        let rc = unsafe {
                            ShellExecuteW(
                                self.hwnd,
                                wide("open").as_ptr(),
                                wide(path.to_str().ok_or("路径字符无效")?).as_ptr(),
                                null(),
                                null(),
                                SW_SHOWNORMAL,
                            )
                        };
                        if rc <= 32 {
                            return Err(format!("Windows Shell 打开失败：{rc}"));
                        }
                        return Ok("已由 Windows Shell 打开所选项目".into());
                    }
                    MOVE => {
                        let target = self.target()?;
                        self.session
                            .edit(|state| state.move_item(&active, &target, &item))?;
                    }
                    REMOVE => {
                        self.session
                            .edit(|state| state.remove_item(&active, &item))?;
                    }
                    UP | DOWN => {
                        let index = self
                            .session
                            .state()
                            .collection(&active)
                            .unwrap()
                            .items
                            .iter()
                            .position(|row| row.id == item)
                            .unwrap();
                        let to = if command == UP {
                            index.saturating_sub(1)
                        } else {
                            index + 1
                        };
                        self.session
                            .edit(|state| state.reorder(&active, &item, to))?;
                    }
                    ARCHIVE => self.session.archive(&active, &item)?,
                    RESTORE => self.session.restore(&active, &item)?,
                    FILE_RENAME => self.session.rename_file(&active, &item, &name)?,
                    SHORTCUT => self.session.create_shortcut(&active, &item, &name)?,
                    _ => unreachable!(),
                }
            }
            _ => return Err("未知收纳命令".into()),
        }
        Ok("操作已完成，集合与文件状态已保存".into())
    }
    unsafe fn command(&mut self, id: i32) {
        match self.perform(id) {
            Ok(notice) => {
                self.success = true;
                self.notice = notice;
            }
            Err(error) => {
                self.success = false;
                self.notice = format!("操作失败：{error}");
            }
        }
        self.refresh();
    }
}
unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let p = (*(l as *const CREATESTRUCTW)).lpCreateParams as *const RefCell<Panel>;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, p as isize);
    }
    if msg == WM_GETMINMAXINFO {
        let info = &mut *(l as *mut MINMAXINFO);
        info.ptMinTrackSize.x = 640;
        info.ptMinTrackSize.y = 440;
        return 0;
    }
    let pointer = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<Panel>;
    if pointer.is_null() {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    let Ok(mut panel) = (*pointer).try_borrow_mut() else {
        return DefWindowProcW(hwnd, msg, w, l);
    };
    match msg {
        WM_CREATE => {
            panel.hwnd = hwnd;
            match panel.create_controls() {
                Ok(()) => 0,
                Err(e) => {
                    panel.notice = e;
                    -1
                }
            }
        }
        WM_SIZE => {
            panel.layout();
            0
        }
        WM_COMMAND => {
            let id = (w & 0xffff) as i32;
            let code = (w >> 16) as u32;
            if id == SEARCH && code == EN_CHANGE {
                panel.refresh();
            } else if id == HOST && code == CBN_SELCHANGE {
                let index = SendMessageW(panel.controls.host, CB_GETCURSEL, 0, 0);
                if let Some(host) = panel.host_ids.get(index.max(0) as usize).cloned() {
                    match panel.remember_bounds() {
                        Ok(()) => {
                            panel.host = host.clone();
                            panel.active = panel.session.state().active(&host).unwrap().id.clone();
                            if panel.session.writable() {
                                if let Err(e) = panel.session.edit(|state| {
                                    state.selected_host = host;
                                    Ok(())
                                }) {
                                    panel.notice = e;
                                }
                            }
                            panel.refresh();
                            let b = visible_bounds(
                                panel
                                    .session
                                    .state()
                                    .collection(&panel.host)
                                    .and_then(|c| c.bounds)
                                    .unwrap_or_default(),
                            );
                            SetWindowPos(
                                hwnd,
                                0,
                                b.x,
                                b.y,
                                b.width,
                                b.height,
                                SWP_NOZORDER | SWP_NOACTIVATE,
                            );
                        }
                        Err(e) => {
                            panel.notice = e;
                            panel.refresh();
                        }
                    }
                }
            } else if (210..=232).contains(&id) {
                panel.command(id);
            }
            0
        }
        WM_NOTIFY => {
            let notification = &*(l as *const NMHDR);
            if notification.idFrom == TABS as usize && notification.code == TCN_SELCHANGE {
                let index = SendMessageW(panel.controls.tabs, TCM_GETCURSEL, 0, 0);
                if let Some(tab) = panel.tab_ids.get(index.max(0) as usize).cloned() {
                    let host = panel.host.clone();
                    if panel.session.writable() {
                        match panel.session.edit(|state| state.activate_tab(&host, &tab)) {
                            Ok(()) => panel.active = tab,
                            Err(e) => panel.notice = e,
                        }
                    } else {
                        panel.active = tab;
                    }
                    panel.refresh();
                }
            } else if notification.idFrom == LIST as usize && notification.code == NM_DBLCLK {
                panel.command(OPEN);
            }
            0
        }
        WM_EXITSIZEMOVE => {
            if let Err(e) = panel.remember_bounds() {
                panel.notice = e;
                panel.refresh();
            }
            0
        }
        WM_CLOSE => {
            if let Err(e) = panel.remember_bounds() {
                panel.close_error = Some(format!("关闭时位置未保存：{e}"));
            }
            // Drop the borrow before synchronous destroy notifications.
            drop(panel);
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            if panel.shown {
                PostQuitMessage(0);
            }
            0
        }
        WM_NCDESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(panel);
            DefWindowProcW(hwnd, msg, w, l)
        }
        _ => {
            // DefWindowProc can synchronously reenter WM_CLOSE/WM_DESTROY.
            // Release the RefCell borrow before delegating to Windows.
            drop(panel);
            DefWindowProcW(hwnd, msg, w, l)
        },
    }
}
unsafe fn create(panel: &RefCell<Panel>) -> Result<HWND, String> {
    let init = INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_TAB_CLASSES | ICC_LISTVIEW_CLASSES,
    };
    if InitCommonControlsEx(&init) == 0 {
        return Err("初始化标签页和列表控件失败".into());
    }
    let instance = GetModuleHandleW(null());
    let class_name = wide(CLASS);
    let class = WNDCLASSW {
        lpfnWndProc: Some(procedure),
        hInstance: instance,
        lpszClassName: class_name.as_ptr(),
        hbrBackground: (COLOR_WINDOW + 1) as isize,
        hCursor: LoadCursorW(0, IDC_ARROW),
        ..zeroed()
    };
    if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
        return Err(format!("注册收纳窗口失败：{}", GetLastError()));
    }
    let b = visible_bounds({
        let p = panel.borrow();
        p.session
            .state()
            .collection(&p.host)
            .and_then(|c| c.bounds)
            .unwrap_or_default()
    });
    let h = CreateWindowExW(
        0,
        wide(CLASS).as_ptr(),
        wide("HarborDock · 图标收纳 · 指定目录").as_ptr(),
        WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
        b.x,
        b.y,
        b.width,
        b.height,
        0,
        0,
        instance,
        (panel as *const RefCell<Panel>).cast(),
    );
    if h == 0 {
        return Err(format!(
            "创建收纳窗口失败：{}；{}",
            GetLastError(),
            panel.borrow().notice
        ));
    }
    Ok(h)
}

#[repr(C)]
struct BrowseInfo {
    owner: HWND,
    root: *const std::ffi::c_void,
    display: *mut u16,
    title: *const u16,
    flags: u32,
    callback: usize,
    parameter: isize,
    image: i32,
}
#[link(name = "shell32")]
extern "system" {
    fn SHBrowseForFolderW(info: *const BrowseInfo) -> *mut std::ffi::c_void;
    fn SHGetPathFromIDListW(id: *const std::ffi::c_void, path: *mut u16) -> i32;
}
fn pick_root() -> Result<Option<PathBuf>, String> {
    use windows::Win32::System::Com::*;
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }
        .ok()
        .map_err(|e| e.to_string())?;
    let title = wide("选择专用测试目录；收纳操作只处理此目录的项目");
    let mut display = [0u16; 260];
    let info = BrowseInfo {
        owner: 0,
        root: null(),
        display: display.as_mut_ptr(),
        title: title.as_ptr(),
        flags: 0x41,
        callback: 0,
        parameter: 0,
        image: 0,
    };
    let id = unsafe { SHBrowseForFolderW(&info) };
    let result = if id.is_null() {
        Ok(None)
    } else {
        let mut path = [0u16; 260];
        let ok = unsafe { SHGetPathFromIDListW(id, path.as_mut_ptr()) };
        unsafe {
            CoTaskMemFree(Some(id.cast()));
        }
        if ok == 0 {
            Err("请选择普通文件系统目录".into())
        } else {
            let end = path.iter().position(|c| *c == 0).unwrap_or(260);
            Ok(Some(PathBuf::from(String::from_utf16_lossy(&path[..end]))))
        }
    };
    unsafe {
        CoUninitialize();
    }
    result
}
pub fn run(root: Option<&Path>) -> Result<(), String> {
    let root = match root {
        Some(root) => root.to_owned(),
        None => match pick_root()? {
            Some(root) => root,
            None => return Ok(()),
        },
    };
    let panel = RefCell::new(Panel::new(Session::open(&root)?, true));
    let hwnd = unsafe { create(&panel)? };
    unsafe {
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        UpdateWindow(hwnd);
    }
    let mut msg: MSG = unsafe { zeroed() };
    loop {
        let result = unsafe { GetMessageW(&mut msg, 0, 0, 0) };
        if result == 0 {
            break;
        }
        if result == -1 {
            unsafe {
                DestroyWindow(hwnd);
            }
            return Err("收纳消息循环失败".into());
        }
        unsafe {
            if IsDialogMessageW(hwnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
    let close_error = panel.borrow().close_error.clone();
    match close_error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

pub fn hidden_check(root: &Path) -> Result<usize, String> {
    let foreground = unsafe { GetForegroundWindow() };
    let desktop = input_desktop()?;
    let panel = RefCell::new(Panel::new(Session::open(root)?, false));
    let hwnd = unsafe { create(&panel)? };
    let checked = (|| -> Result<usize, String> {
        if unsafe { IsWindowVisible(hwnd) } != 0 {
            return Err("隐藏 QA 窗口意外可见".into());
        }
        let (list, path, tabs, name) = {
            let p = panel.borrow();
            (
                p.controls.list,
                p.controls.path,
                p.controls.tabs,
                p.controls.name,
            )
        };
        unsafe {
            SendMessageW(hwnd, WM_COMMAND, SYNC as usize, 0);
        }
        if !panel.borrow().success {
            return Err(panel.borrow().notice.clone());
        }
        let file = root.join("native.txt");
        unsafe {
            SetWindowTextW(
                path,
                wide(file.to_str().ok_or("测试路径字符无效")?).as_ptr(),
            );
            SendMessageW(hwnd, WM_COMMAND, IMPORT as usize, 0);
        }
        let files_index = panel
            .borrow()
            .tab_ids
            .iter()
            .position(|id| id == "files")
            .ok_or("缺少文件 tab")?;
        unsafe {
            SendMessageW(tabs, TCM_SETCURSEL, files_index, 0);
            let notification = NMHDR {
                hwndFrom: tabs,
                idFrom: TABS as usize,
                code: TCN_SELCHANGE,
            };
            SendMessageW(
                hwnd,
                WM_NOTIFY,
                TABS as usize,
                &notification as *const _ as isize,
            );
        }
        if unsafe { SendMessageW(list, LVM_GETITEMCOUNT, 0, 0) } < 1 {
            return Err("真实 ListView 无项目".into());
        }
        if unsafe { GetWindowLongPtrW(list, GWL_STYLE) } as u32 & WS_VISIBLE == 0 {
            return Err("展开状态没有显示列表控件".into());
        }
        unsafe {
            panel.borrow().select_item(0);
            SendMessageW(hwnd, WM_COMMAND, ARCHIVE as usize, 0);
        }
        if !panel.borrow().success || file.exists() {
            return Err(format!("原生归档失败：{}", panel.borrow().notice));
        }
        unsafe {
            SendMessageW(hwnd, WM_COMMAND, RESTORE as usize, 0);
        }
        if !panel.borrow().success || !file.exists() {
            return Err("原生还原失败".into());
        }
        if std::fs::read(&file).map_err(|e| e.to_string())? != b"owned native fixture\n" {
            return Err("原生归档还原后文件字节改变".into());
        }
        unsafe {
            SetWindowTextW(name, wide("原生标签页").as_ptr());
            SendMessageW(hwnd, WM_COMMAND, NEW_TAB as usize, 0);
        }
        if !panel.borrow().success || unsafe { SendMessageW(tabs, TCM_GETITEMCOUNT, 0, 0) } != 3 {
            return Err("原生新标签页失败".into());
        }
        unsafe {
            SendMessageW(hwnd, WM_COMMAND, LAYOUT as usize, 0);
        }
        if unsafe { GetWindowLongPtrW(list, GWL_STYLE) } as u32 & LVS_TYPEMASK != LVS_REPORT {
            return Err("原生列表布局切换失败".into());
        }
        unsafe {
            SendMessageW(hwnd, WM_COMMAND, FOLD as usize, 0);
        }
        if unsafe { GetWindowLongPtrW(list, GWL_STYLE) } as u32 & WS_VISIBLE != 0 {
            return Err("折叠未隐藏列表".into());
        }
        if unsafe { GetForegroundWindow() } != foreground {
            return Err("隐藏 QA 改变前台窗口".into());
        }
        if input_desktop()? != desktop {
            return Err("隐藏 QA 改变输入桌面".into());
        }
        unsafe {
            SendMessageW(hwnd, WM_CLOSE, 0, 0);
        }
        if let Some(error) = panel.borrow().close_error.clone() {
            return Err(error);
        }
        Ok(10)
    })();
    // QA 不依赖用户关闭；所有失败路径也销毁自己的 HWND。
    unsafe {
        if IsWindow(hwnd) != 0 {
            DestroyWindow(hwnd);
        }
    }
    if unsafe { IsWindow(hwnd) } != 0 {
        return Err("QA 窗口清理失败".into());
    }
    if unsafe { GetForegroundWindow() } != foreground || input_desktop()? != desktop {
        return Err("退出清理后前台或输入桌面改变".into());
    }
    checked
}

fn input_desktop() -> Result<String, String> {
    use windows_sys::Win32::System::StationsAndDesktops::*;
    unsafe {
        let desktop = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
        if desktop == 0 {
            return Err(format!("打开输入桌面身份失败：{}", GetLastError()));
        }
        let mut name = [0u16; 512];
        let mut needed = 0;
        let result = GetUserObjectInformationW(
            desktop,
            UOI_NAME,
            name.as_mut_ptr().cast(),
            (name.len() * 2) as u32,
            &mut needed,
        );
        let error = GetLastError();
        CloseDesktop(desktop);
        if result == 0 {
            return Err(format!("读取输入桌面身份失败：{error}"));
        }
        let end = name.iter().position(|c| *c == 0).unwrap_or(name.len());
        Ok(String::from_utf16_lossy(&name[..end]))
    }
}

fn visible_bounds(mut bounds: Bounds) -> Bounds {
    unsafe {
        let rect = RECT {
            left: bounds.x,
            top: bounds.y,
            right: bounds.x + bounds.width,
            bottom: bounds.y + bounds.height,
        };
        let monitor = MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) != 0 {
            let work = info.rcWork;
            bounds.width = bounds.width.min((work.right - work.left).max(640));
            bounds.height = bounds.height.min((work.bottom - work.top).max(440));
            bounds.x = bounds
                .x
                .clamp(work.left, (work.right - bounds.width).max(work.left));
            bounds.y = bounds
                .y
                .clamp(work.top, (work.bottom - bounds.height).max(work.top));
        }
    }
    bounds
}
