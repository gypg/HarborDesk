//! Native GitHub Releases auto-updater for HarborDock (`gypg/HarborDesk`).
//!
//! Uses Windows WinHTTP (zero external network crates) and an embedded FIPS 180-4
//! SHA-256 implementation so the entire workspace remains offline-buildable while
//! delivering real release discovery, streaming downloads with live progress/speed,
//! integrity verification, and atomic self-replacement on Windows.

use harbor_update_catalog::Version;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
mod delta;
mod install;
#[cfg(windows)]
pub(crate) use install::signal_ready;
#[cfg(windows)]
pub mod island;
mod portable;
mod response;
mod rollback;
mod segments;
#[cfg(all(windows, target_env = "msvc"))]
pub(crate) use install::check_running_version;
mod throughput;
use response::FetchError;
use std::{
    cmp::Ordering,
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    net::{Ipv4Addr, Ipv6Addr},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering as AtomicOrdering},
        Arc, Mutex, OnceLock,
    },
    time::Instant,
};

use harbor_app_preferences::shell_state::{
    self, default_update_mirrors, is_safe_public_ipv4, normalize_update_channel_mode,
    normalize_update_mirror_url, normalize_update_preferred_ip, ShellState, UpdateMirrorEntry,
    DEFAULT_UPDATE_MIRROR_LIMIT, MAX_UPDATE_MIRRORS,
};

pub const GITHUB_REPO: &str = "gypg/HarborDesk";
pub const GITHUB_RELEASES_API: &str =
    "https://api.github.com/repos/gypg/HarborDesk/releases?per_page=10";
pub const GITHUB_RELEASES_ATOM: &str =
    "https://github.com/gypg/HarborDesk/releases.atom";
pub const GITHUB_RELEASES_PAGE: &str = "https://github.com/gypg/HarborDesk/releases";
const MAX_RELEASE_API_BYTES: usize = 512 * 1024;
const MAX_SUMS_BYTES: usize = 64 * 1024;
const MAX_PACKAGE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_HTTP_REDIRECTS: usize = 5;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseInfo {
    pub version: String,
    pub tag_name: String,
    pub name: String,
    pub notes: String,
    pub published_at: String,
    pub html_url: String,
    pub prerelease: bool,
    pub asset_name: String,
    pub asset_url: String,
    pub asset_size: u64,
    pub sha256_url: Option<String>,
    #[serde(skip)]
    official_checksums: Option<portable::Checksums>,
}

impl ReleaseInfo {
    fn has_download(&self) -> bool {
        !self.asset_name.trim().is_empty() && !self.asset_url.trim().is_empty()
            && self.sha256_url.as_deref().is_some_and(|url| !url.trim().is_empty())
    }

    fn can_resolve_package(&self) -> bool {
        !self.has_download()
            && Version::parse(&self.version).is_ok()
            && self.tag_name == format!("v{}", self.version)
    }

    fn manifest_url(&self) -> String {
        format!("https://github.com/{GITHUB_REPO}/releases/download/{}/SHA256SUMS.txt", self.tag_name)
    }

    fn reuse_same_package(&mut self, known: &Self) -> bool {
        if !known.has_download()
            || self.tag_name != known.tag_name
            || self.version != known.version
            || (!self.has_download() && !self.can_resolve_package())
            || (!self.asset_name.is_empty() && self.asset_name != known.asset_name)
            || (!self.asset_url.is_empty() && self.asset_url != known.asset_url)
            || (self.sha256_url.is_some() && self.sha256_url != known.sha256_url)
            || (self.asset_size != 0 && known.asset_size != 0 && self.asset_size != known.asset_size)
            || self.official_checksums.as_ref().zip(known.official_checksums.as_ref())
                .is_some_and(|(new, old)| new != old)
        {
            return false;
        }
        self.asset_name.clone_from(&known.asset_name);
        self.asset_url.clone_from(&known.asset_url);
        self.sha256_url.clone_from(&known.sha256_url);
        self.asset_size = self.asset_size.max(known.asset_size);
        true
    }

    fn recover_from_manifest(
        &mut self,
        candidate: &DownloadCandidate,
        fetch: impl FnOnce(&str) -> Option<String>,
    ) -> Option<portable::Checksums> {
        if !self.can_resolve_package() {
            return None;
        }
        let sums = self.manifest_url();
        let url = candidate.mirror_prefix.as_ref().map_or_else(|| sums.clone(), |prefix| apply_mirror_prefix(prefix, &sums));
        let raw = fetch(&url)?;
        let portable = format!("HarborDock-{}-windows-x64-public.zip", self.version);
        for name in [portable.as_str(), "HarborDock.exe"] {
            if let Some(checksums) = portable::Checksums::parse(&raw, name) {
                let canonical = format!("https://github.com/{GITHUB_REPO}/releases/download/{}/{name}", self.tag_name);
                if self.asset_name != name || self.asset_url != canonical {
                    self.asset_size = 0;
                    self.official_checksums = None;
                }
                self.asset_name = name.to_owned();
                self.asset_url = canonical;
                self.sha256_url = Some(sums);
                return Some(checksums);
            }
        }
        None
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct UpdateUiPrefs {
    skipped_version: String,
    last_prompt_day: u32,
    last_working_channel: String,
    last_working_label: String,
    last_download_channel: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChannelProbeEntry {
    ok: bool,
    latency_ms: Option<u64>,
    speed_bps: Option<u64>,
    status: String,
    ip: Option<String>,
    error: String,
}

#[derive(Clone, Debug, Default)]
struct ChannelProbeState {
    running: bool,
    checked_at: String,
    message: String,
    best_mirror_url: String,
    best_preferred_ip: String,
    best_preferred_ip_ms: Option<u64>,
    results: BTreeMap<String, ChannelProbeEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum UpdateTransport {
    SystemProxy,
    DirectNoProxy,
    CustomProxy(String),
    PreferredIp(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DownloadCandidate {
    id: String,
    label: String,
    mirror_prefix: Option<String>,
    url: String,
    transport: UpdateTransport,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ChannelProbePlanItem {
    key: String,
    url: String,
    transport: UpdateTransport,
}

#[derive(Clone, Debug)]
struct StagedPackage {
    executable: PathBuf,
    archive: Option<PathBuf>,
    managed: bool,
    package_sha256: String,
    executable_sha256: String,
}

impl StagedPackage {
    fn required_files_present(&self) -> bool {
        self.executable.is_file() && (!self.managed || self.archive.as_deref().is_some_and(Path::is_file))
    }
}

#[derive(Clone, Debug)]
struct UpdaterRuntime {
    status: String,
    current_version: String,
    checked_at: String,
    latest: Option<ReleaseInfo>,
    update_available: bool,
    rollback: bool,
    downloaded_bytes: u64,
    total_bytes: u64,
    percent: u8,
    speed_bps: u64,
    staged: Option<StagedPackage>,
    error: String,
    source_manual: bool,
    cancel_flag: Option<Arc<AtomicBool>>,
    active_channel: String,
    attempt_summary: String,
    resumed_bytes: u64,
    probe: ChannelProbeState,
}

impl Default for UpdaterRuntime {
    fn default() -> Self {
        Self {
            status: "idle".to_string(),
            current_version: crate::app_version().to_string(),
            checked_at: String::new(),
            latest: None,
            update_available: false,
            rollback: false,
            downloaded_bytes: 0,
            total_bytes: 0,
            percent: 0,
            speed_bps: 0,
            staged: None,
            error: String::new(),
            source_manual: false,
            cancel_flag: None,
            active_channel: String::new(),
            attempt_summary: String::new(),
            resumed_bytes: 0,
            probe: ChannelProbeState::default(),
        }
    }
}

impl UpdaterRuntime {
    fn begin_transfer(&mut self, expected_size: u64, retained: u64) {
        if self.status != "downloading" || retained == 0 || retained < self.downloaded_bytes {
            self.downloaded_bytes = 0;
            self.total_bytes = expected_size;
            self.percent = 0;
            self.resumed_bytes = 0;
        }
        self.status = "downloading".into();
        self.speed_bps = 0;
    }

    fn owns_download(&self, ticket: &Arc<AtomicBool>) -> bool {
        self.cancel_flag.as_ref().is_some_and(|active| Arc::ptr_eq(active, ticket))
            && !ticket.load(AtomicOrdering::Acquire)
    }

    fn cancel_active(&mut self) {
        if let Some(ticket) = self.cancel_flag.take() {
            ticket.store(true, AtomicOrdering::Release);
            self.status = "available".into();
            self.speed_bps = 0;
            self.percent = 0;
            self.downloaded_bytes = 0;
            self.resumed_bytes = 0;
            self.active_channel.clear();
            self.attempt_summary.clear();
            self.error.clear();
        }
    }

    fn newer_release(&self) -> Option<&ReleaseInfo> {
        let current = Version::parse(&self.current_version).ok()?;
        self.latest.as_ref().filter(|release| {
            Version::parse(&release.version).is_ok_and(|version| version > current)
        })
    }

    fn record_release(&mut self, mut latest: Option<ReleaseInfo>) {
        self.rollback = false;
        let same_package = latest.as_mut().zip(self.latest.as_ref())
            .is_some_and(|(incoming, known)| incoming.reuse_same_package(known));
        if !same_package {
            self.staged = None;
            self.downloaded_bytes = 0;
            self.total_bytes = 0;
            self.percent = 0;
            self.resumed_bytes = 0;
        }
        self.latest = latest;
        self.update_available = self.newer_release().is_some();
        self.error.clear();
        if !self.update_available {
            self.staged = None;
            self.status = "up_to_date".into();
        } else if self.staged.as_ref().is_some_and(StagedPackage::required_files_present) {
            self.status = "ready".into();
        } else {
            self.staged = None;
            self.status = "available".into();
        }
    }

    fn clear_channel_result(&mut self) {
        if self.rollback {
            return;
        }
        self.record_release(None);
        self.status = "idle".into();
        self.checked_at.clear();
        self.active_channel.clear();
        self.attempt_summary.clear();
        self.source_manual = false;
    }

    fn ready_package(&self) -> Option<&StagedPackage> {
        let selected = self.selected_release()?;
        let package = self.staged.as_ref().filter(|package| self.status == "ready" && package.required_files_present())?;
        if self.rollback {
            let pinned = selected.official_checksums.as_ref()?;
            if package.package_sha256 != pinned.package
                || pinned.executable.as_ref() != Some(&package.executable_sha256)
            {
                return None;
            }
        }
        Some(package)
    }

    fn confirm_install(&self, version: &str, target: &str, actual: &str) -> Result<&StagedPackage, String> {
        if target.is_empty() || target != actual {
            return Err("更新目标与运行中的程序不一致，请重新确认路径".into());
        }
        if self.selected_release().is_none_or(|release| release.version != version) {
            return Err("更新版本已变化，请重新检查更新".into());
        }
        self.ready_package().ok_or_else(|| "更新包尚未就绪，请重新下载".into())
    }
}

fn runtime() -> &'static Mutex<UpdaterRuntime> {
    static STATE: OnceLock<Mutex<UpdaterRuntime>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(UpdaterRuntime::default()))
}

fn ui_prefs_path() -> Option<PathBuf> {
    harbor_app_preferences::local_app_data_from_env()
        .map(|root| root.join("HarborDesk").join("update-ui-state.json"))
}

fn load_ui_prefs() -> UpdateUiPrefs {
    let Some(path) = ui_prefs_path() else {
        return UpdateUiPrefs::default();
    };
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<UpdateUiPrefs>(&raw).ok())
        .unwrap_or_default()
}

fn save_ui_prefs(prefs: &UpdateUiPrefs) {
    let Some(path) = ui_prefs_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(raw) = serde_json::to_string_pretty(prefs) {
        let _ = fs::write(path, raw);
    }
}

fn remember_working_channel(channel_id: &str, channel_label: &str, downloaded: bool) {
    let saved = shell_state::load_from_env();
    if !saved.update_remember_last_channel {
        return;
    }
    let mut prefs = load_ui_prefs();
    prefs.last_working_channel = channel_id.to_string();
    prefs.last_working_label = channel_label.to_string();
    if downloaded {
        prefs.last_download_channel = channel_id.to_string();
    }
    save_ui_prefs(&prefs);
}

fn mirror_display_host(mirror_url: &str) -> String {
    let rest = mirror_url
        .trim()
        .strip_prefix("https://")
        .or_else(|| mirror_url.trim().strip_prefix("http://"))
        .unwrap_or(mirror_url.trim());
    rest.trim_end_matches('/').to_string()
}

pub fn apply_mirror_prefix(mirror_url: &str, target_url: &str) -> String {
    let prefix = mirror_url.trim().trim_end_matches('/');
    format!("{prefix}/{}", target_url.trim())
}

fn effective_update_proxy(state: &ShellState) -> Option<String> {
    crate::network_acceleration::winhttp_proxy_spec(&state.update_proxy_url)
        .or_else(|| crate::network_acceleration::winhttp_proxy_spec(&state.custom_proxy_url))
}

fn effective_update_preferred_ip(state: &ShellState) -> Option<String> {
    if let Ok(ip) = normalize_update_preferred_ip(&state.update_preferred_ip) {
        if !ip.is_empty() {
            return Some(ip);
        }
    }
    if state.cloudflare_acceleration_enabled {
        for ip in state.cloudflare_preferred_ips.values() {
            if let Ok(parsed) = ip.parse::<Ipv4Addr>() {
                if is_safe_public_ipv4(parsed)
                    && crate::network_acceleration::is_allowed_cloudflare_ip(parsed)
                {
                    return Some(parsed.to_string());
                }
            }
        }
    }
    None
}

fn channel_config_json(state: &ShellState) -> Value {
    let effective_proxy = effective_update_proxy(state).unwrap_or_default();
    let effective_ip = effective_update_preferred_ip(state).unwrap_or_default();
    let mirrors: Vec<Value> = state
        .update_mirrors
        .iter()
        .map(|entry| {
            json!({
                "url": entry.url,
                "host": mirror_display_host(&entry.url),
                "enabled": entry.enabled,
                "builtin": entry.builtin,
            })
        })
        .collect();
    json!({
        "channelMode": normalize_update_channel_mode(&state.update_channel_mode),
        "mirrorsEnabled": state.update_mirrors_enabled,
        "mirrorLimit": state.update_mirror_limit.clamp(1, MAX_UPDATE_MIRRORS as u8),
        "maxMirrorCapacity": MAX_UPDATE_MIRRORS,
        "mirrors": mirrors,
        "proxyUrl": state.update_proxy_url,
        "effectiveProxyUrl": effective_proxy,
        "preferredIp": state.update_preferred_ip,
        "effectivePreferredIp": effective_ip,
        "rememberLastChannel": state.update_remember_last_channel,
        "includePrerelease": state.update_include_prerelease,
    })
}

fn probe_state_json(probe: &ChannelProbeState) -> Value {
    json!({
        "running": probe.running,
        "checkedAt": probe.checked_at,
        "message": probe.message,
        "bestMirrorUrl": probe.best_mirror_url,
        "bestPreferredIp": probe.best_preferred_ip,
        "bestPreferredIpMs": probe.best_preferred_ip_ms,
        "results": probe.results,
    })
}

fn local_day_yyyymmdd() -> u32 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::{
            Foundation::SYSTEMTIME,
            System::SystemInformation::GetLocalTime,
        };
        let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
        unsafe { GetLocalTime(&mut st) };
        u32::from(st.wYear) * 10_000 + u32::from(st.wMonth) * 100 + u32::from(st.wDay)
    }
    #[cfg(not(windows))]
    {
        20260101
    }
}

fn local_hh_mm() -> String {
    #[cfg(windows)]
    {
        use windows_sys::Win32::{
            Foundation::SYSTEMTIME,
            System::SystemInformation::GetLocalTime,
        };
        let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
        unsafe { GetLocalTime(&mut st) };
        format!("{:02}:{:02}", st.wHour, st.wMinute)
    }
    #[cfg(not(windows))]
    {
        "00:00".to_string()
    }
}

/// Returns the current updater state snapshot for Studio UI (zero heavy I/O).
pub fn state_json() -> Value {
    #[cfg(windows)]
    let startup_managed = island::attached();
    #[cfg(not(windows))]
    let startup_managed = false;
    let ui = load_ui_prefs();
    let shell = shell_state::load_from_env();
    let today = local_day_yyyymmdd();
    let cur = crate::app_version();
    let st = runtime()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    let ready = st.ready_package();
    let missing = st.status == "ready" && ready.is_none();
    let skipped = st
        .latest
        .as_ref()
        .is_some_and(|r| !ui.skipped_version.is_empty() && ui.skipped_version == r.version);
    let should_auto_prompt = !startup_managed && !st.rollback && st.update_available && !missing
        && matches!(st.status.as_str(), "available" | "ready")
        && !skipped
        && ui.last_prompt_day != today;

    json!({
        "repo": GITHUB_REPO,
        "releasesPage": GITHUB_RELEASES_PAGE,
        "currentVersion": cur,
        "status": if missing { "error" } else { &st.status },
        "checkedAt": st.checked_at,
        "updateAvailable": st.update_available,
        "rollback": st.rollback,
        "rollbackVersions": if harbor_app_preferences::trial::active() { Vec::new() } else { rollback::options(cur) },
        "rollbackManualVersions": rollback::MANUAL_ONLY,
        "latest": st.latest,
        "canResolvePackage": st.newer_release().is_some_and(ReleaseInfo::can_resolve_package),
        "downloadedBytes": st.downloaded_bytes,
        "totalBytes": st.total_bytes,
        "percent": st.percent,
        "speedBps": st.speed_bps,
        "verifiedSha256": ready.map(|package| &package.package_sha256),
        "readyToInstall": ready.is_some(),
        "managedInstall": ready.is_some_and(|package| package.managed),
        "error": if missing { "更新包已失效，请重新下载" } else { &st.error },
        "sourceManual": st.source_manual,
        "startupManaged": startup_managed,
        "skippedVersion": ui.skipped_version,
        "shouldAutoPrompt": should_auto_prompt,
        "activeChannel": st.active_channel,
        "attemptSummary": st.attempt_summary,
        "resumedBytes": st.resumed_bytes,
        "lastWorkingChannel": ui.last_working_channel,
        "lastWorkingLabel": ui.last_working_label,
        "channelConfig": channel_config_json(&shell),
        "probe": probe_state_json(&st.probe),
    })
}

pub fn set_channel_config(
    channel_mode: Option<&str>,
    mirrors_enabled: Option<bool>,
    mirror_limit: Option<u8>,
    proxy_url: Option<&str>,
    preferred_ip: Option<&str>,
    remember_last_channel: Option<bool>,
    include_prerelease: Option<bool>,
) -> Result<Value, String> {
    let validated_proxy = match proxy_url {
        Some(raw) => Some(crate::network_acceleration::normalize_custom_proxy(raw)?),
        None => None,
    };
    let validated_ip = match preferred_ip {
        Some(raw) => Some(normalize_update_preferred_ip(raw)?),
        None => None,
    };
    let current = shell_state::load_from_env();
    let target_mode = channel_mode
        .map(normalize_update_channel_mode)
        .unwrap_or_else(|| normalize_update_channel_mode(&current.update_channel_mode));
    if target_mode == "proxy" {
        let candidate_proxy = validated_proxy
            .as_deref()
            .unwrap_or(&current.update_proxy_url);
        let has_proxy = crate::network_acceleration::winhttp_proxy_spec(candidate_proxy)
            .or_else(|| crate::network_acceleration::winhttp_proxy_spec(&current.custom_proxy_url))
            .is_some();
        if !has_proxy {
            return Err("请先填写更新代理地址（如 127.0.0.1:7897），或在下方网络模式中配置全局代理".into());
        }
    }

    let switching = include_prerelease.is_some_and(|enabled| enabled != current.update_include_prerelease);
    let channel_change = if switching {
        let updater = runtime().lock().unwrap_or_else(|error| error.into_inner());
        if !updater.can_check(Check::Manual) {
            return Err("正在检查、下载或安装，请等当前任务结束再切换版本通道".into());
        }
        Some(updater)
    } else {
        None
    };
    shell_state::update_in_env(|state| {
        if let Some(mode) = channel_mode {
            state.update_channel_mode = normalize_update_channel_mode(mode).to_string();
        }
        if let Some(enabled) = mirrors_enabled {
            state.update_mirrors_enabled = enabled;
        }
        if let Some(limit) = mirror_limit {
            state.update_mirror_limit = limit.clamp(1, MAX_UPDATE_MIRRORS as u8);
        }
        if let Some(proxy) = validated_proxy {
            state.update_proxy_url = proxy;
        }
        if let Some(ip) = validated_ip {
            state.update_preferred_ip = ip;
        }
        if let Some(remember) = remember_last_channel {
            state.update_remember_last_channel = remember;
        }
        if let Some(include_pre) = include_prerelease {
            state.update_include_prerelease = include_pre;
        }
    })?;
    if let Some(mut updater) = channel_change {
        updater.clear_channel_result();
        drop(updater);
        wake_island(false);
    }
    crate::notify_studio_state_changed();
    Ok(state_json())
}

pub fn add_mirror(raw_url: &str, prepend: bool) -> Result<Value, String> {
    let normalized = normalize_update_mirror_url(raw_url)?;
    let current = shell_state::load_from_env();
    if current
        .update_mirrors
        .iter()
        .any(|item| item.url.eq_ignore_ascii_case(&normalized))
    {
        return Err("该 GitHub 镜像已在列表中".into());
    }
    if current.update_mirrors.len() >= MAX_UPDATE_MIRRORS {
        return Err(format!("最多支持配置 {MAX_UPDATE_MIRRORS} 个 GitHub 镜像，请先删除不需要的镜像"));
    }
    let entry = UpdateMirrorEntry {
        url: normalized,
        enabled: true,
        builtin: false,
    };
    shell_state::update_in_env(|state| {
        if prepend {
            state.update_mirrors.insert(0, entry);
        } else {
            state.update_mirrors.push(entry);
        }
    })?;
    crate::notify_studio_state_changed();
    Ok(state_json())
}

pub fn remove_mirror(raw_url: &str) -> Result<Value, String> {
    let target = normalize_update_mirror_url(raw_url).unwrap_or_else(|_| raw_url.trim().to_string());
    let mut removed = false;
    shell_state::update_in_env(|state| {
        let before = state.update_mirrors.len();
        state
            .update_mirrors
            .retain(|item| !item.url.eq_ignore_ascii_case(&target));
        removed = state.update_mirrors.len() < before;
    })?;
    if !removed {
        return Err("未找到要删除的镜像项".into());
    }
    crate::notify_studio_state_changed();
    Ok(state_json())
}

pub fn toggle_mirror(raw_url: &str, enabled: bool) -> Result<Value, String> {
    let target = normalize_update_mirror_url(raw_url).unwrap_or_else(|_| raw_url.trim().to_string());
    let mut found = false;
    shell_state::update_in_env(|state| {
        for item in &mut state.update_mirrors {
            if item.url.eq_ignore_ascii_case(&target) {
                item.enabled = enabled;
                found = true;
            }
        }
    })?;
    if !found {
        return Err("未找到对应的镜像项".into());
    }
    crate::notify_studio_state_changed();
    Ok(state_json())
}

pub fn move_mirror(index: usize, direction: &str) -> Result<Value, String> {
    let current = shell_state::load_from_env();
    let len = current.update_mirrors.len();
    if index >= len {
        return Err("镜像序号超出范围".into());
    }
    let target_idx = match direction.trim().to_ascii_lowercase().as_str() {
        "up" => index.saturating_sub(1),
        "down" => (index + 1).min(len - 1),
        "top" => 0,
        "bottom" => len - 1,
        other => match other.parse::<usize>() {
            Ok(idx) if idx < len => idx,
            _ => return Err("无效的排序方向".into()),
        },
    };
    if target_idx == index {
        return Ok(state_json());
    }
    shell_state::update_in_env(|state| {
        if index < state.update_mirrors.len() {
            let target = target_idx.min(state.update_mirrors.len() - 1);
            if target != index {
                let item = state.update_mirrors.remove(index);
                state.update_mirrors.insert(target, item);
            }
        }
    })?;
    crate::notify_studio_state_changed();
    Ok(state_json())
}

pub fn reset_mirrors() -> Result<Value, String> {
    shell_state::update_in_env(|state| {
        state.update_mirrors = default_update_mirrors();
        state.update_mirror_limit = DEFAULT_UPDATE_MIRROR_LIMIT;
        state.update_mirrors_enabled = true;
    })?;
    crate::notify_studio_state_changed();
    Ok(state_json())
}

pub fn sort_mirrors_by_speed() -> Result<Value, String> {
    let results = runtime()
        .lock()
        .map(|g| g.probe.results.clone())
        .unwrap_or_default();
    if !shell_state::load_from_env().update_mirrors.iter().any(|mirror| {
        mirror.enabled && results.get(&mirror.url).is_some_and(|entry| entry.speed_bps.is_some())
    }) {
        return Err("没有测得可用镜像的下载速度，请重新测速".into());
    }
    shell_state::update_in_env(|state| {
        state.update_mirrors.sort_by_key(|mirror| {
            (!mirror.enabled, throughput::rank(results.get(&mirror.url)))
        });
    })?;
    crate::notify_studio_state_changed();
    Ok(state_json())
}

pub fn start_channel_probe(apply_best_ip: bool) -> Result<Value, String> {
    {
        let mut st = runtime().lock().unwrap_or_else(|e| e.into_inner());
        if st.probe.running {
            drop(st);
            return Ok(state_json());
        }
        if matches!(st.status.as_str(), "downloading" | "verifying" | "installing") {
            return Err("请等待本次更新完成后再测速".into());
        }
        st.probe.running = true;
        st.probe.message = "正在从各条线路读取同一安装包的前 64 KiB…".to_string();
        st.probe.results.clear();
        st.probe.best_mirror_url.clear();
        st.probe.best_preferred_ip.clear();
        st.probe.best_preferred_ip_ms = None;
    }
    crate::notify_studio_state_changed();

    if let Err(err) = std::thread::Builder::new()
        .name("harbor-update-channel-probe".to_string())
        .spawn(move || {
            run_channel_probe(apply_best_ip);
        })
    {
        if let Ok(mut st) = runtime().lock() {
            st.probe.running = false;
            st.probe.message = format!("无法启动测速线程：{err}");
        }
        return Err(format!("无法启动更新通道测速：{err}"));
    }
    Ok(state_json())
}

fn run_channel_probe(apply_best_ip: bool) {
    let state = shell_state::load_from_env();
    let latest = runtime().lock().ok().and_then(|st| st.latest.clone());
    let asset = latest.as_ref().filter(|rel| !rel.asset_url.is_empty());
    let url = asset.map(|rel| rel.asset_url.as_str()).unwrap_or(
        "https://github.com/gypg/HarborDesk/releases/latest/download/HarborDock.exe",
    );
    let plan = build_channel_probe_plan(&state, url);
    let first_mirror_url = active_mirrors_from_state(&state).into_iter().next();
    let (mut final_results, best_ip) = std::thread::scope(|scope| {
        let probe = scope.spawn(|| throughput::measure(&plan, asset, None));
        let best_ip = first_mirror_url.as_deref().and_then(|mirror| {
            probe_best_preferred_ip_for_mirror(mirror, &state.update_preferred_ip)
        });
        (probe.join().unwrap_or_default(), best_ip)
    });
    if let Some((ref ip, ms)) = best_ip {
        final_results.insert(
            "__preferred_ip__".to_string(),
            ChannelProbeEntry {
                ok: true,
                latency_ms: Some(ms),
                speed_bps: None,
                status: "ready".to_string(),
                ip: Some(ip.clone()),
                error: String::new(),
            },
        );
        if apply_best_ip || state.update_preferred_ip.trim().is_empty() {
            let ip_copy = ip.clone();
            let _ = shell_state::update_in_env(|saved| {
                saved.update_preferred_ip = ip_copy;
            });
        }
    } else if first_mirror_url.is_some() {
        final_results.insert(
            "__preferred_ip__".to_string(),
            ChannelProbeEntry {
                ok: false,
                latency_ms: None,
                speed_bps: None,
                status: "unavailable".to_string(),
                ip: None,
                error: "当前镜像未匹配到可用的 Cloudflare 优选 IP".to_string(),
            },
        );
    }

    let best_mirror = state.update_mirrors
        .iter()
        .filter(|m| m.enabled)
        .filter_map(|m| {
            final_results
                .get(&m.url)
                .filter(|r| r.ok)
                .and_then(|entry| entry.speed_bps.map(|speed| (m.url.clone(), speed)))
        })
        .min_by_key(|(url, _)| throughput::rank(final_results.get(url)));
    let measured = final_results.values().filter(|entry| entry.speed_bps.is_some()).count();

    let now_hm = local_hh_mm();
    let summary = if let Some((url, speed)) = &best_mirror {
        format!("{measured}/{} 条线路完成 64 KiB 测速，最快镜像 {}（{} KiB/s）",
            plan.len(), mirror_display_host(url), speed / 1024)
    } else if measured > 0 {
        format!("{measured}/{} 条线路完成 64 KiB 测速，未测得镜像下载速度", plan.len())
    } else {
        "未取得有效的安装包片段，下载时沿用原顺序".to_string()
    };

    if let Ok(mut st) = runtime().lock() {
        st.probe.running = false;
        st.probe.checked_at = now_hm;
        st.probe.message = summary;
        st.probe.best_mirror_url = best_mirror.map(|(url, _)| url).unwrap_or_default();
        st.probe.best_preferred_ip = best_ip.as_ref().map(|(ip, _)| ip.clone()).unwrap_or_default();
        st.probe.best_preferred_ip_ms = best_ip.map(|(_, ms)| ms);
        st.probe.results = final_results;
    }
    crate::notify_studio_state_changed();
}

fn probe_best_preferred_ip_for_mirror(mirror_url: &str, custom_ip: &str) -> Option<(String, u64)> {
    let mut ips: Vec<String> = Vec::new();
    if let Ok(ip) = normalize_update_preferred_ip(custom_ip) {
        if !ip.is_empty() {
            ips.push(ip);
        }
    }
    for &octets in crate::network_acceleration::cloudflare_candidates().iter().take(6) {
        let ip = Ipv4Addr::from(octets).to_string();
        if !ips.contains(&ip) {
            ips.push(ip);
        }
    }
    let target_url = apply_mirror_prefix(mirror_url, GITHUB_RELEASES_ATOM);
    let best = Mutex::new(None::<(String, u64)>);
    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for ip in ips {
            let url = target_url.clone();
            let best_ref = &best;
            handles.push(scope.spawn(move || {
                let started = Instant::now();
                if let Ok(body) = http_get_text_with_transport(
                    &url,
                    MAX_RELEASE_API_BYTES,
                    &UpdateTransport::PreferredIp(ip.clone()),
                    3_800,
                ) {
                    if body.contains("<feed") || body.contains("<entry>") {
                        let ms = started.elapsed().as_millis() as u64;
                        let mut guard = best_ref.lock().unwrap_or_else(|e| e.into_inner());
                        if guard.as_ref().is_none_or(|(_, old)| ms < *old) {
                            *guard = Some((ip, ms));
                        }
                    }
                }
            }));
        }
        for handle in handles {
            let _ = handle.join();
        }
    });
    best.into_inner().unwrap_or_else(|e| e.into_inner())
}

