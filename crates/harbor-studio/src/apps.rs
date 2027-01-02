use harbor_dock_pins::{store, Builtin, Key, Layout, Program};
mod activation;
pub use activation::{open_launcher_entry, open_pinned, open_recent};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    env, fs,
    path::{Component, Path, PathBuf, Prefix},
    process::Command,
    sync::{Mutex, OnceLock},
    time::SystemTime,
};

#[cfg(windows)]
use std::os::windows::fs::MetadataExt;

const MAX_DEPTH: usize = 5;
const MAX_SCANNED_ITEMS_PER_ROOT: usize = 2048;
const MAX_SHORTCUTS_PER_ROOT: usize = 512;
const MAX_RECENT_APPS: usize = 12;

#[derive(Clone, Debug)]
pub struct LaunchEntry {
    pub id: usize,
    pub name: String,
    pub group: String,
    pub category: &'static str,
    pub source: String,
    pub pinned: bool,
    pub favorite: bool,
    pub on_desktop: bool,
    pub is_script_or_sys: bool,
    pub search_keys: String,
    pub recent_rank: Option<usize>,
    pub icon_data_url: Option<String>,
    pub program: Program,
}

pub struct AppCatalog {
    entries: Vec<LaunchEntry>,
    loaded: bool,
}

static SHARED_CATALOG: OnceLock<Mutex<Option<Vec<LaunchEntry>>>> = OnceLock::new();

pub(crate) fn cached_tray_app(name: &str) -> Option<LaunchEntry> {
    let catalog = SHARED_CATALOG.get()?.lock().ok()?;
    let mut matches = catalog.as_ref()?.iter().filter(|entry| {
        !entry.is_script_or_sys && (entry.name.eq_ignore_ascii_case(name)
            || entry.program.executable().file_stem().and_then(|stem| stem.to_str())
                .is_some_and(|stem| stem.eq_ignore_ascii_case(name)))
    });
    let first = matches.next()?;
    matches.all(|other| other.program.executable() == first.program.executable()).then(|| first.clone())
}

pub fn prewarm_catalog() {
    let cache = SHARED_CATALOG.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock() {
        if guard.is_some() {
            return;
        }
    }
    let discovered = discover_entries();
    if let Ok(mut guard) = cache.lock() {
        *guard = Some(discovered);
    }
}

