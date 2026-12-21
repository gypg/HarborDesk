//! Browser-owned closed sessions, kept separate from Windows document Jump Lists.
//! A binding includes the exact executable and argv selected by the user.
use crate::Pin;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, io::Read, path::{Component, Path, PathBuf}, process::Command};

pub const MAX_SOURCE_BYTES: u64 = 32 * 1024 * 1024;
pub const MAX_CLOSED: usize = 25;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Browser { Edge, Chrome, Firefox }
impl Browser {
    pub fn slot(self) -> usize { match self { Self::Edge => 0, Self::Chrome => 1, Self::Firefox => 2 } }
    pub fn name(self) -> &'static str { match self { Self::Edge => "Edge", Self::Chrome => "Chrome", Self::Firefox => "Firefox" } }
    pub fn of(executable: &Path) -> Result<Self, String> {
        let name = executable.file_name().and_then(|v| v.to_str()).unwrap_or_default();
        if name.eq_ignore_ascii_case("msedge.exe") { Ok(Self::Edge) }
        else if name.eq_ignore_ascii_case("chrome.exe") { Ok(Self::Chrome) }
        else if name.eq_ignore_ascii_case("firefox.exe") { Ok(Self::Firefox) }
        else { Err("此固定项没有支持的浏览器会话入口".into()) }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub browser: Browser,
    pub executable: PathBuf,
    pub args: Vec<String>,
    pub profile: PathBuf,
    pub label: String,
}
impl Binding {
    pub fn from_pin(pin: &Pin, local: &Path, roaming: &Path) -> Result<Self, String> {
        let browser = Browser::of(&pin.path)?;
        crate::validate_pin(browser.slot(), pin)?;
        let (profile, label) = match browser {
            Browser::Edge | Browser::Chrome => {
                let mut directory = "Default".to_owned();
                let mut root = local.join(match browser { Browser::Edge => "Microsoft/Edge/User Data", _ => "Google/Chrome/User Data" });
                for arg in &pin.args {
                    if let Some(name) = arg.strip_prefix("--profile-directory=") { directory = name.into(); }
                    if let Some(path) = arg.strip_prefix("--user-data-dir=") { root = PathBuf::from(path); }
                }
                component(&directory)?;
                local_absolute(&root)?;
                (root.join(&directory), directory)
            }
            Browser::Firefox => {
                if pin.args.first().is_some_and(|v| v == "-profile") {
                    let profile = PathBuf::from(&pin.args[1]);
                    local_absolute(&profile)?;
                    let label = profile.file_name().and_then(|v| v.to_str()).unwrap_or("指定配置").into();
                    (profile, label)
                } else {
                    let root = roaming.join("Mozilla/Firefox");
                    let text = bounded_read(&root.join("profiles.ini"), 1024 * 1024)
                        .and_then(|v| String::from_utf8(v).map_err(|_| "Firefox配置索引不是UTF-8".into()))?;
                    let selected = pin.args.get(1).map(String::as_str);
                    resolve_firefox_profile(&root, &text, selected)?
                }
            }
        };
        local_absolute(&profile)?;
        Ok(Self { browser, executable: pin.path.clone(), args: pin.args.clone(), profile, label })
    }
    pub fn validate(&self) -> Result<(), String> {
        if Browser::of(&self.executable)? != self.browser { return Err("浏览器身份不符".into()); }
        crate::validate_pin(self.browser.slot(), &Pin { path: self.executable.clone(), args: self.args.clone() })?;
        local_absolute(&self.profile)?;
        if self.label.is_empty() || self.label.encode_utf16().count() > 256 || self.label.chars().any(char::is_control) { return Err("配置名称无效".into()); }
        Ok(())
    }
    pub fn open_url(&self, url: &str) -> Result<std::process::Child, String> {
        self.validate()?;
        valid_url(url)?;
        let mut command = Command::new(&self.executable);
        command.args(&self.args);
        command.arg(match self.browser { Browser::Firefox => "-new-window", _ => "--new-window" }).arg(url);
        command.spawn().map_err(|e| format!("{}配置未能打开页面：{e}", self.browser.name()))
    }
}

pub(crate) fn component(value: &str) -> Result<(), String> {
    if value.trim().is_empty() || value == "." || value == ".." || value.encode_utf16().count() > 256
        || value.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '"')) {
        Err("配置目录必须是单个有效名称".into())
    } else { Ok(()) }
}
pub(crate) fn local_absolute(path: &Path) -> Result<(), String> {
    let mut components = path.components();
    let disk = matches!(components.next(), Some(Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)));
    if !disk || !path.is_absolute() || components.any(|c| c == Component::ParentDir)
        || path.as_os_str().to_string_lossy().chars().any(char::is_control) { return Err("配置需要本地磁盘绝对目录".into()); }
    for ancestor in path.ancestors() {
        if let Ok(meta) = fs::symlink_metadata(ancestor) {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 { return Err("配置目录不能经过重解析点".into()); }
        }
    }
    Ok(())
}

