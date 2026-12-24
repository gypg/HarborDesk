//! Native GitHub Releases auto-updater for HarborDock (`gypg/HarborDesk`).
//!
//! Uses Windows WinHTTP (zero external network crates) and an embedded FIPS 180-4
//! SHA-256 implementation so the entire workspace remains offline-buildable while
//! delivering real release discovery, streaming downloads with live progress/speed,
//! integrity verification, and atomic self-replacement on Windows.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    cmp::Ordering,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering as AtomicOrdering},
        Arc, Mutex, OnceLock,
    },
    time::Instant,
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
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct UpdateUiPrefs {
    skipped_version: String,
    last_prompt_day: u32,
}

#[derive(Clone, Debug)]
struct UpdaterRuntime {
    status: String,
    current_version: String,
    checked_at: String,
    latest: Option<ReleaseInfo>,
    update_available: bool,
    downloaded_bytes: u64,
    total_bytes: u64,
    percent: u8,
    speed_bps: u64,
    verified_sha256: Option<String>,
    staged_exe: Option<PathBuf>,
    error: String,
    source_manual: bool,
    cancel_flag: Option<Arc<AtomicBool>>,
}

impl Default for UpdaterRuntime {
    fn default() -> Self {
        Self {
            status: "idle".to_string(),
            current_version: crate::app_version().to_string(),
            checked_at: String::new(),
            latest: None,
            update_available: false,
            downloaded_bytes: 0,
            total_bytes: 0,
            percent: 0,
            speed_bps: 0,
            verified_sha256: None,
            staged_exe: None,
            error: String::new(),
            source_manual: false,
            cancel_flag: None,
        }
    }
}

fn runtime() -> &'static Mutex<UpdaterRuntime> {
    static STATE: OnceLock<Mutex<UpdaterRuntime>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(UpdaterRuntime::default()))
}

fn ui_prefs_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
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
    let ui = load_ui_prefs();
    let today = local_day_yyyymmdd();
    let cur = crate::app_version();
    let st = runtime()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    let skipped = st
        .latest
        .as_ref()
        .is_some_and(|r| !ui.skipped_version.is_empty() && ui.skipped_version == r.version);
    let should_auto_prompt = st.update_available
        && matches!(st.status.as_str(), "available" | "ready")
        && !skipped
        && ui.last_prompt_day != today;

    json!({
        "repo": GITHUB_REPO,
        "releasesPage": GITHUB_RELEASES_PAGE,
        "currentVersion": cur,
        "status": st.status,
        "checkedAt": st.checked_at,
        "updateAvailable": st.update_available,
        "latest": st.latest,
        "downloadedBytes": st.downloaded_bytes,
        "totalBytes": st.total_bytes,
        "percent": st.percent,
        "speedBps": st.speed_bps,
        "verifiedSha256": st.verified_sha256,
        "readyToInstall": st.staged_exe.as_ref().is_some_and(|p| p.is_file()),
        "error": st.error,
        "sourceManual": st.source_manual,
        "skippedVersion": ui.skipped_version,
        "shouldAutoPrompt": should_auto_prompt,
    })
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
}

/// Starts an asynchronous GitHub Releases check in a background thread.
pub fn start_check(manual: bool) -> Value {
    let current = crate::app_version().to_string();
    {
        let mut st = runtime().lock().unwrap_or_else(|e| e.into_inner());
        if matches!(st.status.as_str(), "checking" | "downloading" | "verifying" | "installing") {
            return state_json();
        }
        st.status = "checking".to_string();
        st.current_version = current.clone();
        st.error.clear();
        st.source_manual = manual;
    }

    let _ = std::thread::Builder::new()
        .name("harbor-github-update-check".to_string())
        .spawn(move || {
            let outcome = fetch_latest_github_release(&current);
            let now_hm = local_hh_mm();
            let mut st = runtime().lock().unwrap_or_else(|e| e.into_inner());
            st.checked_at = now_hm;
            match outcome {
                Ok(Some(rel)) => {
                    let newer = compare_versions(&rel.version, &current) == Ordering::Greater;
                    st.update_available = newer;
                    st.latest = Some(rel);
                    st.error.clear();
                    if newer {
                        if st.staged_exe.as_ref().is_some_and(|p| p.is_file()) {
                            st.status = "ready".to_string();
                        } else {
                            st.status = "available".to_string();
                        }
                    } else {
                        st.status = "up_to_date".to_string();
                    }
                }
                Ok(None) => {
                    st.update_available = false;
                    st.latest = None;
                    st.error.clear();
                    st.status = "up_to_date".to_string();
                }
                Err(err) => {
                    harbor_app_preferences::runtime_log::warn(
                        "updater",
                        format!("检查更新失败：{err}"),
                    );
                    st.error = err;
                    st.status = "error".to_string();
                }
            }
            drop(st);
            crate::notify_studio_state_changed();
        });

    state_json()
}