fn active_mirrors_from_state(state: &ShellState) -> Vec<String> {
    if !state.update_mirrors_enabled {
        return Vec::new();
    }
    let limit = usize::from(state.update_mirror_limit.clamp(1, MAX_UPDATE_MIRRORS as u8));
    state
        .update_mirrors
        .iter()
        .filter(|entry| entry.enabled)
        .take(limit)
        .map(|entry| entry.url.clone())
        .collect()
}

fn build_channel_probe_plan(state: &ShellState, asset_url: &str) -> Vec<ChannelProbePlanItem> {
    let candidates = build_download_candidates(asset_url, state, "");
    let mut plan = Vec::new();

    for mirror in &state.update_mirrors {
        let mirror_url = mirror.url.as_str();
        let matching: Vec<&DownloadCandidate> = candidates
            .iter()
            .filter(|candidate| candidate.mirror_prefix.as_deref() == Some(mirror_url))
            .collect();
        let chosen = matching
            .iter()
            .find(|candidate| !matches!(candidate.transport, UpdateTransport::PreferredIp(_)))
            .or_else(|| matching.first());
        if let Some(candidate) = chosen {
            plan.push(ChannelProbePlanItem {
                key: mirror_url.to_string(),
                url: candidate.url.clone(),
                transport: candidate.transport.clone(),
            });
        }
    }

    for candidate in candidates.iter().filter(|item| item.mirror_prefix.is_none()) {
        let key = match candidate.transport {
            UpdateTransport::SystemProxy => "__system__",
            UpdateTransport::DirectNoProxy => "__direct__",
            UpdateTransport::CustomProxy(_) => "__proxy__",
            _ => continue,
        };
        plan.push(ChannelProbePlanItem {
            key: key.to_string(),
            url: candidate.url.clone(),
            transport: candidate.transport.clone(),
        });
    }

    plan
}

fn base_official_transport(state: &ShellState) -> UpdateTransport {
    match resolve_github_proxy_choice_from_state(state) {
        GitHubProxyChoice::Custom(proxy) => UpdateTransport::CustomProxy(proxy),
        GitHubProxyChoice::Direct => UpdateTransport::DirectNoProxy,
        GitHubProxyChoice::Auto => UpdateTransport::SystemProxy,
    }
}

fn push_unique_candidate(list: &mut Vec<DownloadCandidate>, item: DownloadCandidate) {
    if !list
        .iter()
        .any(|existing| existing.url == item.url && existing.transport == item.transport)
    {
        list.push(item);
    }
}

fn build_download_candidates(
    canonical_url: &str,
    state: &ShellState,
    last_working_channel: &str,
) -> Vec<DownloadCandidate> {
    let mode = normalize_update_channel_mode(&state.update_channel_mode);
    let mirrors = active_mirrors_from_state(state);
    let effective_ip = effective_update_preferred_ip(state);
    let base_transport = base_official_transport(state);
    let mut list = Vec::new();

    let add_mirrors = |target: &mut Vec<DownloadCandidate>, transport: &UpdateTransport| {
        for (idx, mirror) in mirrors.iter().enumerate() {
            let host = mirror_display_host(mirror);
            let label = match transport {
                UpdateTransport::PreferredIp(ip) => format!("优选 IP · {host} ({ip})"),
                UpdateTransport::CustomProxy(_) => format!("代理镜像 #{} · {host}", idx + 1),
                _ => format!("镜像 #{} · {host}", idx + 1),
            };
            let id = match transport {
                UpdateTransport::PreferredIp(ip) => format!("preferred-ip:{mirror}@{ip}"),
                UpdateTransport::CustomProxy(proxy) => format!("proxy-mirror:{mirror}@{proxy}"),
                _ => format!("mirror:{mirror}"),
            };
            push_unique_candidate(
                target,
                DownloadCandidate {
                    id,
                    label,
                    mirror_prefix: Some(mirror.clone()),
                    url: apply_mirror_prefix(mirror, canonical_url),
                    transport: transport.clone(),
                },
            );
        }
    };

    match mode {
        "mirror" => {
            add_mirrors(&mut list, &base_transport);
            if let Some(ip) = effective_ip {
                if let Some(first_mirror) = mirrors.first() {
                    let host = mirror_display_host(first_mirror);
                    push_unique_candidate(
                        &mut list,
                        DownloadCandidate {
                            id: format!("preferred-ip:{first_mirror}@{ip}"),
                            label: format!("优选 IP 回退 · {host} ({ip})"),
                            mirror_prefix: Some(first_mirror.clone()),
                            url: apply_mirror_prefix(first_mirror, canonical_url),
                            transport: UpdateTransport::PreferredIp(ip),
                        },
                    );
                }
            }
            push_unique_candidate(
                &mut list,
                DownloadCandidate {
                    id: "system".to_string(),
                    label: "默认网络（系统回退）".to_string(),
                    mirror_prefix: None,
                    url: canonical_url.to_string(),
                    transport: UpdateTransport::SystemProxy,
                },
            );
            push_unique_candidate(
                &mut list,
                DownloadCandidate {
                    id: "direct".to_string(),
                    label: "官方直连（兜底）".to_string(),
                    mirror_prefix: None,
                    url: canonical_url.to_string(),
                    transport: UpdateTransport::DirectNoProxy,
                },
            );
        }
        "preferred-ip" => {
            if let Some(ip) = effective_ip {
                let parsed = ip.parse::<Ipv4Addr>().ok();
                let is_cf_ip = parsed
                    .is_some_and(crate::network_acceleration::is_allowed_cloudflare_ip);
                if !is_cf_ip {
                    push_unique_candidate(
                        &mut list,
                        DownloadCandidate {
                            id: format!("preferred-ip-direct:{ip}"),
                            label: format!("优选 IP 直连官方 ({ip})"),
                            mirror_prefix: None,
                            url: canonical_url.to_string(),
                            transport: UpdateTransport::PreferredIp(ip.clone()),
                        },
                    );
                }
                if !mirrors.is_empty() {
                    add_mirrors(&mut list, &UpdateTransport::PreferredIp(ip.clone()));
                } else if is_cf_ip {
                    push_unique_candidate(
                        &mut list,
                        DownloadCandidate {
                            id: format!("preferred-ip-direct:{ip}"),
                            label: format!("优选 IP 直连 ({ip})"),
                            mirror_prefix: None,
                            url: canonical_url.to_string(),
                            transport: UpdateTransport::PreferredIp(ip),
                        },
                    );
                }
            }
            add_mirrors(&mut list, &UpdateTransport::DirectNoProxy);
            push_unique_candidate(
                &mut list,
                DownloadCandidate {
                    id: "direct".to_string(),
                    label: "官方直连（回退）".to_string(),
                    mirror_prefix: None,
                    url: canonical_url.to_string(),
                    transport: UpdateTransport::DirectNoProxy,
                },
            );
            push_unique_candidate(
                &mut list,
                DownloadCandidate {
                    id: "system".to_string(),
                    label: "默认网络（系统回退）".to_string(),
                    mirror_prefix: None,
                    url: canonical_url.to_string(),
                    transport: UpdateTransport::SystemProxy,
                },
            );
        }
        "proxy" => {
            if let Some(proxy) = effective_update_proxy(state) {
                push_unique_candidate(
                    &mut list,
                    DownloadCandidate {
                        id: format!("proxy:{proxy}"),
                        label: format!("代理下载 · {proxy}"),
                        mirror_prefix: None,
                        url: canonical_url.to_string(),
                        transport: UpdateTransport::CustomProxy(proxy.clone()),
                    },
                );
                add_mirrors(&mut list, &UpdateTransport::CustomProxy(proxy));
            }
            push_unique_candidate(
                &mut list,
                DownloadCandidate {
                    id: "system".to_string(),
                    label: "默认网络（系统回退）".to_string(),
                    mirror_prefix: None,
                    url: canonical_url.to_string(),
                    transport: UpdateTransport::SystemProxy,
                },
            );
        }
        "direct" => {
            push_unique_candidate(
                &mut list,
                DownloadCandidate {
                    id: "system".to_string(),
                    label: "默认网络（系统）".to_string(),
                    mirror_prefix: None,
                    url: canonical_url.to_string(),
                    transport: UpdateTransport::SystemProxy,
                },
            );
            push_unique_candidate(
                &mut list,
                DownloadCandidate {
                    id: "direct".to_string(),
                    label: "官方直连（无代理）".to_string(),
                    mirror_prefix: None,
                    url: canonical_url.to_string(),
                    transport: UpdateTransport::DirectNoProxy,
                },
            );
        }
        _ => {
            if let Some(ip) = effective_ip {
                if let Some(first_mirror) = mirrors.first() {
                    let host = mirror_display_host(first_mirror);
                    push_unique_candidate(
                        &mut list,
                        DownloadCandidate {
                            id: format!("preferred-ip:{first_mirror}@{ip}"),
                            label: format!("优选 IP · {host} ({ip})"),
                            mirror_prefix: Some(first_mirror.clone()),
                            url: apply_mirror_prefix(first_mirror, canonical_url),
                            transport: UpdateTransport::PreferredIp(ip),
                        },
                    );
                }
            }
            add_mirrors(&mut list, &UpdateTransport::SystemProxy);
            push_unique_candidate(
                &mut list,
                DownloadCandidate {
                    id: "system".to_string(),
                    label: "默认网络（系统）".to_string(),
                    mirror_prefix: None,
                    url: canonical_url.to_string(),
                    transport: UpdateTransport::SystemProxy,
                },
            );
            push_unique_candidate(
                &mut list,
                DownloadCandidate {
                    id: "direct".to_string(),
                    label: "官方直连（无代理）".to_string(),
                    mirror_prefix: None,
                    url: canonical_url.to_string(),
                    transport: UpdateTransport::DirectNoProxy,
                },
            );
            let global_proxy_active = matches!(base_transport, UpdateTransport::CustomProxy(_));
            let proxy = crate::network_acceleration::winhttp_proxy_spec(&state.update_proxy_url)
                .map(UpdateTransport::CustomProxy)
                .unwrap_or(base_transport);
            if let UpdateTransport::CustomProxy(proxy) = proxy {
                let position = if global_proxy_active { 0 } else { list.len() };
                list.insert(
                    position,
                    DownloadCandidate {
                        id: format!("proxy:{proxy}"),
                        label: format!("自定义代理 · {proxy}"),
                        mirror_prefix: None,
                        url: canonical_url.to_string(),
                        transport: UpdateTransport::CustomProxy(proxy),
                    },
                );
            }
            if state.update_remember_last_channel && !last_working_channel.trim().is_empty() {
                if let Some(pos) = list.iter().position(|item| item.id == last_working_channel) {
                    if pos > 0 {
                        let remembered = list.remove(pos);
                        list.insert(0, remembered);
                    }
                }
            }
        }
    }

    list
}

pub fn mark_prompted_today() {
    let mut prefs = load_ui_prefs();
    prefs.last_prompt_day = local_day_yyyymmdd();
    save_ui_prefs(&prefs);
}

pub fn skip_version(version: &str) {
    let clean = normalize_version_str(version);
    if clean.is_empty() {
        return;
    }
    let mut prefs = load_ui_prefs();
    prefs.skipped_version = clean;
    prefs.last_prompt_day = local_day_yyyymmdd();
    save_ui_prefs(&prefs);
    wake_island(false);
}

fn wake_island(automatic: bool) {
    #[cfg(windows)]
    island::wake(automatic);
    #[cfg(not(windows))]
    let _ = automatic;
}

fn timed_update<Output>(stage: &'static str, operation: impl FnOnce() -> Output) -> Output {
    let started = Instant::now();
    let result = operation();
    harbor_app_preferences::runtime_log::info(
        "updater",
        format!("{stage}耗时 {} ms", started.elapsed().as_millis()),
    );
    result
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Check {
    Manual,
    Startup,
    Retry,
}

impl UpdaterRuntime {
    fn can_check(&self, request: Check) -> bool {
        match request {
            Check::Manual => !matches!(self.status.as_str(), "checking" | "downloading" | "verifying" | "installing"),
            Check::Startup => !self.probe.running && self.status == "idle",
            Check::Retry => !self.probe.running && !self.source_manual && self.status == "error" && self.latest.is_none(),
        }
    }
}

/// Starts an asynchronous GitHub Releases check in a background thread.
pub fn start_check(manual: bool) -> Value {
    check_with(if manual { Check::Manual } else { Check::Startup }, fetch_latest_github_release)
}

fn check_with(
    request: Check,
    fetch: impl FnOnce(&str) -> Result<Option<ReleaseInfo>, String> + Send + 'static,
) -> Value {
    let current = crate::app_version().to_string();
    let manual = request == Check::Manual;
    {
        let mut st = runtime().lock().unwrap_or_else(|e| e.into_inner());
        if manual && st.status == "checking" {
            st.source_manual = true;
        }
        if !st.can_check(request) {
            drop(st);
            return state_json();
        }
        if st.rollback {
            st.record_release(None);
        }
        st.status = "checking".to_string();
        st.current_version = current.clone();
        st.error.clear();
        st.source_manual = manual;
        st.active_channel = "正在选择更新通道…".to_string();
        st.attempt_summary.clear();
    }

    wake_island(false);
    let worker = std::thread::Builder::new()
        .name("harbor-github-update-check".to_string())
        .spawn(move || {
            let outcome = timed_update("检查版本", || fetch(&current));
            let now_hm = local_hh_mm();
            let mut st = runtime().lock().unwrap_or_else(|e| e.into_inner());
            st.checked_at = now_hm;
            match outcome {
                Ok(latest) => st.record_release(latest),
                Err(err) => {
                    st.record_release(None);
                    harbor_app_preferences::runtime_log::warn(
                        "updater",
                        format!("检查更新失败：{err}"),
                    );
                    st.error = err;
                    st.status = "error".to_string();
                }
            }
            let automatic = !st.source_manual;
            drop(st);
            wake_island(automatic);
            crate::notify_studio_state_changed();
        });

    if let Err(error) = worker {
        let mut state = runtime().lock().unwrap_or_else(|error| error.into_inner());
        state.record_release(None);
        state.status = "error".into();
        state.error = error.to_string();
        drop(state);
        wake_island(!manual);
    }
    state_json()
}

fn active_download(ticket: &Arc<AtomicBool>) -> Option<std::sync::MutexGuard<'static, UpdaterRuntime>> {
    let state = runtime().lock().unwrap_or_else(|error| error.into_inner());
    state.owns_download(ticket).then_some(state)
}