impl AppCatalog {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            loaded: false,
        }
    }

    pub fn ensure_loaded(&mut self) {
        if self.loaded {
            return;
        }
        let cache = SHARED_CATALOG.get_or_init(|| Mutex::new(None));
        if let Ok(guard) = cache.lock() {
            if let Some(cached) = guard.as_ref() {
                self.entries = cached.clone();
                self.loaded = true;
                return;
            }
        }
        let discovered = discover_entries();
        if let Ok(mut guard) = cache.lock() {
            *guard = Some(discovered.clone());
        }
        self.entries = discovered;
        self.loaded = true;
    }

    pub fn refresh(&mut self) {
        let discovered = discover_entries();
        let cache = SHARED_CATALOG.get_or_init(|| Mutex::new(None));
        if let Ok(mut guard) = cache.lock() {
            *guard = Some(discovered.clone());
        }
        self.entries = discovered;
        self.loaded = true;
    }

    pub fn to_json(&mut self) -> Vec<Value> {
        self.ensure_loaded();
        self.entries
            .iter()
            .map(|e| {
                json!({
                    "id": e.id,
                    "name": e.name,
                    "group": e.group,
                    "category": e.category,
                    "source": e.source,
                    "pinned": e.pinned,
                    "favorite": e.favorite,
                    "onDesktop": e.on_desktop,
                    "isScriptOrSys": e.is_script_or_sys,
                    "searchKeys": e.search_keys,
                    "recent": e.recent_rank.is_some(),
                    "recentRank": e.recent_rank,
                    "icon": e.icon_data_url,
                })
            })
            .collect()
    }

    pub fn launch(&mut self, id: usize) -> Result<String, String> {
        self.ensure_loaded();
        let (name, key) = {
            let entry = self
                .entries
                .iter()
                .find(|e| e.id == id)
                .ok_or_else(|| "未找到该应用条目".to_string())?;
            open_launcher_entry(&entry.program)?;
            (entry.name.clone(), recent_key(&entry.program))
        };
        record_recent_app(&key);
        self.sync_recent_ranks();
        Ok(name)
    }

    pub fn toggle_pin(&mut self, id: usize) -> Result<(bool, String), String> {
        self.ensure_loaded();
        let idx = self
            .entries
            .iter()
            .position(|e| e.id == id)
            .ok_or_else(|| "未找到该应用条目".to_string())?;
        let program = self.entries[idx].program.clone();
        let name = self.entries[idx].name.clone();

        let dir = store::directory().map_err(|e| format!("无法访问 Dock 固定目录：{e}"))?;
        let previous = store::load(&dir).map_err(|e| format!("无法读取 Dock 布局：{e}"))?;
        let mut next = previous.clone();

        let existing_key = previous.order().iter().copied().find(|&k| {
            matches!(k, Key::App(_))
                && previous
                    .program(k)
                    .is_some_and(|p| same_entry(p, &program))
        });

        let now_pinned = if let Some(k) = existing_key {
            next.remove(k);
            false
        } else {
            let div_pos = next
                .order()
                .iter()
                .position(|&k| k == Key::Builtin(Builtin::Divider))
                .unwrap_or(next.order().len());
            let limit = harbor_app_preferences::shell_state::load_from_env().dock_pin_limit;
            next.pin_with_limit(program, div_pos, limit)
                .map_err(|e| format!("固定到 Dock 失败：{e}"))?;
            true
        };

        store::commit(&dir, &previous, &next).map_err(|e| format!("保存 Dock 布局失败：{e}"))?;
        self.entries[idx].pinned = now_pinned;
        let is_sys = self.entries[idx].is_script_or_sys;
        let exe = self.entries[idx].program.executable().to_path_buf();
        self.entries[idx].category =
            classify_category(&name, &self.entries[idx].group, &exe, is_sys);
        Ok((now_pinned, name))
    }

    pub fn toggle_favorite(&mut self, id: usize) -> Result<(bool, String), String> {
        self.ensure_loaded();
        let idx = self
            .entries
            .iter()
            .position(|e| e.id == id)
            .ok_or_else(|| "未找到该应用条目".to_string())?;
        let name = self.entries[idx].name.clone();
        let key = recent_key(&self.entries[idx].program);
        let mut favs = load_favorite_apps();
        let now_fav = if let Some(pos) = favs.iter().position(|item| item == &key) {
            favs.remove(pos);
            false
        } else {
            favs.insert(0, key);
            true
        };
        save_favorite_apps(&favs)?;
        self.entries[idx].favorite = now_fav;
        Ok((now_fav, name))
    }

    pub fn open_location(&mut self, id: usize) -> Result<(), String> {
        self.ensure_loaded();
        let entry = self
            .entries
            .iter()
            .find(|e| e.id == id)
            .ok_or_else(|| "未找到该应用条目".to_string())?;
        let target = if entry.program.executable().exists() {
            entry.program.executable()
        } else {
            entry.program.source()
        };
        if !target.exists() {
            return Err("目标文件不存在".into());
        }
        #[cfg(windows)]
        {
            let arg = format!("/select,{}", target.display());
            Command::new("explorer.exe")
                .arg(arg)
                .spawn()
                .map(|_| ())
                .map_err(|e| format!("打开文件位置失败：{e}"))
        }
        #[cfg(not(windows))]
        {
            let _ = target;
            Err("仅 Windows 支持打开文件位置".into())
        }
    }

    pub(crate) fn sync_recent_ranks(&mut self) {
        let recents = load_recent_apps();
        for entry in &mut self.entries {
            let k = recent_key(&entry.program);
            entry.recent_rank = recents.iter().position(|r| r == &k);
        }
    }
}

fn recent_key(program: &Program) -> String {
    program.executable().to_string_lossy().to_ascii_lowercase()
}

fn recent_apps_path() -> Option<PathBuf> {
    Some(
        harbor_app_preferences::local_app_data_from_env()?
            .join("HarborDesk")
            .join("Studio")
            .join("recent_apps.json"),
    )
}

fn load_recent_apps() -> Vec<String> {
    let Some(path) = recent_apps_path() else {
        return Vec::new();
    };
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<String>>(&raw)
        .map(|mut v| {
            v.truncate(MAX_RECENT_APPS);
            v
        })
        .unwrap_or_default()
}

fn record_recent_app(key: &str) {
    if key.trim().is_empty() {
        return;
    }
    let Some(path) = recent_apps_path() else {
        return;
    };
    let mut list = load_recent_apps();
    list.retain(|item| item != key);
    list.insert(0, key.to_owned());
    list.truncate(MAX_RECENT_APPS);
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_string_pretty(&list) {
        let _ = fs::write(path, text);
    }
}

fn favorite_apps_path() -> Option<PathBuf> {
    Some(
        harbor_app_preferences::local_app_data_from_env()?
            .join("HarborDesk")
            .join("Studio")
            .join("launcher_favorites.json"),
    )
}

fn load_favorite_apps() -> Vec<String> {
    let Some(path) = favorite_apps_path() else {
        return Vec::new();
    };
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<String>>(&raw).unwrap_or_default()
}

fn save_favorite_apps(list: &[String]) -> Result<(), String> {
    let path = favorite_apps_path().ok_or_else(|| "未找到 LOCALAPPDATA 目录".to_string())?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建收藏目录失败：{e}"))?;
    }
    let text = serde_json::to_string_pretty(list).map_err(|e| format!("序列化收藏失败：{e}"))?;
    fs::write(path, text).map_err(|e| format!("保存收藏失败：{e}"))
}