/// Starts streaming download of the detected update asset in a background thread.
pub fn start_download() -> Result<Value, String> {
    let (release, cancel) = {
        let mut st = runtime().lock().unwrap_or_else(|e| e.into_inner());
        if matches!(st.status.as_str(), "downloading" | "verifying" | "installing") {
            return Ok(state_json());
        }
        let Some(rel) = st.latest.clone() else {
            return Err("请先检查更新以获取可下载版本".into());
        };
        if rel.asset_url.trim().is_empty() {
            return Err("该 GitHub 版本未附带 Windows 可执行安装包，请前往发布页查看".into());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        st.status = "downloading".to_string();
        st.downloaded_bytes = 0;
        st.total_bytes = rel.asset_size;
        st.percent = 0;
        st.speed_bps = 0;
        st.verified_sha256 = None;
        st.staged_exe = None;
        st.error.clear();
        st.cancel_flag = Some(cancel.clone());
        (rel, cancel)
    };

    let _ = std::thread::Builder::new()
        .name("harbor-github-update-download".to_string())
        .spawn(move || {
            let res = perform_download_and_stage(&release, &cancel);
            let mut st = runtime().lock().unwrap_or_else(|e| e.into_inner());
            st.cancel_flag = None;
            st.speed_bps = 0;
            match res {
                Ok((staged_exe, sha_hex)) => {
                    st.staged_exe = Some(staged_exe);
                    st.verified_sha256 = Some(sha_hex);
                    st.percent = 100;
                    st.error.clear();
                    st.status = "ready".to_string();
                }
                Err(err) if err == "__CANCELLED__" => {
                    st.downloaded_bytes = 0;
                    st.percent = 0;
                    st.error.clear();
                    st.status = "available".to_string();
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
            crate::notify_studio_state_changed();
        });

    Ok(state_json())
}

pub fn cancel_download() -> Value {
    if let Ok(st) = runtime().lock() {
        if let Some(flag) = &st.cancel_flag {
            flag.store(true, AtomicOrdering::Relaxed);
        }
    }
    state_json()
}

/// Launches the detached self-replacement script and returns Ok so the caller can exit cleanly.
pub fn install_staged_update() -> Result<String, String> {
    #[cfg(not(windows))]
    {
        Err("自动替换安装仅支持 Windows".into())
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let (staged, ver) = {
            let mut st = runtime().lock().unwrap_or_else(|e| e.into_inner());
            let Some(path) = st.staged_exe.clone() else {
                return Err("更新包尚未就绪，请先下载".into());
            };
            if !path.is_file() {
                return Err("已下载的新版程序不存在，请重新下载".into());
            }
            st.status = "installing".to_string();
            let v = st
                .latest
                .as_ref()
                .map(|r| r.version.clone())
                .unwrap_or_else(|| "latest".to_string());
            (path, v)
        };

        let target_exe = std::env::current_exe()
            .map_err(|e| format!("无法获取当前程序路径：{e}"))?;
        let updates_root = updates_dir()?;
        fs::create_dir_all(&updates_root).map_err(|e| format!("创建更新目录失败：{e}"))?;
        let script_path = updates_root.join("apply_update.ps1");

        let esc_ps = |p: &Path| p.to_string_lossy().replace('\'', "''");
        let script = format!(
            r#"$ErrorActionPreference = 'Stop'
$target = '{target}'
$staged = '{staged}'
$backup = "$target.bak"
Start-Sleep -Milliseconds 600
for ($i = 0; $i -lt 32; $i++) {{
  $running = Get-Process -Name 'HarborDock' -ErrorAction SilentlyContinue
  if (-not $running) {{ break }}
  if ($i -eq 4) {{
    $running | Stop-Process -Force -ErrorAction SilentlyContinue
  }}
  Start-Sleep -Milliseconds 250
}}
try {{
  if (Test-Path -LiteralPath $target) {{
    Copy-Item -LiteralPath $target -Destination $backup -Force
  }}
  Copy-Item -LiteralPath $staged -Destination $target -Force
  Remove-Item -LiteralPath $backup -Force -ErrorAction SilentlyContinue
  Start-Process -FilePath $target -ArgumentList '--edge-dock' -WindowStyle Hidden
  Start-Sleep -Milliseconds 800
  Start-Process -FilePath $target -ArgumentList '--studio','settings'
}} catch {{
  if (Test-Path -LiteralPath $backup) {{
    Copy-Item -LiteralPath $backup -Destination $target -Force -ErrorAction SilentlyContinue
  }}
}}
"#,
            target = esc_ps(&target_exe),
            staged = esc_ps(&staged),
        );
        fs::write(&script_path, script.as_bytes())
            .map_err(|e| format!("写入更新安装脚本失败：{e}"))?;

        std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-WindowStyle",
                "Hidden",
                "-File",
            ])
            .arg(&script_path)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("启动自动更新安装器失败：{e}"))?;

        Ok(format!("正在安装 HarborDock v{ver} 并自动重启…"))
    }
}

