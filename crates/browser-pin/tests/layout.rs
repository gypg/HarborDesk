#![cfg(windows)]

use harbor_browser_pin::layout::{self, Entry, MAX_PINS};
use harbor_browser_pin::Pin;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const V2: &str = "dock-layout-v2.json";
const V1: &str = "dock-pins.json";

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "harbor-layout-test-{}-{}-{}",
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

    fn subdir(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir_all(&path).unwrap();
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

fn pin(path: &Path, args: &[&str]) -> Pin {
    Pin {
        path: plain_canonical(path),
        args: args.iter().map(|s| s.to_string()).collect(),
    }
}

fn json_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

fn pin_json(pin: &Pin) -> String {
    let args: Vec<String> = pin.args.iter().map(|arg| json_string(arg)).collect();
    format!(
        "{{\"path\":{},\"args\":[{}]}}",
        json_string(pin.path.as_os_str().to_string_lossy().as_ref()),
        args.join(",")
    )
}

fn entry_json(browser: usize, value: Option<&Pin>, app_id: Option<&str>) -> String {
    format!(
        "{{\"browser\":{},\"pin\":{},\"app_id\":{}}}",
        browser,
        value.map(pin_json).unwrap_or_else(|| "null".to_string()),
        app_id
            .map(json_string)
            .unwrap_or_else(|| "null".to_string())
    )
}

fn layout_json(entries: &[String]) -> String {
    format!("{{\"version\":2,\"entries\":[{}]}}", entries.join(","))
}

fn write_v2(dir: &Path, entries: &[String]) {
    fs::write(dir.join(V2), layout_json(entries)).unwrap();
}

fn write_v1(dir: &Path, slots: &[Option<Pin>]) {
    assert_eq!(slots.len(), 3);
    let parts: Vec<String> = slots
        .iter()
        .map(|slot| {
            slot.as_ref()
                .map(pin_json)
                .unwrap_or_else(|| "null".to_string())
        })
        .collect();
    fs::write(
        dir.join(V1),
        format!("{{\"version\":1,\"pins\":[{}]}}", parts.join(",")),
    )
    .unwrap();
}

fn read(path: &Path) -> Vec<u8> {
    fs::read(path).unwrap()
}

fn temp_names(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .unwrap()
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().to_string_lossy().into_owned();
            name.starts_with(".dock-layout-v2.json.").then_some(name)
        })
        .collect()
}

#[test]
fn missing_config_returns_three_entries_in_old_order_without_writing() {
    let dir = TestDir::new();
    let rows = layout::load(dir.path()).unwrap();
    assert_eq!(rows.len(), 3);
    for (index, row) in rows.iter().enumerate() {
        assert_eq!(row.browser, index);
        assert!(row.pin.is_none());
        assert!(row.app_id.is_none());
    }
    assert!(!dir.path().join(V2).exists());
    assert!(!dir.path().join(V1).exists());
}

#[test]
fn legacy_v1_is_converted_in_slot_order_and_never_rewritten() {
    let dir = TestDir::new();
    let chrome = dir.fake("chrome.exe");
    let firefox = dir.fake("firefox.exe");
    let chrome_pin = pin(&chrome, &["--profile-directory=Work"]);
    let firefox_pin = pin(&firefox, &["-P", "Main"]);
    write_v1(
        dir.path(),
        &[None, Some(chrome_pin.clone()), Some(firefox_pin.clone())],
    );
    let v1 = dir.path().join(V1);
    let before = read(&v1);

    let rows = layout::load(dir.path()).unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].browser, 0);
    assert!(rows[0].pin.is_none());
    assert_eq!(rows[1].browser, 1);
    assert_eq!(rows[1].pin.as_ref(), Some(&chrome_pin));
    assert_eq!(rows[2].browser, 2);
    assert_eq!(rows[2].pin.as_ref(), Some(&firefox_pin));
    assert!(rows.iter().all(|row| row.app_id.is_none()));
    assert_eq!(read(&v1), before);
    assert!(!dir.path().join(V2).exists());
}

