use super::{active_download, ReleaseInfo, GITHUB_REPO};
use harbor_update_installer::{hash_bytes, regular_read};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{atomic::AtomicBool, atomic::Ordering, Arc};

pub(super) const MAGIC: &[u8] = b"HDX64D01";
pub(super) const LIMIT: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Asset {
    pub name: String,
    pub size: u64,
    pub digest: String,
    pub target_size: u64,
}

impl ReleaseInfo {
    fn patch(&self) -> Option<Self> {
        let asset = self.official_checksums.as_ref()?.delta.as_ref()?;
        let mut patch = self.clone();
        patch.asset_name.clone_from(&asset.name);
        patch.asset_size = asset.size;
        patch.asset_url = format!(
            "https://github.com/{GITHUB_REPO}/releases/download/{}/{}",
            self.tag_name, asset.name
        );
        patch.official_checksums.as_mut()?.package.clone_from(&asset.digest);
        Some(patch)
    }

    pub(super) fn delta_asset(&self) -> Option<&Asset> {
        let checksums = self.official_checksums.as_ref()?;
        let asset = checksums.delta.as_ref()?;
        (self.asset_name == asset.name && self.asset_size == asset.size && checksums.package == asset.digest)
            .then_some(asset)
    }
}

pub(super) fn prefer<Output>(
    release: &ReleaseInfo,
    managed: bool,
    cancel: &Arc<AtomicBool>,
    mut transfer: impl FnMut(&ReleaseInfo) -> Result<Output, String>,
) -> Result<Output, String> {
    if !managed && cfg!(all(windows, target_arch = "x86_64")) {
        if let Some(patch) = release.patch() {
            if cancel.load(Ordering::Acquire) {
                return Err("__CANCELLED__".into());
            }
            match transfer(&patch) {
                Ok(package) => return Ok(package),
                Err(error) if error == "__CANCELLED__" => return Err(error),
                Err(error) => {
                    if cancel.load(Ordering::Acquire) {
                        return Err("__CANCELLED__".into());
                    }
                    harbor_app_preferences::runtime_log::warn(
                        "updater",
                        format!("增量更新不可用，改用完整包：{error}"),
                    );
                    if let Some(mut state) = active_download(cancel) {
                        state.begin_transfer(release.asset_size, 0);
                        state.attempt_summary = "增量更新不可用，正在切换完整包".into();
                    }
                }
            }
        }
    }
    if cancel.load(Ordering::Acquire) {
        return Err("__CANCELLED__".into());
    }
    transfer(release)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    source: String,
    target: String,
    size: u64,
    base_sha256: String,
    target_sha256: String,
}

fn decode(bytes: &[u8]) -> Option<(Header, &[u8])> {
    let bytes = bytes.strip_prefix(MAGIC)?;
    let length = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
    if !(1..=1024).contains(&length) || bytes.len() <= 4 + length {
        return None;
    }
    let header = serde_json::from_slice(&bytes[4..4 + length]).ok()?;
    Some((header, &bytes[4 + length..]))
}

fn read_checked(path: &Path, expected: &str, size: Option<u64>) -> Result<Vec<u8>, String> {
    let mut file = regular_read(path)?;
    let length = file.metadata().map_err(|error| error.to_string())?.len();
    if !(1..=LIMIT).contains(&length) || size.is_some_and(|size| size != length) {
        return Err("增量更新文件大小不符".into());
    }
    let mut bytes = vec![0; length as usize];
    file.read_exact(&mut bytes).map_err(|error| error.to_string())?;
    if hash_bytes(&bytes) != expected {
        return Err("增量包或当前程序内容已变化".into());
    }
    Ok(bytes)
}