fn resolve_firefox_profile(root: &Path, text: &str, name: Option<&str>) -> Result<(PathBuf, String), String> {
    let mut profiles = Vec::<BTreeMap<String, String>>::new();
    let mut current = None;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            current = if line.starts_with("[Profile") && line.ends_with(']') { profiles.push(BTreeMap::new()); Some(profiles.len() - 1) } else { None };
        } else if let (Some(i), Some((k, v))) = (current, line.split_once('=')) {
            if profiles[i].insert(k.trim().into(), v.trim().into()).is_some() { return Err("Firefox配置索引有重复字段".into()); }
        }
    }
    let selected: Vec<_> = profiles.iter().filter(|p| match name { Some(n) => p.get("Name").is_some_and(|v| v == n), None => p.get("Default").is_some_and(|v| v == "1") }).collect();
    if selected.len() != 1 { return Err("Firefox配置名没有唯一匹配；请绑定明确的-P或-profile配置".into()); }
    let p = selected[0];
    let raw = p.get("Path").ok_or("Firefox配置没有Path")?;
    let path = if p.get("IsRelative").is_some_and(|v| v == "1") {
        let relative = Path::new(raw);
        if relative.is_absolute() || relative.components().any(|c| matches!(c, Component::ParentDir | Component::Prefix(_))) { return Err("Firefox相对配置越界".into()); }
        root.join(relative)
    } else { PathBuf::from(raw) };
    local_absolute(&path)?;
    Ok((path, p.get("Name").cloned().ok_or("Firefox配置没有Name")?))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClosedTab {
    pub session_id: String,
    pub title: String,
    pub url: String,
    pub closed_at_ms: i64,
    #[serde(default)] pub window: bool,
}
impl ClosedTab {
    pub fn validate(&self) -> Result<(), String> {
        if self.session_id.is_empty() || self.session_id.len() > 128 || self.session_id.chars().any(char::is_control)
            || self.title.encode_utf16().count() > 1024 || self.title.contains('\0') { return Err("浏览器会话字段超限".into()); }
        valid_url(&self.url)
    }
}
pub fn valid_url(url: &str) -> Result<(), String> {
    if url.is_empty() || url.len() > 8192 || url.chars().any(char::is_control) { return Err("页面地址无效".into()); }
    let lower = url.to_ascii_lowercase();
    if ["http://", "https://", "file:///", "edge://", "chrome://", "about:"].iter().any(|s| lower.starts_with(s)) { Ok(()) }
    else { Err("此页面协议不能由Dock打开".into()) }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", content = "detail", rename_all = "snake_case")]
pub enum State {
    Items(Vec<ClosedTab>), Empty, Busy(String), Unavailable(String),
}
pub fn read_native(binding: &Binding) -> State {
    let result = (|| {
        binding.validate()?;
        let path = match binding.browser {
            Browser::Edge | Browser::Chrome => {
                let folder = binding.profile.join("Sessions");
                let entries = fs::read_dir(&folder).map_err(|e| format!("会话目录读取失败：{e}"))?;
                let mut candidates = Vec::new();
                for entry in entries {
                    let path = entry.map_err(|e| e.to_string())?.path();
                    if path.file_name().and_then(|s| s.to_str()).is_some_and(|s| s.strip_prefix("Tabs_").is_some_and(|n| !n.is_empty() && n.bytes().all(|v| v.is_ascii_digit()))) { candidates.push(path); }
                }
                candidates.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
                candidates.into_iter().next().ok_or("此配置尚未保存关闭会话")?
            }
            Browser::Firefox => {
                let live = binding.profile.join("sessionstore-backups/recovery.jsonlz4");
                if live.is_file() { live } else { binding.profile.join("sessionstore.jsonlz4") }
            }
        };
        let data = bounded_read(&path, MAX_SOURCE_BYTES)?;
        match binding.browser { Browser::Firefox => parse_firefox(&data), _ => parse_chromium(&data) }
    })();
    match result {
        Ok(items) if items.is_empty() => State::Empty,
        Ok(items) => State::Items(items),
        Err(error) if error.contains("32") || error.contains("Permission denied") || error.contains("拒绝访问") || error.contains("被另一") => State::Busy(format!("浏览器正在占用会话文件；连接会话扩展可读取当前关闭项。{error}")),
        Err(error) => State::Unavailable(error),
    }
}
fn bounded_read(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    local_absolute(path)?;
    let before = fs::metadata(path).map_err(|e| format!("读取{}失败：{e}", path.display()))?;
    if !before.is_file() || before.len() > limit { return Err("浏览器数据文件类型或大小超限".into()); }
    let mut data = Vec::new();
    fs::File::open(path).map_err(|e| format!("打开会话文件失败：{e}"))?.take(limit + 1).read_to_end(&mut data).map_err(|e| e.to_string())?;
    let after = fs::metadata(path).map_err(|e| e.to_string())?;
    if data.len() as u64 > limit || data.len() as u64 != before.len() || before.len() != after.len() || before.modified().ok() != after.modified().ok() { return Err("浏览器会话正在变更，请刷新".into()); }
    Ok(data)
}

fn int(data: &[u8], offset: usize) -> Result<i32, String> {
    Ok(i32::from_le_bytes(data.get(offset..offset + 4).ok_or("会话整数被截断")?.try_into().unwrap()))
}
fn long(data: &[u8], offset: usize) -> Result<i64, String> {
    Ok(i64::from_le_bytes(data.get(offset..offset + 8).ok_or("会话时间被截断")?.try_into().unwrap()))
}
struct Pickle<'a> { data: &'a [u8], at: usize }
impl<'a> Pickle<'a> {
    fn new(data: &'a [u8]) -> Result<Self, String> {
        let length = int(data, 0)?;
        if length < 0 || length as usize != data.len() - 4 { return Err("会话Pickle长度不符".into()); }
        Ok(Self { data, at: 4 })
    }
    fn int(&mut self) -> Result<i32, String> { let value = int(self.data, self.at)?; self.at += 4; Ok(value) }
    fn string(&mut self, wide: bool) -> Result<String, String> {
        let length = self.int()?;
        if length < 0 || length > 32768 { return Err("会话字符串长度超限".into()); }
        let count = (length as usize).checked_mul(if wide { 2 } else { 1 }).ok_or("会话字符串溢出")?;
        let bytes = self.data.get(self.at..self.at + count).ok_or("会话字符串被截断")?;
        self.at += (count + 3) & !3;
        if self.at > self.data.len() { return Err("会话字符串对齐被截断".into()); }
        if wide { String::from_utf16(&bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()).map_err(|_| "会话标题UTF-16无效".into()) }
        else { String::from_utf8(bytes.to_vec()).map_err(|_| "会话地址UTF-8无效".into()) }
    }
}