fn hanzi_pinyin_initial(ch: char) -> Option<char> {
    let c = match ch {
        '微' | '网' | '文' | '玩' | '问' | '维' | '位' | '卫' => 'w',
        '信' | '讯' | '迅' | '系' | '相' | '小' | '新' | '校' | '星' | '行' | '修' | '写' => 'x',
        '易' | '云' | '音' | '影' | '游' | '艺' | '邮' | '印' | '有' | '语' | '元' | '阅' | '原' | '演' => 'y',
        '乐' | '览' | '联' | '录' | '雷' | '蓝' | '老' | '连' | '流' | '滤' | '绿' => 'l',
        '腾' | '图' | '统' | '通' | '天' | '听' | '同' | '淘' | '贴' => 't',
        '记' | '计' | '剪' | '金' | '截' | '简' | '极' | '键' | '教' | '镜' | '解' | '界' | '静' => 'j',
        '事' | '算' | '视' | '设' | '搜' | '书' | '数' | '时' | '手' | '声' | '闪' | '商' | '社' | '深' => 's',
        '本' | '办' | '百' | '笔' | '播' | '表' | '便' | '壁' | '编' | '标' | '宝' | '备' | '保' => 'b',
        '器' | '企' | '奇' | '千' | '清' | '轻' | '全' | '驱' | '群' | '青' | '启' => 'q',
        '画' | '会' | '火' | '海' | '黑' | '护' | '户' | '话' | '汇' | '互' => 'h',
        '浏' => 'l',
        '终' | '桌' | '置' | '直' | '助' | '专' | '转' | '装' | '智' | '知' | '中' | '纸' | '钟' | '抓' => 'z',
        '端' | '钉' | '豆' | '电' | '动' | '度' | '导' | '地' | '点' | '读' | '打' | '大' | '多' | '第' => 'd',
        '飞' | '翻' | '风' | '分' | '方' | '服' | '防' | '复' | '放' => 'f',
        '管' | '工' | '公' | '光' | '国' | '高' | '改' | '歌' | '狗' | '广' | '观' => 'g',
        '控' | '酷' | '快' | '开' | '看' | '卡' | '课' | '客' | '口' | '空' => 'k',
        '面' | '美' | '码' | '模' | '魔' | '明' | '名' | '猫' | '秘' | '免' => 'm',
        '盘' | '频' | '屏' | '平' | '拼' | '批' | '配' | '拍' | '朋' => 'p',
        '任' | '日' | '软' | '入' | '热' | '人' | '润' => 'r',
        '务' => 'w',
        '爱' | '安' | '暗' | '按' => 'a',
        '哔' | '版' | '包' => 'b',
        '册' | '查' | '创' | '窗' | '词' | '彩' | '测' | '超' | '车' | '程' | '传' | '纯' | '磁' => 'c',
        '拟' | '脑' | '内' | '能' | '农' | '暖' => 'n',
        '映' | '意' => 'y',
        '资' | '字' | '自' => 'z',
        '源' => 'y',
        '件' => 'j',
        '理' => 'l',
        '议' => 'y',
        '命' => 'm',
        '令' => 'l',
        '提' => 't',
        '示' => 's',
        '符' => 'f',
        '权' => 'q',
        '限' => 'x',
        '固' => 'g',
        '定' => 'd',
        '项' => 'x',
        '戏' => 'x',
        '媒' => 'm',
        '体' => 't',
        '发' => 'f',
        '具' => 'j',
        '历' => 'l',
        '气' => 'q',
        '待' => 'd',
        _ => return None,
    };
    Some(c)
}