fn updates_dir() -> Result<PathBuf, String> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or_else(|| "未找到 LOCALAPPDATA 环境变量".to_string())?;
    Ok(base.join("HarborDesk").join("updates"))
}

fn fetch_latest_github_release(current_version: &str) -> Result<Option<ReleaseInfo>, String> {
    match http_get_github_text(GITHUB_RELEASES_API, MAX_RELEASE_API_BYTES)
        .and_then(|raw| parse_github_releases_json(&raw, current_version))
    {
        Ok(rel) => Ok(rel),
        Err(api_err) => {
            harbor_app_preferences::runtime_log::warn(
                "updater",
                format!("GitHub API 获取发布列表失败，自动切换 Atom 兜底通道：{api_err}"),
            );
            fetch_latest_github_release_via_atom().map_err(|atom_err| {
                format!("{api_err}（备用通道：{atom_err}）")
            })
        }
    }
}

fn fetch_latest_github_release_via_atom() -> Result<Option<ReleaseInfo>, String> {
    let atom_xml = http_get_github_text(GITHUB_RELEASES_ATOM, MAX_RELEASE_API_BYTES)?;
    let Some(mut rel) = parse_github_releases_atom(&atom_xml)? else {
        return Ok(None);
    };
    let assets_url = format!(
        "https://github.com/{GITHUB_REPO}/releases/expanded_assets/{}",
        rel.tag_name
    );
    if let Ok(assets_html) = http_get_github_text(&assets_url, MAX_RELEASE_API_BYTES) {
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

fn perform_download_and_stage(
    rel: &ReleaseInfo,
    cancel: &Arc<AtomicBool>,
) -> Result<(PathBuf, String), String> {
    let root = updates_dir()?;
    let ver_dir = root.join(sanitize_dir_segment(&rel.version));
    fs::create_dir_all(&ver_dir).map_err(|e| format!("创建更新暂存目录失败：{e}"))?;

    let safe_name = sanitize_file_name(&rel.asset_name);
    let part_path = ver_dir.join(format!("{safe_name}.part"));
    let final_path = ver_dir.join(&safe_name);
    let _ = fs::remove_file(&part_path);

    let started = Instant::now();
    let mut last_tick = Instant::now();
    let mut last_bytes = 0u64;

    http_download_github_asset(&rel.asset_url, &part_path, cancel, |done, total| {
        let now = Instant::now();
        let elapsed_ms = now.duration_since(last_tick).as_millis();
        if elapsed_ms >= 140 || (total > 0 && done >= total) {
            let dt = now.duration_since(last_tick).as_secs_f64().max(0.05);
            let delta = done.saturating_sub(last_bytes);
            let inst_speed = (delta as f64 / dt) as u64;
            let avg_speed = if started.elapsed().as_secs_f64() > 0.2 {
                (done as f64 / started.elapsed().as_secs_f64()) as u64
            } else {
                inst_speed
            };
            let eff_total = if total > 0 { total } else { rel.asset_size };
            let pct = if eff_total > 0 {
                ((done.saturating_mul(100) / eff_total).min(99)) as u8
            } else {
                0
            };
            if let Ok(mut st) = runtime().lock() {
                st.downloaded_bytes = done;
                st.total_bytes = eff_total;
                st.percent = pct;
                st.speed_bps = if inst_speed > 0 { inst_speed } else { avg_speed };
            }
            last_tick = now;
            last_bytes = done;
        }
    })?;

    if cancel.load(AtomicOrdering::Relaxed) {
        let _ = fs::remove_file(&part_path);
        return Err("__CANCELLED__".into());
    }

    if let Ok(mut st) = runtime().lock() {
        st.status = "verifying".to_string();
        st.speed_bps = 0;
    }

    let actual_sha = sha256_file(&part_path)?;
    if let Some(sums_url) = &rel.sha256_url {
        if let Ok(sums_raw) = http_get_github_text(sums_url, MAX_SUMS_BYTES) {
            if let Some(expected) = parse_sha256sums_for_file(&sums_raw, &rel.asset_name) {
                if !expected.eq_ignore_ascii_case(&actual_sha) {
                    let _ = fs::remove_file(&part_path);
                    return Err(format!(
                        "SHA-256 校验失败（文件可能已损坏，预期 {}…，实际 {}…）",
                        &expected[..expected.len().min(12)],
                        &actual_sha[..actual_sha.len().min(12)]
                    ));
                }
            }
        }
    }

    let _ = fs::remove_file(&final_path);
    fs::rename(&part_path, &final_path).map_err(|e| format!("保存下载包失败：{e}"))?;

    let staged_exe = extract_or_validate_exe(&final_path, &ver_dir)?;
    Ok((staged_exe, actual_sha))
}

fn extract_or_validate_exe(downloaded: &Path, ver_dir: &Path) -> Result<PathBuf, String> {
    let ext = downloaded
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "exe" {
        validate_pe_binary(downloaded)?;
        return Ok(downloaded.to_path_buf());
    }
    if ext != "zip" {
        return Err(format!("不支持的更新包格式：.{ext}"));
    }

    let extract_dir = ver_dir.join("extracted");
    let _ = fs::remove_dir_all(&extract_dir);
    fs::create_dir_all(&extract_dir).map_err(|e| format!("创建解压目录失败：{e}"))?;

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let esc = |p: &Path| p.to_string_lossy().replace('\'', "''");
        let cmd = format!(
            "Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
            esc(downloaded),
            esc(&extract_dir)
        );
        let status = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &cmd])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .map_err(|e| format!("解压更新包失败：{e}"))?;
        if !status.success() {
            return Err("解压更新压缩包失败，请重试或前往 GitHub 手动下载".into());
        }
    }

    let exe = find_exe_recursive(&extract_dir)
        .ok_or_else(|| "更新压缩包中未找到 HarborDock.exe".to_string())?;
    validate_pe_binary(&exe)?;
    Ok(exe)
}

