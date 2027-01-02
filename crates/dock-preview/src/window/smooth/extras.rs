use super::*;
use crate::running_apps::WindowTarget;
use harbor_dock_pins::{Builtin, Key, Program};
use std::path::PathBuf;
use windows_sys::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW,
};

pub(super) const APPS: u32 = 8204;
pub(super) const CLOCK: u32 = 8205;
pub(super) const WEATHER: u32 = 8206;
pub(super) const RESOURCES: u32 = 8207;
pub(super) const WALLPAPER: u32 = 8208;
pub(super) const DESKTOPS: u32 = 8209;
pub(super) const MORE: u32 = 8210;

const PAGE_SIZE: usize = 8;
const PREVIOUS_PAGE: u32 = u32::MAX - 1;
const NEXT_PAGE: u32 = u32::MAX;
const TASK_VIEW: &str = "shell:::{3080F90E-D7AD-11D9-BD98-0000947B0257}";

pub(super) fn button(zone: Zone) -> u32 {
    match zone {
        Zone::Apps => APPS,
        Zone::Clock => CLOCK,
        Zone::Weather => WEATHER,
        Zone::Resources => RESOURCES,
        Zone::Wallpaper => WALLPAPER,
        Zone::Desktops => DESKTOPS,
        Zone::More => MORE,
        _ => 0,
    }
}

pub(super) fn hint(zone: Zone, language: Language) -> Option<String> {
    Some(match zone {
        Zone::Apps => tr(language, "应用 · 固定、运行与最近使用", "應用程式 · 固定、執行中與最近使用", "Apps · Pinned, running & recent"),
        Zone::Clock => tr(language, "时钟与倒计时", "時鐘與倒數計時", "Clock & timer"),
        Zone::Weather => tr(language, "天气与地点", "天氣與地點", "Weather & locations"),
        Zone::Resources => tr(language, "系统资源 · 性能组件", "系統資源 · 效能元件", "System resources · Performance widget"),
        Zone::Wallpaper => tr(language, "壁纸管理", "桌布管理", "Wallpaper manager"),
        Zone::Desktops => tr(language, "虚拟桌面 · Windows 任务视图", "虛擬桌面 · Windows 工作檢視", "Virtual desktops · Windows Task View"),
        Zone::More => tr(language, "更多模块", "更多模組", "More modules"),
        _ => return None,
    }.to_owned())
}

fn ready(ui: &Ui) -> bool {
    ui.action_log.is_none() && ui.scene.smooth.is_some() && ui.scene.edit.is_none()
        && !ui.display.suspended && ui.polling == polling::Mode::Idle && ui.drop_hint.is_none()
}

unsafe fn owns_window(dock: HWND) -> bool {
    let mut owner = 0;
    dock != 0 && IsWindow(dock) != 0
        && GetWindowThreadProcessId(dock, &mut owner) != 0 && owner == std::process::id()
}

fn anchor(rect: RECT) -> POINT {
    let mut point = POINT {
        x: rect.left + (rect.right - rect.left) / 2,
        y: rect.top + (rect.bottom - rect.top) / 2,
    };
    if edge_host::active() {
        match edge_host::current_edge() {
            Edge::Bottom => point.y = rect.top - 4,
            Edge::Top => point.y = rect.bottom + 4,
            Edge::Left => point.x = rect.right + 4,
            Edge::Right => point.x = rect.left - 4,
        }
    }
    point
}

unsafe fn notice(dock: HWND, text: impl Into<String>) {
    with(|ui| ui.notice = Some(text.into()));
    refresh(dock);
}

fn module_label(module: Module, language: Language) -> (&'static str, Icon) {
    match module {
        Module::Launcher => (tr(language, "启动台", "啟動台", "Launcher"), Icon::Open),
        Module::Search => (tr(language, "聚焦搜索", "聚焦搜尋", "Spotlight"), Icon::Spark),
        Module::Overview => (tr(language, "窗口总览", "視窗總覽", "Window overview"), Icon::Layers),
        Module::Apps => (tr(language, "应用", "應用程式", "Apps"), Icon::Open),
        Module::Tray => (tr(language, "后台托盘", "背景工作匣", "System tray"), Icon::Open),
        Module::Activity => (tr(language, "活动胶囊", "活動膠囊", "Activity capsule"), Icon::Spark),
        Module::Controls => (tr(language, "控制中心", "控制中心", "Control Center"), Icon::Settings),
        Module::Clock => (tr(language, "时钟", "時鐘", "Clock"), Icon::Open),
        Module::Weather => (tr(language, "天气", "天氣", "Weather"), Icon::Palette),
        Module::Resources => (tr(language, "系统资源", "系統資源", "System resources"), Icon::Edge),
        Module::Wallpaper => (tr(language, "壁纸", "桌布", "Wallpaper"), Icon::Palette),
        Module::Desktops => (tr(language, "虚拟桌面", "虛擬桌面", "Virtual desktops"), Icon::Layers),
    }
}