pub(crate) fn build_search_keys(name: &str, group: &str, exe_stem: &str) -> String {
    let mut tokens: Vec<String> = Vec::new();
    let lower_name = name.to_ascii_lowercase();
    let lower_stem = exe_stem.to_ascii_lowercase();
    if !lower_stem.is_empty() && lower_stem != lower_name {
        tokens.push(lower_stem.clone());
    }

    // English multi-word & CamelCase initials (e.g. "Visual Studio Code" -> "vsc")
    let mut en_initials = String::new();
    let mut prev_sep = true;
    let mut prev_lower = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            if prev_sep || (prev_lower && ch.is_ascii_uppercase()) {
                en_initials.push(ch.to_ascii_lowercase());
            }
            prev_lower = ch.is_ascii_lowercase();
            prev_sep = false;
        } else {
            prev_sep = true;
            prev_lower = false;
        }
    }
    if en_initials.len() >= 2 {
        tokens.push(en_initials);
    }

    // Chinese pinyin initials from character map
    let mut zh_initials = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            zh_initials.push(ch.to_ascii_lowercase());
        } else if let Some(init) = hanzi_pinyin_initial(ch) {
            zh_initials.push(init);
        }
    }
    if !zh_initials.is_empty() && zh_initials != lower_name {
        tokens.push(zh_initials);
    }

    // High-frequency Chinese/English app full pinyin & common aliases
    let hay = format!("{name} {group} {exe_stem}").to_ascii_lowercase();
    for (needle, alias) in [
        ("微信", "weixin wx wechat"),
        ("wechat", "weixin wx 微信"),
        ("企业微信", "qiyeweixin qywx wxwork"),
        ("网易云", "wangyiyun wyy wyyyy netease cloudmusic"),
        ("cloudmusic", "wangyiyun wyy 网易云音乐"),
        ("qq音乐", "qqyinyue qqyy qqmusic"),
        ("记事本", "jishiben jsb notepad"),
        ("notepad", "jishiben jsb 记事本"),
        ("计算器", "jisuanqi jsq calc calculator"),
        ("画图", "huatu ht mspaint paint"),
        ("终端", "zhongduan zd terminal wt"),
        ("terminal", "zhongduan zd 终端"),
        ("资源管理器", "ziyuanguanliqi zyglq explorer"),
        ("控制面板", "kongzhimianban kzmb control"),
        ("任务管理器", "renwuguanliqi rwglq taskmgr"),
        ("飞书", "feishu fs lark"),
        ("钉钉", "dingding dd dingtalk"),
        ("剪映", "jianying jy capcut"),
        ("哔哩哔哩", "bilibili blbl bzhan"),
        ("浏览器", "liulanqi llq browser"),
        ("chrome", "guge gg llq 谷歌浏览器"),
        ("edge", "llq 浏览器"),
        ("visual studio code", "vscode vsc code"),
        ("设置", "shezhi sz settings"),
        ("截图", "jietu jt snip capture"),
    ] {
        if hay.contains(needle) {
            tokens.push(alias.to_string());
        }
    }

    tokens.join(" ")
}

fn is_script_or_system_tool(name: &str, group: &str, exe: &Path) -> bool {
    let ext = exe
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(ext.as_str(), "bat" | "cmd" | "ps1" | "vbs" | "msc" | "cpl" | "chm" | "url" | "html" | "txt") {
        return true;
    }
    let lower = format!("{} {} {}", name, group, exe.to_string_lossy()).to_ascii_lowercase();
    // Pure CLI / runtime / admin / diagnostic tools that shouldn't clutter regular desktop apps
    [
        "administrative tools",
        "application verifier",
        "windows administrative",
        "windows powershell",
        "command prompt",
        "developer command prompt",
        "developer powershell",
        "x64 native tools",
        "x86 native tools",
        "python 3.",
        "idle (python",
        "module docs",
        "node.js command prompt",
        "git bash",
        "git cmd",
        "git gui",
        "git faqs",
        "git release",
        "registry editor",
        "services",
        "task scheduler",
        "event viewer",
        "component services",
        "computer management",
        "disk cleanup",
        "defragment",
        "resource monitor",
        "performance monitor",
        "system configuration",
        "system information",
        "memory diagnostic",
        "odbc data sources",
        "iscsi initiator",
        "print management",
        "recovery drive",
        "remote desktop",
        "steps recorder",
        "character map",
        "windows fax",
        "windows media player",
        "wordpad",
        "xps viewer",
        "narrator",
        "magnifier",
        "on-screen keyboard",
        "speech recognition",
        "live captions",
        "管理工具",
        "命令提示符",
        "系统信息",
        "系统配置",
        "事件查看器",
        "任务计划",
        "组件服务",
        "磁盘清理",
        "碎片整理",
        "资源监视器",
        "性能监视器",
        "注册表",
        "服务",
        "辅助功能",
        "讲述人",
        "放大镜",
        "屏幕键盘",
        "语音识别",
        "步骤记录器",
        "字符映射表",
        "远程桌面",
        "日志",
        "manual",
        "documentation",
        "manuals",
        "release notes",
        "website",
        "homepage",
    ]
    .iter()
    .any(|k| lower.contains(k))
}