#[test]
fn v2_is_preferred_and_v1_is_not_read() {
    let dir = TestDir::new();
    let firefox = dir.fake("firefox.exe");
    let firefox_pin = pin(&firefox, &["-P", "Night"]);
    write_v2(
        dir.path(),
        &[
            entry_json(2, Some(&firefox_pin), Some("Mozilla.Firefox")),
            entry_json(0, None, None),
        ],
    );
    fs::write(dir.path().join(V1), b"{not json").unwrap();
    let v1 = dir.path().join(V1);
    let before = read(&v1);

    let rows = layout::load(dir.path()).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].browser, 2);
    assert_eq!(rows[0].pin.as_ref(), Some(&firefox_pin));
    assert_eq!(rows[0].app_id.as_deref(), Some("Mozilla.Firefox"));
    assert_eq!(rows[1].browser, 0);
    assert!(rows[1].pin.is_none());
    assert_eq!(read(&v1), before);
}

#[test]
fn roundtrip_preserves_order_duplicate_exe_profiles_and_app_id() {
    let dir = TestDir::new();
    let chrome = dir.fake("chrome.exe");
    let rows = vec![
        Entry {
            browser: 1,
            pin: Some(pin(&chrome, &["--profile-directory=Work"])),
            app_id: Some("Chrome.Work".into()),
        },
        Entry {
            browser: 1,
            pin: Some(pin(&chrome, &["--profile-directory=Personal"])),
            app_id: Some("Chrome.Personal".into()),
        },
        Entry {
            browser: 0,
            pin: None,
            app_id: None,
        },
    ];
    layout::save(dir.path(), &rows).unwrap();
    let loaded = layout::load(dir.path()).unwrap();
    assert_eq!(loaded, rows);
    assert!(!dir.path().join(V1).exists());
    let text = fs::read_to_string(dir.path().join(V2)).unwrap();
    assert!(text.contains("\"version\": 2"), "{text}");
    assert!(text.contains("Work"), "{text}");
    assert!(text.contains("Personal"), "{text}");
    assert!(temp_names(dir.path()).is_empty());
}

#[test]
fn empty_order_roundtrips_as_empty_not_defaults() {
    let dir = TestDir::new();
    layout::save(dir.path(), &[]).unwrap();
    let loaded = layout::load(dir.path()).unwrap();
    assert!(loaded.is_empty());
    let text = fs::read_to_string(dir.path().join(V2)).unwrap();
    assert!(text.contains("\"entries\": []"), "{text}");
}

#[test]
fn max_pins_boundary_is_enforced_without_touching_existing_file() {
    let dir = TestDir::new();
    let chrome = dir.fake("chrome.exe");
    let mut rows: Vec<Entry> = (0..MAX_PINS)
        .map(|index| Entry {
            browser: 1,
            pin: Some(Pin {
                path: plain_canonical(&chrome),
                args: vec![format!("--profile-directory=P{index}")],
            }),
            app_id: None,
        })
        .collect();
    layout::save(dir.path(), &rows).unwrap();
    let loaded = layout::load(dir.path()).unwrap();
    assert_eq!(loaded.len(), MAX_PINS);
    assert_eq!(loaded, rows);

    let v2 = dir.path().join(V2);
    let before = read(&v2);
    rows.push(Entry {
        browser: 1,
        pin: Some(Pin {
            path: plain_canonical(&chrome),
            args: vec!["--profile-directory=Overflow".into()],
        }),
        app_id: None,
    });
    let error = layout::save(dir.path(), &rows).unwrap_err();
    assert!(error.contains("32") || error.contains("上限"), "{error}");
    assert_eq!(read(&v2), before);
    assert!(temp_names(dir.path()).is_empty());
}

#[test]
fn rejects_invalid_browser_slots() {
    let dir = TestDir::new();
    for browser in ["3", "-1", "1.5", "\"1\""] {
        fs::write(
            dir.path().join(V2),
            format!(
                "{{\"version\":2,\"entries\":[{{\"browser\":{browser},\"pin\":null,\"app_id\":null}}]}}"
            ),
        )
        .unwrap();
        let error = layout::load(dir.path()).unwrap_err();
        assert!(
            error.contains("browser") || error.contains("槽位") || error.contains("浏览器"),
            "{browser}: {error}"
        );
    }

    fs::remove_file(dir.path().join(V2)).unwrap();
    let error = layout::save(
        dir.path(),
        &[Entry {
            browser: 3,
            pin: None,
            app_id: None,
        }],
    )
    .unwrap_err();
    assert!(
        error.contains("browser") || error.contains("槽位") || error.contains("浏览器"),
        "{error}"
    );
    assert!(!dir.path().join(V2).exists());
}