pub fn parse_chromium(data: &[u8]) -> Result<Vec<ClosedTab>, String> {
    if data.len() as u64 > MAX_SOURCE_BYTES || data.get(..4) != Some(b"SNSS") { return Err("浏览器会话SNSS签名无效".into()); }
    let version = int(data, 4)?;
    if !matches!(version, 1 | 3) { return Err(format!("会话格式{version}需要浏览器会话扩展")); }
    struct Tab { selected: i32, time: i64, group: Option<i32>, nav: BTreeMap<i32, (String, String)>, order: usize }
    let mut tabs = BTreeMap::<i32, Tab>::new();
    let mut offset = 8;
    let mut order = 0;
    let mut marker = version == 1;
    let mut group: Option<(i32, usize)> = None;
    while offset < data.len() {
        let bytes = data.get(offset..offset + 2).ok_or("会话命令长度被截断")?;
        let size = u16::from_le_bytes(bytes.try_into().unwrap()) as usize;
        offset += 2;
        if size == 0 { return Err("会话命令长度为零".into()); }
        let command = data.get(offset..offset + size).ok_or("会话命令被截断")?;
        offset += size;
        let payload = &command[1..];
        match command[0] {
            255 => { if !payload.is_empty() { return Err("会话初始标记无效".into()); } marker = true; }
            4 => {
                if !matches!(payload.len(), 8 | 16) { return Err("关闭标签字段长度不符".into()); }
                let id = int(payload, 0)?;
                let selected = int(payload, 4)?;
                if id <= 0 || selected < 0 { return Err("关闭标签身份或索引无效".into()); }
                order += 1;
                tabs.insert(id, Tab { selected, time: if payload.len() == 16 { (long(payload, 8)? - 11_644_473_600_000_000) / 1000 } else { 0 },
                    group: group.map(|v| v.0), nav: BTreeMap::new(), order });
                if let Some((_, count)) = group.as_mut() { *count = count.checked_sub(1).ok_or("关闭窗口数量无效")?; if *count == 0 { group = None; } }
            }
            1 => {
                let mut pickle = Pickle::new(payload)?;
                let id = pickle.int()?;
                let index = pickle.int()?;
                let url = pickle.string(false)?;
                let title = pickle.string(true)?;
                if index < 0 { return Err("关闭页导航索引无效".into()); }
                if let Some(tab) = tabs.get_mut(&id) { tab.nav.insert(index, (url, title)); }
                else { return Err("导航没有对应的关闭标签".into()); }
            }
            2 => {
                if payload.len() != 4 { return Err("恢复记录长度不符".into()); }
                let id = int(payload, 0)?;
                tabs.retain(|key, tab| *key != id && tab.group != Some(id));
                group = None;
            }
            3 | 9 => {
                let (id, count) = if command[0] == 9 { let mut p = Pickle::new(payload)?; let id = p.int()?; p.int()?; (id, p.int()?) }
                    else { (int(payload, 0)?, int(payload, 8)?) };
                if id <= 0 || !(1..=10000).contains(&count) { return Err("关闭窗口字段无效".into()); }
                group = Some((id, count as usize));
            }
            13 | 15 => return Err("此会话包含分组或分屏关闭项，请连接会话扩展".into()),
            _ => {}
        }
    }
    if !marker || group.is_some() { return Err("会话初始快照尚未完成".into()); }
    let mut values: Vec<_> = tabs.into_iter().filter_map(|(id, tab)| {
        tab.nav.get(&tab.selected).map(|(url, title)| (tab.order, ClosedTab { session_id: format!("native-{id}"), title: title.clone(), url: url.clone(), closed_at_ms: tab.time, window: tab.group.is_some() }))
    }).collect();
    values.sort_by(|a, b| b.0.cmp(&a.0));
    let mut result = Vec::new();
    for (_, tab) in values { if tab.validate().is_ok() { result.push(tab); } if result.len() == MAX_CLOSED { break; } }
    Ok(result)
}