fn classify_category(name: &str, group: &str, exe: &Path, is_sys: bool) -> &'static str {
    if is_sys {
        return "system";
    }
    let lower = format!("{} {} {}", name, group, exe.to_string_lossy()).to_ascii_lowercase();
    if [
        "visual studio", "vscode", "android studio", "cherry studio", "codebuddy", "cursor",
        "windsurf", "trae", "zed", "codex", "claude", "jetbrains", "idea", "pycharm", "webstorm",
        "goland", "clion", "rider", "docker", "wsl", "postman", "apifox", "dbeaver", "navicat",
        "finalshell", "xshell", "mobaxterm", "tabby", "warp", "wezterm", "windows terminal",
        "github", "fork", "sourcetree", "dev", "ide", "开发", "编程", "终端",
    ]
    .iter()
    .any(|k| lower.contains(k))
    {
        return "dev";
    }
    if [
        "music", "spotify", "qqmusic", "netease", "cloudmusic", "vlc", "potplayer", "mpv", "obs",
        "photo", "video", "steam", "epic", "wegame", "game", "discord", "bilibili", "douyin",
        "音乐", "视频", "影视", "影音", "游戏", "相册", "剪映", "直播", "加速器",
    ]
    .iter()
    .any(|k| lower.contains(k))
    {
        return "media";
    }
    if [
        "edge", "chrome", "firefox", "brave", "arc", "browser", "word", "excel", "powerpoint",
        "office", "wps", "notion", "obsidian", "typora", "wechat", "weixin", "qq", "feishu",
        "lark", "dingtalk", "teams", "slack", "telegram", "mail", "outlook", "foxmail",
        "chatgpt", "doubao", "qianwen", "kimi", "deepseek", "豆包", "千问", "浏览器", "微信",
        "飞书", "钉钉", "办公", "文档", "笔记", "邮箱", "小艺",
    ]
    .iter()
    .any(|k| lower.contains(k))
    {
        return "work";
    }
    "other"
}

fn discover_desktop_executables() -> std::collections::HashSet<String> {
    let mut set = std::collections::HashSet::new();
    for dir in [
        env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("Desktop")),
        env::var_os("PUBLIC").map(|p| PathBuf::from(p).join("Desktop")),
    ]
    .into_iter()
    .flatten()
    {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
            {
                if let Ok(prog) = Program::resolve(&p) {
                    set.insert(prog.executable().to_string_lossy().to_ascii_lowercase());
                }
            } else if p
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
            {
                set.insert(p.to_string_lossy().to_ascii_lowercase());
            }
        }
    }
    set
}

fn scan_desktop_shortcuts(out: &mut Vec<(String, String, bool, bool, Program)>) {
    for dir in [
        env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("Desktop")),
        env::var_os("PUBLIC").map(|p| PathBuf::from(p).join("Desktop")),
    ]
    .into_iter()
    .flatten()
    {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if ext != "lnk" && ext != "exe" {
                continue;
            }
            let Ok(program) = Program::resolve(&path) else {
                continue;
            };
            let title = program.title();
            if is_uninstall_noise(&title) {
                continue;
            }
            push_unique(out, (title, "桌面常用".to_string(), false, true, program));
        }
    }
}

fn scan_dev_cli_tools(out: &mut Vec<(String, String, bool, bool, Program)>) {
    let mut search_dirs: Vec<PathBuf> = Vec::new();
    if let Some(appdata) = env::var_os("APPDATA") {
        search_dirs.push(PathBuf::from(&appdata).join("npm"));
    }
    if let Some(local) = env::var_os("LOCALAPPDATA") {
        search_dirs.push(PathBuf::from(&local).join("Programs"));
        search_dirs.push(PathBuf::from(&local).join("Microsoft").join("WinGet").join("Links"));
    }
    if let Some(profile) = env::var_os("USERPROFILE") {
        let p = PathBuf::from(profile);
        search_dirs.push(p.join(".local").join("bin"));
        search_dirs.push(p.join(".cargo").join("bin"));
        search_dirs.push(p.join(".claude").join("local"));
    }
    let known: [(&str, &str); 4] = [
        ("codex", "Codex CLI"),
        ("claude", "Claude Code"),
        ("gemini", "Gemini CLI"),
        ("opencode", "OpenCode CLI"),
    ];
    for (bin, display) in known {
        let mut found: Option<PathBuf> = None;
        'outer: for dir in &search_dirs {
            for ext in ["exe", "cmd", "bat"] {
                let cand = dir.join(format!("{bin}.{ext}"));
                if cand.is_file() {
                    found = Some(cand);
                    break 'outer;
                }
            }
        }
        if let Some(path) = found {
            if let Ok(program) = Program::resolve(&path) {
                push_unique(out, (display.to_string(), "AI 开发终端".to_string(), false, false, program));
            }
        }
    }
}