/// Starts streaming download of the detected update asset in a background thread.
pub fn start_download() -> Result<Value, String> {
    download_with(None, perform_download_and_stage)
}

pub fn select_rollback(version: &str) -> Result<Value, String> {
    harbor_app_preferences::trial::require_daily()?;
    runtime().lock().unwrap_or_else(|error| error.into_inner()).select_rollback(version)?;
    wake_island(false);
    Ok(state_json())
}

pub fn download_rollback(version: &str) -> Result<Value, String> {
    harbor_app_preferences::trial::require_daily()?;
    transfer_selection(Some(version), true, perform_download_and_stage)
}

fn download_with(
    expected_version: Option<&str>,
    transfer: impl FnOnce(&mut ReleaseInfo, &Arc<AtomicBool>) -> Result<StagedPackage, String> + Send + 'static,
) -> Result<Value, String> {
    transfer_selection(expected_version, false, transfer)
}

fn transfer_selection(
    expected_version: Option<&str>,
    rollback: bool,
    transfer: impl FnOnce(&mut ReleaseInfo, &Arc<AtomicBool>) -> Result<StagedPackage, String> + Send + 'static,
) -> Result<Value, String> {
    let (mut release, cancel) = {
        let mut st = runtime().lock().unwrap_or_else(|e| e.into_inner());
        if matches!(st.status.as_str(), "checking" | "downloading" | "verifying" | "installing") {
            drop(st);
            return Ok(state_json());
        }
        if st.probe.running {
            return Err("更新线路正在测速，请稍后下载".into());
        }
        if rollback != st.rollback {
            return Err("版本选择已变化，请重新确认升级或回退".into());
        }
        let Some(rel) = st.selected_release().cloned() else {
            return Err("没有比当前程序更新的版本，请重新检查更新".into());
        };
        let downloadable = matches!(st.status.as_str(), "available" | "error")
            || (st.status == "ready" && st.ready_package().is_none());
        if expected_version.is_some_and(|version| rel.version != version || !downloadable) {
            return Err("更新状态已变化，请查看当前版本".into());
        }
        if !rel.has_download() && !rel.can_resolve_package() {
            return Err("无法确认更新版本，请重新检查更新".into());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        st.begin_transfer(rel.asset_size, 0);
        st.staged = None;
        st.error.clear();
        st.cancel_flag = Some(cancel.clone());
        st.active_channel = "正在连接更新下载通道…".to_string();
        st.attempt_summary.clear();
        (rel, cancel)
    };

    wake_island(false);
    crate::notify_studio_state_changed();
    let ticket = cancel.clone();
    let worker = std::thread::Builder::new()
        .name("harbor-github-update-download".to_string())
        .spawn(move || {
            static STAGING: Mutex<()> = Mutex::new(());
            let _writer = STAGING.lock().unwrap_or_else(|error| error.into_inner());
            if cancel.load(AtomicOrdering::Acquire) { return; }
            let res = timed_update("下载及暂存总计", || transfer(&mut release, &cancel));
            let Some(mut st) = active_download(&cancel) else { return };
            st.cancel_flag = None;
            st.speed_bps = 0;
            match res {
                Ok(package) => {
                    st.staged = Some(package);
                    st.percent = 100;
                    st.error.clear();
                    st.status = "ready".to_string();
                }
                Err(err) => {
                    harbor_app_preferences::runtime_log::error(
                        "updater",
                        format!("下载更新失败：{err}"),
                    );
                    st.error = err;
                    st.status = "error".to_string();
                }
            }
            drop(st);
            wake_island(false);
            crate::notify_studio_state_changed();
        });

    if let Err(error) = worker {
        if let Some(mut state) = active_download(&ticket) {
            state.cancel_active();
            state.error = error.to_string();
            state.status = "error".into();
        }
        wake_island(false);
        return Err(error.to_string());
    }
    Ok(state_json())
}

pub fn cancel_download() -> Value {
    runtime().lock().unwrap_or_else(|error| error.into_inner()).cancel_active();
    wake_island(false);
    crate::notify_studio_state_changed();
    state_json()
}

/// Launches the detached self-replacement script and returns Ok so the caller can exit cleanly.
pub fn install_staged_update(version: &str, target: &str, rollback: bool) -> Result<String, String> {
    if rollback {
        harbor_app_preferences::trial::require_daily()?;
    }
    let build = crate::build_info();
    let package = {
        let mut state = runtime().lock().unwrap_or_else(|error| error.into_inner());
        if state.rollback != rollback {
            return Err("版本选择已变化，请重新确认升级或回退".into());
        }
        let package = state.confirm_install(version, target, &build.executable_path)?.clone();
        state.status = "installing".into();
        package
    };
    wake_island(false);
    if let Err(error) = install::launch(build, &package, version) {
        let mut state = runtime().lock().unwrap_or_else(|error| error.into_inner());
        state.staged = None;
        state.status = "error".into();
        state.error = error.clone();
        wake_island(false);
        return Err(error);
    }
    let action = if rollback { "回退至" } else { "安装" };
    Ok(format!("正在{action} HarborDock v{version} 并自动重启…"))
}

fn updates_dir() -> Result<PathBuf, String> {
    let base = harbor_app_preferences::local_app_data_from_env()
        .ok_or_else(|| "未找到 LOCALAPPDATA 环境变量".to_string())?;
    Ok(base.join("HarborDesk").join("updates"))
}

enum ChannelCheck {
    Complete(Option<ReleaseInfo>),
    MissingAssets(ReleaseInfo),
}

fn resolve_channel(
    current_version: &str,
    previous: Option<ReleaseInfo>,
    attempt: Result<Option<ReleaseInfo>, String>,
    candidate: &DownloadCandidate,
    fetch: impl FnOnce(&str) -> Option<String>,
) -> Result<ChannelCheck, String> {
    let mut release = match (previous, attempt) {
        (None, Err(error)) => return Err(error),
        (None, Ok(None)) => return Ok(ChannelCheck::Complete(None)),
        (Some(pending), Ok(Some(next))) if compare_versions(&next.version, &pending.version) == Ordering::Less => pending,
        (_, Ok(Some(next))) => next,
        (Some(pending), _) => pending,
    };
    if compare_versions(&release.version, current_version) == Ordering::Greater && !release.has_download() {
        release.recover_from_manifest(candidate, fetch);
        if !release.has_download() {
            return Ok(ChannelCheck::MissingAssets(release));
        }
    }
    Ok(ChannelCheck::Complete(Some(release)))
}

fn fetch_tag_assets(
    release: &ReleaseInfo,
    candidate: &DownloadCandidate,
    include_prerelease: bool,
) -> Option<ReleaseInfo> {
    let api = format!("https://api.github.com/repos/{GITHUB_REPO}/releases/tags/{}", release.tag_name);
    let url = candidate.mirror_prefix.as_ref().map_or_else(|| api.clone(), |prefix| apply_mirror_prefix(prefix, &api));
    let started = Instant::now();
    let official = candidate.mirror_prefix.is_none();
    let source = if official { "官方" } else { "镜像" };
    let result = http_get_buffer(&url, MAX_RELEASE_API_BYTES, &candidate.transport, 5_000, None)
        .and_then(|response| {
            response::tag_assets(&response.body, &release.tag_name, include_prerelease, official)
        });
    let elapsed = started.elapsed().as_millis();
    match result {
        Ok(full) => {
            let status = match &full.official_checksums {
                Some(checksums) if checksums.delta.is_some() => "已匹配差分",
                Some(_) => "已核对摘要，无适用差分",
                None if official => "附件齐全，未取得可复用的官方摘要",
                None => "附件齐全，仍需核对官方摘要",
            };
            harbor_app_preferences::runtime_log::info(
                "updater", format!("补查{source}同版附件：{status}，耗时 {elapsed} ms"),
            );
            Some(full)
        }
        Err(error) => {
            harbor_app_preferences::runtime_log::warn(
                "updater",
                format!("补查{source}同版附件失败：{}，耗时 {elapsed} ms", error.diagnostic()),
            );
            None
        }
    }
}

fn fetch_latest_github_release(current_version: &str) -> Result<Option<ReleaseInfo>, String> {
    let state = shell_state::load_from_env();
    let ui = load_ui_prefs();
    let include_prerelease = state.update_include_prerelease;
    let candidates =
        build_download_candidates(GITHUB_RELEASES_ATOM, &state, &ui.last_working_channel);
    let mut errors = Vec::new();
    let mut incomplete: Option<ReleaseInfo> = None;

    for (idx, candidate) in candidates.iter().enumerate() {
        if let Ok(mut st) = runtime().lock() {
            st.active_channel = candidate.label.clone();
            if incomplete.is_some() {
                st.attempt_summary = format!("已读到新版本，正在通过 {} 补查安装包和校验清单", candidate.label);
            } else if idx > 0 {
                st.attempt_summary = format!("前序通道不可达，正在尝试 {}", candidate.label);
            }
        }
        let mut attempt = if let Some(prefix) = &candidate.mirror_prefix {
            fetch_latest_via_mirror_atom(
                prefix,
                &candidate.transport,
                include_prerelease,
                current_version,
            )
        } else {
            fetch_latest_official_with_transport(
                &candidate.transport,
                include_prerelease,
                current_version,
            )
        };
        if let Ok(Some(release)) = &mut attempt {
            if release.can_resolve_package() && compare_versions(&release.version, current_version).is_gt() {
                if let Some(full) = fetch_tag_assets(release, candidate, include_prerelease) {
                    *release = full;
                }
            }
        }
        match resolve_channel(current_version, incomplete.take(), attempt, candidate, |url| {
            http_get_text_with_transport(url, MAX_SUMS_BYTES, &candidate.transport, 5_000).ok()
        }) {
            Ok(ChannelCheck::MissingAssets(release)) => {
                harbor_app_preferences::runtime_log::warn(
                    "updater",
                    format!("通道 [{}] 仅返回 {} 的部分发布信息，继续补查", candidate.label, release.tag_name),
                );
                incomplete = Some(release);
            }
            Ok(ChannelCheck::Complete(rel)) => {
                remember_working_channel(&candidate.id, &candidate.label, false);
                if let Ok(mut st) = runtime().lock() {
                    st.active_channel = candidate.label.clone();
                    if idx > 0 {
                        st.attempt_summary = format!("已自动回退并通过 {} 完成检查", candidate.label);
                    } else {
                        st.attempt_summary = format!("通过 {} 检查成功", candidate.label);
                    }
                }
                return Ok(rel);
            }
            Err(err) => {
                harbor_app_preferences::runtime_log::warn(
                    "updater",
                    format!("检查更新通道 [{}] 失败：{err}", candidate.label),
                );
                errors.push(format!("{}：{}", candidate.label, err));
            }
        }
    }
    if incomplete.is_some() {
        if let Ok(mut state) = runtime().lock() {
            state.attempt_summary = "附件信息不完整，下载时将按版本核对发布清单".into();
        }
        return Ok(incomplete);
    }
    Err(errors
        .first()
        .cloned()
        .unwrap_or_else(|| "所有更新通道均不可达，请检查网络、镜像或代理设置".to_string()))
}

fn fetch_latest_official_with_transport(
    transport: &UpdateTransport,
    include_prerelease: bool,
    _current_version: &str,
) -> Result<Option<ReleaseInfo>, String> {
    match http_get_text_with_transport(GITHUB_RELEASES_API, MAX_RELEASE_API_BYTES, transport, 12_000)
        .and_then(|raw| {
            parse_release_feed(&raw, include_prerelease, true)
        }) {
        Ok(rel) => Ok(rel),
        Err(api_err) => {
            harbor_app_preferences::runtime_log::warn(
                "updater",
                format!("GitHub API 获取发布列表失败，自动切换 Atom 兜底通道：{api_err}"),
            );
            fetch_latest_via_atom_url(
                GITHUB_RELEASES_ATOM,
                None,
                transport,
                include_prerelease,
            )
            .map_err(|atom_err| format!("{api_err}（Atom 备用：{atom_err}）"))
        }
    }
}

fn fetch_latest_via_mirror_atom(
    mirror_prefix: &str,
    transport: &UpdateTransport,
    include_prerelease: bool,
    current_version: &str,
) -> Result<Option<ReleaseInfo>, String> {
    let atom_url = apply_mirror_prefix(mirror_prefix, GITHUB_RELEASES_ATOM);
    match fetch_latest_via_atom_url(&atom_url, Some(mirror_prefix), transport, include_prerelease) {
        Ok(rel) => Ok(rel),
        Err(atom_err) => {
            let api_url = apply_mirror_prefix(mirror_prefix, GITHUB_RELEASES_API);
            http_get_text_with_transport(&api_url, MAX_RELEASE_API_BYTES, transport, 10_000)
                .and_then(|raw| {
                    parse_github_releases_json_with_options(
                        &raw,
                        current_version,
                        include_prerelease,
                    )
                })
                .map_err(|_| atom_err)
        }
    }
}

fn fetch_latest_via_atom_url(
    atom_url: &str,
    mirror_prefix: Option<&str>,
    transport: &UpdateTransport,
    include_prerelease: bool,
) -> Result<Option<ReleaseInfo>, String> {
    let atom_xml = http_get_text_with_transport(atom_url, MAX_RELEASE_API_BYTES, transport, 12_000)?;
    if !atom_xml.contains("<feed") && !atom_xml.contains("<entry>") {
        return Err("镜像返回非 Atom 发布页内容".into());
    }
    let Some(mut rel) = parse_github_releases_atom_with_options(&atom_xml, include_prerelease)? else {
        return Ok(None);
    };
    let canonical_assets = format!(
        "https://github.com/{GITHUB_REPO}/releases/expanded_assets/{}",
        rel.tag_name
    );
    let assets_url = match mirror_prefix {
        Some(prefix) => apply_mirror_prefix(prefix, &canonical_assets),
        None => canonical_assets,
    };
    if let Ok(assets_html) =
        http_get_text_with_transport(&assets_url, MAX_RELEASE_API_BYTES, transport, 12_000)
    {
        let (asset_name, asset_url, sha256_url) =
            parse_github_expanded_assets_html(&assets_html, &rel.tag_name);
        if !asset_url.is_empty() {
            rel.asset_name = asset_name;
            rel.asset_url = asset_url;
        }
        if sha256_url.is_some() {
            rel.sha256_url = sha256_url;
        }
    }
    Ok(Some(rel))
}

fn build_checksum_candidates(sums_url: &str, state: &ShellState) -> Vec<DownloadCandidate> {
    build_download_candidates(sums_url, state, "")
}

fn release_cdn(
    public_base: Option<&str>,
    release: &ReleaseInfo,
    state: &ShellState,
) -> Option<DownloadCandidate> {
    let base = public_base?.trim();
    let version = &release.version;
    let tag = &release.tag_name;
    let name = &release.asset_name;
    if normalize_update_channel_mode(&state.update_channel_mode) != "auto"
        || !state.update_mirrors_enabled
        || !base.starts_with("https://")
        || Version::parse(version).is_err()
        || !version.bytes().all(|byte| byte.is_ascii_alphanumeric() || b".-".contains(&byte))
        || tag != &format!("v{version}")
        || (name != "HarborDock.exe" && name != &format!("HarborDock-{version}-windows-x64-public.zip"))
        || release.asset_url != format!("https://github.com/{GITHUB_REPO}/releases/download/{tag}/{name}")
    {
        return None;
    }
    let base = normalize_update_mirror_url(base).ok()?;
    if base.contains('%') || parse_http_url(&base).ok()?.2 != 443 {
        return None;
    }
    Some(DownloadCandidate {
        id: "release-cdn".into(),
        label: "HarborDock 分发节点".into(),
        url: format!("{base}{tag}/{name}"),
        transport: base_official_transport(state),
        mirror_prefix: None,
    })
}

fn fetch_expected_sha256(
    candidates: &[DownloadCandidate],
    asset_name: &str,
    cancel: &AtomicBool,
    automatic: bool,
) -> Result<portable::Checksums, String> {
    let mut remaining = candidates;
    if automatic && candidates.first().is_some_and(|source| source.mirror_prefix.is_none()) {
        let count = candidates.iter().take(2).take_while(|source| source.mirror_prefix.is_none()).count();
        remaining = &candidates[count..];
        let (sender, receiver) = std::sync::mpsc::channel();
        for source in candidates[..count].iter().chain((count == 1).then_some(&candidates[0])) {
            if cancel.load(AtomicOrdering::Acquire) {
                return Err("__CANCELLED__".into());
            }
            let source = source.clone();
            let reply = sender.clone();
            let _ = std::thread::Builder::new().name("harbor-update-checksums".into()).spawn(move || {
                let text = http_get_text_with_transport(
                    &source.url, MAX_SUMS_BYTES, &source.transport, 5_000,
                ).ok();
                let _ = reply.send(text);
            });
            if let Ok(Some(raw)) = receiver.recv_timeout(std::time::Duration::from_millis(900)) {
                if let Some(sums) = portable::Checksums::parse(&raw, asset_name) {
                    return Ok(sums);
                }
            }
        }
        drop(sender);
        let started = Instant::now();
        while !cancel.load(AtomicOrdering::Acquire) && started.elapsed().as_secs() < 6 {
            match receiver.recv_timeout(std::time::Duration::from_millis(100)) {
                Ok(Some(raw)) => {
                    if let Some(sums) = portable::Checksums::parse(&raw, asset_name) {
                        return Ok(sums);
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                _ => {}
            }
        }
    }
    for candidate in remaining {
        if cancel.load(AtomicOrdering::Relaxed) {
            break;
        }
        if let Ok(raw) = http_get_text_with_transport(
            &candidate.url,
            MAX_SUMS_BYTES,
            &candidate.transport,
            10_000,
        ) {
            if let Some(checksums) = portable::Checksums::parse(&raw, asset_name) {
                return Ok(checksums);
            }
        }
    }
    Err(format!("无法获取 {asset_name} 的 SHA-256 校验值，请切换通道或重试"))
}

fn resolve_download(
    release: &mut ReleaseInfo,
    sources: &[DownloadCandidate],
    cancel: &AtomicBool,
    mut fetch: impl FnMut(&DownloadCandidate, &str) -> Option<String>,
) -> Result<portable::Checksums, String> {
    for source in sources {
        if cancel.load(AtomicOrdering::Relaxed) {
            return Err("__CANCELLED__".into());
        }
        if let Some(checksums) = release.recover_from_manifest(source, |url| fetch(source, url)) {
            return Ok(checksums);
        }
    }
    Err(format!("未能取得 {} 的 Windows 更新校验清单，尚未安装。请重试下载。", release.tag_name))
}

fn perform_download_and_stage(
    rel: &mut ReleaseInfo,
    cancel: &Arc<AtomicBool>,
) -> Result<StagedPackage, String> {
    let mut state = shell_state::load_from_env();
    if normalize_update_channel_mode(&state.update_channel_mode) == "preferred-ip"
        && effective_update_preferred_ip(&state).is_none()
    {
        if let Some(first_mirror) = active_mirrors_from_state(&state).first() {
            if let Some(mut st) = active_download(cancel) {
                st.active_channel = "正在探测 Cloudflare 优选 IP…".to_string();
            }
            crate::notify_studio_state_changed();
            if let Some((ip, _)) = probe_best_preferred_ip_for_mirror(first_mirror, "") {
                let _active = active_download(cancel).ok_or("__CANCELLED__")?;
                let _ = shell_state::update_in_env(|saved| {
                    saved.update_preferred_ip = ip.clone();
                });
                state.update_preferred_ip = ip;
            }
        }
    }

    let ui = load_ui_prefs();
    let remembered = if ui.last_download_channel.is_empty() {
        &ui.last_working_channel
    } else {
        &ui.last_download_channel
    };
    #[cfg(windows)]
    let managed = install::requires_bundle(Path::new(&crate::build_info().executable_path));
    #[cfg(not(windows))]
    let managed = false;
    let automatic = state.update_channel_mode == "auto";
    if !managed && automatic && rel.official_checksums.is_none() && rel.tag_name == format!("v{}", rel.version) {
        if let Some(official) = build_download_candidates(&rel.manifest_url(), &state, remembered)
            .into_iter().find(|candidate| candidate.mirror_prefix.is_none())
        {
            if let Some(mut runtime) = active_download(cancel) {
                runtime.attempt_summary = "正在核对同版本 GitHub 官方附件摘要".into();
            }
            if let Some(full) = fetch_tag_assets(rel, &official, state.update_include_prerelease)
                .filter(|full| full.official_checksums.is_some())
            {
                *rel = full;
                active_download(cancel).ok_or("__CANCELLED__")?.latest = Some(rel.clone());
            }
        }
    }
    if cancel.load(AtomicOrdering::Acquire) { return Err("__CANCELLED__".into()); }
    let bundle = format!("HarborDock-{}-windows-x64-public.zip", rel.version);
    if managed && rel.asset_name != bundle {
        rel.asset_name.clear();
        rel.asset_size = 0;
        rel.asset_url.clear();
    }
    let recovered = if rel.can_resolve_package() {
        let sources = build_download_candidates(&rel.manifest_url(), &state, remembered);
        let checksums = timed_update("补查同版清单", || {
            resolve_download(rel, &sources, cancel, |source, url| {
                if let Some(mut runtime) = active_download(cancel) {
                    runtime.active_channel = source.label.clone();
                    runtime.attempt_summary = "正在补查同版本 Windows 更新包与 SHA-256 校验清单".into();
                }
                http_get_text_with_transport(url, MAX_SUMS_BYTES, &source.transport, 10_000).ok()
            })
        })?;
        if let Some(mut runtime) = active_download(cancel) {
            runtime.latest = Some(rel.clone());
            runtime.total_bytes = rel.asset_size;
        }
        Some(checksums)
    } else {
        None
    };
    if managed && rel.asset_name != bundle {
        return Err("安装版需要同版 Windows ZIP，暂未取得完整安装清单，请重试下载".into());
    }
    delta::prefer(rel, managed, cancel, |asset| {
        let mut candidates = build_download_candidates(&asset.asset_url, &state, remembered);
        if let Some(cdn) = release_cdn(option_env!("HARBORDOCK_RELEASE_CDN"), asset, &state) {
            candidates.push(cdn);
        }
        let url = asset.sha256_url.as_deref().ok_or("发布页缺少 SHA-256 校验清单")?;
        let sources = build_checksum_candidates(url, &state);
        let pinned = asset.official_checksums.as_ref();
        download_from_candidates(asset, cancel, automatic, candidates, sources, pinned.cloned().or_else(|| recovered.clone()), managed)
    })
}

fn download_from_candidates(
    rel: &ReleaseInfo,
    cancel: &Arc<AtomicBool>,
    automatic: bool,
    mut candidates: Vec<DownloadCandidate>,
    mut sources: Vec<DownloadCandidate>,
    recovered: Option<portable::Checksums>,
    managed: bool,
) -> Result<StagedPackage, String> {
    let root = updates_dir()?;
    let ver_dir = root.join(sanitize_dir_segment(&rel.version));
    fs::create_dir_all(&ver_dir).map_err(|e| format!("创建更新暂存目录失败：{e}"))?;
    harbor_update_installer::safe_directory(&ver_dir)?;

    let safe_name = sanitize_file_name(&rel.asset_name);
    let part_path = ver_dir.join(format!("{safe_name}.part"));
    let final_path = ver_dir.join(&safe_name);
    let is_delta = rel.delta_asset().is_some();
    let kind = if is_delta { "增量包" } else { "完整包" };
    if let Some(mut state) = active_download(cancel) {
        state.begin_transfer(rel.asset_size, 0);
        state.active_channel = format!("正在连接{kind}下载通道…");
    }
    let compare = automatic && candidates.len() > 1;
    if compare {
        sources.sort_by_key(|source| source.mirror_prefix.is_some());
        if let Some(mut st) = active_download(cancel) {
            st.active_channel = format!("正在比较{kind}下载速度…");
            st.attempt_summary = "同时核对校验清单和线路速度，新下载复用最快线路的前 64 KiB".into();
        }
        crate::notify_studio_state_changed();
    }
    let (mut selection, checksum) = std::thread::scope(|scope| {
        let probe = compare.then(|| scope.spawn(|| {
            timed_update("下载线路测速", || throughput::select(&mut candidates, rel, cancel))
        }));
        let checksum = match (recovered, automatic, &rel.official_checksums) {
            (Some(checksums), _, _) => Ok(checksums),
            (None, true, Some(checksums)) => {
                harbor_app_preferences::runtime_log::info("updater", "GitHub 官方附件摘要与同版校验清单一致，复用清单");
                Ok(checksums.clone())
            }
            _ => timed_update("获取校验清单", || {
                fetch_expected_sha256(&sources, &rel.asset_name, cancel, compare)
            }),
        };
        (probe.and_then(|thread| thread.join().ok().flatten()), checksum)
    });
    if cancel.load(AtomicOrdering::Acquire) {
        return Err("__CANCELLED__".into());
    }
    let checksums = checksum?;
    let expected_sha = &checksums.package;

    let mut failures = Vec::new();
    let channel_count = candidates.len();
    let mut can_switch = automatic;
    let mut handoff = None;
    while !candidates.is_empty() {
        if cancel.load(AtomicOrdering::Acquire) {
            return Err("__CANCELLED__".into());
        }
        let candidate = candidates.remove(0);
        let idx = failures.len();
        let (mode, expected_size, switch_message) = match handoff.take() {
            Some((offset, total, message)) => (DownloadMode::ResumeOnly(offset), total, Some(message)),
            None if can_switch && !candidates.is_empty() => (
                DownloadMode::Compare(throughput::Watch::new(&candidates, rel)), rel.asset_size, None,
            ),
            None if candidates.is_empty() => (DownloadMode::Last, rel.asset_size, None),
            None => (DownloadMode::Normal, rel.asset_size, None),
        };
        let mut last_bytes = fs::metadata(&part_path).map(|metadata| metadata.len()).unwrap_or(0);
        if let Some(mut st) = active_download(cancel) {
            st.begin_transfer(expected_size, last_bytes);
            st.active_channel = format!("{kind} · {}", candidate.label);
            st.attempt_summary = if let Some(message) = switch_message {
                message
            } else if idx == 0 {
                match selection.as_ref().map(|sample| sample.speed_bps) {
                    Some(rate) => format!("分段实测 {} KiB/s，优先使用 {}", rate / 1024, candidate.label),
                    None => format!("正在使用 {} 下载", candidate.label),
                }
            } else {
                format!(
                    "前序通道失败，已自动切换至 {}（第 {}/{} 通道）",
                    candidate.label,
                    idx + 1,
                    channel_count
                )
            };
        }
        crate::notify_studio_state_changed();

        let started = Instant::now();
        let mut first_byte = None;
        let mut received = 0;
        let mut last_tick = started;
        #[cfg(windows)]
        let mut activity = harbor_activity_island::activities::Download::start(
            harbor_activity_island::activities::Source::Update, last_bytes, rel.asset_size,
        );

        let dl_result = segments::transfer(
            &candidate,
            &part_path,
            expected_size,
            cancel,
            mode,
            selection.take(),
            |done, total, resumed_from| {
                let now = Instant::now();
                received = done.saturating_sub(resumed_from);
                if received > 0 && first_byte.is_none() {
                    first_byte = Some(now.duration_since(started));
                }
                let elapsed_ms = now.duration_since(last_tick).as_millis();
                if done == resumed_from || done < last_bytes || elapsed_ms >= 140 || (total > 0 && done >= total) {
                    let dt = now.duration_since(last_tick).as_secs_f64().max(0.05);
                    let delta = done.saturating_sub(last_bytes);
                    let inst_speed = (delta as f64 / dt) as u64;
                    let net_done = done.saturating_sub(resumed_from);
                    let avg_speed = if started.elapsed().as_secs_f64() > 0.2 {
                        (net_done as f64 / started.elapsed().as_secs_f64()) as u64
                    } else {
                        inst_speed
                    };
                    let eff_total = if total > 0 { total } else { rel.asset_size };
                    let pct = if eff_total > 0 {
                        ((done.saturating_mul(100) / eff_total).min(99)) as u8
                    } else {
                        0
                    };
                    if let Some(mut st) = active_download(cancel) {
                        #[cfg(windows)]
                        activity.report(done, eff_total);
                        st.downloaded_bytes = done;
                        st.total_bytes = eff_total;
                        st.percent = pct;
                        st.speed_bps = if inst_speed > 0 { inst_speed } else { avg_speed };
                        st.resumed_bytes = resumed_from;
                        wake_island(false);
                    }
                    last_tick = now;
                    last_bytes = done;
                }
            },
        );

        #[cfg(windows)]
        drop(activity);
        if let Some(first) = first_byte {
            let elapsed = started.elapsed();
            let rate = (received as f64 / elapsed.as_secs_f64().max(0.001)) as u64;
            harbor_app_preferences::runtime_log::info("updater", format!(
                "更新包首字节 {} ms，接收 {received} 字节，用时 {} ms，平均 {rate} B/s",
                first.as_millis(), elapsed.as_millis(),
            ));
        }
        match dl_result {
            Ok(Transfer::Switch(change)) => {
                let (offset, total) = (change.offset, change.total);
                let message = change.schedule(&mut candidates, candidate);
                harbor_app_preferences::runtime_log::info("updater", format!("{message}，已保留 {offset} 字节"));
                can_switch = false;
                handoff = Some((offset, total, message));
            }
            Ok(Transfer::Complete(resumed_from)) => {
                {
                    let mut st = active_download(cancel).ok_or("__CANCELLED__")?;
                    st.status = "verifying".to_string();
                    st.speed_bps = 0;
                    st.resumed_bytes = resumed_from;
                }
                wake_island(false);
                crate::notify_studio_state_changed();
                let actual_sha = match timed_update("更新包校验", || sha256_file(&part_path)) {
                    Ok(sha) => sha,
                    Err(err) => {
                        let _ = fs::remove_file(&part_path);
                        failures.push(format!("{}：{err}", candidate.label));
                        continue;
                    }
                };
                if !expected_sha.eq_ignore_ascii_case(&actual_sha) {
                    let _ = fs::remove_file(&part_path);
                    let msg = format!(
                        "SHA-256 校验失败（预期 {}…，实际 {}…）",
                        &expected_sha[..expected_sha.len().min(12)],
                        &actual_sha[..actual_sha.len().min(12)]
                    );
                    harbor_app_preferences::runtime_log::warn(
                        "updater",
                        format!("通道 [{}] 校验失败，切换下一通道：{msg}", candidate.label),
                    );
                    failures.push(format!("{}：{msg}", candidate.label));
                    continue;
                }
                if cancel.load(AtomicOrdering::Acquire) { return Err("__CANCELLED__".into()); }
                let _ = fs::remove_file(&final_path);
                if let Err(err) = fs::rename(&part_path, &final_path) {
                    let _ = fs::remove_file(&part_path);
                    return Err(format!("保存下载包失败：{err}"));
                }
                let extracted = if is_delta {
                    timed_update("还原增量更新程序", || delta::unpack(rel, &final_path, &ver_dir, crate::build_info()))
                } else {
                    timed_update("提取更新程序", || extract_or_validate_exe(&final_path, &ver_dir, &actual_sha))
                };
                match extracted {
                    Ok(staged_exe) => {
                        let executable_sha256 = timed_update("程序版本与摘要校验", || install::verify_payload(&staged_exe, &rel.version))?;
                        if staged_exe == final_path && executable_sha256 != actual_sha {
                            return Err("暂存程序内容已变化，请重新下载".into());
                        }
                        checksums.verify_executable(&executable_sha256)?;
                        {
                            let mut st = active_download(cancel).ok_or("__CANCELLED__")?;
                            remember_working_channel(&candidate.id, &candidate.label, true);
                            st.active_channel = format!("{kind} · {}", candidate.label);
                            st.attempt_summary = if resumed_from > 0 {
                                format!("{kind}通过 {} 断点续传并校验完成", candidate.label)
                            } else {
                                format!("{kind}通过 {} 下载并校验完成", candidate.label)
                            };
                        }
                        return Ok(StagedPackage {
                            archive: (staged_exe != final_path).then_some(final_path),
                            managed,
                            executable: staged_exe,
                            package_sha256: actual_sha,
                            executable_sha256,
                        });
                    }
                    Err(err) => {
                        let _ = fs::remove_file(&final_path);
                        if is_delta { return Err(err); }
                        harbor_app_preferences::runtime_log::warn(
                            "updater",
                            format!("通道 [{}] 安装包校验失败，切换下一通道：{err}", candidate.label),
                        );
                        failures.push(format!("{}：{err}", candidate.label));
                    }
                }
            }
            Err(err) if err == "__CANCELLED__" => {
                return Err("__CANCELLED__".into());
            }
            Err(err) => {
                harbor_app_preferences::runtime_log::warn(
                    "updater",
                    format!("更新下载通道 [{}] 失败：{err}", candidate.label),
                );
                failures.push(format!("{}：{err}", candidate.label));
            }
        }
    }

    let summary = if failures.is_empty() {
        "没有可用的更新下载通道，请检查网络或镜像设置".to_string()
    } else if failures.len() == 1 {
        failures[0].clone()
    } else {
        format!(
            "已尝试 {} 个通道均失败（首错：{}；末错：{}）",
            failures.len(),
            failures[0],
            failures[failures.len() - 1]
        )
    };
    let saved = fs::metadata(&part_path).map(|meta| meta.len()).unwrap_or(0);
    if saved > 0
        && saved < MAX_PACKAGE_BYTES
        && (rel.asset_size == 0 || saved < rel.asset_size)
    {
        return Err(format!("{summary}。已保留下载进度，重试时将尝试续传"));
    }
    let _ = fs::remove_file(&part_path);
    Err(summary)
}

fn extract_or_validate_exe(downloaded: &Path, ver_dir: &Path, digest: &str) -> Result<PathBuf, String> {
    let ext = downloaded
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "exe" {
        return Ok(downloaded.to_path_buf());
    }
    if ext != "zip" {
        return Err(format!("不支持的更新包格式：.{ext}"));
    }

    let locked = harbor_update_installer::regular_read(downloaded)?;
    if harbor_update_installer::hash_file(downloaded)? != digest {
        return Err("暂存的更新包已变化，请重新下载".into());
    }
    let mut archive = zip::ZipArchive::new(locked).map_err(|error| format!("读取压缩包失败：{error}"))?;
    let name = {
        let mut names = archive.file_names().filter(|name| {
            Path::new(name).file_name().is_some_and(|file| file.eq_ignore_ascii_case("HarborDock.exe"))
        });
        let first = names.next().ok_or("更新压缩包中未找到 HarborDock.exe")?;
        if names.next().is_some() {
            return Err("更新压缩包中存在多份 HarborDock.exe，无法确认更新目标".into());
        }
        first.to_owned()
    };
    let entry = archive.by_name(&name).map_err(|error| error.to_string())?;
    let expected = entry.size();
    if !entry.is_file() || entry.encrypted() || entry.enclosed_name().is_none()
        || !(512 * 1024..=MAX_PACKAGE_BYTES).contains(&expected)
    {
        return Err("压缩包中的程序文件无效".into());
    }
    stage_program(ver_dir, entry, expected)
}

fn stage_program(ver_dir: &Path, entry: impl Read, expected: u64) -> Result<PathBuf, String> {
    let pending = ver_dir.join(format!("{}.part", harbor_update_installer::nonce()));
    let exe = ver_dir.join("HarborDock.unpacked.exe");
    let mut output = fs::File::create_new(&pending).map_err(|error| error.to_string())?;
    let copied = std::io::copy(&mut entry.take(expected + 1), &mut output);
    drop(output);
    if !matches!(copied, Ok(size) if size == expected) || fs::rename(&pending, &exe).is_err() {
        let _ = fs::remove_file(&pending);
        return Err("解压更新程序失败，请重试或前往发布页手动下载".into());
    }
    Ok(exe)
}

pub fn normalize_version_str(raw: &str) -> String {
    raw.trim()
        .trim_start_matches(['v', 'V'])
        .trim()
        .to_string()
}

/// SemVer-aware comparator handling `0.6.0-preview.6` < `0.6.0-preview.27` < `0.6.0`.
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let parse = |s: &str| -> (Vec<u64>, Option<Vec<String>>) {
        let clean = normalize_version_str(s);
        let clean = clean.split('+').next().unwrap_or(&clean);
        let (core, pre) = match clean.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (clean, None),
        };
        let nums: Vec<u64> = core
            .split('.')
            .map(|seg| seg.parse::<u64>().unwrap_or(0))
            .collect();
        let pre_parts = pre.map(|p| p.split(['.', '-']).map(|x| x.to_ascii_lowercase()).collect());
        (nums, pre_parts)
    };
    let (an, ap) = parse(a);
    let (bn, bp) = parse(b);
    let max_len = an.len().max(bn.len());
    for i in 0..max_len {
        let av = *an.get(i).unwrap_or(&0);
        let bv = *bn.get(i).unwrap_or(&0);
        match av.cmp(&bv) {
            Ordering::Equal => {}
            ord => return ord,
        }
    }
    match (ap, bp) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(av), Some(bv)) => {
            let m = av.len().max(bv.len());
            for i in 0..m {
                match (av.get(i), bv.get(i)) {
                    (None, None) => return Ordering::Equal,
                    (None, Some(_)) => return Ordering::Less,
                    (Some(_), None) => return Ordering::Greater,
                    (Some(x), Some(y)) => {
                        let ord = match (x.parse::<u64>(), y.parse::<u64>()) {
                            (Ok(xn), Ok(yn)) => xn.cmp(&yn),
                            _ => x.cmp(y),
                        };
                        if ord != Ordering::Equal {
                            return ord;
                        }
                    }
                }
            }
            Ordering::Equal
        }
    }
}

