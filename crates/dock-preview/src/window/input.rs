//! Input capture, popup choices, and dispatch. All modal Win32 calls run outside a Ui borrow.
mod selection;
use super::*;
use crate::actions::{self, Action};
use harbor_dock_pins::{gesture::End, Key};
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Target {
    Item(usize),
    Button(u32),
    Favorite(Option<usize>, u64),
    Card(crate::scene::smooth::Choice),
}
pub(super) unsafe fn target(h: HWND, horizontal: i32, vertical: i32) -> Option<Target> {
    let viewport = view(h);
    let (x, y) = viewport.pos(horizontal, vertical);
    if (277.0..313.0).contains(&y) {
        BUTTONS
            .iter()
            .find(|(l, r, _, _)| x >= *l as f32 && x < *r as f32)
            .map(|b| Target::Button(b.2))
    } else {
        with(|ui| {
            ui.scene.card_at(viewport, horizontal, vertical).map(Target::Card)
                .or_else(|| ui.scene.smooth_hit(x, y).map(|zone| smooth::target(zone, ui.scene.pin_revision)))
                .or_else(|| ui.scene.hit(x, y).map(Target::Item))
        }).flatten()
    }
}
pub(super) unsafe fn down(h: HWND, l: LPARAM) {
    super::window_preview::hide();
    super::hover_label::hide();
    // A new press replaces a lost/incomplete press. Never carry an old
    // item's gesture over to a toolbar button or an empty patch of window.
    if pin_ui::cancel(h) && GetCapture() == h {
        ReleaseCapture();
    }
    let t = target(h, l as i16 as i32, (l >> 16) as i16 as i32);
    with(|u| u.pressed = t);
    if let Some(Target::Item(id)) = t {
        if with(|u| u.scene.set_pressed(Some(id))) == Some(true) {
            animate(h);
        }
        pin_ui::arm(h, id, l);
    }
    if t.is_some() {
        SetCapture(h);
    }
}
pub(super) unsafe fn up(h: HWND, l: LPARAM) {
    let hit = target(h, l as i16 as i32, (l >> 16) as i16 as i32);
    let down = with(|u| {
        u.scene.set_pressed(None);
        u.pressed.take()
    })
    .flatten();
    let result = pin_ui::finish(
        h,
        l,
        match hit {
            Some(Target::Item(id)) => Some(id),
            _ => None,
        },
    );
    if GetCapture() == h {
        ReleaseCapture();
    }
    if !matches!(down, Some(Target::Card(_) | Target::Button(smooth::ACTIVITY))) {
        smooth::card::close(h);
    }
    match result {
        pin_ui::FinishOutcome::MoveRunning { key, at } => {
            pin_ui::apply_running_move(h, &key, at);
        }
        pin_ui::FinishOutcome::PinRunning { path, at } => {
            pin_ui::apply_pin_running(h, &path, at);
        }
        pin_ui::FinishOutcome::RemovePinned(key) => {
            pin_ui::apply_remove(h, key);
        }
        pin_ui::FinishOutcome::RunningCancelled => {
            refresh(h);
            animate(h);
        }
        pin_ui::FinishOutcome::Pinned(End::Move { key, to }) => pin_ui::apply_move(h, key, to),
        pin_ui::FinishOutcome::Pinned(End::Click(k)) => {
            if let Some(id) = with(|u| u.scene.handle(k)).flatten() {
                click_item(h, id);
            }
        }
        pin_ui::FinishOutcome::Pinned(End::Cancel) => {
            if let Some(Target::Card(choice)) = down {
                if down == hit {
                    smooth::card::activate(h, choice);
                }
                return;
            }
            if let Some(Target::Favorite(index, revision)) = down {
                if down == hit {
                    smooth::pins::activate(h, index, revision, false);
                }
                return;
            }
            if let (Some(Target::Button(a)), Some(Target::Button(b))) = (down, hit) {
                if a == b {
                    command(h, a);
                    return;
                }
            }
            if let (Some(Target::Item(a)), Some(Target::Item(b))) = (down, hit) {
                if a == b
                    && with(|u| {
                        u.scene.is_recent(a)
                            || u.scene.running_hwnd(a).is_some()
                            || u.scene.is_tray(a)
                            || u.scene.is_trash(a)
                    }) == Some(true)
                {
                    click_item(h, a);
                    return;
                }
            }
            if down.is_some() {
                refresh(h);
                animate(h);
            }
        }
    }
}
unsafe fn click_item(dock: HWND, slot: usize) {
    with(|ui| {
        ui.suppress_app_double_click = ui.scene.is_recent(slot) || ui.scene.running_target(slot).is_some();
    });
    activate(dock, slot);
}