fn discover_entries() -> Vec<LaunchEntry> {
    let mut raw: Vec<(String, String, bool, bool, Program)> = Vec::new();
    let desktop_exes = discover_desktop_executables();

    if let Ok(layout) = store::directory().and_then(|dir| store::load(&dir)) {
        append_pins(&layout, &desktop_exes, &mut raw);
    }

    scan_desktop_shortcuts(&mut raw);
    scan_dev_cli_tools(&mut raw);

    for (env_key, group) in [("APPDATA", "用户应用"), ("PROGRAMDATA", "系统应用")] {
        let Some(base) = env::var_os(env_key).map(PathBuf::from) else {
            continue;
        };
        let root = base
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs");
        scan_root(&root, group, &desktop_exes, &mut raw);
    }

    raw.sort_by(|a, b| {
        b.3.cmp(&a.3)
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase()))
            .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
    });

    let mut icon_cache: HashMap<String, Option<String>> = HashMap::new();
    let recents = load_recent_apps();
    let favorites = load_favorite_apps();
    raw.into_iter()
        .enumerate()
        .map(|(idx, (name, group, pinned, on_desktop, program))| {
            let exe_key = program.executable().to_string_lossy().to_ascii_lowercase();
            let recent_rank = recents.iter().position(|r| r == &exe_key);
            let favorite = favorites.iter().any(|f| f == &exe_key);
            let exe_stem = program
                .executable()
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("");
            let search_keys = build_search_keys(&name, &group, exe_stem);
            let icon_data_url = icon_cache
                .entry(exe_key)
                .or_insert_with(|| extract_icon_data_url(program.source(), program.executable()))
                .clone();
            let is_ai_cli = group == "AI 开发终端";
            let is_sys = !on_desktop && !pinned && !is_ai_cli && is_script_or_system_tool(&name, &group, program.executable());
            let category = classify_category(&name, &group, program.executable(), is_sys);
            let source = program.source().display().to_string();
            LaunchEntry {
                id: idx + 1,
                name,
                group,
                category,
                source,
                pinned,
                favorite,
                on_desktop,
                is_script_or_sys: is_sys,
                search_keys,
                recent_rank,
                icon_data_url,
                program,
            }
        })
        .collect()
}

fn append_pins(
    layout: &Layout,
    desktop_exes: &std::collections::HashSet<String>,
    out: &mut Vec<(String, String, bool, bool, Program)>,
) {
    for key in layout.order() {
        let Some(program) = layout.program(*key) else {
            continue;
        };
        let on_desk = desktop_exes.contains(&program.executable().to_string_lossy().to_ascii_lowercase());
        push_unique(
            out,
            (program.title(), "Dock 固定项".to_string(), true, on_desk, program.clone()),
        );
    }
}

fn is_uninstall_noise(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("uninstall")
        || lower.contains("卸载")
        || lower.contains("readme")
        || lower.contains("license")
        || lower.contains("帮助文档")
}

fn scan_root(
    root: &Path,
    group: &str,
    desktop_exes: &std::collections::HashSet<String>,
    out: &mut Vec<(String, String, bool, bool, Program)>,
) {
    if !is_local_directory(root) {
        return;
    }
    struct Pending {
        path: PathBuf,
        relative: PathBuf,
        depth: usize,
    }
    let mut pending = vec![Pending {
        path: root.to_owned(),
        relative: PathBuf::new(),
        depth: 0,
    }];
    let mut scanned = 0usize;
    let mut shortcuts = 0usize;

    while let Some(cur) = pending.pop() {
        if scanned >= MAX_SCANNED_ITEMS_PER_ROOT
            || shortcuts >= MAX_SHORTCUTS_PER_ROOT
            || !is_local_directory(&cur.path)
        {
            continue;
        }
        let Ok(read_dir) = fs::read_dir(&cur.path) else {
            continue;
        };
        let mut children = Vec::new();
        for item in read_dir.flatten() {
            if scanned >= MAX_SCANNED_ITEMS_PER_ROOT {
                break;
            }
            scanned += 1;
            children.push(item);
        }
        children.sort_by_key(|a| a.file_name().to_string_lossy().to_lowercase());

        let mut dirs = Vec::new();
        for child in children {
            let path = child.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            #[cfg(windows)]
            if meta.file_attributes()
                & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
                != 0
            {
                continue;
            }
            if meta.is_dir() {
                if cur.depth < MAX_DEPTH {
                    dirs.push(Pending {
                        path,
                        relative: cur.relative.join(child.file_name()),
                        depth: cur.depth + 1,
                    });
                }
                continue;
            }
            if !meta.is_file()
                || !path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
            {
                continue;
            }
            shortcuts += 1;
            let Ok(program) = Program::resolve(&path) else {
                continue;
            };
            let title = program.title();
            if is_uninstall_noise(&title) {
                continue;
            }
            let folder = cur.relative.to_string_lossy();
            let label = if folder.is_empty() {
                group.to_string()
            } else {
                folder.to_string()
            };
            let on_desk = desktop_exes.contains(&program.executable().to_string_lossy().to_ascii_lowercase());
            push_unique(out, (title, label, false, on_desk, program));
        }
        pending.extend(dirs.into_iter().rev());
    }
}

fn is_local_directory(path: &Path) -> bool {
    let mut components = path.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        return false;
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return false;
    };
    if !path.is_absolute() || components.any(|c| c == Component::ParentDir) {
        return false;
    }
    #[cfg(windows)]
    {
        let drive_root = [u16::from(letter), b':' as u16, b'\\' as u16, 0];
        if !matches!(
            unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(drive_root.as_ptr()) },
            2 | 3 | 5 | 6
        ) {
            return false;
        }
        let Ok(meta) = fs::symlink_metadata(path) else {
            return false;
        };
        meta.is_dir()
            && meta.file_attributes()
                & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
                == 0
    }
    #[cfg(not(windows))]
    {
        let _ = letter;
        path.is_dir()
    }
}