fn asset_score(lowercase: &str) -> i32 {
    if lowercase == "harbordock.exe" {
        return 100;
    }
    if !lowercase.ends_with(".zip")
        || !lowercase.starts_with("harbordock")
        || ["source", "-src", "symbols", "arm64"].iter().any(|part| lowercase.contains(part))
    {
        return 0;
    }
    if lowercase.contains("windows") || lowercase.contains("x64") || lowercase.contains("便携") {
        85
    } else {
        70
    }
}

pub fn parse_github_releases_json(
    raw: &str,
    _current_version: &str,
) -> Result<Option<ReleaseInfo>, String> {
    parse_github_releases_json_with_options(raw, _current_version, true)
}

pub fn parse_github_releases_json_with_options(
    raw: &str,
    _current_version: &str,
    include_prerelease: bool,
) -> Result<Option<ReleaseInfo>, String> {
    parse_release_feed(raw, include_prerelease, false)
}

fn parse_release_feed(
    raw: &str,
    include_prerelease: bool,
    official_api: bool,
) -> Result<Option<ReleaseInfo>, String> {
    let val: Value =
        serde_json::from_str(raw).map_err(|e| format!("解析 GitHub 发布列表失败：{e}"))?;
    let list = if let Some(arr) = val.as_array() {
        arr.clone()
    } else if val.is_object() {
        vec![val]
    } else {
        return Ok(None);
    };

    let mut best: Option<ReleaseInfo> = None;
    for item in list {
        if item.get("draft").and_then(Value::as_bool).unwrap_or(false) {
            continue;
        }
        let tag = item
            .get("tag_name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let ver = normalize_version_str(&tag);
        let Ok(parsed) = Version::parse(&ver) else {
            continue;
        };
        let prerelease = parsed.preview().is_some() || item
            .get("prerelease")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if prerelease && !include_prerelease {
            continue;
        }
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&tag)
            .trim()
            .to_string();
        let notes = item
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let published_at = item
            .get("published_at")
            .and_then(Value::as_str)
            .unwrap_or("")
            .get(..10)
            .unwrap_or("")
            .to_string();
        let html_url = item
            .get("html_url")
            .and_then(Value::as_str)
            .unwrap_or(GITHUB_RELEASES_PAGE)
            .to_string();

        let assets = item
            .get("assets")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut sha256_url: Option<String> = None;
        let mut chosen: Option<(i32, String, String, u64)> = None;

        for a in &assets {
            let aname = a.get("name").and_then(Value::as_str).unwrap_or("").trim();
            let aurl = a
                .get("browser_download_url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let asize = a.get("size").and_then(Value::as_u64).unwrap_or(0);
            if aname.is_empty() || aurl.is_empty() {
                continue;
            }
            let low = aname.to_ascii_lowercase();
            if low.contains("sha256") && low.ends_with(".txt") {
                sha256_url = Some(aurl.to_string());
                continue;
            }
            let score = asset_score(&low);
            if score > 0 && chosen.as_ref().is_none_or(|c| score > c.0) {
                chosen = Some((score, aname.to_string(), aurl.to_string(), asize));
            }
        }

        let (asset_name, asset_url, asset_size) = chosen
            .map(|(_, n, u, s)| (n, u, s))
            .unwrap_or_default();

        let mut candidate = ReleaseInfo {
            version: ver,
            tag_name: tag,
            name,
            notes,
            published_at,
            html_url,
            prerelease,
            asset_name,
            asset_url,
            asset_size,
            sha256_url,
            official_checksums: None,
        };
        candidate.prefer_smaller_portable(&assets);
        if official_api {
            candidate.official_checksums = candidate.match_official_manifest(&assets, crate::app_version());
        }
        let take = match &best {
            None => true,
            Some(prev) => compare_versions(&candidate.version, &prev.version) == Ordering::Greater,
        };
        if take {
            best = Some(candidate);
        }
    }
    Ok(best)
}

fn decode_xml_entities(input: &str) -> String {
    input
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

fn extract_xml_tag(block: &str, tag: &str) -> Option<String> {
    let open_prefix = format!("<{tag}");
    let start = block.find(&open_prefix)?;
    let after_open = &block[start + open_prefix.len()..];
    let gt = after_open.find('>')?;
    let body_start = &after_open[gt + 1..];
    let close_tag = format!("</{tag}>");
    let end = body_start.find(&close_tag)?;
    Some(body_start[..end].to_string())
}

fn atom_html_to_markdown(raw_escaped_html: &str) -> String {
    let html = decode_xml_entities(raw_escaped_html);
    let mut text = html
        .replace("\r\n", "\n")
        .replace("<h1>", "\n## ")
        .replace("<h2>", "\n## ")
        .replace("<h3>", "\n### ")
        .replace("<h4>", "\n### ")
        .replace("</h1>", "\n")
        .replace("</h2>", "\n")
        .replace("</h3>", "\n")
        .replace("</h4>", "\n")
        .replace("<li>", "\n- ")
        .replace("</li>", "")
        .replace("<p>", "\n")
        .replace("</p>", "\n")
        .replace("<br>", "\n")
        .replace("<br/>", "\n")
        .replace("<br />", "\n")
        .replace("<strong>", "**")
        .replace("</strong>", "**")
        .replace("<b>", "**")
        .replace("</b>", "**")
        .replace("<code>", "`")
        .replace("</code>", "`");

    let mut stripped = String::with_capacity(text.len());
    let mut in_tag = false;
    for ch in text.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => stripped.push(ch),
            _ => {}
        }
    }
    text = decode_xml_entities(&stripped);
    let mut out_lines = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        out_lines.push(trimmed.to_string());
    }
    out_lines.join("\n")
}

pub fn parse_github_releases_atom(xml: &str) -> Result<Option<ReleaseInfo>, String> {
    parse_github_releases_atom_with_options(xml, true)
}

pub fn parse_github_releases_atom_with_options(
    xml: &str,
    include_prerelease: bool,
) -> Result<Option<ReleaseInfo>, String> {
    let mut best: Option<ReleaseInfo> = None;
    let mut cursor = xml;
    while let Some(start) = cursor.find("<entry>") {
        let rest = &cursor[start + 7..];
        let Some(end) = rest.find("</entry>") else {
            break;
        };
        let entry = &rest[..end];
        cursor = &rest[end + 8..];

        let tag_marker = "/releases/tag/";
        let Some(tag_idx) = entry.find(tag_marker) else {
            continue;
        };
        let after_tag = &entry[tag_idx + tag_marker.len()..];
        let tag_end = after_tag
            .find(['"', '\'', '<', ' ', '\n', '\r'])
            .unwrap_or(after_tag.len());
        let tag = after_tag[..tag_end].trim().to_string();
        let ver = normalize_version_str(&tag);
        if Version::parse(&ver).is_err() {
            continue;
        }
        let name = extract_xml_tag(entry, "title")
            .map(|s| decode_xml_entities(s.trim()))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| tag.clone());
        let published_at = extract_xml_tag(entry, "updated")
            .map(|s| s.trim().chars().take(10).collect::<String>())
            .unwrap_or_default();
        let notes = extract_xml_tag(entry, "content")
            .map(|s| atom_html_to_markdown(&s))
            .unwrap_or_default();
        let prerelease = ver.contains('-');
        if prerelease && !include_prerelease {
            continue;
        }
        let candidate = ReleaseInfo {
            version: ver,
            tag_name: tag.clone(),
            name,
            notes,
            published_at,
            html_url: format!("https://github.com/{GITHUB_REPO}/releases/tag/{tag}"),
            prerelease,
            asset_name: String::new(),
            asset_url: String::new(),
            asset_size: 0,
            sha256_url: None,
            official_checksums: None,
        };
        let take = match &best {
            None => true,
            Some(prev) => compare_versions(&candidate.version, &prev.version) == Ordering::Greater,
        };
        if take {
            best = Some(candidate);
        }
    }
    Ok(best)
}