pub(super) unsafe fn activate(h: HWND, i: usize) {
    feedback::launch(h, i);
    if with(|u| u.scene.is_trash(i)).unwrap_or(false) {
        crate::actions::open_recycle_bin();
        return;
    }
    if with(|u| u.scene.is_tray(i)).unwrap_or(false) {
        let r = anchor(h, i);
        let _ = crate::actions::open_tray_popup_in_process(r);
        return;
    }
    if let Some(root) = folder_stack::path(i) {
        folder_stack::activate(h, i, &root, false);
        return;
    }
    if with(|ui| ui.scene.is_recent(i)) == Some(true) {
        let next = with(|ui| {
            if ui.action_log.is_some() { return None; }
            let item = ui.recent.begin_launch(ui.scene.app_path(i)?)?;
            Some((item.app.exe_path.clone(), item.target.map(|target| (target.hwnd, target.pid))))
        }).flatten();
        if let Some((path, target)) = next {
            let result = harbor_studio::apps::open_recent(h, path, target);
            if let Err(error) = result {
                MessageBoxW(h, wide(&error).as_ptr(), wide("HarborDock").as_ptr(), MB_OK | MB_ICONWARNING);
            }
            super::sync_running_apps(h);
        }
        return;
    }
    if let Some(target) = with(|ui| ui.scene.running_target(i)).flatten() {
        if let Err(error) = crate::running_apps::activate_or_toggle(target) {
            if !target.is_current() {
                super::sync_running_apps(h);
                return;
            }
            with(|ui| ui.notice = Some(error));
            refresh(h);
        }
        return;
    }
    let local = with(|u| u.scene.key(i)).flatten().and_then(|k| {
        if let Key::App(id) = k {
            Some(Action::Pinned(id))
        } else {
            None
        }
    });
    if let Some(a) = local.or_else(|| actions::primary(i)) {
        dispatch(h, i, a);
    }
}
unsafe fn anchor(h: HWND, i: usize) -> Option<harbor_control_center::Bounds> {
    let rc = item_screen_rect(h, i)?;
    Some(harbor_control_center::Bounds {
        left: rc.left,
        top: rc.top,
        right: rc.right,
        bottom: rc.bottom,
    })
}
pub(super) unsafe fn item_screen_rect(h: HWND, i: usize) -> Option<RECT> {
    let r = with(|ui| ui.scene.slots.get(i).copied()).flatten()?;
    screen_rect(h, r)
}
pub(super) unsafe fn screen_rect(h: HWND, r: harbor_dock_core::Rect) -> Option<RECT> {
    let v = view(h);
    let r = v.rect(r.x, r.y, r.x + r.width, r.y + r.height);
    let mut a = POINT {
        x: r.left,
        y: r.top,
    };
    let mut b = POINT {
        x: r.right,
        y: r.bottom,
    };
    if ClientToScreen(h, &mut a) == 0 || ClientToScreen(h, &mut b) == 0 {
        return None;
    }
    Some(RECT {
        left: a.x,
        top: a.y,
        right: b.x,
        bottom: b.y,
    })
}
pub(super) unsafe fn dispatch(h: HWND, i: usize, a: Action) {
    let fake = with(|u| {
        u.selected = Some(i);
        u.notice = None;
        if let Some(log) = &mut u.action_log {
            log.push(a);
            true
        } else {
            false
        }
    })
    .unwrap_or(true);
    refresh(h);
    if fake {
        return;
    }
    let r = anchor(h, i);
    if a == Action::Appearance {
        if let Err(e) = actions::execute(h, Action::Settings, None, None) {
            with(|u| u.notice = Some(e));
            refresh(h);
        }
        return;
    }
    let program = if let Action::Pinned(id) = a {
        with(|u| u.layout.program(Key::App(id)).cloned()).flatten()
    } else {
        None
    };
    if let Err(e) = actions::execute(h, a, r, program.as_ref()) {
        with(|u| u.notice = Some(e));
        refresh(h);
    }
}
unsafe fn build_material_submenu(h: HWND) -> Vec<modern_menu::Entry> {
    use modern_menu::{Entry, Icon};
    let src = GetSubMenu(edge_host::menu(h), 0);
    let opt = GetSubMenu(edge_host::menu(h), 1);
    let is_checked = |menu: HMENU, id: u32| (GetMenuState(menu, id, MF_BYCOMMAND) & MF_CHECKED) != 0;
    let mut items = vec![
        Entry::checked(101, "透明玻璃", Icon::Layers, is_checked(src, 101)),
        Entry::checked(102, "磨砂玻璃", Icon::Layers, is_checked(src, 102)),
        Entry::checked(103, "液态玻璃", Icon::Layers, is_checked(src, 103)),
        Entry::checked(104, "实心纯色", Icon::Layers, is_checked(src, 104)),
        Entry::Separator,
    ];
    if GetMenuState(opt, 110, MF_BYCOMMAND) & (MF_GRAYED | MF_DISABLED) == 0 {
        items.push(Entry::checked(110, "显示图标倒影", Icon::Spark, is_checked(opt, 110)));
    }
    items.push(Entry::checked(111, "减少动态效果", Icon::Spark, is_checked(opt, 111)));
    if let Some(app_items) = with(|u| appearance_pref::menu_items(&u.appearance)) {
        if !app_items.is_empty() {
            items.push(Entry::Separator);
            for (id, label, flags) in app_items {
                items.push(Entry::Action {
                    id,
                    label,
                    icon: Icon::Spark,
                    checked: (flags & MF_CHECKED) != 0,
                    danger: false,
                    enabled: (flags & (MF_GRAYED | MF_DISABLED)) == 0,
                });
            }
        }
    }
    items
}