fn overflow_entries(modules: &[Module], language: Language) -> Vec<Entry> {
    let mut entries: Vec<_> = modules.iter().map(|module| {
        let (label, icon) = module_label(*module, language);
        Entry::action(super::button(Zone::from(*module)), label, icon)
    }).collect();
    if !entries.is_empty() { entries.push(Entry::Separator); }
    entries.push(Entry::action(
        super::button(Zone::Edit),
        tr(language, "编辑 Smooth 模块…", "編輯 Smooth 模組…", "Edit Smooth modules…"),
        Icon::Settings,
    ));
    entries
}

unsafe fn more(dock: HWND, rect: RECT, language: Language) {
    let Some(modules) = with(|ui| ui.scene.overflow_modules().collect::<Vec<_>>()) else { return };
    let selected = modern_menu::show(dock, anchor(rect), overflow_entries(&modules, language));
    if selected == 0 || with(|ui| ready(ui)) != Some(true) { return; }
    if selected == super::button(Zone::Edit) {
        command(dock, selected);
        return;
    }
    let Some(module) = modules.into_iter().find(|module| super::button(Zone::from(*module)) == selected) else { return };
    if with(|ui| ui.scene.overflow_modules().any(|current| current == module)) != Some(true) {
        notice(dock, tr(language, "布局已更新，请重新打开更多模块。", "佈局已更新，請重新開啟更多模組。", "The layout changed. Reopen More modules."));
        return;
    }
    match module {
        Module::Tray | Module::Controls | Module::Activity => super::popup_at(dock, selected, rect),
        _ if (APPS..=MORE).contains(&selected) => open(dock, selected, rect),
        _ => command(dock, selected),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum AppIdentity {
    Pinned(Key, Program),
    Folder(Key, PathBuf),
    Builtin(Builtin),
    Running { group: String, path: PathBuf, target: WindowTarget },
    Recent(PathBuf),
}

impl AppIdentity {
    fn group(&self, language: Language) -> &'static str {
        match self {
            Self::Pinned(..) | Self::Folder(..) | Self::Builtin(_) => tr(language, "固定", "固定", "Pinned"),
            Self::Running { .. } => tr(language, "运行", "執行中", "Running"),
            Self::Recent(_) => tr(language, "最近", "最近", "Recent"),
        }
    }
}

struct AppChoice {
    label: String,
    identity: AppIdentity,
}

fn app_identity(ui: &Ui, slot: usize) -> Option<AppIdentity> {
    if ui.scene.is_separator(slot) || ui.scene.is_tray(slot) || ui.scene.is_trash(slot) { return None; }
    if let Some(key) = ui.scene.key(slot) {
        if !ui.layout.order().contains(&key) { return None; }
        return Some(match key {
            Key::App(_) => AppIdentity::Pinned(key, ui.layout.program(key)?.clone()),
            Key::Folder(_) => AppIdentity::Folder(key, ui.layout.folder(key)?.to_path_buf()),
            Key::Builtin(builtin @ (Builtin::Start | Builtin::Appearance | Builtin::Edge | Builtin::Music)) => AppIdentity::Builtin(builtin),
            _ => return None,
        });
    }
    let path = ui.scene.app_path(slot)?.clone();
    if ui.scene.is_recent(slot) { return Some(AppIdentity::Recent(path)); }
    Some(AppIdentity::Running {
        group: ui.scene.running_key(slot)?.to_owned(),
        path,
        target: ui.scene.running_target(slot)?,
    })
}

fn app_choices(ui: &Ui) -> Vec<AppChoice> {
    ui.scene.order.iter().filter_map(|slot| {
        let identity = app_identity(ui, *slot)?;
        let title = ui.scene.name(*slot).trim();
        if title.is_empty() { return None; }
        Some(AppChoice { label: format!("{} · {title}", identity.group(ui.prefs.language)), identity })
    }).collect()
}

fn resolve_app(expected: &AppIdentity, candidates: impl IntoIterator<Item = (usize, AppIdentity)>) -> Option<usize> {
    candidates.into_iter().find_map(|(slot, current)| (current == *expected).then_some(slot))
}

fn app_entries(choices: &[AppChoice], page: usize, language: Language) -> Vec<Entry> {
    let pages = choices.len().div_ceil(PAGE_SIZE).max(1);
    let title = tr(language, "应用", "應用程式", "Apps");
    let mut entries = vec![Entry::Header(format!("{title}  {}/{pages}", page + 1))];
    if choices.is_empty() {
        entries.push(Entry::Header(tr(language, "暂无应用，请打开启动台", "尚無應用程式，請開啟啟動台", "No apps yet. Open Launcher.").into()));
    }
    for (offset, choice) in choices.iter().skip(page * PAGE_SIZE).take(PAGE_SIZE).enumerate() {
        entries.push(Entry::action(offset as u32 + 1, &choice.label, Icon::Open));
    }
    entries.push(Entry::Separator);
    if page > 0 {
        entries.push(Entry::action(PREVIOUS_PAGE, tr(language, "上一页", "上一頁", "Previous page"), Icon::Edge));
    }
    if page + 1 < pages {
        entries.push(Entry::action(NEXT_PAGE, tr(language, "下一页", "下一頁", "Next page"), Icon::Edge));
    }
    entries.push(Entry::action(super::button(Zone::Launcher), tr(language, "打开启动台…", "開啟啟動台…", "Open Launcher…"), Icon::Open));
    entries
}

unsafe fn apps(dock: HWND, rect: RECT, language: Language) {
    let Some(choices) = with(|ui| app_choices(ui)) else { return };
    let pages = choices.len().div_ceil(PAGE_SIZE).max(1);
    let mut page = 0usize;
    loop {
        let selected = modern_menu::show_with_pages(
            dock, anchor(rect), app_entries(&choices, page, language), Some([PREVIOUS_PAGE, NEXT_PAGE]),
        );
        if selected == 0 || with(|ui| ready(ui)) != Some(true) { return; }
        match selected {
            PREVIOUS_PAGE => { page = page.saturating_sub(1); continue; }
            NEXT_PAGE => { page = (page + 1).min(pages - 1); continue; }
            _ if selected == super::button(Zone::Launcher) => { command(dock, selected); return; }
            1..=8 => {}
            _ => return,
        }
        let Some(choice) = choices.get(page * PAGE_SIZE + selected as usize - 1) else { return };
        let slot = with(|ui| resolve_app(&choice.identity, ui.scene.order.iter().filter_map(|slot| {
            app_identity(ui, *slot).map(|identity| (*slot, identity))
        }))).flatten();
        if let Some(slot) = slot {
            input::activate(dock, slot);
        } else {
            notice(dock, tr(language, "应用列表已更新，请重新打开应用菜单。", "應用程式清單已更新，請重新開啟選單。", "The app list changed. Reopen the Apps menu."));
        }
        return;
    }
}

fn desktop_guidance(language: Language) -> &'static str {
    tr(language,
        "无法打开 Windows 任务视图。请按 Win+Tab，或点击任务栏的“任务视图”来管理虚拟桌面。",
        "無法開啟 Windows 工作檢視。請按 Win+Tab，或點選工作列的「工作檢視」來管理虛擬桌面。",
        "Windows Task View could not open. Press Win+Tab or choose Task View on the taskbar to manage virtual desktops.",
    )
}