pub fn parse_github_expanded_assets_html(
    html: &str,
    tag_name: &str,
) -> (String, String, Option<String>) {
    let prefix = format!("/{GITHUB_REPO}/releases/download/{tag_name}/");
    let mut chosen: Option<(i32, String, String)> = None;
    let mut sha256_url: Option<String> = None;
    let mut cursor = html;
    while let Some(idx) = cursor.find(&prefix) {
        let rest = &cursor[idx..];
        let end = rest
            .find(['"', '\'', '<', '>', ' ', '\n', '\r'])
            .unwrap_or(rest.len());
        let rel_href = &rest[..end];
        cursor = &rest[end..];
        let aname = rel_href
            .rsplit('/')
            .next()
            .unwrap_or("")
            .split('?')
            .next()
            .unwrap_or("");
        if aname.is_empty() {
            continue;
        }
        let full_url = format!("https://github.com{rel_href}");
        let low = aname.to_ascii_lowercase();
        if low == "sha256sums.txt" || (low.contains("sha256") && low.ends_with(".txt")) {
            sha256_url = Some(full_url);
            continue;
        }
        let score = asset_score(&low);
        if score > 0 && chosen.as_ref().is_none_or(|c| score > c.0) {
            chosen = Some((score, aname.to_string(), full_url));
        }
    }
    let (asset_name, asset_url) = chosen.map(|(_, n, u)| (n, u)).unwrap_or_default();
    (asset_name, asset_url, sha256_url)
}

pub fn parse_sha256sums_for_file(raw: &str, filename: &str) -> Option<String> {
    let target = filename.trim().to_ascii_lowercase();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(first) = parts.next() else {
            continue;
        };
        let rest = parts.collect::<Vec<_>>().join(" ");
        let rest_clean = rest.trim_start_matches('*').trim().to_ascii_lowercase();
        let first_clean = first.trim().to_ascii_lowercase();
        if first_clean.len() == 64 && first_clean.chars().all(|c| c.is_ascii_hexdigit()) {
            if rest_clean == target
                || rest_clean.ends_with(&format!("/{target}"))
                || rest_clean.ends_with(&format!("\\{target}"))
            {
                return Some(first_clean);
            }
        }
    }
    None
}

fn sanitize_dir_segment(s: &str) -> String {
    let out: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if out.is_empty() {
        "latest".to_string()
    } else {
        out
    }
}

fn sanitize_file_name(s: &str) -> String {
    let base = Path::new(s)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("HarborDock-update.zip");
    let clean: String = base
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            _ => c,
        })
        .collect();
    if clean.is_empty() {
        "HarborDock-update.zip".to_string()
    } else {
        clean
    }
}

/// Zero-dependency FIPS 180-4 SHA-256 implementation.
pub fn sha256_bytes(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize_hex()
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut f = fs::File::open(path).map_err(|e| format!("打开待校验文件失败：{e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = f.read(&mut buf).map_err(|e| format!("读取待校验文件失败：{e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize_hex())
}

struct Sha256 {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_len: u64,
}

impl Sha256 {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c,
                0x1f83d9ab, 0x5be0cd19,
            ],
            buf: [0u8; 64],
            buf_len: 0,
            total_len: 0,
        }
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(Self::K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        let vals = [a, b, c, d, e, f, g, h];
        for (dst, add) in self.state.iter_mut().zip(vals) {
            *dst = dst.wrapping_add(add);
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_len = self.total_len.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            self.compress(&block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn finalize_hex(mut self) -> String {
        let bit_len = self.total_len.wrapping_mul(8);
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            for b in &mut self.buf[self.buf_len..64] {
                *b = 0;
            }
            let block = self.buf;
            self.compress(&block);
            self.buf_len = 0;
        }
        for b in &mut self.buf[self.buf_len..56] {
            *b = 0;
        }
        self.buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let block = self.buf;
        self.compress(&block);

        let mut out = String::with_capacity(64);
        for word in self.state {
            use std::fmt::Write as _;
            let _ = write!(&mut out, "{word:08x}");
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum GitHubProxyChoice {
    Auto,
    Direct,
    Custom(String),
}

fn resolve_github_proxy_choice_from_state(
    state: &harbor_app_preferences::shell_state::ShellState,
) -> GitHubProxyChoice {
    match crate::network_acceleration::normalize_network_mode(&state.network_mode) {
        "custom-proxy" => match crate::network_acceleration::winhttp_proxy_spec(&state.custom_proxy_url) {
            Some(proxy) => GitHubProxyChoice::Custom(proxy),
            None => GitHubProxyChoice::Auto,
        },
        "cloudflare-direct" => GitHubProxyChoice::Direct,
        _ => GitHubProxyChoice::Auto,
    }
}

#[cfg(windows)]
unsafe fn open_github_winhttp_session(
    ua_w: &[u16],
    choice: &GitHubProxyChoice,
) -> *mut std::ffi::c_void {
    use std::ptr::null;
    use windows_sys::Win32::Networking::WinHttp::{
        WinHttpOpen, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_NAMED_PROXY,
        WINHTTP_ACCESS_TYPE_NO_PROXY,
    };
    match choice {
        GitHubProxyChoice::Custom(proxy) => {
            let proxy_w: Vec<u16> = proxy.encode_utf16().chain([0]).collect();
            WinHttpOpen(
                ua_w.as_ptr(),
                WINHTTP_ACCESS_TYPE_NAMED_PROXY,
                proxy_w.as_ptr(),
                null(),
                0,
            )
        }
        GitHubProxyChoice::Direct => {
            WinHttpOpen(ua_w.as_ptr(), WINHTTP_ACCESS_TYPE_NO_PROXY, null(), null(), 0)
        }
        GitHubProxyChoice::Auto => WinHttpOpen(
            ua_w.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        ),
    }
}

#[allow(dead_code)]
fn parse_content_range_header(raw: &str) -> Option<(u64, u64, Option<u64>)> {
    let trimmed = raw.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() < 6 || !bytes[..6].eq_ignore_ascii_case(b"bytes ") {
        return None;
    }
    let rest = &trimmed[6..];
    let (range_part, total_part) = rest.split_once('/')?;
    let (start_str, end_str) = range_part.split_once('-')?;
    let start = start_str.trim().parse::<u64>().ok()?;
    let end = end_str.trim().parse::<u64>().ok()?;
    if end < start {
        return None;
    }
    let total = if total_part.trim() == "*" {
        None
    } else {
        let value = total_part.trim().parse::<u64>().ok()?;
        if value <= end {
            return None;
        }
        Some(value)
    };
    Some((start, end, total))
}

fn format_url_authority(host: &str, port: u16, https: bool) -> String {
    let default_port = if https { 443 } else { 80 };
    let host_part = if host.parse::<Ipv6Addr>().is_ok() {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    if port == default_port {
        host_part
    } else {
        format!("{host_part}:{port}")
    }
}

fn normalize_url_path(path: &str) -> String {
    let trailing_slash = path.ends_with('/');
    let mut segments = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            other => segments.push(other),
        }
    }
    let mut normalized = format!("/{}", segments.join("/"));
    if trailing_slash && normalized != "/" {
        normalized.push('/');
    }
    normalized
}

fn resolve_redirect_url(base_url: &str, location: &str) -> Result<String, String> {
    let loc = location.trim();
    if loc.is_empty() {
        return Err("重定向地址为空".into());
    }
    if loc
        .chars()
        .any(|ch| ch.is_whitespace() || ch.is_control() || ch == '\\')
    {
        return Err("重定向地址包含无效字符".into());
    }
    let (base_https, base_host, base_port, base_path) = parse_http_url(base_url)?;
    let base_scheme = if base_https { "https" } else { "http" };

    let scheme_prefix = {
        let mut chars = loc.char_indices();
        match chars.next() {
            Some((_, first)) if first.is_ascii_alphabetic() => {
                let mut end = first.len_utf8();
                for (idx, ch) in chars {
                    if ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '.') {
                        end = idx + ch.len_utf8();
                    } else {
                        break;
                    }
                }
                loc[end..].starts_with(':').then(|| &loc[..end])
            }
            _ => None,
        }
    };
    if let Some(scheme) = scheme_prefix {
        if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
            return Err("重定向仅支持 HTTP/HTTPS 地址".into());
        }
        let (target_https, _, _, _) = parse_http_url(loc)?;
        if base_https && !target_https {
            return Err("出于传输安全考虑，不允许从 HTTPS 重定向到 HTTP".into());
        }
        return Ok(loc.to_string());
    }

    if let Some(rest) = loc.strip_prefix("//") {
        let candidate = format!("{base_scheme}://{rest}");
        parse_http_url(&candidate)?;
        return Ok(candidate);
    }

    let (loc_before_frag, fragment) = match loc.find('#') {
        Some(idx) => (&loc[..idx], &loc[idx..]),
        None => (loc, ""),
    };
    let (base_path_only, _) = match base_path.find('?') {
        Some(idx) => (&base_path[..idx], &base_path[idx..]),
        None => (base_path.as_str(), ""),
    };
    let resolved_path = if loc_before_frag.is_empty() {
        base_path.as_str()
    } else if loc_before_frag.starts_with('?') {
        &base_path_only
    } else {
        let (loc_path, _) = match loc_before_frag.find('?') {
            Some(idx) => (&loc_before_frag[..idx], &loc_before_frag[idx..]),
            None => (loc_before_frag, ""),
        };
        if loc_path.starts_with('/') {
            // Handled below to keep path normalization on the owned path string.
            loc_path
        } else {
            loc_path
        }
    };
    let joined_path = if loc_before_frag.is_empty() || loc_before_frag.starts_with('?') {
        resolved_path.to_string()
    } else if resolved_path.starts_with('/') {
        resolved_path.to_string()
    } else {
        let base_dir = match base_path_only.rfind('/') {
            Some(idx) => &base_path_only[..=idx],
            None => "/",
        };
        format!("{base_dir}{resolved_path}")
    };
    let normalized_path = normalize_url_path(&joined_path);
    let query_suffix = if loc_before_frag.is_empty() {
        ""
    } else if loc_before_frag.starts_with('?') {
        loc_before_frag
    } else {
        match loc_before_frag.find('?') {
            Some(idx) => &loc_before_frag[idx..],
            None => "",
        }
    };
    let authority = format_url_authority(&base_host, base_port, base_https);
    Ok(format!(
        "{base_scheme}://{authority}{normalized_path}{query_suffix}{fragment}"
    ))
}

#[cfg(windows)]
fn query_winhttp_header_string(req: *mut std::ffi::c_void, query_flag: u32) -> Option<String> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Networking::WinHttp::WinHttpQueryHeaders;
    let mut byte_len = 0u32;
    unsafe {
        WinHttpQueryHeaders(req, query_flag, null(), null_mut(), &mut byte_len, null_mut());
    }
    if byte_len == 0 || byte_len > 16_384 {
        return None;
    }
    let mut buf = vec![0u16; (byte_len as usize / 2) + 2];
    let mut actual_bytes = (buf.len() * 2) as u32;
    let ok = unsafe {
        WinHttpQueryHeaders(
            req,
            query_flag,
            null(),
            buf.as_mut_ptr().cast(),
            &mut actual_bytes,
            null_mut(),
        )
    };
    if ok == 0 {
        return None;
    }
    let u16_len = (actual_bytes as usize / 2).min(buf.len());
    Some(String::from_utf16_lossy(&buf[..u16_len]).trim_end_matches('\0').to_string())
}

#[cfg(windows)]
fn response_length(req: *mut std::ffi::c_void) -> Result<Option<u64>, String> {
    use windows_sys::Win32::Networking::WinHttp::WINHTTP_QUERY_CONTENT_LENGTH;
    query_winhttp_header_string(req, WINHTTP_QUERY_CONTENT_LENGTH)
        .map(|value| value.trim().parse().map_err(|_| "响应长度无效".to_string()))
        .transpose()
}

#[cfg(windows)]
fn read_response_chunk(req: *mut std::ffi::c_void, buf: &mut [u8]) -> Result<usize, FetchError> {
    use windows_sys::Win32::Networking::WinHttp::{WinHttpQueryDataAvailable, WinHttpReadData};
    let mut available = 0u32;
    if unsafe { WinHttpQueryDataAvailable(req, &mut available) } == 0 {
        return Err(FetchError::last("等待响应数据失败"));
    }
    if available == 0 {
        return Ok(0);
    }
    let want = available.min(buf.len() as u32);
    let mut read = 0u32;
    if unsafe { WinHttpReadData(req, buf.as_mut_ptr().cast(), want, &mut read) } == 0 {
        return Err(FetchError::last("读取响应时连接中断"));
    }
    if read == 0 {
        return Err("读取响应时连接中断".into());
    }
    Ok(read as usize)
}

#[cfg(windows)]
fn open_transport_session(
    ua_w: &[u16],
    host: &str,
    https: bool,
    port: u16,
    transport: &UpdateTransport,
    connect_timeout_ms: u64,
) -> Result<(*mut std::ffi::c_void, Option<crate::network_acceleration::PreferredConnectTunnel>), String> {
    use std::ptr::null;
    use windows_sys::Win32::Networking::WinHttp::{
        WinHttpOpen, WINHTTP_ACCESS_TYPE_NAMED_PROXY,
    };
    match transport {
        UpdateTransport::PreferredIp(ip) => {
            if !https || port != 443 {
                return Err("优选 IP 通道仅支持标准 HTTPS (443) 地址".into());
            }
            let tunnel = crate::network_acceleration::PreferredConnectTunnel::start_for_updater(
                host,
                ip,
                connect_timeout_ms,
            )?;
            let proxy_w: Vec<u16> = tunnel.proxy_spec().encode_utf16().chain([0]).collect();
            let handle = unsafe {
                WinHttpOpen(
                    ua_w.as_ptr(),
                    WINHTTP_ACCESS_TYPE_NAMED_PROXY,
                    proxy_w.as_ptr(),
                    null(),
                    0,
                )
            };
            Ok((handle, Some(tunnel)))
        }
        UpdateTransport::CustomProxy(proxy) => {
            let handle =
                unsafe { open_github_winhttp_session(ua_w, &GitHubProxyChoice::Custom(proxy.clone())) };
            Ok((handle, None))
        }
        UpdateTransport::DirectNoProxy => {
            let handle = unsafe { open_github_winhttp_session(ua_w, &GitHubProxyChoice::Direct) };
            Ok((handle, None))
        }
        UpdateTransport::SystemProxy => {
            let handle = unsafe { open_github_winhttp_session(ua_w, &GitHubProxyChoice::Auto) };
            Ok((handle, None))
        }
    }
}

fn http_get_text_with_transport(
    url: &str,
    max_bytes: usize,
    transport: &UpdateTransport,
    timeout_ms: i32,
) -> Result<String, String> {
    let response = http_get_buffer(url, max_bytes, transport, timeout_ms, None)?;
    Ok(String::from_utf8_lossy(&response.body).into_owned())
}

struct ByteRange<'request> {
    start: u64,
    total: u64,
    stopped: &'request dyn Fn() -> bool,
    receive: Option<&'request dyn Fn(u64, &[u8])>,
}

struct BufferedResponse {
    body: Vec<u8>,
    first_byte_ms: u64,
    total: u64,
}

#[cfg(windows)]
fn http_get_buffer(
    url: &str,
    max_bytes: usize,
    transport: &UpdateTransport,
    timeout_ms: i32,
    range: Option<ByteRange<'_>>,
) -> Result<BufferedResponse, FetchError> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Networking::WinHttp::{
        WinHttpCloseHandle, WinHttpConnect, WinHttpOpenRequest, WinHttpQueryHeaders,
        WinHttpReceiveResponse, WinHttpSendRequest,
        WinHttpSetOption, WinHttpSetTimeouts, WINHTTP_FLAG_SECURE,
        WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
        WINHTTP_QUERY_CONTENT_RANGE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_LOCATION,
        WINHTTP_QUERY_STATUS_CODE,
    };

    struct HNet(*mut std::ffi::c_void);
    impl Drop for HNet {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    WinHttpCloseHandle(self.0);
                }
            }
        }
    }
    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    let ua = wide(&format!("HarborDock/{}", crate::app_version()));
    let mut current_url = url.to_string();
    let mut current_transport = transport.clone();
    let original_host = parse_http_url(url)?.1;
    let effective_timeout = timeout_ms.clamp(2_000, 30_000);
    let started = Instant::now();
    let stopped = || range.as_ref().is_some_and(|request| (request.stopped)());
    let range_end = range.as_ref().map(|request| {
        request.start.checked_add(max_bytes as u64)
            .filter(|end| max_bytes > 0 && *end <= MAX_PACKAGE_BYTES)
            .map(|end| end - 1).ok_or("下载分段越界")
    }).transpose()?;

    for _hop in 0..=MAX_HTTP_REDIRECTS {
        if stopped() {
            return Err("分段请求已停止".into());
        }
        let (https, host, port, path) = parse_http_url(&current_url)?;
        if matches!(current_transport, UpdateTransport::PreferredIp(_))
            && !host.eq_ignore_ascii_case(&original_host)
        {
            current_transport = UpdateTransport::DirectNoProxy;
        }
        let (session_ptr, _tunnel) = open_transport_session(
            &ua,
            &host,
            https,
            port,
            &current_transport,
            effective_timeout as u64,
        )?;
        let session = HNet(session_ptr);
        if session.0.is_null() {
            return Err("初始化网络会话失败".into());
        }
        let host_w = wide(&host);
        let conn = HNet(unsafe { WinHttpConnect(session.0, host_w.as_ptr(), port, 0) });
        if conn.0.is_null() {
            return Err(FetchError::last("无法连接更新服务器"));
        }
        let verb = wide("GET");
        let path_w = wide(&path);
        let flags = if https { WINHTTP_FLAG_SECURE } else { 0 };
        let req = HNet(unsafe {
            WinHttpOpenRequest(
                conn.0,
                verb.as_ptr(),
                path_w.as_ptr(),
                null(),
                null(),
                null(),
                flags,
            )
        });
        if req.0.is_null() {
            return Err("创建更新请求失败".into());
        }
        let policy = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
        unsafe {
            WinHttpSetOption(
                req.0,
                WINHTTP_OPTION_REDIRECT_POLICY,
                (&policy as *const u32).cast(),
                std::mem::size_of::<u32>() as u32,
            );
            WinHttpSetTimeouts(
                req.0,
                effective_timeout,
                effective_timeout,
                effective_timeout,
                if range.is_some() { effective_timeout } else { effective_timeout + 5_000 },
            );
        }
        let hdr = if let (Some(request), Some(end)) = (&range, range_end) {
            wide(&format!("Accept: application/octet-stream, */*\r\nAccept-Encoding: identity\r\nRange: bytes={}-{end}\r\n", request.start))
        } else if host.eq_ignore_ascii_case("api.github.com") {
            wide("Accept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2022-11-28\r\n")
        } else {
            wide("Accept: application/atom+xml,text/html,*/*\r\n")
        };
        if unsafe { WinHttpSendRequest(req.0, hdr.as_ptr(), u32::MAX, null_mut(), 0, 0, 0) } == 0 {
            return Err(FetchError::last("发送更新请求失败"));
        }
        if unsafe { WinHttpReceiveResponse(req.0, null_mut()) } == 0 {
            return Err(FetchError::last("等待更新响应失败"));
        }
        let mut status = 0u32;
        let mut slen = std::mem::size_of::<u32>() as u32;
        if unsafe {
            WinHttpQueryHeaders(
                req.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                (&mut status as *mut u32).cast(),
                &mut slen,
                null_mut(),
            )
        } == 0 {
            return Err(FetchError::last("读取响应状态失败"));
        }
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let Some(loc) = query_winhttp_header_string(req.0, WINHTTP_QUERY_LOCATION) else {
                return Err(FetchError::Http("缺少重定向地址", status));
            };
            current_url = resolve_redirect_url(&current_url, &loc)?;
            continue;
        }
        if range.is_some() && status != 206 {
            return Err(FetchError::Http("未返回请求的分段", status));
        }
        if range.is_none() && status != 200 {
            return Err(FetchError::Http("更新请求未成功", status));
        }
        let expected = response_length(req.0).map_err(|_| "响应长度无效")?;
        let mut total = expected.unwrap_or(0);
        if let Some(request) = &range {
            let returned = query_winhttp_header_string(req.0, WINHTTP_QUERY_CONTENT_RANGE)
                .and_then(|value| parse_content_range_header(&value));
            let Some((start, end, Some(size))) = returned else {
                return Err("下载分段起点或总长度无效".into());
            };
            if start != request.start || Some(end) != range_end || size > MAX_PACKAGE_BYTES
                || (request.total != 0 && size != request.total)
                || expected.is_some_and(|len| len != max_bytes as u64)
            {
                return Err("下载分段与发布信息不符".into());
            }
            total = size;
        }
        let mut out = Vec::new();
        let mut received = 0;
        let mut first_byte_ms = 0;
        let mut chunk = vec![0u8; 65_536];
        loop {
            if stopped() {
                return Err("分段请求已停止".into());
            }
            let read = read_response_chunk(req.0, &mut chunk)?;
            if read == 0 {
                break;
            }
            if received == 0 {
                first_byte_ms = started.elapsed().as_millis() as u64;
            }
            if received + read > max_bytes {
                return Err("响应体积超限".into());
            }
            if let Some(ByteRange { start, receive: Some(send), .. }) = &range {
                send(start + received as u64, &chunk[..read]);
            } else {
                out.extend_from_slice(&chunk[..read]);
            }
            received += read;
        }
        if expected.is_some_and(|size| size != received as u64)
            || (range.is_some() && received != max_bytes)
        {
            return Err("响应内容不完整".into());
        }
        return Ok(BufferedResponse { body: out, first_byte_ms, total });
    }
    Err("重定向次数过多".into())
}

#[cfg(not(windows))]
fn http_get_buffer(
    _url: &str,
    _max_bytes: usize,
    _transport: &UpdateTransport,
    _timeout_ms: i32,
    _range: Option<ByteRange<'_>>,
) -> Result<BufferedResponse, FetchError> {
    Err("仅支持 Windows 平台检查更新".into())
}

enum DownloadMode<'a> {
    Normal,
    Last,
    Compare(throughput::Watch<'a>),
    ResumeOnly(u64),
}

enum Transfer {
    Complete(u64),
    Switch(throughput::Switch),
}