pub(super) fn unpack(
    release: &ReleaseInfo,
    path: &Path,
    directory: &Path,
    build: &crate::build_info::BuildInfo,
) -> Result<PathBuf, String> {
    let asset = release.delta_asset().ok_or("缺少官方增量包摘要")?;
    let expected = release.official_checksums.as_ref()
        .and_then(|sums| sums.executable.as_deref()).ok_or("缺少目标程序摘要")?;
    let bytes = read_checked(path, &asset.digest, Some(asset.size))?;
    let (header, patch) = decode(&bytes).ok_or("无法读取增量包头")?;
    if header.source != build.version
        || header.target != release.version
        || Some(header.base_sha256.as_str()) != build.executable_sha256.as_deref()
        || header.target_sha256 != expected
        || header.size != asset.target_size
        || !(512 * 1024..=LIMIT).contains(&header.size)
    {
        return Err("增量包与当前程序或目标版本不匹配".into());
    }
    let source = read_checked(Path::new(&build.executable_path), &header.base_sha256, None)?;
    let restored = apply(&source, patch, header.size as usize)?;
    drop(source);
    if hash_bytes(&restored) != expected {
        return Err("还原后的程序与官方发布摘要不一致".into());
    }
    super::stage_program(directory, restored.as_slice(), header.size)
}

#[cfg(windows)]
fn apply(source: &[u8], patch: &[u8], length: usize) -> Result<Vec<u8>, String> {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE};
    use windows_sys::Win32::System::ApplicationInstallationAndServicing::{
        DELTA_HEADER_INFO, DELTA_INPUT, DELTA_INPUT_0,
    };
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    type Inspect = unsafe extern "system" fn(DELTA_INPUT, *mut DELTA_HEADER_INFO) -> i32;
    type Apply = unsafe extern "system" fn(i64, DELTA_INPUT, DELTA_INPUT, *mut c_void, usize) -> i32;

    struct Library(HMODULE);
    impl Drop for Library {
        fn drop(&mut self) {
            unsafe { FreeLibrary(self.0) };
        }
    }

    let input = |bytes: &[u8]| DELTA_INPUT {
        Anonymous: DELTA_INPUT_0 { lpcStart: bytes.as_ptr().cast() },
        uSize: bytes.len(),
        Editable: 0,
    };
    let name: Vec<_> = "msdelta.dll\0".encode_utf16().collect();
    let module = unsafe { LoadLibraryExW(name.as_ptr(), 0, LOAD_LIBRARY_SEARCH_SYSTEM32) };
    if module == 0 {
        return Err("系统不支持增量更新".into());
    }
    let library = Library(module);
    let inspect: Inspect = unsafe {
        std::mem::transmute(GetProcAddress(library.0, c"GetDeltaInfoB".as_ptr().cast())
            .ok_or("系统缺少增量包检查接口")?)
    };
    let apply_to: Apply = unsafe {
        std::mem::transmute(GetProcAddress(library.0, c"ApplyDeltaProvidedB".as_ptr().cast())
            .ok_or("系统缺少增量还原接口")?)
    };
    let mut info: DELTA_HEADER_INFO = unsafe { std::mem::zeroed() };
    if unsafe { inspect(input(patch), &mut info) } == 0
        || info.FileTypeSet != 1 || info.FileType != 1 || info.Flags != 0 || info.TargetSize != length
    {
        return Err("增量包类型或还原长度不正确".into());
    }
    let mut output = vec![0u8; length];
    if unsafe { apply_to(0, input(source), input(patch), output.as_mut_ptr().cast(), length) } == 0 {
        return Err("无法还原增量更新".into());
    }
    Ok(output)
}

#[cfg(not(windows))]
fn apply(_: &[u8], _: &[u8], _: usize) -> Result<Vec<u8>, String> {
    Err("增量更新仅支持 Windows".into())
}

#[cfg(all(test, windows, target_arch = "x86_64"))]
mod tests {
    use super::*;
    use crate::updater::{install, portable::Checksums, tests::test_release};
    use std::fs;

    fn offer() -> ReleaseInfo {
        let mut release = test_release("1.0.4");
        release.official_checksums = Some(Checksums {
            package: "ab".repeat(32),
            executable: Some("cd".repeat(32)),
            delta: Some(Asset {
                name: "HarborDock-1.0.3-to-1.0.4-windows-x64.hdelta".into(),
                size: 2_000_000,
                digest: "ef".repeat(32),
                target_size: 25_000_000,
            }),
        });
        release
    }