#[test]
fn rejects_bad_paths_and_arguments() {
    let dir = TestDir::new();
    let chrome = dir.fake("chrome.exe");
    let edge = dir.fake("msedge.exe");
    let notepad = dir.fake("notepad.exe");
    let directory = dir.subdir("fake-dir");
    let directory_exe = directory.join("chrome.exe");
    fs::create_dir(&directory_exe).unwrap();

    let path_cases: Vec<(usize, String)> = vec![
        (1, json_string(notepad.to_string_lossy().as_ref())),
        (1, json_string(edge.to_string_lossy().as_ref())),
        (1, json_string(directory_exe.to_string_lossy().as_ref())),
        (1, json_string("chrome.exe")),
        (1, json_string(r"\\server\share\chrome.exe")),
    ];
    for (browser, path) in path_cases {
        fs::write(
            dir.path().join(V2),
            format!(
                "{{\"version\":2,\"entries\":[{{\"browser\":{browser},\"pin\":{{\"path\":{path},\"args\":[]}},\"app_id\":null}}]}}"
            ),
        )
        .unwrap();
        let error = layout::load(dir.path()).unwrap_err();
        assert!(
            error.contains("路径")
                || error.contains("浏览器")
                || error.contains("文件")
                || error.contains("常规")
                || error.contains("槽位")
                || error.contains("应为"),
            "{error}"
        );
    }

    let args_cases: Vec<Vec<&str>> = vec![
        vec!["--profile-directory=Work", "extra"],
        vec!["--profile-directory"],
        vec!["https://example.test/"],
        vec!["--profile-directory=bad\u{0}"],
    ];
    for args in args_cases {
        let value = Pin {
            path: plain_canonical(&chrome),
            args: args.iter().map(|arg| arg.to_string()).collect(),
        };
        fs::write(
            dir.path().join(V2),
            layout_json(&[entry_json(1, Some(&value), None)]),
        )
        .unwrap();
        let error = layout::load(dir.path()).unwrap_err();
        assert!(
            error.contains("参数")
                || error.contains("网址")
                || error.contains("控制")
                || error.contains("配置"),
            "{error}"
        );
    }
}

#[test]
fn missing_local_browser_is_kept_and_removable_without_locking_the_rest() {
    let dir = TestDir::new();
    let chrome = dir.fake("chrome.exe");
    let firefox = dir.fake("firefox.exe");
    let gone = dir.path().join("removed").join("chrome.exe");
    let gone_pin = Pin {
        path: gone.clone(),
        args: vec!["--profile-directory=Old".into()],
    };
    let rows = vec![
        Entry {
            browser: 1,
            pin: Some(gone_pin.clone()),
            app_id: Some("Chrome.Old".into()),
        },
        Entry {
            browser: 1,
            pin: Some(pin(&chrome, &["--profile-directory=Work"])),
            app_id: None,
        },
        Entry {
            browser: 2,
            pin: Some(pin(&firefox, &["-P", "Main"])),
            app_id: None,
        },
    ];
    layout::save(dir.path(), &rows).unwrap();
    let loaded = layout::load(dir.path()).unwrap();
    assert_eq!(loaded.len(), 3);
    assert_eq!(loaded[0].pin.as_ref(), Some(&gone_pin));

    let rest = vec![rows[1].clone(), rows[2].clone()];
    layout::save(dir.path(), &rest).unwrap();
    assert_eq!(layout::load(dir.path()).unwrap(), rest);
}