#[cfg(all(windows, test))]
fn http_download_asset_with_transport<F: FnMut(u64, u64, u64)>(
    url: &str,
    dest: &Path,
    expected_size: u64,
    transport: &UpdateTransport,
    cancel: &Arc<AtomicBool>,
    on_progress: F,
) -> Result<u64, String> {
    match transfer_asset(url, dest, expected_size, transport, cancel, DownloadMode::Normal, on_progress)? {
        Transfer::Complete(offset) => Ok(offset),
        Transfer::Switch(_) => unreachable!(),
    }
}

#[cfg(windows)]
fn transfer_asset<F: FnMut(u64, u64, u64)>(
    url: &str,
    dest: &Path,
    expected_size: u64,
    transport: &UpdateTransport,
    cancel: &Arc<AtomicBool>,
    mut mode: DownloadMode<'_>,
    mut on_progress: F,
) -> Result<Transfer, String> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Networking::WinHttp::{
        WinHttpCloseHandle, WinHttpConnect, WinHttpOpenRequest, WinHttpQueryHeaders,
        WinHttpReceiveResponse, WinHttpSendRequest,
        WinHttpSetOption, WinHttpSetTimeouts, WINHTTP_FLAG_SECURE,
        WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
        WINHTTP_QUERY_CONTENT_RANGE, WINHTTP_QUERY_CONTENT_TYPE,
        WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_LOCATION,
        WINHTTP_QUERY_STATUS_CODE,
    };

    struct HNet(*mut std::ffi::c_void);
    impl Drop for HNet {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    WinHttpCloseHandle(self.0);
                }
            }
        }
    }
    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    let ua = wide(&format!("HarborDock/{}", crate::app_version()));
    let original_host = parse_http_url(url)?.1;
    let mut allow_resume = true;

    for _attempt in 0..2 {
        let existing_len = if allow_resume {
            fs::metadata(dest)
                .map(|m| m.len())
                .ok()
                .filter(|&len| {
                    len > 0
                        && len < MAX_PACKAGE_BYTES
                        && (expected_size == 0 || len < expected_size)
                })
                .unwrap_or(0)
        } else {
            0
        };

        if let DownloadMode::ResumeOnly(offset) = mode {
            if existing_len != offset || offset == 0 {
                return Err("切线时下载进度已变化，保留原分片".into());
            }
        }
        let mut current_url = url.to_string();
        let mut current_transport = transport.clone();
        let mut retry_clean_range = false;

        for _hop in 0..=MAX_HTTP_REDIRECTS {
            if cancel.load(AtomicOrdering::Relaxed) {
                return Err("__CANCELLED__".into());
            }
            let (https, host, port, path) = parse_http_url(&current_url)?;
            if matches!(current_transport, UpdateTransport::PreferredIp(_))
                && !host.eq_ignore_ascii_case(&original_host)
            {
                current_transport = UpdateTransport::DirectNoProxy;
            }
            let (session_ptr, _tunnel) =
                open_transport_session(&ua, &host, https, port, &current_transport, 12_000)?;
            let session = HNet(session_ptr);
            if session.0.is_null() {
                return Err("初始化下载会话失败".into());
            }
            let host_w = wide(&host);
            let conn = HNet(unsafe { WinHttpConnect(session.0, host_w.as_ptr(), port, 0) });
            if conn.0.is_null() {
                return Err(format!("无法连接下载服务器：{host}"));
            }
            let verb = wide("GET");
            let path_w = wide(&path);
            let flags = if https { WINHTTP_FLAG_SECURE } else { 0 };
            let req = HNet(unsafe {
                WinHttpOpenRequest(
                    conn.0,
                    verb.as_ptr(),
                    path_w.as_ptr(),
                    null(),
                    null(),
                    null(),
                    flags,
                )
            });
            if req.0.is_null() {
                return Err("创建下载请求失败".into());
            }
            let policy = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
            unsafe {
                WinHttpSetOption(
                    req.0,
                    WINHTTP_OPTION_REDIRECT_POLICY,
                    (&policy as *const u32).cast(),
                    std::mem::size_of::<u32>() as u32,
                );
                let receive_ms = if matches!(mode, DownloadMode::Compare(_)) { 8_000 } else { 15_000 };
                WinHttpSetTimeouts(req.0, 12_000, 12_000, 15_000, receive_ms);
            }
            let hdr_str = if existing_len > 0 {
                format!(
                    "Accept: application/octet-stream, */*\r\nAccept-Encoding: identity\r\nRange: bytes={existing_len}-\r\n"
                )
            } else {
                "Accept: application/octet-stream, */*\r\nAccept-Encoding: identity\r\n".to_string()
            };
            let hdr = wide(&hdr_str);
            if unsafe { WinHttpSendRequest(req.0, hdr.as_ptr(), u32::MAX, null_mut(), 0, 0, 0) } == 0
                || unsafe { WinHttpReceiveResponse(req.0, null_mut()) } == 0
            {
                return Err(format!("下载连接中断（{host}）"));
            }
            let mut status = 0u32;
            let mut slen = std::mem::size_of::<u32>() as u32;
            unsafe {
                WinHttpQueryHeaders(
                    req.0,
                    WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                    null(),
                    (&mut status as *mut u32).cast(),
                    &mut slen,
                    null_mut(),
                );
            }
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                let Some(loc) = query_winhttp_header_string(req.0, WINHTTP_QUERY_LOCATION) else {
                    return Err(format!("下载源返回 HTTP {status} 但缺少跳转地址"));
                };
                current_url = resolve_redirect_url(&current_url, &loc)?;
                continue;
            }
            if cancel.load(AtomicOrdering::Acquire) { return Err("__CANCELLED__".into()); }
            if matches!(mode, DownloadMode::ResumeOnly(_)) && status != 206 {
                return Err(format!("备用通道未接受续传（HTTP {status}），保留原分片"));
            }
            if status == 416 && existing_len > 0 {
                let _ = fs::remove_file(dest);
                allow_resume = false;
                retry_clean_range = true;
                break;
            }
            if status != 200 && !(status == 206 && existing_len > 0) {
                return Err(format!("下载源返回 HTTP {status}"));
            }
            if let Some(ctype) = query_winhttp_header_string(req.0, WINHTTP_QUERY_CONTENT_TYPE) {
                let low = ctype.to_ascii_lowercase();
                if low.contains("text/html") || low.contains("application/xhtml") {
                    return Err("镜像返回了网页而非安装包文件".into());
                }
            }

            let content_len = response_length(req.0)?;
            let (resumed_from, total) = if status == 206 {
                let range = query_winhttp_header_string(req.0, WINHTTP_QUERY_CONTENT_RANGE)
                    .and_then(|value| parse_content_range_header(&value));
                let Some((start, end, range_total)) = range else {
                    allow_resume = false;
                    retry_clean_range = true;
                    break;
                };
                if matches!(mode, DownloadMode::ResumeOnly(_)) && range_total != Some(expected_size) {
                    return Err("备用通道未确认原文件长度，保留原分片".into());
                }
                let total = range_total.unwrap_or(expected_size);
                if start != existing_len
                    || end.checked_add(1) != Some(total)
                    || (expected_size != 0 && total != expected_size)
                    || content_len.is_some_and(|size| size != total - start)
                {
                    allow_resume = false;
                    retry_clean_range = true;
                    break;
                }
                (start, total)
            } else {
                if content_len.is_some_and(|size| {
                    size == 0 || (expected_size != 0 && size != expected_size)
                }) {
                    return Err("下载源返回的文件大小与发布信息不符".into());
                }
                (0, content_len.unwrap_or(expected_size))
            };

            if total > MAX_PACKAGE_BYTES {
                return Err("更新包体积超出安全上限".into());
            }

            let mut file = if resumed_from > 0 {
                fs::OpenOptions::new()
                    .append(true)
                    .open(dest)
                    .map_err(|e| format!("打开续传暂存文件失败：{e}"))?
            } else {
                fs::File::create(dest).map_err(|e| format!("创建暂存文件失败：{e}"))?
            };
            let mut done = resumed_from;
            if resumed_from > 0 {
                on_progress(done, total, resumed_from);
            }
            let mut buf = vec![0u8; 65_536];
            loop {
                if cancel.load(AtomicOrdering::Relaxed) {
                    return Err("__CANCELLED__".into());
                }
                let read = read_response_chunk(req.0, &mut buf)?;
                if cancel.load(AtomicOrdering::Acquire) { return Err("__CANCELLED__".into()); }
                if read == 0 {
                    break;
                }
                done += read as u64;
                if done > MAX_PACKAGE_BYTES {
                    return Err("更新包体积超出安全上限".into());
                }
                if total != 0 && done > total {
                    return Err("下载内容超过预期长度".into());
                }
                file.write_all(&buf[..read])
                    .map_err(|e| format!("写入更新包失败：{e}"))?;
                on_progress(done, total, resumed_from);
                if let DownloadMode::Compare(watch) = &mut mode {
                    if let Some(change) = watch.observe(done, total) {
                        file.flush().map_err(|err| format!("保存下载分片失败：{err}"))?;
                        return Ok(Transfer::Switch(change));
                    }
                }
            }
            file.flush().map_err(|e| format!("落盘更新包失败：{e}"))?;
            if done < 64 * 1024 || (total != 0 && done != total) {
                return Err("下载内容不完整，请重试".into());
            }
            if total == 0 {
                on_progress(done, done, resumed_from);
            }
            return Ok(Transfer::Complete(resumed_from));
        }
        if matches!(mode, DownloadMode::ResumeOnly(_)) && retry_clean_range {
            return Err("备用通道的续传范围不匹配，保留原分片".into());
        }
        if !retry_clean_range {
            return Err("下载重定向次数过多".into());
        }
    }
    Err("下载初始化失败，请重试".into())
}

#[cfg(not(windows))]
fn transfer_asset<F: FnMut(u64, u64, u64)>(
    _url: &str,
    _dest: &Path,
    _expected_size: u64,
    _transport: &UpdateTransport,
    _cancel: &Arc<AtomicBool>,
    _mode: DownloadMode<'_>,
    _on_progress: F,
) -> Result<Transfer, String> {
    Err("仅支持 Windows 平台下载更新".into())
}