fn same_entry(first: &Program, second: &Program) -> bool {
    first.executable().as_os_str().eq_ignore_ascii_case(second.executable().as_os_str())
        && first.arguments() == second.arguments()
        && first.working_directory().or_else(|| first.executable().parent()).map(Path::as_os_str)
            .zip(second.working_directory().or_else(|| second.executable().parent()).map(Path::as_os_str))
            .is_some_and(|(left, right)| left.eq_ignore_ascii_case(right))
}

fn push_unique(
    out: &mut Vec<(String, String, bool, bool, Program)>,
    cand: (String, String, bool, bool, Program),
) {
    if let Some(existing) = out.iter_mut().find(|existing| same_entry(&existing.4, &cand.4)) {
        if existing.4.source() == existing.4.executable() && cand.4.source() != cand.4.executable() {
            existing.0 = cand.0;
            existing.4 = cand.4;
        }
        existing.2 |= cand.2;
        existing.3 |= cand.3;
        return;
    }
    out.push(cand);
}

#[cfg(windows)]
pub(crate) fn extract_icon_data_url(source: &Path, executable: &Path) -> Option<String> {
    let target = if executable.exists() { executable } else { source };
    let wide: Vec<u16> = target
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain([0])
        .collect();
    unsafe {
        use std::mem::{size_of, zeroed};
        use windows_sys::Win32::{
            Graphics::Gdi::*,
            UI::{
                Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON},
                WindowsAndMessaging::{DestroyIcon, DrawIconEx, DI_NORMAL},
            },
        };
        let mut shfi: SHFILEINFOW = zeroed();
        let ok = SHGetFileInfoW(
            wide.as_ptr(),
            0,
            &mut shfi,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if ok == 0 || shfi.hIcon == 0 {
            return None;
        }
        let side: i32 = 32;
        let dc = CreateCompatibleDC(0);
        if dc == 0 {
            DestroyIcon(shfi.hIcon);
            return None;
        }
        let mut bmi: BITMAPINFO = zeroed();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = side;
        bmi.bmiHeader.biHeight = -side;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB as u32;
        let mut raw_bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut raw_bits, 0, 0);
        let mut rgba = Vec::new();
        if bmp != 0 && !raw_bits.is_null() {
            let old = SelectObject(dc, bmp);
            let pixel_count = (side * side) as usize;
            std::ptr::write_bytes(raw_bits, 0, pixel_count * 4);
            let _ = DrawIconEx(dc, 0, 0, shfi.hIcon, side, side, 0, 0, DI_NORMAL);
            GdiFlush();
            let bgra = std::slice::from_raw_parts(raw_bits as *const u8, pixel_count * 4);
            let has_alpha = bgra.chunks_exact(4).any(|px| px[3] != 0);
            rgba.reserve(pixel_count * 4);
            for px in bgra.chunks_exact(4) {
                let a = if has_alpha {
                    px[3]
                } else if px[0] | px[1] | px[2] != 0 {
                    255
                } else {
                    0
                };
                rgba.push(px[2]);
                rgba.push(px[1]);
                rgba.push(px[0]);
                rgba.push(a);
            }
            SelectObject(dc, old);
            DeleteObject(bmp);
        }
        DeleteDC(dc);
        DestroyIcon(shfi.hIcon);
        if rgba.is_empty() || rgba.chunks_exact(4).all(|px| px[3] == 0) {
            return None;
        }
        let png = encode_rgba_png(side as u32, side as u32, &rgba);
        Some(format!("data:image/png;base64,{}", base64_encode(&png)))
    }
}

#[cfg(not(windows))]
pub(crate) fn extract_icon_data_url(_source: &Path, _executable: &Path) -> Option<String> {
    None
}

const MAX_FILE_ICONS: usize = 512;
type FileStamp = (u64, SystemTime);

struct FileIcon {
    stamp: FileStamp,
    last_used: u64,
    url: String,
}

#[derive(Default)]
struct FileIconCache {
    entries: HashMap<String, FileIcon>,
    sequence: u64,
}

impl FileIconCache {
    fn get(&mut self, key: &str, stamp: FileStamp) -> Option<String> {
        let entry = self.entries.get_mut(key)?;
        if entry.stamp != stamp {
            return None;
        }
        self.sequence += 1;
        entry.last_used = self.sequence;
        Some(entry.url.clone())
    }

    fn insert(&mut self, key: String, stamp: FileStamp, url: String) {
        if self.entries.len() >= MAX_FILE_ICONS && !self.entries.contains_key(&key) {
            if let Some(oldest) = self.entries.iter()
                .min_by_key(|(_, icon)| icon.last_used)
                .map(|(name, _)| name.clone())
            {
                self.entries.remove(&oldest);
            }
        }
        self.sequence += 1;
        self.entries.insert(key, FileIcon { stamp, last_used: self.sequence, url });
    }
}