#[test]
fn app_id_and_unknown_fields_are_validated() {
    let dir = TestDir::new();
    let cases: Vec<(&str, &str)> = vec![
        (
            r#"{"version":2,"entries":[{"browser":0,"pin":null,"app_id":"bad\u0000id"}]}"#,
            "app_id",
        ),
        (
            r#"{"version":2,"entries":[{"browser":0,"pin":null,"app_id":"bad\nid"}]}"#,
            "app_id",
        ),
        (
            r#"{"version":2,"entries":[{"browser":0,"pin":null,"app_id":null,"extra":1}]}"#,
            "未知字段",
        ),
        (
            r#"{"version":2,"entries":[{"browser":0,"pin":null,"app_id":null}],"extra":1}"#,
            "未知字段",
        ),
        (
            r#"{"version":2,"entries":[{"browser":0,"pin":{"path":"x","args":[],"extra":1},"app_id":null}]}"#,
            "未知字段",
        ),
        (r#"{"version":2,"version":2,"entries":[]}"#, "重复"),
    ];
    for (text, needle) in cases {
        let path = dir.path().join(V2);
        fs::write(&path, text.as_bytes()).unwrap();
        let before = read(&path);
        let error = layout::load(dir.path()).unwrap_err();
        assert!(error.contains(needle), "{text}: {error}");
        assert_eq!(read(&path), before);
    }
}

#[test]
fn corrupt_unsupported_and_oversized_v2_does_not_fall_back_to_v1() {
    let dir = TestDir::new();
    let chrome = dir.fake("chrome.exe");
    write_v1(dir.path(), &[None, Some(pin(&chrome, &[])), None]);
    let v1 = dir.path().join(V1);
    let v1_before = read(&v1);
    let v2 = dir.path().join(V2);

    let bad_cases: Vec<Vec<u8>> = vec![
        b"{not json".to_vec(),
        b"{\"version\":1,\"entries\":[]}".to_vec(),
        b"{\"version\":3,\"entries\":[]}".to_vec(),
        b"{\"version\":2,\"entries\":{}}".to_vec(),
        b"{\"version\":2,\"entries\":[null]}".to_vec(),
        b"{\"version\":2,\"entries\":[]} trailing".to_vec(),
        vec![0xff, 0xfe, 0x00],
        vec![b' '; 1024 * 1024 + 1],
    ];
    for bytes in bad_cases {
        fs::write(&v2, &bytes).unwrap();
        let before = read(&v2);
        let error = layout::load(dir.path()).unwrap_err();
        assert!(!error.is_empty());
        assert_eq!(read(&v2), before);
        assert_eq!(read(&v1), v1_before);
    }
}

#[test]
fn partial_invalid_v2_is_rejected_without_discarding_any_entry() {
    let dir = TestDir::new();
    let chrome = dir.fake("chrome.exe");
    let good = entry_json(1, Some(&pin(&chrome, &["--profile-directory=Good"])), None);
    let bad = entry_json(3, None, None);
    fs::write(dir.path().join(V2), layout_json(&[good, bad])).unwrap();
    let before = read(&dir.path().join(V2));
    let error = layout::load(dir.path()).unwrap_err();
    assert!(
        error.contains("browser") || error.contains("槽位"),
        "{error}"
    );
    assert_eq!(read(&dir.path().join(V2)), before);
}

#[test]
fn save_failure_keeps_previous_v2_and_leaves_no_temp() {
    let dir = TestDir::new();
    let chrome = dir.fake("chrome.exe");
    let rows = vec![Entry {
        browser: 1,
        pin: Some(pin(&chrome, &[])),
        app_id: None,
    }];
    layout::save(dir.path(), &rows).unwrap();
    let v2 = dir.path().join(V2);
    let before = read(&v2);

    let duplicate = vec![
        Entry {
            browser: 1,
            pin: Some(pin(&chrome, &[])),
            app_id: None,
        },
        Entry {
            browser: 1,
            pin: Some(pin(&chrome, &[])),
            app_id: None,
        },
    ];
    let error = layout::save(dir.path(), &duplicate).unwrap_err();
    assert!(error.contains("重复"), "{error}");
    assert_eq!(read(&v2), before);
    assert!(temp_names(dir.path()).is_empty());

    let notepad = dir.fake("notepad.exe");
    let error = layout::save(
        dir.path(),
        &[Entry {
            browser: 1,
            pin: Some(pin(&notepad, &[])),
            app_id: None,
        }],
    )
    .unwrap_err();
    assert!(
        error.contains("浏览器") || error.contains("只接受"),
        "{error}"
    );
    assert_eq!(read(&v2), before);
    assert!(temp_names(dir.path()).is_empty());
}

#[test]
fn same_identity_compares_browser_exe_argv_and_app_id() {
    let dir = TestDir::new();
    let chrome = dir.fake("chrome.exe");
    let base = Entry {
        browser: 1,
        pin: Some(Pin {
            path: plain_canonical(&chrome),
            args: vec!["--profile-directory=Work".into()],
        }),
        app_id: Some("Chrome.Work".into()),
    };

    let mut upper = base.clone();
    let upper_path = upper
        .pin
        .as_ref()
        .unwrap()
        .path
        .as_os_str()
        .to_string_lossy()
        .to_ascii_uppercase();
    upper.pin.as_mut().unwrap().path = PathBuf::from(upper_path);
    assert!(base.same_identity(&upper));

    let mut different_args = base.clone();
    different_args
        .pin
        .as_mut()
        .unwrap()
        .args
        .push("--new-window".into());
    assert!(!base.same_identity(&different_args));

    let mut different_app_id = base.clone();
    different_app_id.app_id = Some("Chrome.Personal".into());
    assert!(!base.same_identity(&different_app_id));

    let mut different_browser = base.clone();
    different_browser.browser = 2;
    assert!(!base.same_identity(&different_browser));

    let mut automatic = base.clone();
    automatic.pin = None;
    assert!(!base.same_identity(&automatic));

    let mut automatic_without_app_id = automatic;
    automatic_without_app_id.app_id = None;
    assert!(!base.same_identity(&automatic_without_app_id));
}

#[test]
fn duplicate_identity_rejects_same_app_id_but_allows_distinct_app_ids() {
    let dir = TestDir::new();
    let chrome = dir.fake("chrome.exe");
    let work = pin(&chrome, &["--profile-directory=Work"]);
    let personal = pin(&chrome, &["--profile-directory=Personal"]);

    let first = Entry {
        browser: 1,
        pin: Some(work.clone()),
        app_id: Some("Chrome.Work".into()),
    };
    let same_exe_same_args_other_app = Entry {
        browser: 1,
        pin: Some(work.clone()),
        app_id: Some("Chrome.Work.Second".into()),
    };
    let distinct = vec![first.clone(), same_exe_same_args_other_app.clone()];
    layout::save(dir.path(), &distinct).unwrap();
    assert_eq!(layout::load(dir.path()).unwrap(), distinct);

    let duplicate = vec![first.clone(), first.clone()];
    let error = layout::save(dir.path(), &duplicate).unwrap_err();
    assert!(error.contains("重复"), "{error}");

    let profile_rows = vec![
        Entry {
            browser: 1,
            pin: Some(work),
            app_id: Some("Same.App".into()),
        },
        Entry {
            browser: 1,
            pin: Some(personal),
            app_id: Some("Same.App".into()),
        },
    ];
    layout::save(dir.path(), &profile_rows).unwrap();
    assert_eq!(layout::load(dir.path()).unwrap(), profile_rows);
}

#[test]
fn save_writes_v2_only_and_leaves_v1_untouched() {
    let dir = TestDir::new();
    let chrome = dir.fake("chrome.exe");
    write_v1(dir.path(), &[None, Some(pin(&chrome, &[])), None]);
    let v1 = dir.path().join(V1);
    let before = read(&v1);

    let rows = vec![Entry {
        browser: 1,
        pin: Some(pin(&chrome, &["--profile-directory=New"])),
        app_id: None,
    }];
    layout::save(dir.path(), &rows).unwrap();
    assert_eq!(read(&v1), before);
    assert_eq!(layout::load(dir.path()).unwrap(), rows);
}

#[test]
fn v2_directory_is_rejected_without_removal_or_temp() {
    let dir = TestDir::new();
    let path = dir.path().join(V2);
    fs::create_dir(&path).unwrap();
    let error = layout::load(dir.path()).unwrap_err();
    assert!(
        error.contains("不是文件") || error.contains("文件"),
        "{error}"
    );
    let error = layout::save(dir.path(), &[]).unwrap_err();
    assert!(
        error.contains("不是文件") || error.contains("文件"),
        "{error}"
    );
    assert!(path.is_dir());
    assert!(temp_names(dir.path()).is_empty());
}

#[test]
fn oversized_serialized_layout_is_rejected_before_writing() {
    let dir = TestDir::new();
    let chrome = dir.fake("chrome.exe");
    let path = plain_canonical(&chrome);
    let rows: Vec<Entry> = (0..MAX_PINS)
        .map(|index| Entry {
            browser: 1,
            pin: Some(Pin {
                path: path.clone(),
                args: vec![format!(
                    "--profile-directory=P{index}-{}",
                    "x".repeat(40_000)
                )],
            }),
            app_id: None,
        })
        .collect();
    let error = layout::save(dir.path(), &rows).unwrap_err();
    assert!(error.contains("过大") || error.contains("上限"), "{error}");
    assert!(!dir.path().join(V2).exists());
    assert!(temp_names(dir.path()).is_empty());
}

#[test]
fn unicode_paths_and_app_id_roundtrip() {
    let dir = TestDir::new();
    let sub = dir.subdir("配置 目录");
    let chrome = sub.join("chrome.exe");
    fs::write(&chrome, b"MZ").unwrap();
    let rows = vec![Entry {
        browser: 1,
        pin: Some(Pin {
            path: plain_canonical(&chrome),
            args: vec!["--profile-directory=配置 \"1\"".into()],
        }),
        app_id: Some("示例.应用 \"A\"".into()),
    }];
    layout::save(dir.path(), &rows).unwrap();
    assert_eq!(layout::load(dir.path()).unwrap(), rows);
    let text = fs::read_to_string(dir.path().join(V2)).unwrap();
    assert!(text.contains("配置"), "{text}");
    assert!(text.contains("\\\""), "{text}");
}

#[test]
fn load_missing_subdirectory_returns_defaults_without_creating_it() {
    let dir = TestDir::new();
    let missing = dir.path().join("does-not-exist");
    let rows = layout::load(&missing).unwrap();
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|row| row.pin.is_none()));
    assert!(!missing.exists());
}