    #[test]
    fn delta_failure_uses_original_package_but_cancellation_stops() {
        let release = offer();
        let cancel = Arc::new(AtomicBool::new(false));
        for managed in [false, true] {
            let mut attempts = Vec::new();
            prefer(&release, managed, &cancel, |item| {
                attempts.push(item.delta_asset().is_some());
                if item.delta_asset().is_some() {
                    assert_eq!(item.official_checksums.as_ref().unwrap().package, "ef".repeat(32));
                    return Err("bad patch".into());
                }
                assert_eq!(item, &release);
                Ok(())
            }).unwrap();
            assert_eq!(attempts, if managed { vec![false] } else { vec![true, false] });
        }
        let mut calls = 0;
        let result = prefer(&release, false, &cancel, |_| {
            calls += 1;
            cancel.store(true, Ordering::Release);
            Err::<(), _>("interrupted".into())
        });
        assert_eq!(result.unwrap_err(), "__CANCELLED__");
        assert_eq!(calls, 1);
    }

    #[test]
    fn truncated_headers_and_unbounded_lengths_are_rejected() {
        for length in [0, 128, 1025, u32::MAX] {
            let mut bytes = MAGIC.to_vec();
            bytes.extend(length.to_le_bytes());
            bytes.extend(b"{}");
            assert!(decode(&bytes).is_none());
        }
        assert!(decode(&[]).is_none());
        assert!(decode(MAGIC).is_none());
        assert!(apply(b"source", b"invalid", 512 * 1024).is_err());
    }

    #[test]
    #[ignore = "Requires HARBORDOCK_DELTA, HARBORDOCK_DELTA_BASE and HARBORDOCK_DELTA_TARGET"]
    fn published_program_round_trip_and_rejection() {
        let path = |key| PathBuf::from(std::env::var_os(key).unwrap());
        let patch = path("HARBORDOCK_DELTA");
        let base = path("HARBORDOCK_DELTA_BASE");
        let target = path("HARBORDOCK_DELTA_TARGET");
        let bytes = fs::read(&patch).unwrap();
        let (header, payload) = decode(&bytes).unwrap();
        let before = install::verify_payload(&base, &header.source).unwrap();
        let after = install::verify_payload(&target, &header.target).unwrap();
        let mut release = test_release(&header.target);
        release.official_checksums = Some(Checksums {
            package: "00".repeat(32),
            executable: Some(after.clone()),
            delta: Some(Asset {
                name: patch.file_name().unwrap().to_str().unwrap().to_owned(),
                size: bytes.len() as u64,
                digest: hash_bytes(&bytes),
                target_size: fs::metadata(&target).unwrap().len(),
            }),
        });
        let release = release.patch().unwrap();
        crate::set_app_version(&header.source);
        let mut build = crate::build_info::BuildInfo {
            version: crate::app_version(),
            executable_path: base.display().to_string(),
            executable_sha256: Some("00".repeat(32)),
            coexist: false,
            release_channel: "stable",
            build_number: String::new(),
            data_directory: String::new(),
        };
        let folder = std::env::temp_dir().join(harbor_update_installer::nonce());
        fs::create_dir(&folder).unwrap();
        assert!(unpack(&release, &patch, &folder, &build).is_err());
        build.executable_sha256 = Some(before);
        let bad = folder.join("corrupt.hdelta");
        let mut damaged = bytes.clone();
        *damaged.last_mut().unwrap() ^= 1;
        fs::write(&bad, damaged).unwrap();
        assert!(unpack(&release, &bad, &folder, &build).is_err());
        assert!(apply(&fs::read(&base).unwrap(), payload, header.size as usize - 1).is_err());
        let restored = unpack(&release, &patch, &folder, &build).unwrap();
        assert_eq!(install::verify_payload(&restored, &header.target).unwrap(), after);
        assert_eq!(fs::read(&restored).unwrap(), fs::read(target).unwrap());
        println!("{} -> {}: {} bytes, restored {after}", header.source, header.target, bytes.len());
        fs::remove_file(bad).unwrap();
        fs::remove_file(restored).unwrap();
        fs::remove_dir(folder).unwrap();
    }
}