pub(crate) fn file_icon_data_url(path: &Path) -> Option<String> {
    file_icon_for_metadata(path, &path.metadata().ok()?)
}

pub(crate) fn file_icon_for_metadata(path: &Path, metadata: &fs::Metadata) -> Option<String> {
    static ICON_CACHE: OnceLock<Mutex<FileIconCache>> = OnceLock::new();
    let Ok(modified) = metadata.modified() else {
        return extract_icon_data_url(path, path);
    };
    let stamp = (metadata.len(), modified);
    let key = crate::widget_store::organizer_path_key(&path.to_string_lossy());
    let cache = ICON_CACHE.get_or_init(Mutex::default);
    if let Some(url) = cache.lock().ok().and_then(|mut icons| icons.get(&key, stamp)) {
        return Some(url);
    }
    let url = extract_icon_data_url(path, path)?;
    if let Ok(mut icons) = cache.lock() {
        icons.insert(key, stamp, url.clone());
    }
    Some(url)
}

pub(crate) fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let row_bytes = (width as usize) * 4;
    let mut raw = Vec::with_capacity((row_bytes + 1) * (height as usize));
    for y in 0..height as usize {
        raw.push(0); // filter type 0 (None)
        raw.extend_from_slice(&rgba[y * row_bytes..(y + 1) * row_bytes]);
    }
    let zlib = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 1);

    let mut out = Vec::with_capacity(zlib.len() + 64);
    out.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    write_png_chunk(&mut out, b"IHDR", &ihdr);
    write_png_chunk(&mut out, b"IDAT", &zlib);
    write_png_chunk(&mut out, b"IEND", &[]);
    out
}

fn write_png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc = 0xffff_ffffu32;
    for &b in kind.iter().chain(data.iter()) {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    out.extend_from_slice(&(!crc).to_be_bytes());
}

pub(crate) fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_icons_evict_only_the_oldest_and_recheck_changed_files() {
        let mut icons = FileIconCache::default();
        let stamp = (128, SystemTime::UNIX_EPOCH);
        for index in 0..MAX_FILE_ICONS {
            icons.insert(index.to_string(), stamp, "initial".into());
        }
        assert_eq!(icons.get("0", stamp).as_deref(), Some("initial"));
        icons.insert("extra".into(), stamp, "added".into());
        assert_eq!(icons.entries.len(), MAX_FILE_ICONS);
        assert!(icons.get("1", stamp).is_none());
        assert!(icons.get("0", stamp).is_some());
        assert!(icons.get("0", (129, stamp.1)).is_none());
        let modified = (128, stamp.1 + std::time::Duration::from_secs(1));
        assert!(icons.get("0", modified).is_none());
        icons.insert("0".into(), modified, "updated".into());
        assert_eq!(icons.entries.len(), MAX_FILE_ICONS);
        assert_eq!(icons.get("0", modified).as_deref(), Some("updated"));
    }

    #[test]
    fn compressed_icon_round_trips_transparent_pixels_and_scanlines() {
        let pixels = [93, 87, 190, 0, 75, 220, 194, 255].repeat(512);
        let png = encode_rgba_png(32, 32, &pixels);
        assert!(png.len() < pixels.len() / 4);
        let length = u32::from_be_bytes(png[33..37].try_into().unwrap()) as usize;
        let rows = miniz_oxide::inflate::decompress_to_vec_zlib(&png[41..41 + length]).unwrap();
        assert_eq!(rows.len(), 32 * 129);
        for (row, original) in rows.chunks_exact(129).zip(pixels.chunks_exact(128)) {
            assert_eq!(row[0], 0);
            assert_eq!(&row[1..], original);
        }
    }

    #[test]
    fn encodes_valid_png_and_base64() {
        let rgba = [255, 0, 128, 255, 0, 255, 64, 128, 10, 20, 30, 255, 0, 0, 0, 0];
        let png = encode_rgba_png(2, 2, &rgba);
        assert_eq!(&png[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
        assert!(png.windows(4).any(|w| w == b"IHDR"));
        assert!(png.windows(4).any(|w| w == b"IDAT"));
        assert!(png.windows(4).any(|w| w == b"IEND"));
        let encoded = base64_encode(&png);
        assert!(encoded.starts_with("iVBORw0KGgo"));
    }

    #[test]
    fn search_keys_cover_pinyin_initials_and_english_acronyms() {
        let vsc = build_search_keys("Visual Studio Code", "开发工具", "Code");
        assert!(vsc.contains("vsc"));
        assert!(vsc.contains("code"));
        let wx = build_search_keys("微信", "用户应用", "WeChat");
        assert!(wx.contains("wx"));
        assert!(wx.contains("weixin"));
        assert!(wx.contains("wechat"));
        let jsb = build_search_keys("记事本", "系统应用", "notepad");
        assert!(jsb.contains("jsb"));
        assert!(jsb.contains("notepad"));
    }
}