#[test]
fn empty_dir_argument_is_rejected() {
    let error = layout::load(Path::new("")).unwrap_err();
    assert!(error.contains("目录") || error.contains("空"), "{error}");
    let error = layout::save(Path::new(""), &[]).unwrap_err();
    assert!(error.contains("目录") || error.contains("空"), "{error}");
}

#[test]
fn v2_pin_null_is_preserved() {
    let dir = TestDir::new();
    write_v2(
        dir.path(),
        &[entry_json(0, None, None), entry_json(2, None, None)],
    );
    let rows = layout::load(dir.path()).unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows[0].pin.is_none());
    assert!(rows[0].app_id.is_none());
    assert_eq!(rows[1].browser, 2);
    assert!(rows[1].pin.is_none());
}

#[test]
fn automatic_entries_are_one_per_browser_and_have_no_app_id() {
    let dir = TestDir::new();
    let defaults = layout::load(dir.path()).unwrap();
    layout::save(dir.path(), &defaults).unwrap();
    assert_eq!(layout::load(dir.path()).unwrap(), defaults);

    let duplicate_auto = vec![
        Entry {
            browser: 0,
            pin: None,
            app_id: None,
        },
        Entry {
            browser: 0,
            pin: None,
            app_id: None,
        },
    ];
    let error = layout::save(dir.path(), &duplicate_auto).unwrap_err();
    assert!(
        error.contains("自动探测") && error.contains("一个"),
        "{error}"
    );

    let auto_with_app_id = vec![Entry {
        browser: 0,
        pin: None,
        app_id: Some("Edge.Auto".into()),
    }];
    let error = layout::save(dir.path(), &auto_with_app_id).unwrap_err();
    assert!(
        error.contains("自动探测") && error.contains("app_id"),
        "{error}"
    );

    let v2 = dir.path().join(V2);
    fs::write(&v2, layout_json(&[entry_json(0, None, Some("Edge.Auto"))])).unwrap();
    let before = read(&v2);
    let error = layout::load(dir.path()).unwrap_err();
    assert!(
        error.contains("自动探测") && error.contains("app_id"),
        "{error}"
    );
    assert_eq!(read(&v2), before);
}

