#![cfg(windows)]

use harbor_browser_pin::{load, resolve_drop, save, Pin};
#[path = "support/links.rs"]
mod links;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

struct TestDir(PathBuf);

static NEXT: AtomicU32 = AtomicU32::new(1);

impl TestDir {
    fn new() -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "harbor-browser-pin-test-{}-{}-{}",
            std::process::id(),
            stamp,
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn fake(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, b"MZ").unwrap();
        path
    }

    fn shortcut(&self, name: &str, target: &Path, arguments: &str) -> PathBuf {
        let path = self.0.join(name);
        links::write(&path, target, arguments, None);
        path
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn plain_canonical(path: &Path) -> PathBuf {
    let canonical = fs::canonicalize(path).unwrap();
    let text = canonical.as_os_str().to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) => PathBuf::from(rest),
        None => canonical,
    }
}

#[test]
fn direct_executables_map_to_edge_chrome_firefox() {
    let dir = TestDir::new();
    for (expected, name) in [(0, "msedge.exe"), (1, "chrome.exe"), (2, "firefox.exe")] {
        let exe = dir.fake(name);
        let (index, pin) = resolve_drop(&exe).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(index, expected);
        assert_eq!(pin.path, plain_canonical(&exe));
        assert!(pin.args.is_empty());
    }
}

#[test]
fn chrome_shortcut_keeps_profile_argument_with_spaces() {
    let dir = TestDir::new();
    let chrome = dir.fake("chrome.exe");
    let link = dir.shortcut(
        "Chrome Profile.lnk",
        &chrome,
        r#"--profile-directory="Profile 1""#,
    );
    let (index, pin) = resolve_drop(&link).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(index, 1);
    assert_eq!(pin.path, plain_canonical(&chrome));
    assert_eq!(pin.args, vec!["--profile-directory=Profile 1"]);
}