unsafe fn build_edge_submenu() -> Vec<modern_menu::Entry> {
    use modern_menu::{Entry, Icon};
    let active_edge = edge_host::current_edge();
    vec![
        Entry::checked(
            121,
            "底部停靠",
            Icon::Edge,
            active_edge == harbor_dock_core::reflection::Edge::Bottom,
        ),
        Entry::checked(
            122,
            "顶部停靠",
            Icon::Edge,
            active_edge == harbor_dock_core::reflection::Edge::Top,
        ),
        Entry::checked(
            123,
            "左侧停靠",
            Icon::Edge,
            active_edge == harbor_dock_core::reflection::Edge::Left,
        ),
        Entry::checked(
            124,
            "右侧停靠",
            Icon::Edge,
            active_edge == harbor_dock_core::reflection::Edge::Right,
        ),
    ]
}

unsafe fn build_theme_submenu() -> Vec<modern_menu::Entry> {
    use modern_menu::{Entry, Icon};
    let Some(items) = with(|u| u.theme.items()) else {
        return Vec::new();
    };
    items
        .into_iter()
        .map(|(id, label, flags)| Entry::Action {
            id,
            label,
            icon: Icon::Palette,
            checked: (flags & MF_CHECKED) != 0,
            danger: false,
            enabled: (flags & (MF_GRAYED | MF_DISABLED)) == 0,
        })
        .collect()
}

unsafe fn build_style_submenu() -> Vec<modern_menu::Entry> {
    use modern_menu::{Entry, Icon};
    let style = with(|ui| ui.scene.style()).unwrap_or_default();
    vec![
        Entry::checked(188, "macOS 经典风格（状态栏 + Dock）", Icon::Spark, style == DockStyle::Classic),
        Entry::checked(187, "海港融合风格（灵动岛 + Dock）", Icon::Layers, style == DockStyle::Fusion),
        Entry::checked(smooth::STYLE, "Smooth 分区（搜索 + 应用 + 活动）", Icon::Edge, style == DockStyle::Smooth),
    ]
}