pub fn parse_firefox(data: &[u8]) -> Result<Vec<ClosedTab>, String> {
    let json = if data.starts_with(b"mozLz40\0") { decode_moz_lz4(data)? } else { return Err("Firefox会话压缩签名无效".into()); };
    let value: serde_json::Value = serde_json::from_slice(&json).map_err(|e| format!("Firefox会话JSON无效：{e}"))?;
    let mut result = Vec::new();
    if let Some(windows) = value.get("windows").and_then(|v| v.as_array()) {
        for window in windows {
            if let Some(tabs) = window.get("_closedTabs").and_then(|v| v.as_array()) {
                for (i, tab) in tabs.iter().enumerate() {
                    let state = tab.get("state").ok_or("Firefox关闭页没有state")?;
                    let entries = state.get("entries").and_then(|v| v.as_array()).ok_or("Firefox关闭页没有entries")?;
                    let index = state.get("index").and_then(|v| v.as_u64()).ok_or("Firefox关闭页没有索引")?;
                    let entry = entries.get(index.checked_sub(1).ok_or("Firefox关闭页索引为零")? as usize).ok_or("Firefox关闭页索引越界")?;
                    let closed = ClosedTab { session_id: format!("firefox-native-{}", tab.get("closedId").and_then(|v| v.as_u64()).unwrap_or(i as u64)),
                        title: entry.get("title").and_then(|v| v.as_str()).unwrap_or("").into(), url: entry.get("url").and_then(|v| v.as_str()).ok_or("Firefox关闭页没有地址")?.into(),
                        closed_at_ms: tab.get("closedAt").and_then(|v| v.as_i64()).unwrap_or(0), window: false };
                    if closed.validate().is_ok() { result.push(closed); }
                }
            }
        }
    }
    result.sort_by(|a, b| b.closed_at_ms.cmp(&a.closed_at_ms));
    result.truncate(MAX_CLOSED);
    Ok(result)
}
fn decode_moz_lz4(data: &[u8]) -> Result<Vec<u8>, String> {
    let size = int(data, 8)?;
    if size < 0 || size as u64 > MAX_SOURCE_BYTES { return Err("Firefox会话解压大小超限".into()); }
    let mut output = Vec::with_capacity(size as usize);
    let mut at = 12;
    fn length(data: &[u8], at: &mut usize, initial: usize) -> Result<usize, String> {
        let mut value = initial;
        if initial == 15 { loop { let v = *data.get(*at).ok_or("LZ4长度被截断")? as usize; *at += 1;
            value = value.checked_add(v).filter(|v| *v <= MAX_SOURCE_BYTES as usize).ok_or("LZ4长度超限")?; if v != 255 { break; } } }
        Ok(value)
    }
    while at < data.len() {
        let token = data[at]; at += 1;
        let literals = length(data, &mut at, (token >> 4) as usize)?;
        let end = at.checked_add(literals).ok_or("LZ4地址溢出")?;
        let bytes = data.get(at..end).ok_or("LZ4字面串被截断")?;
        if output.len() + bytes.len() > size as usize { return Err("LZ4输出超限".into()); }
        output.extend_from_slice(bytes); at = end;
        if at == data.len() { break; }
        let offset = data.get(at..at + 2).ok_or("LZ4引用被截断")?;
        let offset = u16::from_le_bytes(offset.try_into().unwrap()) as usize; at += 2;
        if offset == 0 || offset > output.len() { return Err("LZ4引用越界".into()); }
        let count = length(data, &mut at, (token & 15) as usize)?.checked_add(4).ok_or("LZ4匹配溢出")?;
        if output.len() + count > size as usize { return Err("LZ4匹配输出超限".into()); }
        for _ in 0..count { output.push(output[output.len() - offset]); }
    }
    if output.len() != size as usize { return Err("Firefox会话解压长度不符".into()); }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn command(data: &mut Vec<u8>, id: u8, payload: &[u8]) { data.extend_from_slice(&((payload.len() + 1) as u16).to_le_bytes()); data.push(id); data.extend_from_slice(payload); }
    fn string(p: &mut Vec<u8>, value: &str, wide: bool) {
        let bytes = if wide { value.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>() } else { value.as_bytes().to_vec() };
        p.extend_from_slice(&((if wide { bytes.len() / 2 } else { bytes.len() }) as i32).to_le_bytes()); p.extend(&bytes);
        while p.len() % 4 != 0 { p.push(0); }
    }
    fn add(data: &mut Vec<u8>, id: i32, url: &str, title: &str) {
        let mut p = id.to_le_bytes().to_vec(); p.extend(0i32.to_le_bytes()); p.extend(13_400_000_000_000_000i64.to_le_bytes()); command(data, 4, &p);
        let mut p = id.to_le_bytes().to_vec(); p.extend(0i32.to_le_bytes()); string(&mut p, url, false); string(&mut p, title, true);
        let mut with_header = (p.len() as i32).to_le_bytes().to_vec(); with_header.extend(p); command(data, 1, &with_header);
    }
    fn source() -> Vec<u8> { let mut d = b"SNSS".to_vec(); d.extend(3i32.to_le_bytes()); command(&mut d, 255, &[]); d }
    #[test] fn native_selected_navigation_title_and_order_are_real_fields() {
        let mut d = source(); add(&mut d, 1, "https://example.test/a", "甲😀"); add(&mut d, 2, "https://example.test/b", "乙");
        let tabs = parse_chromium(&d).unwrap(); assert_eq!(tabs.len(), 2); assert_eq!(tabs[0].url, "https://example.test/b"); assert_eq!(tabs[1].title, "甲😀");
    }
    #[test] fn restored_ids_disappear_instead_of_becoming_history() {
        let mut d = source(); add(&mut d, 1, "https://example.test/a", "A"); command(&mut d, 2, &1i32.to_le_bytes()); assert!(parse_chromium(&d).unwrap().is_empty());
    }
    #[test] fn truncation_and_encrypted_versions_never_return_partial_tabs() {
        let mut d = source(); add(&mut d, 1, "https://example.test/a", "A"); d.pop(); assert!(parse_chromium(&d).is_err());
        d[4..8].copy_from_slice(&5i32.to_le_bytes()); assert!(parse_chromium(&d).unwrap_err().contains("扩展"));
        assert!(parse_chromium(b"SNSS\x03\0\0\0").is_err());
    }
    #[test] fn unsafe_url_and_profile_components_are_rejected() {
        for url in ["javascript:alert(1)", "https://test/\n", ""] { assert!(valid_url(url).is_err()); }
        for value in ["..", "../Default", "x\\Default", "C:Default"] { assert!(component(value).is_err()); }
        assert!(component("Profile 1").is_ok());
    }
    #[test] fn firefox_closed_tabs_preserve_selected_entry_and_timestamp() {
        let j = br#"{"windows":[{"_closedTabs":[{"state":{"entries":[{"url":"https://example.test/old","title":"old"},{"url":"https://example.test/new","title":"new"}],"index":2},"closedAt":123,"closedId":7}]}]}"#;
        let mut d = b"mozLz40\0".to_vec(); d.extend((j.len() as i32).to_le_bytes()); d.push(0xf0); let mut n = j.len() - 15; while n >= 255 { d.push(255); n -= 255; } d.push(n as u8); d.extend(j);
        let tabs = parse_firefox(&d).unwrap(); assert_eq!(tabs[0].url, "https://example.test/new"); assert_eq!(tabs[0].closed_at_ms, 123);
        d.pop(); assert!(parse_firefox(&d).is_err());
    }
}