#[test]
fn app_id_limits_count_utf16_code_units() {
    let dir = TestDir::new();
    let chrome = dir.fake("chrome.exe");
    let canonical = plain_canonical(&chrome);
    let make = |app_id: String| Entry {
        browser: 1,
        pin: Some(Pin {
            path: canonical.clone(),
            args: Vec::new(),
        }),
        app_id: Some(app_id),
    };

    let error = layout::save(dir.path(), &[make(String::new())]).unwrap_err();
    assert!(error.contains("app_id") && error.contains("空"), "{error}");

    let error = layout::save(dir.path(), &[make("bad\napp".into())]).unwrap_err();
    assert!(error.contains("控制"), "{error}");

    let exact = make("a".repeat(128));
    layout::save(dir.path(), std::slice::from_ref(&exact)).unwrap();
    assert_eq!(layout::load(dir.path()).unwrap(), vec![exact]);

    let error = layout::save(dir.path(), &[make("a".repeat(129))]).unwrap_err();
    assert!(error.contains("128"), "{error}");

    let exact_emoji = make("😀".repeat(64));
    layout::save(dir.path(), std::slice::from_ref(&exact_emoji)).unwrap();
    assert_eq!(layout::load(dir.path()).unwrap(), vec![exact_emoji]);

    let error = layout::save(dir.path(), &[make("😀".repeat(65))]).unwrap_err();
    assert!(error.contains("128"), "{error}");

    let over = "a".repeat(129);
    fs::write(
        dir.path().join(V2),
        layout_json(&[entry_json(1, Some(&pin(&chrome, &[])), Some(&over))]),
    )
    .unwrap();
    let error = layout::load(dir.path()).unwrap_err();
    assert!(error.contains("128"), "{error}");
}