fn sizing_actions() -> Vec<modern_menu::Entry> {
    use harbor_studio::bridge::{EDIT_DOCK_PLATE, EDIT_DOCK_SCALE};
    use modern_menu::{Entry, Icon};
    let Some(language) = with(|ui| ui.prefs.language) else { return Vec::new() };
    vec![
        Entry::action(EDIT_DOCK_SCALE as u32, tr(language, "调整整体大小", "調整整體大小", "Resize Dock"), Icon::Edge),
        Entry::action(EDIT_DOCK_PLATE as u32, tr(language, "单独调底板", "單獨調底板", "Resize background"), Icon::Layers),
    ]
}

unsafe fn build_dock_quick_submenu(h: HWND) -> Vec<modern_menu::Entry> {
    use modern_menu::{Entry, Icon};
    let src = GetSubMenu(edge_host::menu(h), 0);
    let is_checked = |id: u32| (GetMenuState(src, id, MF_BYCOMMAND) & MF_CHECKED) != 0;
    let style = with(|ui| ui.scene.style()).unwrap_or_default();
    let mut items = vec![
        Entry::action(169, "打开 HarborDock 主控台", Icon::Settings),
        Entry::Separator,
        Entry::checked(188, "macOS 经典风格", Icon::Spark, style == DockStyle::Classic),
        Entry::checked(187, "海港融合风格", Icon::Layers, style == DockStyle::Fusion),
        Entry::checked(smooth::STYLE, "Smooth 分区", Icon::Edge, style == DockStyle::Smooth),
        Entry::Separator,
        Entry::checked(103, "液态玻璃材质", Icon::Layers, is_checked(103)),
        Entry::checked(102, "磨砂玻璃材质", Icon::Layers, is_checked(102)),
        Entry::checked(101, "透明玻璃材质", Icon::Layers, is_checked(101)),
        Entry::checked(104, "实心纯色材质", Icon::Layers, is_checked(104)),
        Entry::Separator,
    ];
    if edge_host::active() {
        items.extend(sizing_actions());
        items.push(Entry::checked(
            183,
            "始终置顶显示",
            Icon::Topmost,
            edge_host::is_topmost(),
        ));
        let (label, flags) = with(|u| startup_pref::menu_item(&u.startup))
            .unwrap_or_else(|| ("下次启动时贴边".into(), 0));
        items.push(Entry::Action {
            id: 114,
            label,
            icon: Icon::Edge,
            checked: (flags & MF_CHECKED) != 0,
            danger: false,
            enabled: (flags & (MF_GRAYED | MF_DISABLED)) == 0,
        });
        items.push(Entry::Separator);
        items.push(Entry::danger(140, "退出 HarborDock", Icon::Power));
    } else {
        items.push(Entry::action(113, "切换为贴边 Dock", Icon::Edge));
    }
    items
}

fn pin_menu_entry() -> modern_menu::Entry {
    use modern_menu::{Entry, Icon};
    let language = folder_stack::language();
    if let Some((count, limit)) = with(|ui| {
        ui.pin_limit_reached().then_some((ui.layout.pin_count(), ui.pin_limit))
    }).flatten() {
        let label = tr(language, "固定已满", "固定已滿", "Pin limit");
        let settings = tr(language, "固定设置", "固定設定", "Settings");
        Entry::action(227, format!("{label} {count}/{limit} · {settings}…"), Icon::Settings)
    } else {
        Entry::action(218, tr(language, "固定到 Dock", "固定到 Dock", "Pin to Dock"), Icon::Pin)
    }
}