fn parse_http_url(url: &str) -> Result<(bool, String, u16, String), String> {
    let trimmed = url.trim();
    let (https, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        (false, r)
    } else {
        return Err("仅支持 HTTP/HTTPS 更新地址".into());
    };
    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (
            h.to_string(),
            p.parse::<u16>().unwrap_or(if https { 443 } else { 80 }),
        ),
        None => (authority.to_string(), if https { 443 } else { 80 }),
    };
    if host.is_empty() {
        return Err("无效的更新服务器地址".into());
    }
    Ok((https, host, port, path.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn test_release(version: &str) -> ReleaseInfo {
        let sample = json!({
            "tag_name": format!("v{version}"),
            "assets": [
                {"name":"HarborDock.exe", "browser_download_url":"https://example.invalid/HarborDock.exe"},
                {"name":"SHA256SUMS.txt", "browser_download_url":"https://example.invalid/SHA256SUMS.txt"}
            ]
        });
        parse_github_releases_json(&sample.to_string(), "0.7.3").unwrap().unwrap()
    }

    #[test]
    #[cfg(windows)]
    #[ignore = "Set HARBORDOCK_UPDATE_FIXTURE and empty LOCALAPPDATA; downloads a public Windows ZIP without a proxy, stages only"]
    fn live_smart_download_without_a_local_proxy() {
        let fixture = PathBuf::from(std::env::var_os("HARBORDOCK_UPDATE_FIXTURE").unwrap());
        let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
        assert!(local.is_absolute() && local.read_dir().unwrap().next().is_none());
        let feed = fs::read_to_string(fixture.join("releases.json")).unwrap();
        let release = parse_release_feed(&feed, true, true).unwrap().unwrap();
        assert_eq!(release.asset_name, format!("HarborDock-{}-windows-x64-public.zip", release.version));
        let sums = fs::read_to_string(fixture.join("SHA256SUMS.txt")).unwrap();
        let expected = portable::Checksums::parse(&sums, &release.asset_name).unwrap();
        let state = ShellState::default();
        let mut candidates = build_download_candidates(&release.asset_url, &state, "");
        candidates.retain(|item| item.id == "direct" || item.id.starts_with("mirror:"));
        for item in &mut candidates {
            item.transport = UpdateTransport::DirectNoProxy;
        }
        let mut sources = build_checksum_candidates(&release.manifest_url(), &state);
        sources.retain(|item| item.transport == UpdateTransport::DirectNoProxy);
        assert!(candidates.len() > 1 && !sources.is_empty());
        println!("{} / {} bytes / {} direct connections", release.asset_name, release.asset_size, candidates.len());
        let cancel = Arc::new(AtomicBool::new(false));
        runtime().lock().unwrap().cancel_flag = Some(cancel.clone());
        let started = Instant::now();
        let staged = download_from_candidates(&release, &cancel, true, candidates, sources, None, false).unwrap();
        assert!(!staged.managed);
        let elapsed = started.elapsed();
        let current = runtime().lock().unwrap();
        println!("{} / resumed {} / {:.3}s / {:.2} KiB/s", current.active_channel, current.resumed_bytes,
            elapsed.as_secs_f64(), release.asset_size as f64 / 1024.0 / elapsed.as_secs_f64());
        assert!(staged.executable.starts_with(updates_dir().unwrap()));
        assert_eq!(staged.package_sha256, expected.package);
        assert_eq!(staged.executable_sha256, parse_sha256sums_for_file(&sums, "HarborDock.exe").unwrap());
        println!("ZIP {} / EXE {}", staged.package_sha256, staged.executable_sha256);
    }

    #[test]
    #[cfg(windows)]
    #[ignore = "Requires an empty LOCALAPPDATA, HARBORDOCK_LIVE_UPDATE_TAG and network access; stages only"]
    fn live_download_from_notes_only_stages_verified_update() {
        let tag = std::env::var("HARBORDOCK_LIVE_UPDATE_TAG").unwrap();
        let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
        assert!(local.is_absolute() && local.read_dir().unwrap().next().is_none());
        let state = ShellState { update_channel_mode: "direct".into(), ..Default::default() };
        shell_state::save_in(&local, &state).unwrap();
        let atom = format!(r#"<feed><entry><link href="https://github.com/{GITHUB_REPO}/releases/tag/{tag}"/></entry></feed>"#);
        let release = parse_github_releases_atom(&atom).unwrap().unwrap();
        assert!(release.can_resolve_package());
        {
            let mut current = runtime().lock().unwrap();
            current.current_version = "0.8.0-preview.1".into();
            current.record_release(Some(release));
        }
        assert_eq!(state_json()["canResolvePackage"], true);
        let mut snapshot = start_download().unwrap();
        let start = Instant::now();
        let mut before = String::new();
        loop {
            let status = snapshot["status"].as_str().unwrap();
            if before != status {
                println!("{tag} {status} {} {}", snapshot["activeChannel"], snapshot["latest"]["assetName"]);
                before = status.to_owned();
            }
            if !matches!(status, "downloading" | "verifying") {
                break;
            }
            assert!(start.elapsed().as_secs() < 600);
            std::thread::sleep(std::time::Duration::from_millis(200));
            snapshot = state_json();
        }
        assert_eq!(snapshot["readyToInstall"], true, "{}", snapshot["error"]);
        let current = runtime().lock().unwrap();
        let staged = current.ready_package().unwrap();
        assert!(staged.executable.starts_with(updates_dir().unwrap()));
        assert_eq!(install::verify_payload(&staged.executable, &tag[1..]).unwrap(), staged.executable_sha256);
        println!("package {} / EXE {}", staged.package_sha256, staged.executable_sha256);
    }

    #[test]
    fn download_click_resolves_partial_atom_without_rechecking_latest() {
        let atom = r#"<feed><entry><link href="https://github.com/gypg/HarborDesk/releases/tag/v0.8.1-preview.1"/></entry></feed>"#;
        let release = parse_github_releases_atom(atom).unwrap().unwrap();
        assert!(release.can_resolve_package());
        let state = ShellState { update_channel_mode: "direct".into(), ..Default::default() };
        let sources = build_download_candidates(&release.manifest_url(), &state, "preferred-ip:old");
        let cancelled = AtomicBool::new(false);
        let mut pending = release.clone();
        let mut attempted = Vec::new();
        let package = "HarborDock-0.8.1-preview.1-windows-x64-public.zip";
        let hash = "55".repeat(32);
        let exe = "77".repeat(32);
        let expected = resolve_download(&mut pending, &sources, &cancelled, |candidate, url| {
            attempted.push(candidate.id.clone());
            assert_eq!(url, "https://github.com/gypg/HarborDesk/releases/download/v0.8.1-preview.1/SHA256SUMS.txt");
            if candidate.id == "system" {
                return Some(format!("{hash}  HarborDock-0.8.0-preview.1-windows-x64-public.zip"));
            }
            Some(format!("{exe}  HarborDock.exe\n{hash}  {package}"))
        }).unwrap();
        assert_eq!(attempted, ["system", "direct"]);
        assert!(pending.has_download());
        assert_eq!(pending.asset_name, package);
        assert_eq!(expected.package, hash);
        assert!(expected.verify_executable(&hash).is_err());
        expected.verify_executable(&exe).unwrap();
        let mut runtime = UpdaterRuntime { current_version: "0.8.0-preview.1".into(), ..Default::default() };
        runtime.record_release(Some(pending.clone()));
        runtime.staged = Some(StagedPackage {
            archive: None,
            managed: false,
            executable: std::env::current_exe().unwrap(), package_sha256: hash, executable_sha256: exe,
        });
        runtime.record_release(Some(release));
        assert_eq!(runtime.latest.as_ref(), Some(&pending));
        assert!(runtime.ready_package().is_some());
        let full = ReleaseInfo { asset_size: 9_538_203, notes: "Updated notes".into(), ..pending };
        runtime.record_release(Some(full.clone()));
        assert!(runtime.ready_package().is_some(), "refreshing notes and a missing size must not discard a verified package");
        runtime.record_release(Some(ReleaseInfo { asset_size: full.asset_size + 1, ..full }));
        assert!(runtime.staged.is_none());
    }

    #[test]
    fn unresolved_download_requires_exact_tag_and_a_valid_manifest() {
        let mut partial = test_release("0.8.1-preview.1");
        partial.sha256_url = None;
        let sources = build_download_candidates(&partial.manifest_url(), &ShellState::default(), "");
        let cancelled = AtomicBool::new(false);
        assert!(resolve_download(&mut partial, &sources, &cancelled, |_, _| Some("<html>blocked</html>".into())).is_err());
        assert!(!partial.has_download());
        cancelled.store(true, AtomicOrdering::Relaxed);
        assert!(resolve_download(&mut partial, &sources, &cancelled, |_, _| panic!("cancelled")).is_err());
        cancelled.store(false, AtomicOrdering::Relaxed);
        partial.tag_name = "v0.8.1-preview.2".into();
        assert!(!partial.can_resolve_package());
        assert!(resolve_download(&mut partial, &sources, &cancelled, |_, _| panic!("wrong tag")).is_err());
    }

    #[test]
    fn partial_mirror_skips_stale_results_and_recovers_on_another_channel() {
        let candidate = DownloadCandidate {
            id: "system".into(), label: "system".into(), mirror_prefix: None,
            url: String::new(), transport: UpdateTransport::SystemProxy,
        };
        let version = "0.8.0-preview.1";
        let mut partial = test_release(version);
        partial.asset_url.clear();
        partial.sha256_url = None;
        let pending = resolve_channel("0.7.3", None, Ok(Some(partial)), &candidate, |_| None).unwrap();
        let ChannelCheck::MissingAssets(release) = pending else { panic!("must continue checking") };
        let stale = Ok(Some(test_release("0.7.3")));
        let next = resolve_channel("0.7.3", Some(release), stale, &candidate, |_| None).unwrap();
        let ChannelCheck::MissingAssets(release) = next else { panic!("stale feed masked preview") };
        assert_eq!(release.version, version);
        let failure = Err("feed unavailable".into());
        let repaired = resolve_channel("0.7.3", Some(release.clone()), failure, &candidate, |url| {
            assert!(url.ends_with("/v0.8.0-preview.1/SHA256SUMS.txt"));
            Some(format!("{}  HarborDock.exe", "a".repeat(64)))
        }).unwrap();
        assert!(matches!(repaired, ChannelCheck::Complete(Some(found)) if found.version == version && found.has_download()));
        let mut actual = test_release(version);
        actual.asset_size = 25_622_528;
        let direct = resolve_channel("0.7.3", Some(release), Ok(Some(actual)), &candidate, |_| {
            panic!("direct response already includes both assets")
        }).unwrap();
        assert!(matches!(direct, ChannelCheck::Complete(Some(found)) if found.asset_size == 25_622_528));
    }

    #[test]
    fn partial_mirror_feed_recovers_only_the_same_tag_from_matching_sums() {
        let atom = r#"<feed><entry><link href="https://github.com/gypg/HarborDesk/releases/tag/v0.8.0-preview.1"/><title>HarborDock v0.8.0-preview.1</title></entry></feed>"#;
        let mut release = parse_github_releases_atom(atom).unwrap().unwrap();
        let candidate = DownloadCandidate {
            id: "mirror".into(),
            label: "mirror".into(),
            mirror_prefix: Some("https://mirror.invalid/".into()),
            url: String::new(),
            transport: UpdateTransport::SystemProxy,
        };
        assert!(!release.has_download());
        let digest = "a".repeat(64);
        release.recover_from_manifest(&candidate, |_| Some(format!("{digest}  HarborDock-0.7.3-windows-x64-public.zip")));
        assert!(!release.has_download());
        release.recover_from_manifest(&candidate, |_| Some("<html>blocked</html>".into()));
        assert!(!release.has_download());
        let base = "https://github.com/gypg/HarborDesk/releases/download/v0.8.0-preview.1";
        for name in ["HarborDock.exe", "HarborDock-0.8.0-preview.1-windows-x64-public.zip"] {
            let mut repaired = release.clone();
            repaired.recover_from_manifest(&candidate, |url| {
                assert_eq!(url, format!("https://mirror.invalid/{base}/SHA256SUMS.txt"));
                Some(format!("{digest}  {name}"))
            });
            assert!(repaired.has_download());
            assert_eq!(repaired.asset_name, name);
            assert_eq!(repaired.asset_url, format!("{base}/{name}"));
            assert_eq!(repaired.sha256_url, Some(format!("{base}/SHA256SUMS.txt")));
            repaired.recover_from_manifest(&candidate, |_| panic!("complete releases need no repair"));
        }
        release.tag_name = "v0.7.3".into();
        release.recover_from_manifest(&candidate, |_| panic!("mismatched tags must be ignored"));
    }

    #[test]
    fn release_channels_filter_atom_and_forget_the_previous_offer() {
        let feed = r#"<feed>
            <entry><link href="/releases/tag/v1.1.1-preview.1"/></entry>
            <entry><link href="/releases/tag/v1.1.0"/></entry>
        </feed>"#;
        let mut state = UpdaterRuntime { current_version: "1.1.0".into(), ..Default::default() };
        state.record_release(parse_github_releases_atom_with_options(feed, true).unwrap());
        assert_eq!(state.newer_release().unwrap().version, "1.1.1-preview.1");
        state.checked_at = "14:00".into();
        state.clear_channel_result();
        assert!(state.checked_at.is_empty() && state.latest.is_none());
        assert!(state.selected_release().is_none() && !state.update_available);
        state.record_release(parse_github_releases_atom_with_options(feed, false).unwrap());
        assert_eq!(state.latest.as_ref().unwrap().version, "1.1.0");
        assert_eq!(state.status, "up_to_date");
        state.select_rollback("1.0.9").unwrap();
        state.clear_channel_result();
        assert_eq!(state.selected_release().unwrap().version, "1.0.9");
    }

    #[test]
    fn stable_channel_ignores_unmarked_previews_and_invalid_tags() {
        let sample = r#"[{"tag_name":"v0.7.4-preview.1","prerelease":false},
            {"tag_name":"v999.0.0-local"},{"tag_name":"v0.7.3"}]"#;
        let latest = parse_github_releases_json_with_options(sample, "0.7.3", false).unwrap().unwrap();
        assert_eq!(latest.version, "0.7.3");
        assert!(test_release("0.7.4-preview.1").prerelease);
    }

    #[test]
    fn installer_helper_is_never_selected_as_the_dock() {
        let sample = r#"{"tag_name":"v0.7.4","assets":[
            {"name":"harbor-update-installer.exe","browser_download_url":"https://example.invalid/helper"},
            {"name":"HarborDock-windows-x64.zip","browser_download_url":"https://example.invalid/portable"}
        ]}"#;
        let release = parse_github_releases_json(sample, "0.7.3").unwrap().unwrap();
        assert_eq!(release.asset_name, "HarborDock-windows-x64.zip");
        let prefix = format!("/{GITHUB_REPO}/releases/download/v0.7.4");
        let helper = format!(r#"<a href="{prefix}/harbor-update-installer.exe">helper</a>"#);
        assert!(parse_github_expanded_assets_html(&helper, "v0.7.4").0.is_empty());
        let portable = format!(r#"{helper}<a href="{prefix}/HarborDock-windows-x64.zip">zip</a>"#);
        assert_eq!(parse_github_expanded_assets_html(&portable, "v0.7.4").0, release.asset_name);
    }

    #[test]
    fn portable_zip_requires_a_single_verified_dock_and_ignores_stale_files() {
        let directory = std::env::temp_dir().join(format!("Harbor 更新 {}", harbor_update_installer::nonce()));
        fs::create_dir(&directory).unwrap();
        let archive = directory.join("HarborDock-windows-x64.zip");
        let contents = vec![0x55; 512 * 1024];
        let pack = |names: &[&str]| {
            let mut writer = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
            for name in names {
                writer.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
                writer.write_all(&contents).unwrap();
            }
            drop(writer.finish().unwrap());
            harbor_update_installer::hash_file(&archive).unwrap()
        };
        let digest = pack(&["sub/HarborDock.exe", "harbor-update-installer.exe"]);
        assert!(extract_or_validate_exe(&archive, &directory, &"00".repeat(32)).is_err());
        let picked = extract_or_validate_exe(&archive, &directory, &digest).unwrap();
        assert_eq!(fs::read(&picked).unwrap(), contents);
        assert!(install::verify_payload(&picked, "0.7.4").is_err());
        assert!(!directory.join("harbor-update-installer.exe").exists());
        let helper_only = pack(&["harbor-update-installer.exe"]);
        assert!(extract_or_validate_exe(&archive, &directory, &helper_only).is_err());
        let ambiguous = pack(&["old/HarborDock.exe", "new/HarborDock.exe"]);
        assert!(extract_or_validate_exe(&archive, &directory, &ambiguous).is_err());
        fs::remove_file(picked).unwrap();
        fs::remove_file(archive).unwrap();
        fs::remove_dir(directory).unwrap();
    }

    #[test]
    fn preview_can_upgrade_to_stable_but_not_reinstall_or_downgrade() {
        let mut state = UpdaterRuntime {
            current_version: "0.7.4-preview.1".into(),
            ..Default::default()
        };
        for version in ["0.7.3", "0.7.4-preview.1"] {
            state.record_release(Some(test_release(version)));
            assert!(!state.update_available && state.newer_release().is_none());
            assert_eq!(state.status, "up_to_date");
        }
        state.record_release(Some(test_release("0.7.4")));
        assert!(state.update_available);
        assert_eq!(state.status, "available");
    }

    #[test]
    fn missing_managed_zip_invalidates_install_even_when_executable_remains() {
        let version = "1.0.0";
        let target = r"C:\Test\Programs\HarborDock\versions\1.0.0-preview.7\HarborDock.exe";
        let mut release = test_release(version);
        release.asset_name = format!("HarborDock-{version}-windows-x64-public.zip");
        release.asset_url = format!("https://example.invalid/{}", release.asset_name);
        let mut state = UpdaterRuntime {
            current_version: "1.0.0-preview.7".into(),
            ..Default::default()
        };
        let archive = std::env::temp_dir().join(format!("harbor-{}.zip", harbor_update_installer::nonce()));
        fs::File::create_new(&archive).unwrap();
        state.record_release(Some(release.clone()));
        state.staged = Some(StagedPackage {
            executable: std::env::current_exe().unwrap(),
            archive: Some(archive.clone()),
            managed: true,
            package_sha256: "11".repeat(32),
            executable_sha256: "22".repeat(32),
        });
        state.record_release(Some(release.clone()));
        let mut portable = state.clone();
        portable.staged.as_mut().unwrap().managed = false;
        let ready = state.confirm_install(version, target, target).is_ok();
        fs::remove_file(archive).unwrap();
        assert!(ready);
        assert!(state.ready_package().is_none());
        assert!(state.confirm_install(version, target, target).is_err());
        state.record_release(Some(release.clone()));
        assert_eq!(state.status, "available");
        assert!(state.staged.is_none());
        portable.record_release(Some(release));
        let portable_path = r"C:\Test\Portable\HarborDock.exe";
        assert!(portable.confirm_install(version, portable_path, portable_path).is_ok());
    }

    #[test]
    fn installation_requires_current_release_copy_and_ready_state() {
        let release = test_release("0.7.4");
        let mut state = UpdaterRuntime {
            current_version: "0.7.3".into(),
            ..Default::default()
        };
        let staged = StagedPackage {
            executable: std::env::current_exe().unwrap(),
            archive: None,
            managed: false,
            package_sha256: "11".repeat(32),
            executable_sha256: "22".repeat(32),
        };
        let actual = r"F:\试用\HarborDock.exe";
        for next in [Some(test_release("0.8.0")), Some(ReleaseInfo {
            asset_url: "https://example.invalid/other.zip".into(), ..release.clone()
        }), None] {
            state.record_release(Some(release.clone()));
            state.staged = Some(staged.clone());
            state.record_release(Some(release.clone()));
            assert!(state.confirm_install("0.7.4", actual, actual).is_ok());
            assert!(state.confirm_install("0.7.4", "other", actual).is_err());
            assert!(state.confirm_install("0.8.0", actual, actual).is_err());
            state.status = "checking".into();
            assert!(state.confirm_install("0.7.4", actual, actual).is_err());
            state.record_release(next);
            assert!(state.staged.is_none());
            assert!(state.confirm_install("0.7.4", actual, actual).is_err());
        }
        state.record_release(Some(release));
        state.staged = Some(StagedPackage {
            executable: staged.executable.join("missing.exe"),
            ..staged
        });
        state.status = "ready".into();
        assert!(state.confirm_install("0.7.4", actual, actual).is_err());
    }

    #[test]
    fn semver_comparison_handles_previews_and_stable_releases() {
        assert_eq!(
            compare_versions("v0.6.0-preview.6", "0.6.0-preview.27"),
            Ordering::Less
        );
        assert_eq!(
            compare_versions("0.6.0-preview.39", "0.6.0-preview.27"),
            Ordering::Greater
        );
        assert_eq!(
            compare_versions("0.6.0", "0.6.0-preview.99"),
            Ordering::Greater
        );
        assert_eq!(
            compare_versions("v0.6.0-preview.27", "0.6.0-preview.27"),
            Ordering::Equal
        );
        assert_eq!(compare_versions("1.0.0", "0.9.9"), Ordering::Greater);
    }

    #[test]
    fn parses_github_releases_and_selects_windows_package_over_source_zip() {
        let sample = r###"[
          {
            "tag_name": "v0.6.0-preview.40",
            "draft": true,
            "prerelease": true,
            "name": "Draft should be ignored",
            "assets": []
          },
          {
            "tag_name": "v0.6.0-preview.39",
            "draft": false,
            "prerelease": true,
            "name": "HarborDock 0.6.0-preview.39",
            "body": "## 更新内容\n- 灵动岛支持贴顶隐去\n- 全新液态玻璃更新弹窗",
            "published_at": "2026-12-23T08:00:00Z",
            "html_url": "https://github.com/gypg/HarborDesk/releases/tag/v0.6.0-preview.39",
            "assets": [
              {
                "name": "HarborDock-0.6.0-preview.39-source-public.zip",
                "size": 1700000,
                "browser_download_url": "https://example.invalid/src.zip"
              },
              {
                "name": "HarborDock-0.6.0-preview.39-windows-x64-public.zip",
                "size": 8400000,
                "browser_download_url": "https://example.invalid/win64.zip"
              },
              {
                "name": "SHA256SUMS.txt",
                "size": 227,
                "browser_download_url": "https://example.invalid/SHA256SUMS.txt"
              }
            ]
          }
        ]"###;
        let rel = parse_github_releases_json(sample, "0.6.0-preview.27")
            .unwrap()
            .expect("release");
        assert_eq!(rel.version, "0.6.0-preview.39");
        assert_eq!(
            rel.asset_name,
            "HarborDock-0.6.0-preview.39-windows-x64-public.zip"
        );
        assert_eq!(rel.asset_url, "https://example.invalid/win64.zip");
        assert_eq!(
            rel.sha256_url.as_deref(),
            Some("https://example.invalid/SHA256SUMS.txt")
        );
        assert_eq!(rel.published_at, "2026-12-23");
    }

    #[test]
    fn parses_sha256sums_and_computes_standard_fips_vectors() {
        assert_eq!(
            sha256_bytes(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_bytes(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let sums =
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  HarborDock.exe\n";
        assert_eq!(
            parse_sha256sums_for_file(sums, "HarborDock.exe").as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
    }

    #[test]
    fn github_proxy_choice_follows_network_mode_settings() {
        let mut state = harbor_app_preferences::shell_state::ShellState::default();
        state.network_mode = "auto".into();
        assert_eq!(resolve_github_proxy_choice_from_state(&state), GitHubProxyChoice::Auto);

        state.network_mode = "cloudflare-direct".into();
        assert_eq!(resolve_github_proxy_choice_from_state(&state), GitHubProxyChoice::Direct);

        state.network_mode = "custom-proxy".into();
        state.custom_proxy_url = "http://127.0.0.1:7897".into();
        assert_eq!(
            resolve_github_proxy_choice_from_state(&state),
            GitHubProxyChoice::Custom("127.0.0.1:7897".into())
        );

        state.custom_proxy_url = "not-valid-proxy".into();
        assert_eq!(resolve_github_proxy_choice_from_state(&state), GitHubProxyChoice::Auto);
    }

    #[test]
    fn parses_github_atom_and_expanded_assets_fallback() {
        let atom = r#"<feed xmlns="http://www.w3.org/2005/Atom">
          <entry>
            <updated>2026-12-22T23:05:32Z</updated>
            <link rel="alternate" type="text/html" href="https://github.com/gypg/HarborDesk/releases/tag/v0.7.0"/>
            <title>HarborDock v0.7.0</title>
            <content type="html">&lt;h3&gt;核心亮点&lt;/h3&gt;&lt;ul&gt;&lt;li&gt;&lt;strong&gt;液态玻璃&lt;/strong&gt;：支持 &lt;code&gt;SHA-256&lt;/code&gt; 校验&lt;/li&gt;&lt;/ul&gt;</content>
          </entry>
        </feed>"#;
        let rel = parse_github_releases_atom(atom).unwrap().expect("atom release");
        assert_eq!(rel.version, "0.7.0");
        assert_eq!(rel.tag_name, "v0.7.0");
        assert_eq!(rel.published_at, "2026-12-22");
        assert!(rel.notes.contains("### 核心亮点"));
        assert!(rel.notes.contains("- **液态玻璃**：支持 `SHA-256` 校验"));

        let assets = r#"
          <a href="/gypg/HarborDesk/releases/download/v0.7.0/HarborDock-v0.7.0-windows-x64-portable.zip">zip</a>
          <a href="/gypg/HarborDesk/releases/download/v0.7.0/HarborDock.exe">exe</a>
          <a href="/gypg/HarborDesk/releases/download/v0.7.0/SHA256SUMS.txt">sums</a>
        "#;
        let (name, url, sums) = parse_github_expanded_assets_html(assets, "v0.7.0");
        assert_eq!(name, "HarborDock.exe");
        assert_eq!(
            url,
            "https://github.com/gypg/HarborDesk/releases/download/v0.7.0/HarborDock.exe"
        );
        assert_eq!(
            sums.as_deref(),
            Some("https://github.com/gypg/HarborDesk/releases/download/v0.7.0/SHA256SUMS.txt")
        );
    }

    #[test]
    fn download_candidates_respect_channel_mode_mirror_limit_order_and_remembered_channel() {
        let mut state = ShellState::default();
        state.update_channel_mode = "mirror".into();
        state.update_mirrors_enabled = true;
        state.update_mirror_limit = 2;
        state.update_mirrors = vec![
            UpdateMirrorEntry {
                url: "https://m1.example/".into(),
                enabled: true,
                builtin: false,
            },
            UpdateMirrorEntry {
                url: "https://m2.example/".into(),
                enabled: false,
                builtin: false,
            },
            UpdateMirrorEntry {
                url: "https://m3.example/".into(),
                enabled: true,
                builtin: false,
            },
            UpdateMirrorEntry {
                url: "https://m4.example/".into(),
                enabled: true,
                builtin: false,
            },
        ];
        let canonical = "https://github.com/gypg/HarborDesk/releases/download/v0.7.1/HarborDock.exe";
        let mirror_plan = build_download_candidates(canonical, &state, "mirror:https://m3.example/");
        assert_eq!(
            mirror_plan[0].url,
            "https://m1.example/https://github.com/gypg/HarborDesk/releases/download/v0.7.1/HarborDock.exe"
        );
        assert_eq!(
            mirror_plan[1].url,
            "https://m3.example/https://github.com/gypg/HarborDesk/releases/download/v0.7.1/HarborDock.exe"
        );
        assert!(mirror_plan.iter().all(|c| !c.url.contains("m2.example") && !c.url.contains("m4.example")));
        assert_eq!(mirror_plan[2].id, "system");
        assert_eq!(mirror_plan[3].id, "direct");

        state.update_channel_mode = "auto".into();
        state.update_remember_last_channel = true;
        let auto_plan = build_download_candidates(canonical, &state, "mirror:https://m3.example/");
        assert_eq!(auto_plan[0].id, "mirror:https://m3.example/");
        assert_eq!(auto_plan[1].id, "mirror:https://m1.example/");

        state.update_channel_mode = "preferred-ip".into();
        state.update_preferred_ip = "104.16.132.229".into();
        let ip_plan = build_download_candidates(canonical, &state, "");
        assert_eq!(
            ip_plan[0].transport,
            UpdateTransport::PreferredIp("104.16.132.229".into())
        );
        assert!(ip_plan[0].url.starts_with("https://m1.example/"));

        state.update_channel_mode = "proxy".into();
        state.update_proxy_url = "socks5://127.0.0.1:10808".into();
        let proxy_plan = build_download_candidates(canonical, &state, "");
        assert_eq!(
            proxy_plan[0].transport,
            UpdateTransport::CustomProxy("socks=127.0.0.1:10808".into())
        );
        assert_eq!(proxy_plan[0].url, canonical);

        state.update_channel_mode = "direct".into();
        let direct_plan = build_download_candidates(canonical, &state, "");
        assert_eq!(direct_plan.len(), 2);
        assert_eq!(direct_plan[0].transport, UpdateTransport::SystemProxy);
        assert_eq!(direct_plan[1].transport, UpdateTransport::DirectNoProxy);
    }

    #[test]
    fn content_range_and_prerelease_filter_behave_accurately() {
        assert_eq!(
            parse_content_range_header("bytes 1024-2047/4096"),
            Some((1024, 2047, Some(4096)))
        );
        assert_eq!(
            parse_content_range_header("bytes 500-999/*"),
            Some((500, 999, None))
        );
        assert_eq!(parse_content_range_header("invalid"), None);

        let sample = r#"[
          {"tag_name":"v0.8.0-preview.1","draft":false,"prerelease":true,"name":"Preview","assets":[]},
          {"tag_name":"v0.7.1","draft":false,"prerelease":false,"name":"Stable","assets":[]}
        ]"#;
        let stable_only = parse_github_releases_json_with_options(sample, "0.7.0", false)
            .unwrap()
            .unwrap();
        assert_eq!(stable_only.version, "0.7.1");
        let with_pre = parse_github_releases_json_with_options(sample, "0.7.0", true)
            .unwrap()
            .unwrap();
        assert_eq!(with_pre.version, "0.8.0-preview.1");
    }

    #[cfg(windows)]
    #[test]
    fn http_get_text_follows_redirects_manually() {
        use std::net::TcpListener;

        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut req_buf = [0u8; 2048];
                let n = stream.read(&mut req_buf).unwrap_or(0);
                let req_str = String::from_utf8_lossy(&req_buf[..n]);
                let first_line = req_str.lines().next().unwrap_or("");
                if first_line.starts_with("GET /start ") {
                    let resp = "HTTP/1.1 302 Found\r\nLocation: /final\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    let _ = stream.write_all(resp.as_bytes());
                } else {
                    let body = "<feed><entry><title>v0.7.2</title></entry></feed>";
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/atom+xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes());
                }
            }
        });

        let url = format!("http://127.0.0.1:{port}/start");
        let text = http_get_text_with_transport(
            &url,
            MAX_RELEASE_API_BYTES,
            &UpdateTransport::DirectNoProxy,
            5_000,
        )
        .unwrap();
        assert!(text.contains("v0.7.2"));
        let _ = server.join();
    }

    #[cfg(windows)]
    pub(super) fn serve_once(headers: &str, body: &[u8]) -> String {
        use std::net::TcpListener;

        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let mut response = format!("HTTP/1.1 {headers}\r\nConnection: close\r\n\r\n").into_bytes();
        response.extend_from_slice(body);
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 4096];
            assert!(stream.read(&mut request).unwrap() > 0);
            let _ = stream.write_all(&response);
        });
        format!("http://{address}/file")
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "Requires a published HARBORDOCK_UPDATE_FIXTURE and empty LOCALAPPDATA; loopback only"]
    fn loopback_update_records_staging_times_without_download_urls() {
        use harbor_activity_island::update::Phase;
        use windows_sys::Win32::UI::WindowsAndMessaging::*;

        let fixture = PathBuf::from(std::env::var_os("HARBORDOCK_UPDATE_FIXTURE").unwrap());
        let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
        assert!(local.is_absolute() && local.read_dir().unwrap().next().is_none());
        let feed = fs::read_to_string(fixture.join("releases.json")).unwrap();
        let release = parse_github_releases_json(&feed, "0.7.3").unwrap().unwrap();
        let sums = fs::read_to_string(fixture.join("SHA256SUMS.txt")).unwrap();
        let package = fs::read(fixture.join(&release.asset_name)).unwrap();
        let source = |bytes: &[u8]| DownloadCandidate {
            id: "direct".into(),
            label: "loopback".into(),
            mirror_prefix: None,
            url: serve_once(&format!("200 OK\r\nContent-Length: {}", bytes.len()), bytes),
            transport: UpdateTransport::DirectNoProxy,
        };
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let dock = unsafe { CreateWindowExW(0, class.as_ptr(), std::ptr::null(), 0, 0, 0, 0, 0,
            HWND_MESSAGE, 0, 0, std::ptr::null()) };
        assert_ne!(dock, 0);
        crate::set_app_version("0.7.3");
        island::attach(dock);
        let wait_for = |expected: Phase| {
            let started = Instant::now();
            while started.elapsed().as_secs() < 30 {
                let mut message = unsafe { std::mem::zeroed() };
                if unsafe { PeekMessageW(&mut message, dock, island::CHANGED, island::CHANGED, PM_REMOVE) } != 0 {
                    if let island::Notice::Show(card) = island::current(message.wParam != 0) {
                        assert_eq!(card.version, release.version);
                        if card.phase == expected {
                            return;
                        }
                        assert_ne!(card.phase, Phase::Failed, "{}", state_json()["error"]);
                        assert_ne!(card.phase, Phase::Ready, "unexpected installation offer");
                    }
                } else {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            }
            panic!("waiting for {expected:?}: {}", state_json()["status"]);
        };
        let manifest = source(feed.as_bytes());
        check_with(Check::Startup, move |current| {
            let text = http_get_text_with_transport(&manifest.url, MAX_RELEASE_API_BYTES, &manifest.transport, 5000)?;
            parse_github_releases_json(&text, current)
        });
        wait_for(Phase::Offer);
        let offered = state_json();
        assert_eq!(offered["startupManaged"], true);
        assert_eq!(offered["shouldAutoPrompt"], false);
        assert!(island::download("0.7.2").is_err());
        assert!(!updates_dir().unwrap().exists());
        let expected_zip = parse_sha256sums_for_file(&sums, &release.asset_name).unwrap();
        let expected_exe = parse_sha256sums_for_file(&sums, "HarborDock.exe").unwrap();
        let (started, ticket) = std::sync::mpsc::channel();
        let (finish, blocked) = std::sync::mpsc::channel::<()>();
        download_with(Some(&release.version), move |_, cancel| {
            started.send(cancel.clone()).unwrap();
            let _ = blocked.recv_timeout(std::time::Duration::from_secs(10));
            Err("__CANCELLED__".into())
        }).unwrap();
        let active = ticket.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        assert!(matches!(island::current(false), island::Notice::Show(
            harbor_activity_island::update::Card { phase: Phase::Downloading { .. }, .. }
        )));
        assert_eq!(cancel_download()["status"], "available");
        assert_eq!(island::current(false), island::Notice::Clear);
        assert!(active.load(AtomicOrdering::Acquire));
        drop(finish);
        let invalid = "00".repeat(32);
        for (zip, exe, reason) in [
            (&invalid, &expected_exe, "SHA-256 校验失败"),
            (&expected_zip, &invalid, "HarborDock.exe 校验值不一致"),
        ] {
            let wrong = format!("{zip}  {}\n{exe}  HarborDock.exe\n", release.asset_name);
            let bytes = package.clone();
            download_with(Some(&release.version), move |entry, cancel| {
                download_from_candidates(entry, cancel, false, vec![source(&bytes)],
                    vec![source(wrong.as_bytes())], None, false)
            }).unwrap();
            wait_for(Phase::Failed);
            let failed = state_json();
            assert_eq!(failed["readyToInstall"], false);
            assert!(failed["error"].as_str().unwrap().contains(reason), "{}", failed["error"]);
            assert!(runtime().lock().unwrap().staged.is_none());
        }
        download_with(Some(&release.version), move |entry, cancel| {
            download_from_candidates(entry, cancel, false, vec![source(&package)],
                vec![source(sums.as_bytes())], None, false)
        }).unwrap();
        wait_for(Phase::Ready);
        let staged = runtime().lock().unwrap().ready_package().unwrap().clone();
        assert_eq!(staged.package_sha256, expected_zip);
        assert_eq!(staged.executable_sha256, expected_exe);
        assert_eq!(state_json()["readyToInstall"], true);
        island::attach(0);
        unsafe { DestroyWindow(dock); }
        let log = fs::read_to_string(harbor_app_preferences::runtime_log::log_file_path_in(&local)).unwrap();
        for stage in ["获取校验清单耗时", "更新包首字节", "更新包校验耗时", "提取更新程序耗时", "程序版本与摘要校验耗时"] {
            assert!(log.contains(stage), "{stage}");
        }
        assert!(!log.contains("127.0.0.1"));
    }

    #[cfg(windows)]
    #[test]
    fn range_samples_reject_ignored_misaligned_short_and_wrong_format_responses() {
        let headers = "206 Partial Content\r\nContent-Range: bytes 0-65535/131072";
        let mut executable = vec![0; 65536];
        executable[..2].copy_from_slice(b"MZ");
        let cases = [
            ("ok", headers, executable.as_slice()),
            ("ignored", "200 OK", executable.as_slice()),
            ("short", headers, &executable[..64000]),
            ("wrong-start", "206 Partial Content\r\nContent-Range: bytes 1-65536/131072", executable.as_slice()),
            ("wrong-end", "206 Partial Content\r\nContent-Range: bytes 0-65534/131072", executable.as_slice()),
            ("invalid", headers, &[1; 65536][..]),
        ];
        let plan: Vec<_> = cases.into_iter().map(|(key, headers, body)| ChannelProbePlanItem {
            key: key.into(),
            url: serve_once(headers, body),
            transport: UpdateTransport::DirectNoProxy,
        }).collect();
        let measured = throughput::measure(&plan, None, None);
        assert!(measured["ok"].speed_bps.is_some(), "{measured:?}");
        assert_eq!(measured.values().filter(|entry| entry.ok).count(), 1);
    }

    #[test]
    fn transfer_keeps_the_saved_prefix_but_drops_rejected_progress_on_retry() {
        let mut state = UpdaterRuntime {
            status: "downloading".into(),
            downloaded_bytes: 81920,
            total_bytes: 163840,
            speed_bps: 2048,
            resumed_bytes: 65536,
            percent: 50,
            ..Default::default()
        };
        state.begin_transfer(163840, 81920);
        assert_eq!((state.percent, state.downloaded_bytes, state.speed_bps), (50, 81920, 0));
        state.status = "verifying".into();
        state.begin_transfer(0, 0);
        assert_eq!((state.percent, state.total_bytes, state.downloaded_bytes, state.resumed_bytes), (0, 0, 0, 0));
        state.downloaded_bytes = 81920;
        state.begin_transfer(163840, 0);
        assert_eq!((state.downloaded_bytes, state.total_bytes), (0, 163840));
    }

    #[test]
    fn immediate_retry_invalidates_every_previous_callback() {
        let first = Arc::new(AtomicBool::new(false));
        let second = Arc::new(AtomicBool::new(false));
        let mut state = UpdaterRuntime {
            status: "downloading".into(),
            downloaded_bytes: 81920,
            cancel_flag: Some(first.clone()),
            ..Default::default()
        };
        assert!(state.owns_download(&first));
        state.cancel_active();
        assert_eq!(state.status, "available");
        assert!(first.load(AtomicOrdering::Acquire));
        state.cancel_flag = Some(second.clone());
        state.status = "downloading".into();
        assert!(!state.owns_download(&first));
        assert!(state.owns_download(&second));
        assert_eq!(state.downloaded_bytes, 0);
    }

    #[cfg(windows)]
    #[test]
    fn absent_or_disabled_ranges_restart_without_duplicate_completion() {
        let dest = std::env::temp_dir().join(format!("harbor-range-{}.part", harbor_update_installer::nonce()));
        let bytes = vec![42; 98304];
        for headers in ["200 OK\r\nContent-Length: 98304", "200 OK\r\nAccept-Ranges: none\r\nContent-Length: 98304"] {
            fs::write(&dest, [3; 2048]).unwrap();
            let mut reports = Vec::new();
            let resume = http_download_asset_with_transport(
                &serve_once(headers, &bytes), &dest, bytes.len() as u64,
                &UpdateTransport::DirectNoProxy, &Arc::new(AtomicBool::new(false)),
                |done, total, offset| reports.push((done, total, offset)),
            ).unwrap();
            assert_eq!(resume, 0);
            assert_eq!(reports.last(), Some(&(98304, 98304, 0)));
            assert!(reports.windows(2).all(|pair| pair[0].0 < pair[1].0));
            assert_eq!(fs::read(&dest).unwrap(), bytes);
        }
        fs::remove_file(dest).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn slow_continuous_body_can_switch_and_resume_without_losing_bytes() {
        use std::{net::TcpListener, time::Duration};
        let size = 2 * 1024 * 1024;
        let path = std::env::temp_dir().join(format!("slow-{}.part", harbor_update_installer::nonce()));
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/update", server.local_addr().unwrap());
        let sender = std::thread::spawn(move || {
            let (mut stream, _) = server.accept().unwrap();
            let mut request = [0; 4096];
            assert!(stream.read(&mut request).unwrap() > 0);
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {size}\r\nConnection: close\r\n\r\n").unwrap();
            for chunk in 0..19 {
                if chunk != 0 { std::thread::sleep(Duration::from_millis(510)); }
                let mut bytes = [7; 16384];
                if chunk == 0 { bytes[..2].copy_from_slice(b"MZ"); }
                if stream.write_all(&bytes).is_err() { return; }
            }
            let _ = stream.write_all(&vec![7; size - 19 * 16384]);
        });
        let backup = TcpListener::bind("127.0.0.1:0").unwrap();
        let faster = DownloadCandidate {
            id: "fast".into(), label: "fast".into(), mirror_prefix: None,
            url: format!("http://{}/update", backup.local_addr().unwrap()),
            transport: UpdateTransport::DirectNoProxy,
        };
        let mut pending = vec![faster.clone()];
        let fallback = DownloadCandidate { id: "slow".into(), url: url.clone(), ..faster.clone() };
        let tail = std::thread::spawn(move || {
            let mut offset = 0;
            for attempt in 0..2 {
                let (mut stream, _) = backup.accept().unwrap();
                let mut request = [0; 4096];
                let count = stream.read(&mut request).unwrap();
                let headers = String::from_utf8_lossy(&request[..count]).to_ascii_lowercase();
                let range = headers.lines().find_map(|line| line.strip_prefix("range: bytes=")).unwrap();
                let end = if attempt == 0 {
                    assert_eq!(range, "0-262143");
                    262143
                } else {
                    offset = range.strip_suffix('-').unwrap().parse::<usize>().unwrap();
                    size - 1
                };
                let mut bytes = vec![7; end - offset + 1];
                if offset == 0 { bytes[..2].copy_from_slice(b"MZ"); }
                write!(stream, "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {offset}-{end}/{size}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", bytes.len()).unwrap();
                stream.write_all(&bytes).unwrap();
            }
            offset as u64
        });
        let cancel = Arc::new(AtomicBool::new(false));
        let start = Instant::now();
        let asset = test_release("0.9.5");
        let result = transfer_asset(&url, &path, size as u64, &UpdateTransport::DirectNoProxy, &cancel,
            DownloadMode::Compare(throughput::Watch::new(&pending, &asset)), |_, _, _| {}).unwrap();
        let saved = fs::metadata(&path).unwrap().len();
        let Transfer::Switch(change) = result else { panic!("slow transfer did not switch") };
        assert!(saved > 0 && saved < size as u64);
        assert_eq!(saved, change.offset);
        let message = change.schedule(&mut pending, fallback.clone());
        assert_eq!(pending, [faster, fallback]);
        let resumed = transfer_asset(&pending[0].url, &path, size as u64, &pending[0].transport,
            &cancel, DownloadMode::ResumeOnly(saved), |_, _, _| {}).unwrap();
        assert!(matches!(resumed, Transfer::Complete(offset) if offset == saved));
        assert_eq!(tail.join().unwrap(), saved);
        let mut expected = vec![7; size];
        expected[..2].copy_from_slice(b"MZ");
        assert_eq!(fs::read(&path).unwrap(), expected);
        println!("{message} / {saved} bytes resumed in {:?}", start.elapsed());
        sender.join().unwrap();
        fs::remove_file(path).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn rejected_handoff_never_truncates_the_working_prefix() {
        let path = std::env::temp_dir().join(format!("handoff-{}.part", harbor_update_installer::nonce()));
        let cancel = Arc::new(AtomicBool::new(false));
        let prefix = [9; 32768];
        fs::write(&path, prefix).unwrap();
        for headers in [
            "200 OK", "416 Range Not Satisfiable", "206 Partial Content",
            "206 Partial Content\r\nContent-Range: bytes 1-131071/131072",
            "206 Partial Content\r\nContent-Range: bytes 32768-131071/*",
        ] {
            let result = transfer_asset(&serve_once(headers, &[]), &path, 131072, &UpdateTransport::DirectNoProxy,
                &cancel, DownloadMode::ResumeOnly(32768), |_, _, _| {});
            assert!(result.is_err(), "{headers}");
            assert_eq!(fs::read(&path).unwrap(), prefix);
        }
        let original = serve_once("206 Partial Content\r\nContent-Range: bytes 32768-131071/131072", &[9; 98304]);
        assert_eq!(http_download_asset_with_transport(&original, &path, 131072, &UpdateTransport::DirectNoProxy,
            &cancel, |_, _, _| {}).unwrap(), 32768);
        assert_eq!(fs::read(&path).unwrap(), vec![9; 131072]);
        fs::remove_file(path).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn cancellation_during_body_read_keeps_prefix_and_retry_validates_tail() {
        use std::net::TcpListener;
        let dest = std::env::temp_dir().join(format!("harbor-retry-{}.part", harbor_update_installer::nonce()));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/update", listener.local_addr().unwrap());
        let cancel = Arc::new(AtomicBool::new(false));
        let sender = cancel.clone();
        let (ack, wait) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 4096];
            assert!(stream.read(&mut request).unwrap() > 0);
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 131072\r\nConnection: close\r\n\r\n").unwrap();
            stream.write_all(&[9; 65536]).unwrap();
            wait.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(60));
            sender.store(true, AtomicOrdering::Release);
            let _ = stream.write_all(&[1; 65536]);
        });
        let error = http_download_asset_with_transport(&url, &dest, 131072,
            &UpdateTransport::DirectNoProxy, &cancel, |done, _, _| {
                assert!(done <= 65536);
                if done == 65536 { ack.send(()).unwrap(); }
            }).unwrap_err();
        server.join().unwrap();
        assert_eq!(error, "__CANCELLED__");
        assert_eq!(fs::metadata(&dest).unwrap().len(), 65536);
        let retry = serve_once("206 Partial Content\r\nContent-Range: bytes 65536-131071/131072\r\nContent-Length: 65536", &[7; 65536]);
        let resumed = http_download_asset_with_transport(&retry, &dest, 131072,
            &UpdateTransport::DirectNoProxy, &Arc::new(AtomicBool::new(false)), |_, _, _| {}).unwrap();
        assert_eq!(resumed, 65536);
        assert_eq!(fs::read(&dest).unwrap(), [vec![9; 65536], vec![7; 65536]].concat());
        fs::remove_file(dest).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn http_rejects_truncated_responses_and_resumes_the_saved_prefix() {
        let dest = std::env::temp_dir().join(format!("harbor-cut-{}.part", std::process::id()));
        assert!(!dest.exists());
        let transport = UpdateTransport::DirectNoProxy;
        let cancel = Arc::new(AtomicBool::new(false));
        let download = |url: String, size| {
            http_download_asset_with_transport(&url, &dest, size, &transport, &cancel, |_, _, _| {})
        };
        let prefix = vec![1u8; 81920];
        let tail = vec![2u8; 49152];
        let cut = download(serve_once("200 OK\r\nContent-Length: 131072", &prefix), 0);
        let partial = fs::read(&dest).unwrap();
        let resumed = download(
            serve_once(
                "206 Partial Content\r\nContent-Range: bytes 81920-131071/131072\r\nContent-Length: 49152",
                &tail,
            ),
            131072,
        );
        let complete = fs::read(&dest).unwrap();
        fs::remove_file(&dest).unwrap();
        assert!(cut.is_err(), "truncated response reported success: {cut:?}");
        assert_eq!(partial, prefix);
        assert_eq!(resumed.unwrap(), 81920);
        assert_eq!(complete, [prefix.as_slice(), tail.as_slice()].concat());

        let unexpected = serve_once("206 Partial Content\r\nContent-Range: bytes 0-81919/131072", &prefix);
        assert!(download(unexpected, 0).is_err());
        assert!(!dest.exists());
        assert!(download(serve_once("200 OK\r\nContent-Length: 81920", &prefix), 131072).is_err());
        assert!(!dest.exists());
        assert!(download(serve_once("200 OK", &prefix), 131072).is_err());
        assert_eq!(fs::metadata(&dest).unwrap().len(), 81920);
        let full_body = [prefix.as_slice(), tail.as_slice()].concat();
        assert_eq!(download(serve_once("200 OK", &full_body), 131072).unwrap(), 0);
        assert_eq!(fs::read(&dest).unwrap(), full_body);
        fs::remove_file(&dest).unwrap();
        let text = serve_once("200 OK\r\nContent-Length: 187", b"cut");
        assert!(http_get_text_with_transport(&text, MAX_SUMS_BYTES, &transport, 5_000).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn http_rejects_html_in_place_of_a_checksum_manifest() {
        let source = |body: &[u8]| DownloadCandidate {
            id: "local".into(),
            label: "local".into(),
            mirror_prefix: None,
            url: serve_once("200 OK", body),
            transport: UpdateTransport::DirectNoProxy,
        };
        let cancel = AtomicBool::new(false);
        let name = "HarborDock.exe";
        let digest = sha256_bytes(b"package");
        let html = b"<html>Mirror Error</html>";
        let other = format!("{digest}  other.zip\n");
        let invalid = [source(html), source(other.as_bytes())];
        assert!(fetch_expected_sha256(&invalid, name, &cancel, false).is_err());
        let manifest = format!("{digest}  {name}\n");
        let fallback = [source(html), source(manifest.as_bytes())];
        assert_eq!(fetch_expected_sha256(&fallback, name, &cancel, true).unwrap().package, digest);
    }

    #[test]
    fn release_cdn_only_adds_the_canonical_asset_in_automatic_mode() {
        let mut state = ShellState::default();
        let mut release = test_release("1.0.0-preview.14");
        let base = Some("https://downloads.example.com/harbor/");
        assert!(release_cdn(base, &release, &state).is_none());
        release.asset_url = format!("https://github.com/{GITHUB_REPO}/releases/download/{}/HarborDock.exe", release.tag_name);
        let item = release_cdn(base, &release, &state).unwrap();
        assert_eq!(item.url, "https://downloads.example.com/harbor/v1.0.0-preview.14/HarborDock.exe");
        assert!(build_checksum_candidates(&release.manifest_url(), &state).iter().all(|source| source.id != item.id));
        for invalid in [None, Some("http://downloads.example.com"), Some("https://127.0.0.1"),
            Some("https://downloads.example.com/../"), Some("https://downloads.example.com/?key=1")]
        {
            assert!(release_cdn(invalid, &release, &state).is_none());
        }
        state.update_mirrors_enabled = false;
        assert!(release_cdn(base, &release, &state).is_none());
        state.update_mirrors_enabled = true;
        state.update_channel_mode = "direct".into();
        assert!(release_cdn(base, &release, &state).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn http_download_supports_range_resume_416_recovery_and_rejects_html() {
        use std::net::TcpListener;

        let payload: Vec<u8> = (0..(128 * 1024))
            .map(|idx| ((idx * 31 + 17) & 0xff) as u8)
            .collect();
        let expected_sha = sha256_bytes(&payload);
        let payload_srv = payload.clone();

        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            for _ in 0..4 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut req_buf = [0u8; 4096];
                let n = stream.read(&mut req_buf).unwrap_or(0);
                let req_str = String::from_utf8_lossy(&req_buf[..n]);
                let first_line = req_str.lines().next().unwrap_or("");
                let has_range = req_str
                    .lines()
                    .any(|line| line.to_ascii_lowercase().starts_with("range: bytes=32768-"));
                if first_line.starts_with("GET /html ") {
                    let body = "<html><body>Mirror Error Page</body></html>";
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes());
                } else if first_line.starts_with("GET /bin ") && has_range {
                    let slice = &payload_srv[32768..];
                    let header = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Type: application/octet-stream\r\nContent-Range: bytes 32768-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        payload_srv.len() - 1,
                        payload_srv.len(),
                        slice.len()
                    );
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.write_all(slice);
                } else if first_line.starts_with("GET /stale ") && has_range {
                    let resp = "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    let _ = stream.write_all(resp.as_bytes());
                } else if first_line.starts_with("GET /stale ") {
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        payload_srv.len()
                    );
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.write_all(&payload_srv);
                }
            }
        });

        let tmp_dir = std::env::temp_dir().join(format!(
            "harbor-updater-http-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp_dir);
        fs::create_dir_all(&tmp_dir).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));

        let html_dest = tmp_dir.join("html.part");
        let html_err = http_download_asset_with_transport(
            &format!("http://127.0.0.1:{port}/html"),
            &html_dest,
            payload.len() as u64,
            &UpdateTransport::DirectNoProxy,
            &cancel,
            |_, _, _| {},
        )
        .unwrap_err();
        assert!(html_err.contains("网页"));

        let resume_dest = tmp_dir.join("resume.part");
        fs::write(&resume_dest, &payload[..32768]).unwrap();
        let resumed = http_download_asset_with_transport(
            &format!("http://127.0.0.1:{port}/bin"),
            &resume_dest,
            payload.len() as u64,
            &UpdateTransport::DirectNoProxy,
            &cancel,
            |_, _, _| {},
        )
        .unwrap();
        assert_eq!(resumed, 32768);
        assert_eq!(sha256_file(&resume_dest).unwrap(), expected_sha);

        let stale_dest = tmp_dir.join("stale.part");
        fs::write(&stale_dest, &payload[..32768]).unwrap();
        let recovered = http_download_asset_with_transport(
            &format!("http://127.0.0.1:{port}/stale"),
            &stale_dest,
            payload.len() as u64,
            &UpdateTransport::DirectNoProxy,
            &cancel,
            |_, _, _| {},
        )
        .unwrap();
        assert_eq!(recovered, 0);
        assert_eq!(sha256_file(&stale_dest).unwrap(), expected_sha);

        let _ = fs::remove_dir_all(&tmp_dir);
        let _ = server.join();
    }

    #[test]
    fn rollback_allows_redownload_when_ready_package_disappears() {
        let mut initial = UpdaterRuntime {
            current_version: "1.0.9".into(),
            ..Default::default()
        };
        initial.select_rollback("1.0.7").unwrap();
        let pinned = initial
            .selected_release()
            .unwrap()
            .official_checksums
            .clone()
            .unwrap();
        initial.status = "ready".into();
        initial.staged = None;
        let previous = {
            let mut guard = runtime().lock().unwrap_or_else(|error| error.into_inner());
            std::mem::replace(&mut *guard, initial)
        };
        let result = (|| {
            let snapshot = state_json();
            assert_eq!(snapshot["status"], "error");
            assert_eq!(snapshot["readyToInstall"], false);
            let package = StagedPackage {
                executable: std::env::current_exe().unwrap(),
                archive: None,
                managed: false,
                package_sha256: pinned.package,
                executable_sha256: pinned.executable.unwrap(),
            };
            let (done_tx, done_rx) = std::sync::mpsc::channel();
            transfer_selection(Some("1.0.7"), true, move |_, _| {
                let _ = done_tx.send(());
                Ok(package)
            })
            .unwrap();
            done_rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
            let deadline = Instant::now() + std::time::Duration::from_secs(10);
            loop {
                let ready = {
                    let guard = runtime().lock().unwrap_or_else(|error| error.into_inner());
                    guard.cancel_flag.is_none() && guard.status == "ready"
                };
                if ready {
                    break;
                }
                assert!(Instant::now() < deadline, "rollback redownload did not finish");
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert_eq!(state_json()["status"], "ready");
            assert_eq!(state_json()["readyToInstall"], true);
            assert!(transfer_selection(Some("1.0.7"), true, |_, _| Err("should not run".into())).is_err());
        })();
        *runtime().lock().unwrap_or_else(|error| error.into_inner()) = previous;
        result
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "live network probe against GitHub and default mirrors"]
    fn live_update_channels_probe_smoke() {
        let mut ok_channels = Vec::new();
        for &mirror in harbor_app_preferences::shell_state::DEFAULT_UPDATE_MIRRORS {
            let target = apply_mirror_prefix(mirror, GITHUB_RELEASES_ATOM);
            let started = Instant::now();
            if let Ok(body) = http_get_text_with_transport(
                &target,
                MAX_RELEASE_API_BYTES,
                &UpdateTransport::SystemProxy,
                6_000,
            ) {
                if body.contains("<feed") || body.contains("<entry>") {
                    ok_channels.push(format!("{mirror} ({}ms)", started.elapsed().as_millis()));
                }
            }
        }
        let started = Instant::now();
        if let Ok(body) = http_get_text_with_transport(
            GITHUB_RELEASES_ATOM,
            MAX_RELEASE_API_BYTES,
            &UpdateTransport::SystemProxy,
            6_000,
        ) {
            if body.contains("<feed") || body.contains("<entry>") {
                ok_channels.push(format!("direct ({}ms)", started.elapsed().as_millis()));
            }
        }
        println!("Live reachable update channels: {ok_channels:?}");
        assert!(!ok_channels.is_empty(), "expected at least one reachable update channel");
    }
}