unsafe fn desktops(dock: HWND, language: Language) {
    if harbor_app_preferences::trial::active() {
        notice(dock, tr(language,
            "共存试用保留系统桌面，请从 Windows 任务栏打开“任务视图”。",
            "共存試用保留系統桌面，請從 Windows 工作列開啟「工作檢視」。",
            "Coexistence mode preserves the system desktop. Open Task View from the Windows taskbar.",
        ));
        return;
    }
    if GetShellWindow() == 0 {
        notice(dock, desktop_guidance(language));
        return;
    }
    let verb = wide("open");
    let target = wide(TASK_VIEW);
    let mut request: SHELLEXECUTEINFOW = zeroed();
    request.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    request.fMask = SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC;
    request.hwnd = dock;
    request.lpVerb = verb.as_ptr();
    request.lpFile = target.as_ptr();
    request.nShow = SW_SHOWNORMAL;
    if ShellExecuteExW(&mut request) == 0 { notice(dock, desktop_guidance(language)); }
}

pub(super) unsafe fn open(dock: HWND, id: u32, rect: RECT) {
    if !(APPS..=MORE).contains(&id) || modern_menu::is_open() || !owns_window(dock) { return; }
    let Some(language) = with(|ui| ready(ui).then_some(ui.prefs.language)).flatten() else { return };
    match id {
        APPS => apps(dock, rect, language),
        MORE => more(dock, rect, language),
        WALLPAPER => command(dock, 163),
        DESKTOPS => desktops(dock, language),
        CLOCK | WEATHER | RESOURCES => {
            let kind = match id { CLOCK => "clock", WEATHER => "weather", _ => "performance" };
            if let Err(error) = crate::actions::open_glass_widget_in_process(kind) {
                crate::emit_debug_string(&format!("HarborDock Smooth {kind}: {error}\n"));
                notice(dock, tr(language,
                    "无法打开组件，请从主控台的组件页重试。",
                    "無法開啟元件，請從主控台的元件頁重試。",
                    "The widget could not open. Try again from Widgets in Studio.",
                ));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action_ids(entries: Vec<Entry>) -> Vec<u32> {
        entries.into_iter().filter_map(|entry| match entry { Entry::Action { id, .. } => Some(id), _ => None }).collect()
    }

    #[test]
    fn new_buttons_avoid_existing_commands_and_leave_tray_overflow_unchanged() {
        let zones = [Zone::Apps, Zone::Clock, Zone::Weather, Zone::Resources, Zone::Wallpaper, Zone::Desktops, Zone::More];
        assert_eq!(zones.map(button), [8204, 8205, 8206, 8207, 8208, 8209, 8210]);
        for zone in zones {
            assert_ne!(button(zone), harbor_studio::quick_setup::APPLY_SAVED_STYLE as u32);
            assert_ne!(button(zone), harbor_studio::bridge::SYNC_SMOOTH_LAYOUT as u32);
            for language in [Language::SimplifiedChinese, Language::TraditionalChinese, Language::English] {
                assert!(!hint(zone, language).unwrap().is_empty());
            }
        }
        assert_eq!(button(Zone::Overflow(3)), 0);
        assert_eq!(super::super::button(Zone::Overflow(3)), TRAY);
        assert!(hint(Zone::Overflow(3), Language::English).is_none());
    }

    #[test]
    fn overflow_uses_snapshot_order_with_edit_last_even_when_empty() {
        let modules = [Module::Desktops, Module::Tray, Module::Clock, Module::Apps, Module::Overview];
        let mut expected: Vec<_> = modules.into_iter().map(|module| super::super::button(Zone::from(module))).collect();
        expected.push(super::super::button(Zone::Edit));
        assert_eq!(action_ids(overflow_entries(&modules, Language::English)), expected);
        assert_eq!(action_ids(overflow_entries(&[], Language::English)), [super::super::button(Zone::Edit)]);
        assert_ne!(super::super::button(Zone::Desktops), super::super::button(Zone::Overview));
    }

    #[test]
    fn app_selection_relocates_identity_instead_of_using_a_previous_slot() {
        let expected = AppIdentity::Builtin(Builtin::Edge);
        let candidates = [(2, AppIdentity::Builtin(Builtin::Music)), (9, expected.clone())];
        assert_eq!(resolve_app(&expected, candidates), Some(9));
        assert_eq!(resolve_app(&expected, [(2, AppIdentity::Builtin(Builtin::Music))]), None);
    }

    #[test]
    fn running_and_recent_replacements_cannot_inherit_an_open_menu_action() {
        let expected = AppIdentity::Running {
            group: "sample".into(), path: PathBuf::from("F:/sample.exe"), target: WindowTarget { hwnd: 100, pid: 200 },
        };
        let mut replacement = expected.clone();
        if let AppIdentity::Running { target, .. } = &mut replacement { target.pid = 201; }
        assert_eq!(resolve_app(&expected, [(4, replacement)]), None);
        assert_eq!(resolve_app(&expected, [(12, expected.clone())]), Some(12));
        assert_eq!(resolve_app(
            &AppIdentity::Recent(PathBuf::from("F:/first.exe")),
            [(4, AppIdentity::Recent(PathBuf::from("F:/second.exe")))],
        ), None);
    }

    #[test]
    fn one_hundred_apps_are_reachable_in_bounded_pages() {
        let choices: Vec<_> = (0..100).map(|index| AppChoice {
            label: format!("App {index}"), identity: AppIdentity::Recent(PathBuf::from(format!("F:/app-{index}.exe"))),
        }).collect();
        let mut reachable = Vec::new();
        for page in 0..choices.len().div_ceil(PAGE_SIZE) {
            let ids = action_ids(app_entries(&choices, page, Language::English));
            let rows: Vec<_> = ids.into_iter().filter(|id| (1..=PAGE_SIZE as u32).contains(id)).collect();
            assert!(rows.len() <= PAGE_SIZE);
            reachable.extend(rows.into_iter().map(|id| page * PAGE_SIZE + id as usize - 1));
        }
        assert_eq!(reachable, (0..100).collect::<Vec<_>>());
        for language in [Language::SimplifiedChinese, Language::TraditionalChinese, Language::English] {
            assert!(desktop_guidance(language).contains("Win+Tab"));
        }
    }
}