unsafe fn popup(h: HWND, i: usize, pt: POINT) {
    use modern_menu::{Entry, Icon};
    update_menu(h);
    let mut entries = Vec::new();
    let windows = selection::WindowList::capture(i);

    match i {
        1 => {
            entries.push(Entry::Header("HarborDock 栏设置".into()));
            entries.push(Entry::action(169, "打开主控台 Studio", Icon::Settings));
            entries.push(Entry::Separator);
            entries.push(Entry::submenu(
                "桌面风格",
                Icon::Spark,
                build_style_submenu(),
            ));
            entries.push(Entry::submenu(
                "材质与效果",
                Icon::Layers,
                build_material_submenu(h),
            ));
            entries.push(Entry::submenu(
                "停靠位置",
                Icon::Edge,
                build_edge_submenu(),
            ));
            if edge_host::active() {
                entries.extend(sizing_actions());
            }
            let themes = build_theme_submenu();
            if !themes.is_empty() {
                entries.push(Entry::submenu("配色主题", Icon::Palette, themes));
            }
            entries.push(Entry::Separator);
            if edge_host::active() {
                entries.push(Entry::checked(
                    183,
                    "始终置顶（暂停自动收起）",
                    Icon::Topmost,
                    edge_host::is_topmost(),
                ));
                let (label, flags) = with(|u| startup_pref::menu_item(&u.startup))
                    .unwrap_or_else(|| ("下次启动时贴边".into(), 0));
                entries.push(Entry::Action {
                    id: 114,
                    label,
                    icon: Icon::Edge,
                    checked: (flags & MF_CHECKED) != 0,
                    danger: false,
                    enabled: (flags & (MF_GRAYED | MF_DISABLED)) == 0,
                });
                entries.push(Entry::Separator);
                entries.push(Entry::danger(140, "退出 HarborDock", Icon::Power));
            } else {
                entries.push(Entry::action(113, "切换为贴边 Dock", Icon::Edge));
            }
        }
        2 => {
            let profile = crate::edge::current_label().unwrap_or_else(|e| e);
            entries.push(Entry::Header(format!("Edge · {profile}")));
            entries.push(Entry::action(201, "新建窗口", Icon::Open));
            entries.push(Entry::action(202, "新建 InPrivate 窗口", Icon::Spark));
            entries.push(Entry::Separator);
            entries.push(Entry::action(216, "最近和常用文档", Icon::Folder));
            entries.push(Entry::action(217, "最近关闭的标签页", Icon::Layers));
            entries.push(Entry::action(203, "恢复默认配置", Icon::Settings));
            entries.push(Entry::Separator);
            entries.push(Entry::submenu(
                "Dock 快捷设置",
                Icon::Settings,
                build_dock_quick_submenu(h),
            ));
        }
        7.. => {
            if with(|u| u.scene.is_tray(i)).unwrap_or(false) {
                entries.push(Entry::Header("Windows 后台托盘".into()));
                entries.push(Entry::action(193, "展开后台运行程序", Icon::Open));
                entries.push(Entry::action(152, "打开快捷控制中心", Icon::Layers));
                entries.push(Entry::Separator);
                entries.push(Entry::submenu(
                    "Dock 快捷设置",
                    Icon::Settings,
                    build_dock_quick_submenu(h),
                ));
            } else if with(|u| u.scene.is_trash(i)).unwrap_or(false) {
                let language = folder_stack::language();
                let count = with(|u| u.scene.trash_count).unwrap_or(0);
                entries.push(Entry::Header(with(|ui| ui.scene.name(i).to_owned()).unwrap_or_default()));
                entries.push(Entry::action(221, tr(language, "打开回收站", "開啟資源回收筒", "Open Recycle Bin"), Icon::Open));
                entries.push(Entry::Action {
                    id: 222,
                    label: tr(language, "清空回收站…", "清空資源回收筒…", "Empty Recycle Bin…").into(),
                    icon: Icon::Danger,
                    checked: false,
                    danger: true,
                    enabled: count > 0 && !harbor_app_preferences::trial::active(),
                });
                entries.push(Entry::Separator);
                entries.push(Entry::submenu(
                    "Dock 快捷设置",
                    Icon::Settings,
                    build_dock_quick_submenu(h),
                ));
            } else if folder_stack::path(i).is_some() {
                let language = folder_stack::language();
                entries.push(Entry::Header(with(|ui| ui.scene.name(i).to_owned()).unwrap_or_default()));
                entries.push(Entry::action(201, tr(language, "展开堆栈", "展開堆疊", "Browse stack"), Icon::Layers));
                entries.push(Entry::action(223, tr(language, "在资源管理器中打开", "在檔案總管中開啟", "Open in Explorer"), Icon::Folder));
                entries.push(Entry::Separator);
                entries.push(Entry::danger(204, tr(language, "从 Dock 移除", "從 Dock 移除", "Remove from Dock"), Icon::Danger));
            } else if with(|ui| ui.scene.is_recent(i)) == Some(true) {
                let language = with(|ui| ui.prefs.language).unwrap_or(harbor_app_preferences::Language::SimplifiedChinese);
                let title = with(|ui| ui.scene.name(i).to_owned()).unwrap_or_default();
                entries.push(Entry::Header(format!("{} · {title}", tr(language, "最近使用", "最近使用", "Recent"))));
                entries.push(Entry::action(201, tr(language, "再次打开", "再次開啟", "Reopen"), Icon::Open));
                entries.push(pin_menu_entry());
                entries.push(Entry::action(220, tr(language, "打开所在位置", "開啟所在位置", "Show in Explorer"), Icon::Folder));
                entries.push(Entry::Separator);
                entries.push(Entry::action(224, tr(language, "从最近应用移除", "從最近使用移除", "Remove from recents"), Icon::Layers));
                entries.push(Entry::danger(225, tr(language, "清空最近应用", "清除最近使用", "Clear recent apps"), Icon::Danger));
            } else if with(|u| u.scene.running_hwnd(i).is_some()).unwrap_or(false) {
                let title = with(|u| u.scene.name(i).to_owned()).unwrap_or_default();
                entries.push(Entry::Header(format!("{title} · 运行中")));
                if windows.is_none() {
                    entries.push(Entry::action(201, "切换到窗口", Icon::Open));
                }
                entries.push(pin_menu_entry());
                if with(|u| u.scene.app_path(i).is_some()).unwrap_or(false) {
                    entries.push(Entry::action(220, "打开所在位置", Icon::Folder));
                }
                entries.push(Entry::Separator);
                entries.push(Entry::danger(219, "关闭窗口", Icon::Danger));
                entries.push(Entry::Separator);
                entries.push(Entry::submenu(
                    "Dock 快捷设置",
                    Icon::Settings,
                    build_dock_quick_submenu(h),
                ));
            } else {
                let Some(title) = with(|u| u.scene.name(i).to_owned()) else {
                    return;
                };
                entries.push(Entry::Header(title));
                entries.push(Entry::action(201, "打开应用", Icon::Open));
                entries.push(Entry::action(220, "打开所在位置", Icon::Folder));
                let browser = with(|u| u.scene.key(i).and_then(|k| u.layout.program(k).cloned()))
                    .flatten()
                    .is_some_and(|p| {
                        harbor_browser_pin::sessions::Browser::of(p.executable()).is_ok()
                    });
                if browser {
                    entries.push(Entry::action(217, "最近关闭的标签页", Icon::Layers));
                }
                entries.push(Entry::Separator);
                entries.push(Entry::danger(204, tr(folder_stack::language(), "取消固定", "取消固定", "Unpin from Dock"), Icon::Pin));
                entries.push(Entry::Separator);
                entries.push(Entry::submenu(
                    "Dock 快捷设置",
                    Icon::Settings,
                    build_dock_quick_submenu(h),
                ));
            }
        }
        _ => {
            let (header, primary) = match i {
                0 => ("开始菜单", "打开 Windows 开始菜单"),
                3 => ("本地音乐", "打开音乐播放器"),
                5 => ("启动台", "打开应用启动台"),
                6 => ("控制中心", "打开控制中心"),
                _ => return,
            };
            entries.push(Entry::Header(header.into()));
            entries.push(Entry::action(201, primary, Icon::Open));
            if i == 3 {
                entries.push(Entry::action(207, "打开音乐文件夹", Icon::Folder));
            }
            if i == 5 {
                entries.push(Entry::action(206, "打开系统应用文件夹", Icon::Folder));
            }
            if i == 6 {
                let language = harbor_app_preferences::load_from_env().language;
                let glass_widgets = super::modern_menu::widget_entries(language);
                let mut desktop_tools = Vec::new();
                for &(id, label, action) in actions::PANELS {
                    if action == Action::Center || actions::widget_kind(action).is_some() {
                        continue;
                    }
                    desktop_tools.push(Entry::action(id, label, Icon::Spark));
                }
                if !glass_widgets.is_empty() {
                    let label = harbor_app_preferences::tr(language, "桌面玻璃小组件", "桌面玻璃小工具", "Glass Widgets");
                    entries.push(Entry::submenu(label, Icon::Layers, glass_widgets));
                }
                if !desktop_tools.is_empty() {
                    entries.push(Entry::submenu("桌面美化与工具", Icon::Spark, desktop_tools));
                }
            }
            entries.push(Entry::Separator);
            entries.push(Entry::submenu(
                "Dock 快捷设置",
                Icon::Settings,
                build_dock_quick_submenu(h),
            ));
        }
    }

    if let Some(list) = &windows {
        entries.insert(1, list.entry());
    }
    let menu_anchor = if edge_host::active() {
        if let Some(icon_rc) = anchor(h, i) {
            match edge_host::current_edge() {
                harbor_dock_core::reflection::Edge::Bottom => POINT {
                    x: (icon_rc.left + icon_rc.right) / 2,
                    y: icon_rc.top - 4,
                },
                harbor_dock_core::reflection::Edge::Top => POINT {
                    x: (icon_rc.left + icon_rc.right) / 2,
                    y: icon_rc.bottom + 4,
                },
                _ => pt,
            }
        } else {
            pt
        }
    } else {
        pt
    };
    let id = modern_menu::show(h, menu_anchor, entries);
    if id == selection::CHOOSE {
        if let Some(target) = windows.and_then(|list| list.select(h, menu_anchor)) {
            crate::running_apps::focus_window(target);
        }
    } else {
        choice(h, i, id);
    }
}
pub(super) unsafe fn choice(h: HWND, i: usize, id: u32) {
    if matches!(id as usize, harbor_studio::bridge::EDIT_DOCK_PLATE | harbor_studio::bridge::EDIT_DOCK_SCALE) {
        return command(h, id);
    }
    match (i, id) {
        (
            _,
            113
                | 121..=124
                | 140
                | 183
                | 186..=190
                | 193
                | theme_pref::DARK
                | theme_pref::LIGHT
                | theme_pref::ORIGINAL,
        ) => command(h, id),
        (_, 114 | appearance_pref::SAVE | appearance_pref::CLEAR) => command(h, id),
        (6, id) if actions::panel(id).is_some() => command(h, id),
        (5, 206) => dispatch(h, i, Action::SystemApps),
        (3, 207) => dispatch(h, i, Action::MusicFolder),
        (_, 101..=104 | 110..=112 | 169) => command(h, id),
        (_, 201) => activate(h, i),
        (6, 205) => dispatch(h, i, Action::Weather),
        (7.., 220) => {
            let path = with(|u| {
                u.scene.app_path(i).cloned().or_else(|| {
                    u.scene
                        .key(i)
                        .and_then(|k| u.layout.program(k))
                        .map(|p| p.executable().to_path_buf())
                })
            })
            .flatten();
            if let Some(p) = path {
                use std::os::windows::process::CommandExt;
                let arg = format!("/select,\"{}\"", p.display());
                let _ = std::process::Command::new("explorer.exe")
                    .raw_arg(arg)
                    .spawn();
            }
        }
        (7.., 221) => {
            crate::actions::open_recycle_bin();
        }
        (7.., 222) if with(|ui| ui.action_log.is_none() && ui.scene.is_trash(i)) == Some(true) => {
            crate::actions::empty_recycle_bin_async(h);
        }
        (7.., 223) => {
            if let Some(root) = folder_stack::path(i) {
                folder_stack::activate(h, i, &root, true);
            }
        }
        (7.., 224 | 225) => {
            with(|ui| {
                if ui.scene.is_recent(i) {
                    let path = ui.scene.app_path(i).filter(|_| id == 224);
                    ui.recent.forget(path.map(|file| file.as_path()));
                }
            });
            super::sync_running_apps(h);
        }
        (7.., 227) => {
            let _ = actions::open_studio_page_in_process("dock-behavior");
        }
        (7.., 218) => {
            if let Some(path) = with(|u| u.scene.app_path(i).cloned()).flatten() {
                let at = with(|u| {
                    u.layout
                        .position(Key::Builtin(harbor_dock_pins::Builtin::Divider))
                        .unwrap_or(4)
                })
                .unwrap_or(4);
                let msg = pin_ui::pin(h, &path, at).unwrap_or_else(|e| e);
                with(|u| u.notice = Some(msg));
                refresh(h);
            }
        }
        (7.., 219) => {
            if let Some(target) = with(|ui| ui.scene.running_target(i)).flatten() {
                if target.is_current() {
                    crate::running_apps::close_window(target.hwnd);
                }
            }
        }
        (7.., 204) => {
            if let Some(k) = with(|u| u.scene.key(i)).flatten() {
                let note = pin_ui::remove(h, k).unwrap_or_else(|e| e);
                with(|u| u.notice = Some(note));
                refresh(h);
            }
        }
        (2, 202) => dispatch(h, 2, Action::Edge(true)),
        (2, 214) => dispatch(h, 2, Action::EdgeHistory),
        (2, 216) => dispatch(h, 2, Action::EdgeDocuments),
        (_, 217) => {
            let binding = if i == 2 { crate::browser::edge_binding() } else {
                with(|u| u.scene.key(i).and_then(|k| u.layout.program(k).cloned())).flatten()
                    .ok_or_else(|| "固定项已改变".to_owned()).and_then(|p| crate::browser::for_program(&p))
            };
            let notice = binding.and_then(crate::browser::launch)
                .map(|_| "已打开此配置的最近关闭窗口".to_owned()).unwrap_or_else(|e| e);
            with(|u| u.notice = Some(notice)); refresh(h);
        }
        (2, 203) => {
            let msg = crate::edge::reset()
                .map(|_| "已恢复默认 Edge 配置".to_string())
                .unwrap_or_else(|e| e);
            with(|u| u.notice = Some(msg));
            refresh(h);
        }
        _ => {}
    }
}
pub(super) unsafe fn context(h: HWND, l: LPARAM) {
    super::window_preview::hide();
    super::hover_label::hide();
    if l != -1 {
        let mut cursor = POINT { x: l as i16 as i32, y: (l >> 16) as i16 as i32 };
        if ScreenToClient(h, &mut cursor) != 0 {
            match target(h, cursor.x, cursor.y) {
                Some(Target::Favorite(index, revision)) => {
                    smooth::pins::activate(h, index, revision, true);
                    return;
                }
                Some(Target::Card(_) | Target::Button(smooth::ACTIVITY)) => {
                    smooth::card::close(h);
                    smooth::popup(h, smooth::ACTIVITY);
                    return;
                }
                _ => {}
            }
        }
        super::sync_running_apps(h);
    }
    let (i, pt) = if l == -1 {
        let Some(i) = with(|u| {
            u.selected
                .or(u.scene.hot)
                .or_else(|| u.edge.as_ref().map(|_| 1))
        })
        .flatten() else {
            return;
        };
        let Some(r) = anchor(h, i) else { return };
        (
            i,
            POINT {
                x: r.left,
                y: r.bottom,
            },
        )
    } else {
        let pt = POINT {
            x: l as i16 as i32,
            y: (l >> 16) as i16 as i32,
        };
        let mut p = pt;
        if ScreenToClient(h, &mut p) == 0 {
            return;
        }
        let i = match target(h, p.x, p.y) {
            Some(Target::Item(i)) => i,
            _ if edge_host::active() => 1,
            _ => return,
        };
        (i, pt)
    };
    with(|u| u.selected = Some(i));
    refresh(h);
    popup(h, i, pt);
}
pub(super) unsafe fn drop_file(h: HWND, w: WPARAM) {
    window_preview::hide();
    hover_label::hide();
    match actions::drop_paths(w as isize) {
        Ok((point, files)) => {
            file_drop::apply(h, point, &files);
        }
        Err(message) => {
            with(|ui| ui.notice = Some(message));
            refresh(h);
        }
    }
}