#[test]
fn firefox_shortcut_keeps_profile_pair() {
    let dir = TestDir::new();
    let firefox = dir.fake("firefox.exe");
    let link = dir.shortcut("Firefox Profile.lnk", &firefox, r#"-P "Profile 1""#);
    let (index, pin) = resolve_drop(&link).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(index, 2);
    assert_eq!(pin.args, vec!["-P", "Profile 1"]);
}

#[test]
fn unquoted_profile_spaces_are_rejected_instead_of_joined() {
    let dir = TestDir::new();
    let chrome = dir.fake("chrome.exe");
    let link = dir.shortcut(
        "Chrome Unquoted.lnk",
        &chrome,
        "--profile-directory=Profile 1",
    );
    let error = resolve_drop(&link).unwrap_err();
    assert!(error.contains("额外的") && error.contains('1'), "{error}");

    let firefox = dir.fake("firefox.exe");
    let link = dir.shortcut("Firefox Unquoted.lnk", &firefox, "-P Profile 1");
    let error = resolve_drop(&link).unwrap_err();
    assert!(error.contains("额外的") && error.contains('1'), "{error}");
}

#[test]
fn executable_matching_is_case_insensitive_and_ignores_empty_arguments() {
    let dir = TestDir::new();
    let chrome = dir.fake("Chrome.EXE");
    let link = dir.shortcut("Chrome Upper.lnk", &chrome, "   ");
    let (index, pin) = resolve_drop(&link).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(index, 1);
    assert_eq!(pin.path, plain_canonical(&chrome));
    assert!(pin.args.is_empty());
}

#[test]
fn rejects_non_browser_files_and_shortcuts() {
    let dir = TestDir::new();
    let notepad = dir.fake("notepad.exe");
    let direct = resolve_drop(&notepad).unwrap_err();
    assert!(direct.contains("只接受"), "{direct}");

    let link = dir.shortcut("Notepad.lnk", &notepad, "");
    let shortcut = resolve_drop(&link).unwrap_err();
    assert!(shortcut.contains("不是受支持的浏览器"), "{shortcut}");
}

#[test]
fn rejects_invalid_shortcut_file_and_missing_inputs() {
    let dir = TestDir::new();
    let broken = dir.path().join("broken.lnk");
    fs::write(&broken, b"not a shell link").unwrap();
    let error = resolve_drop(&broken).unwrap_err();
    assert!(
        error.contains("快捷方式") && error.contains("HRESULT"),
        "{error}"
    );

    let missing = dir.path().join("chrome.exe");
    let error = resolve_drop(&missing).unwrap_err();
    assert!(
        error.contains("不存在") || error.contains("无法访问"),
        "{error}"
    );
}

#[test]
fn rejects_urls_unknown_arguments_and_packaged_aliases() {
    let dir = TestDir::new();
    let chrome = dir.fake("chrome.exe");

    let url = dir.shortcut("URL.lnk", &chrome, "https://example.test/");
    let error = resolve_drop(&url).unwrap_err();
    assert!(error.contains("网址"), "{error}");

    let unknown = dir.shortcut("Unknown.lnk", &chrome, "--no-first-run");
    let error = resolve_drop(&unknown).unwrap_err();
    assert!(error.contains("不支持"), "{error}");

    let explorer = dir.fake("explorer.exe");
    let alias = dir.shortcut(
        "Alias.lnk",
        &explorer,
        r"shell:AppsFolder\Microsoft.MicrosoftEdge_8wekyb3d8bbwe!MicrosoftEdge",
    );
    let error = resolve_drop(&alias).unwrap_err();
    assert!(error.contains("打包应用别名"), "{error}");
}

#[test]
fn rejects_remote_relative_and_directory_inputs_without_touching_them() {
    let dir = TestDir::new();
    let remote = Path::new(r"\\server\share\msedge.exe");
    assert!(resolve_drop(remote).is_err());

    let relative = Path::new("msedge.exe");
    assert!(resolve_drop(relative).is_err());

    let directory = dir.path().join("chrome.exe");
    fs::create_dir(&directory).unwrap();
    let error = resolve_drop(&directory).unwrap_err();
    assert!(error.contains("常规文件"), "{error}");
}

#[test]
fn config_roundtrip_overwrites_and_has_no_temp_file_left() {
    let dir = TestDir::new();
    let config_dir = dir.path().join("配置 目录");
    let chrome = dir.fake("chrome.exe");
    let firefox = dir.fake("firefox.exe");
    let edge = dir.fake("msedge.exe");

    let first = [
        None,
        Some(Pin {
            path: plain_canonical(&chrome),
            args: vec!["--profile-directory=Profile 1".into()],
        }),
        None,
    ];
    save(&config_dir, &first).unwrap();
    let config = config_dir.join("dock-pins.json");
    let text = fs::read_to_string(&config).unwrap();
    assert!(text.contains("\"version\": 1"), "{text}");
    let loaded = load(&config_dir).unwrap();
    assert!(loaded[0].is_none());
    assert_eq!(
        loaded[1].as_ref().unwrap().path,
        first[1].as_ref().unwrap().path
    );
    assert_eq!(
        loaded[1].as_ref().unwrap().args,
        first[1].as_ref().unwrap().args
    );
    assert!(loaded[2].is_none());

    let second = [
        Some(Pin {
            path: plain_canonical(&edge),
            args: Vec::new(),
        }),
        None,
        Some(Pin {
            path: plain_canonical(&firefox),
            args: vec!["-P".into(), "Profile 1".into()],
        }),
    ];
    save(&config_dir, &second).unwrap();
    let loaded = load(&config_dir).unwrap();
    assert_eq!(
        loaded[0].as_ref().unwrap().path,
        second[0].as_ref().unwrap().path
    );
    assert!(loaded[1].is_none());
    assert_eq!(
        loaded[2].as_ref().unwrap().args,
        second[2].as_ref().unwrap().args
    );

    let text = fs::read_to_string(&config).unwrap();
    assert!(!text.contains("chrome.exe"), "{text}");
    for entry in fs::read_dir(&config_dir).unwrap() {
        let name = entry.unwrap().file_name();
        if name == OsStr::new("dock-pins.json") {
            continue;
        }
        let name = name.to_string_lossy();
        assert!(!name.starts_with(".dock-pins"), "leftover temp: {name}");
    }
}

#[test]
fn load_defaults_missing_config_and_rejects_bad_config() {
    let dir = TestDir::new();
    let empty = load(dir.path()).unwrap();
    assert!(empty.iter().all(Option::is_none));
    assert!(!dir.path().join("dock-pins.json").exists());

    let config = dir.path().join("dock-pins.json");
    fs::write(&config, b"{\"version\": 1, \"pins\": [null, null, null]}").unwrap();

    fs::write(&config, b"{not json}").unwrap();
    let error = load(dir.path()).unwrap_err();
    assert!(error.contains("JSON"), "{error}");

    fs::write(&config, b"{\"version\": 2, \"pins\": [null, null, null]}").unwrap();
    let error = load(dir.path()).unwrap_err();
    assert!(error.contains("版本"), "{error}");

    fs::write(&config, b"{\"version\": 1, \"pins\": [null]}").unwrap();
    let error = load(dir.path()).unwrap_err();
    assert!(error.contains("3"), "{error}");

    let notepad = dir.fake("notepad.exe");
    let text = format!(
        "{{\"version\":1,\"pins\":[null,{{\"path\":{},\"args\":[]}},null]}}",
        serde_like_string(&plain_canonical(&notepad))
    );
    fs::write(&config, text).unwrap();
    let error = load(dir.path()).unwrap_err();
    assert!(error.contains("浏览器"), "{error}");

    let chrome = dir.fake("chrome.exe");
    let text = format!(
        "{{\"version\":1,\"pins\":[null,{{\"path\":{},\"args\":[\"https://example.test/\"]}},null]}}",
        serde_like_string(&plain_canonical(&chrome))
    );
    fs::write(&config, text).unwrap();
    let error = load(dir.path()).unwrap_err();
    assert!(error.contains("网址"), "{error}");
}

#[test]
fn save_rejects_non_browser_and_bad_profile_spelling() {
    let dir = TestDir::new();
    let notepad = dir.fake("notepad.exe");
    let error = save(
        dir.path(),
        &[
            Some(Pin {
                path: plain_canonical(&notepad),
                args: Vec::new(),
            }),
            None,
            None,
        ],
    )
    .unwrap_err();
    assert!(
        error.contains("浏览器") || error.contains("只接受"),
        "{error}"
    );
    assert!(!dir.path().join("dock-pins.json").exists());

    let chrome = dir.fake("chrome.exe");
    let error = save(
        dir.path(),
        &[
            None,
            Some(Pin {
                path: plain_canonical(&chrome),
                args: vec!["--profile-directory".into(), "Profile 1".into()],
            }),
            None,
        ],
    )
    .unwrap_err();
    assert!(error.contains("--profile-directory="), "{error}");
}

#[test]
fn save_rejects_wrong_slot_and_bad_firefox_arguments() {
    let dir = TestDir::new();
    let edge = dir.fake("msedge.exe");
    let error = save(
        dir.path(),
        &[
            None,
            Some(Pin {
                path: plain_canonical(&edge),
                args: Vec::new(),
            }),
            None,
        ],
    )
    .unwrap_err();
    assert!(
        error.contains("应为") && error.contains("Chrome"),
        "{error}"
    );
    assert!(!dir.path().join("dock-pins.json").exists());

    let firefox = dir.fake("firefox.exe");
    let error = save(
        dir.path(),
        &[
            None,
            None,
            Some(Pin {
                path: plain_canonical(&firefox),
                args: vec!["-P".into()],
            }),
        ],
    )
    .unwrap_err();
    assert!(error.contains("缺少配置名"), "{error}");
    assert!(!dir.path().join("dock-pins.json").exists());
}

#[test]
fn config_roundtrip_preserves_unicode_profile_name() {
    let dir = TestDir::new();
    let chrome = dir.fake("chrome.exe");
    let pin = Pin {
        path: plain_canonical(&chrome),
        args: vec!["--profile-directory=配置 \"1\"".into()],
    };
    save(dir.path(), &[None, Some(pin), None]).unwrap();
    let loaded = load(dir.path()).unwrap();
    assert_eq!(
        loaded[1].as_ref().unwrap().args,
        vec!["--profile-directory=配置 \"1\"".to_string()]
    );
    let text = fs::read_to_string(dir.path().join("dock-pins.json")).unwrap();
    assert!(text.contains("配置"), "{text}");
    assert!(text.contains("\\\""), "{text}");
}

#[test]
fn load_rejects_unknown_duplicate_and_wrong_typed_fields() {
    let dir = TestDir::new();
    let config = dir.path().join("dock-pins.json");

    fs::write(
        &config,
        br#"{"version":1,"pins":[null,null,null],"extra":true}"#,
    )
    .unwrap();
    let error = load(dir.path()).unwrap_err();
    assert!(error.contains("未知字段"), "{error}");

    fs::write(
        &config,
        br#"{"version":1,"version":1,"pins":[null,null,null]}"#,
    )
    .unwrap();
    let error = load(dir.path()).unwrap_err();
    assert!(error.contains("重复"), "{error}");

    let chrome = dir.fake("chrome.exe");
    let text = format!(
        "{{\"version\":1,\"pins\":[null,{{\"path\":{},\"args\":[1]}},null]}}",
        serde_like_string(&plain_canonical(&chrome))
    );
    fs::write(&config, text).unwrap();
    let error = load(dir.path()).unwrap_err();
    assert!(error.contains("字符串"), "{error}");
}

#[test]
fn load_rejects_oversized_and_non_utf8_config() {
    let dir = TestDir::new();
    let config = dir.path().join("dock-pins.json");

    fs::write(&config, vec![b' '; 1024 * 1024 + 1]).unwrap();
    let error = load(dir.path()).unwrap_err();
    assert!(error.contains("过大"), "{error}");

    fs::write(&config, [0xff, 0xfe, 0x00]).unwrap();
    let error = load(dir.path()).unwrap_err();
    assert!(error.contains("UTF-8"), "{error}");
}

#[test]
fn load_validates_that_the_configured_executable_still_exists() {
    let dir = TestDir::new();
    let chrome = dir.fake("chrome.exe");
    let pin = Pin {
        path: plain_canonical(&chrome),
        args: Vec::new(),
    };
    save(dir.path(), &[None, Some(pin), None]).unwrap();
    fs::remove_file(&chrome).unwrap();
    let error = load(dir.path()).unwrap_err();
    assert!(
        error.contains("槽位 2") && error.contains("不存在"),
        "{error}"
    );
}

#[test]
fn save_failure_leaves_existing_config_intact() {
    let dir = TestDir::new();
    let chrome = dir.fake("chrome.exe");
    let original = Pin {
        path: plain_canonical(&chrome),
        args: Vec::new(),
    };
    save(dir.path(), &[None, Some(original), None]).unwrap();
    let config = dir.path().join("dock-pins.json");
    let before = fs::read(&config).unwrap();

    let notepad = dir.fake("notepad.exe");
    let error = save(
        dir.path(),
        &[
            None,
            Some(Pin {
                path: plain_canonical(&notepad),
                args: Vec::new(),
            }),
            None,
        ],
    )
    .unwrap_err();
    assert!(
        error.contains("浏览器") || error.contains("只接受"),
        "{error}"
    );
    assert_eq!(fs::read(&config).unwrap(), before);
}

fn serde_like_string(path: &Path) -> String {
    let mut out = String::from("\"");
    for ch in path.to_string_lossy().chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c <= '\u{1f}' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