fn find_exe_recursive(dir: &Path) -> Option<PathBuf> {
    let mut fallback: Option<PathBuf> = None;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(rd) = fs::read_dir(&cur) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.is_file() {
                let name = p
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if name == "harbordock.exe" {
                    return Some(p);
                }
                if name.ends_with(".exe") && fallback.is_none() {
                    fallback = Some(p);
                }
            }
        }
    }
    fallback
}

fn validate_pe_binary(path: &Path) -> Result<(), String> {
    let meta = fs::metadata(path).map_err(|e| format!("无法读取新版程序：{e}"))?;
    if meta.len() < 512 * 1024 {
        return Err("下载的程序体积异常偏小，已中止安装".into());
    }
    let mut f = fs::File::open(path).map_err(|e| format!("无法打开新版程序：{e}"))?;
    let mut magic = [0u8; 2];
    f.read_exact(&mut magic)
        .map_err(|e| format!("读取可执行文件头失败：{e}"))?;
    if &magic != b"MZ" {
        return Err("下载的文件不是有效的 Windows 可执行程序（PE 头校验失败）".into());
    }
    Ok(())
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

pub fn parse_github_releases_json(
    raw: &str,
    _current_version: &str,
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
        if ver.is_empty() {
            continue;
        }
        let prerelease = item
            .get("prerelease")
            .and_then(Value::as_bool)
            .unwrap_or(false);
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
            if low.contains("source") || low.contains("-src") {
                continue;
            }
            let score = if low == "harbordock.exe" {
                100
            } else if low.ends_with(".exe") {
                90
            } else if low.ends_with(".zip")
                && (low.contains("windows") || low.contains("x64") || aname.contains("便携"))
            {
                85
            } else if low.ends_with(".zip") {
                70
            } else {
                0
            };
            if score > 0 && chosen.as_ref().is_none_or(|c| score > c.0) {
                chosen = Some((score, aname.to_string(), aurl.to_string(), asize));
            }
        }

        let (asset_name, asset_url, asset_size) = chosen
            .map(|(_, n, u, s)| (n, u, s))
            .unwrap_or_default();

        let candidate = ReleaseInfo {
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
        if ver.is_empty() {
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
        if low.contains("source") {
            continue;
        }
        let score = if low == "harbordock.exe" {
            100
        } else if low.ends_with(".exe") {
            90
        } else if low.ends_with(".zip")
            && (low.contains("windows") || low.contains("x64") || aname.contains("便携"))
        {
            85
        } else if low.ends_with(".zip") {
            70
        } else {
            0
        };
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

fn resolve_github_proxy_choice() -> GitHubProxyChoice {
    let state = harbor_app_preferences::shell_state::load_from_env();
    resolve_github_proxy_choice_from_state(&state)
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

#[cfg(windows)]
fn http_get_github_text(url: &str, max_bytes: usize) -> Result<String, String> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Networking::WinHttp::{
        WinHttpCloseHandle, WinHttpConnect, WinHttpOpenRequest, WinHttpQueryDataAvailable,
        WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
        WinHttpSetTimeouts,
        WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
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

    let (https, host, port, path) = parse_http_url(url)?;
    let ua = wide(&format!("HarborDock/{}", crate::app_version()));
    let proxy_choice = resolve_github_proxy_choice();
    let session = HNet(unsafe { open_github_winhttp_session(&ua, &proxy_choice) });
    if session.0.is_null() {
        return Err("初始化网络会话失败".into());
    }
    let host_w = wide(&host);
    let conn = HNet(unsafe { WinHttpConnect(session.0, host_w.as_ptr(), port, 0) });
    if conn.0.is_null() {
        return Err(format!("无法连接到 {host}"));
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
        return Err("创建 GitHub 更新请求失败".into());
    }
    unsafe {
        WinHttpSetTimeouts(req.0, 10_000, 10_000, 15_000, 20_000);
    }
    let hdr = if host.eq_ignore_ascii_case("api.github.com") {
        wide("Accept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2022-11-28\r\n")
    } else {
        wide("Accept: application/atom+xml,text/html,*/*\r\n")
    };
    if unsafe { WinHttpSendRequest(req.0, hdr.as_ptr(), u32::MAX, null_mut(), 0, 0, 0) } == 0
        || unsafe { WinHttpReceiveResponse(req.0, null_mut()) } == 0
    {
        let hint = match &proxy_choice {
            GitHubProxyChoice::Custom(proxy) => {
                format!("连接 GitHub 失败（当前自定义代理 {proxy}），请检查代理地址是否可用")
            }
            GitHubProxyChoice::Direct => {
                "直连 GitHub 失败，可在「设置 → 关于」下方的网络设置切换自动模式或自定义代理".into()
            }
            GitHubProxyChoice::Auto => "连接 GitHub 失败，请检查网络连接或稍后重试".into(),
        };
        return Err(hint);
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
    if status == 403 {
        return Err("GitHub API 请求频率受限（HTTP 403），请稍后再试".into());
    }
    if !(200..300).contains(&status) {
        return Err(format!("GitHub 返回异常状态 HTTP {status}"));
    }
    let mut out = Vec::new();
    loop {
        let mut avail = 0u32;
        if unsafe { WinHttpQueryDataAvailable(req.0, &mut avail) } == 0 || avail == 0 {
            break;
        }
        let take = (avail as usize).min(65_536);
        if out.len() + take > max_bytes {
            return Err("GitHub 响应体积超限".into());
        }
        let mut chunk = vec![0u8; take];
        let mut read = 0u32;
        if unsafe { WinHttpReadData(req.0, chunk.as_mut_ptr().cast(), take as u32, &mut read) } == 0
            || read == 0
        {
            break;
        }
        out.extend_from_slice(&chunk[..read as usize]);
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

#[cfg(not(windows))]
fn http_get_github_text(_url: &str, _max_bytes: usize) -> Result<String, String> {
    Err("仅支持 Windows 平台检查更新".into())
}

#[cfg(windows)]
fn http_download_github_asset<F: FnMut(u64, u64)>(
    url: &str,
    dest: &Path,
    cancel: &Arc<AtomicBool>,
    mut on_progress: F,
) -> Result<(), String> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Networking::WinHttp::{
        WinHttpCloseHandle, WinHttpConnect, WinHttpOpenRequest, WinHttpQueryDataAvailable,
        WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
        WinHttpSetTimeouts,
        WINHTTP_FLAG_SECURE, WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER,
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

    let (https, host, port, path) = parse_http_url(url)?;
    let ua = wide(&format!("HarborDock/{}", crate::app_version()));
    let proxy_choice = resolve_github_proxy_choice();
    let session = HNet(unsafe { open_github_winhttp_session(&ua, &proxy_choice) });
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
    unsafe {
        WinHttpSetTimeouts(req.0, 12_000, 12_000, 30_000, 60_000);
    }
    let hdr = wide("Accept: application/octet-stream, */*\r\n");
    if unsafe { WinHttpSendRequest(req.0, hdr.as_ptr(), u32::MAX, null_mut(), 0, 0, 0) } == 0
        || unsafe { WinHttpReceiveResponse(req.0, null_mut()) } == 0
    {
        return Err("下载连接中断，请检查网络或代理设置".into());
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
    if !(200..300).contains(&status) {
        return Err(format!("下载源返回 HTTP {status}"));
    }
    let mut total_u32 = 0u32;
    let mut clen = std::mem::size_of::<u32>() as u32;
    let total = if unsafe {
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&mut total_u32 as *mut u32).cast(),
            &mut clen,
            null_mut(),
        )
    } != 0
    {
        u64::from(total_u32)
    } else {
        0
    };
    if total > MAX_PACKAGE_BYTES {
        return Err("更新包体积超出安全上限".into());
    }

    let mut file = fs::File::create(dest).map_err(|e| format!("创建暂存文件失败：{e}"))?;
    let mut done = 0u64;
    let mut buf = vec![0u8; 65_536];
    loop {
        if cancel.load(AtomicOrdering::Relaxed) {
            return Err("__CANCELLED__".into());
        }
        let mut avail = 0u32;
        if unsafe { WinHttpQueryDataAvailable(req.0, &mut avail) } == 0 || avail == 0 {
            break;
        }
        let want = (avail as usize).min(buf.len());
        let mut read = 0u32;
        if unsafe { WinHttpReadData(req.0, buf.as_mut_ptr().cast(), want as u32, &mut read) } == 0
            || read == 0
        {
            break;
        }
        done = done.saturating_add(u64::from(read));
        if done > MAX_PACKAGE_BYTES {
            return Err("更新包体积超出安全上限".into());
        }
        file.write_all(&buf[..read as usize])
            .map_err(|e| format!("写入更新包失败：{e}"))?;
        on_progress(done, total);
    }
    file.flush().map_err(|e| format!("落盘更新包失败：{e}"))?;
    if done < 64 * 1024 {
        return Err("下载内容不完整，请重试".into());
    }
    on_progress(done, total.max(done));
    Ok(())
}

#[cfg(not(windows))]
fn http_download_github_asset<F: FnMut(u64, u64)>(
    _url: &str,
    _dest: &Path,
    _cancel: &Arc<AtomicBool>,
    _on_progress: F,
) -> Result<(), String> {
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
}
