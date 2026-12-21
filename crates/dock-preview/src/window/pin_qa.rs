//! End-to-end QA for user application pins.
//!
//! The drop blocks below are real `DROPFILES`/`HDROP` allocations. They are
//! created, sent, and finished by this process only; no foreign process handle
//! or real desktop is involved.
use super::*;
use harbor_dock_pins::{store, Key, Layout, Program};
use std::{
    ffi::c_void,
    fs::{self, OpenOptions},
    io::Write,
    os::windows::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::{Interface, PCWSTR},
    Win32::{
        System::Com::*,
        UI::Shell::{IShellLinkW, ShellLink},
    },
};
use windows_sys::Win32::{
    Foundation::{HWND, POINT},
    UI::WindowsAndMessaging::*,
};

const RESUME_ENV: &str = "HARBORDESK_PIN_QA_RESUME_FILE";
const FIXTURE_ENV: &str = "HARBORDESK_PIN_QA_FIXTURE_ROOT";
const REPORT: &str = "pin-drop-proof.txt";
const WM_DROPFILES: u32 = 0x0233;
const LINK_ONE_ARGS: &str = "--profile=WorkAlpha --session=one";
const LINK_TWO_ARGS: &str = "--profile=LabBeta --session=two";
const LINK_TWO_CHANGED_ARGS: &str = "--profile=Changed --session=two";

#[repr(C)]
struct DropFiles {
    files_offset: u32,
    point: POINT,
    non_client: i32,
    wide: i32,
}

#[link(name = "kernel32")]
extern "system" {
    fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
    fn GlobalLock(memory: *mut c_void) -> *mut c_void;
    fn GlobalUnlock(memory: *mut c_void) -> i32;
    fn GlobalFree(memory: *mut c_void) -> *mut c_void;
    fn GetCurrentProcessId() -> u32;
    fn GetCurrentThreadId() -> u32;
}

#[derive(Clone)]
struct Fixture {
    root: PathBuf,
    exe: PathBuf,
    one: PathBuf,
    two: PathBuf,
    cwd_one: PathBuf,
    cwd_two: PathBuf,
}

fn ensure(ok: bool, message: impl Into<String>) -> Result<(), String> {
    if ok {
        Ok(())
    } else {
        Err(message.into())
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn path_wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

fn plain(path: &Path) -> Result<PathBuf, String> {
    let text = fs::canonicalize(path)
        .map_err(|e| format!("解析 {}：{e}", path.display()))?
        .to_string_lossy()
        .into_owned();
    Ok(PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text)))
}

fn append_report(path: &Path, line: &str) -> Result<(), String> {
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("打开验收记录：{e}"))?;
    writeln!(f, "{line}").map_err(|e| format!("写验收记录：{e}"))
}

fn write_shortcut(link_path: &Path, exe: &Path, arguments: &str, cwd: &Path) -> Result<(), String> {
    let link_path = link_path.to_owned();
    let exe = exe.to_owned();
    let arguments = arguments.to_owned();
    let cwd = cwd.to_owned();
    thread::Builder::new()
        .name("dock-pin-qa-shell-link".into())
        .spawn(move || unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)
                .ok()
                .map_err(|e| format!("初始化快捷方式 STA：{e}"))?;
            struct Com;
            impl Drop for Com {
                fn drop(&mut self) {
                    unsafe { CoUninitialize() }
                }
            }
            let _com = Com;
            let shortcut: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("创建 Shell Link：{e}"))?;
            let exe = path_wide(&exe);
            let arguments = wide(&arguments);
            let cwd = path_wide(&cwd);
            shortcut
                .SetPath(PCWSTR(exe.as_ptr()))
                .map_err(|e| format!("设置快捷方式目标：{e}"))?;
            shortcut
                .SetArguments(PCWSTR(arguments.as_ptr()))
                .map_err(|e| format!("设置快捷方式参数：{e}"))?;
            shortcut
                .SetWorkingDirectory(PCWSTR(cwd.as_ptr()))
                .map_err(|e| format!("设置快捷方式工作目录：{e}"))?;
            let persist: IPersistFile = shortcut
                .cast()
                .map_err(|e| format!("取得快捷方式持久化接口：{e}"))?;
            let link_path = path_wide(&link_path);
            persist
                .Save(PCWSTR(link_path.as_ptr()), true)
                .map_err(|e| format!("保存快捷方式：{e}"))
        })
        .map_err(|e| format!("创建快捷方式 STA 线程：{e}"))?
        .join()
        .map_err(|_| "快捷方式 STA 线程异常退出".to_owned())?
}

fn prepare_fixture(root: &Path) -> Result<Fixture, String> {
    fs::create_dir_all(root).map_err(|e| format!("创建 recorder 夹具目录：{e}"))?;
    let exe = root.join("pin_argv_recorder.exe");
    let source = root.join("pin_argv_recorder.rs");
    fs::write(
        &source,
        include_str!("../../../dock-pins/tests/fixtures/argv_recorder.rs"),
    )
    .map_err(|e| format!("写入本轮 recorder 夹具：{e}"))?;
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let status = Command::new(rustc)
        .arg(&source)
        .arg("--edition=2021")
        .arg("--crate-name")
        .arg("pin_argv_recorder")
        .arg("-o")
        .arg(&exe)
        .current_dir(root)
        .creation_flags(0x0800_0000)
        .status()
        .map_err(|e| format!("启动 rustc 编译 recorder：{e}"))?;
    ensure(
        status.success(),
        format!("编译 argv_recorder.rs 失败：{status}"),
    )?;

    let cwd_one = root.join("工作区 Work Alpha");
    let cwd_two = root.join("工作区 Lab Beta");
    fs::create_dir_all(&cwd_one).map_err(|e| format!("创建第一工作目录：{e}"))?;
    fs::create_dir_all(&cwd_two).map_err(|e| format!("创建第二工作目录：{e}"))?;
    for cwd in [root, cwd_one.as_path(), cwd_two.as_path()] {
        fs::write(cwd.join("pin-fixture.token"), b"owned HarborDesk pin test")
            .map_err(|e| format!("写 recorder 令牌：{e}"))?;
    }
    let one = root.join("会话 Work Alpha.lnk");
    let two = root.join("会话 Lab Beta.lnk");
    write_shortcut(&one, &exe, LINK_ONE_ARGS, &cwd_one)?;
    write_shortcut(&two, &exe, LINK_TWO_ARGS, &cwd_two)?;
    Ok(Fixture {
        root: root.to_owned(),
        exe,
        one,
        two,
        cwd_one,
        cwd_two,
    })
}

fn fixture_from_env() -> Result<Fixture, String> {
    let root = PathBuf::from(std::env::var_os(FIXTURE_ENV).ok_or("缺少 recorder 夹具路径")?);
    let fixture = Fixture {
        exe: root.join("pin_argv_recorder.exe"),
        one: root.join("会话 Work Alpha.lnk"),
        two: root.join("会话 Lab Beta.lnk"),
        cwd_one: root.join("工作区 Work Alpha"),
        cwd_two: root.join("工作区 Lab Beta"),
        root,
    };
    for path in [&fixture.exe, &fixture.one, &fixture.two] {
        ensure(path.is_file(), format!("重进夹具缺少 {}", path.display()))?;
    }
    Ok(fixture)
}

fn fixture_layout() -> Result<Layout, String> {
    let dir = store::directory()?;
    store::load(&dir)
}

fn key_for(layout: &Layout, source: &Path) -> Result<(Key, Program), String> {
    let source = plain(source)?;
    layout
        .order()
        .iter()
        .copied()
        .find_map(|key| {
            layout
                .program(key)
                .filter(|program| program.source() == source)
                .cloned()
                .map(|program| (key, program))
        })
        .ok_or_else(|| format!("布局中未找到 {}", source.display()))
}

fn verify_layout(layout: &Layout, fixture: &Fixture) -> Result<(Key, Key, Key), String> {
    let (exe_key, exe) = key_for(layout, &fixture.exe)?;
    let (one_key, one) = key_for(layout, &fixture.one)?;
    let (two_key, two) = key_for(layout, &fixture.two)?;
    ensure(
        exe_key != one_key && exe_key != two_key && one_key != two_key,
        "EXE 与两个快捷方式没有保持独立固定身份",
    )?;
    let target = plain(&fixture.exe)?;
    ensure(exe.executable() == target, "直接固定 EXE 的启动目标不一致")?;
    ensure(
        exe.arguments().is_empty() && exe.working_directory().is_none(),
        "直接固定 EXE 不应继承快捷方式参数或工作目录",
    )?;
    ensure(
        one.executable() == target && two.executable() == target,
        "两个快捷方式没有指向同一个目标 EXE",
    )?;
    ensure(
        one.arguments() == LINK_ONE_ARGS && two.arguments() == LINK_TWO_ARGS,
        "两个快捷方式的启动参数未分别保存",
    )?;
    ensure(
        one.working_directory() == Some(plain(&fixture.cwd_one)?.as_path())
            && two.working_directory() == Some(plain(&fixture.cwd_two)?.as_path()),
        "两个快捷方式的工作目录未分别保存",
    )?;
    Ok((exe_key, one_key, two_key))
}

fn describe_layout(layout: &Layout) -> String {
    layout
        .order()
        .iter()
        .map(|key| match key {
            Key::Builtin(builtin) => format!("Builtin::{builtin:?}"),
            Key::App(id) => layout
                .program(*key)
                .map(|program| {
                    format!(
                        "App({id})={}",
                        program
                            .source()
                            .file_name()
                            .and_then(|name| name.to_str())
                            .unwrap_or("<non-utf8>")
                    )
                })
                .unwrap_or_else(|| format!("App({id})=<missing>")),
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

fn layout_file() -> Result<PathBuf, String> {
    Ok(store::directory()?.join(store::FILE))
}

fn refresh_from_disk() -> Result<Layout, String> {
    let dir = store::directory()?;
    let layout = store::load(&dir)?;
    let scene = Scene::from_layout(&layout);
    with(|u| {
        u.layout = layout.clone();
        u.scene = scene;
        u.persist_dir = Some(dir);
        u.selected = None;
    })
    .ok_or_else(|| "刷新 QA 布局时窗口状态不可用".to_owned())?;
    Ok(layout)
}

unsafe fn same_process_window(hwnd: HWND) -> Result<(), String> {
    ensure(hwnd != 0, "QA 窗口句柄为空")?;
    let mut pid = 0_u32;
    let tid = GetWindowThreadProcessId(hwnd, &mut pid);
    ensure(
        pid == GetCurrentProcessId(),
        "QA HWND 不属于生成 HDROP 的进程",
    )?;
    ensure(
        tid == GetCurrentThreadId(),
        "QA HWND 不属于生成 HDROP 的线程",
    )
}

unsafe fn native_drop(hwnd: HWND, path: &Path, point: POINT) -> Result<(), String> {
    same_process_window(hwnd)?;
    let mut names = path.as_os_str().encode_wide().collect::<Vec<_>>();
    ensure(
        !names.is_empty() && !names.contains(&0),
        "HDROP 路径为空或含 NUL",
    )?;
    names.extend([0, 0]);
    let header = DropFiles {
        files_offset: std::mem::size_of::<DropFiles>() as u32,
        point,
        non_client: 0,
        wide: 1,
    };
    let bytes = std::mem::size_of::<DropFiles>() + names.len() * std::mem::size_of::<u16>();
    // GMEM_MOVEABLE | GMEM_ZEROINIT. DragFinish owns the block after the
    // synchronous WM_DROPFILES dispatch returns.
    let memory = GlobalAlloc(0x0002 | 0x0040, bytes);
    ensure(
        !memory.is_null(),
        format!(
            "GlobalAlloc(DROPFILES) 失败：{}",
            std::io::Error::last_os_error()
        ),
    )?;
    struct Pending(*mut c_void, bool);
    impl Drop for Pending {
        fn drop(&mut self) {
            if !self.1 {
                unsafe { GlobalFree(self.0) };
            }
        }
    }
    let mut pending = Pending(memory, false);
    let block = GlobalLock(memory);
    if block.is_null() {
        return Err(format!(
            "GlobalLock(DROPFILES) 失败：{}",
            std::io::Error::last_os_error()
        ));
    }
    std::ptr::write(block.cast::<DropFiles>(), header);
    std::ptr::copy_nonoverlapping(
        names.as_ptr(),
        block
            .cast::<u8>()
            .add(std::mem::size_of::<DropFiles>())
            .cast(),
        names.len(),
    );
    GlobalUnlock(memory);
    SendMessageW(hwnd, WM_DROPFILES, memory as usize, 0);
    pending.1 = true;
    Ok(())
}

unsafe fn logical_point(hwnd: HWND, x: f32, y: f32) -> POINT {
    let v = view(hwnd);
    POINT {
        x: v.ox + v.px(x),
        y: v.oy + v.px(y),
    }
}

unsafe fn key_point(hwnd: HWND, key: Key) -> Result<POINT, String> {
    with(|u| {
        let id = u.scene.handle(key)?;
        let r = u.scene.slots[id];
        Some(logical_point(hwnd, r.x + r.width / 2., r.y + r.height / 2.))
    })
    .flatten()
    .ok_or_else(|| format!("布局中没有可交互的 {key:?}"))
}

unsafe fn insertion_end(hwnd: HWND) -> POINT {
    with(|u| logical_point(hwnd, u.scene.left + u.scene.width - 1., 120.))
        .unwrap_or(logical_point(hwnd, 840., 120.))
}

fn mouse_lparam(point: POINT) -> LPARAM {
    ((point.x as u32 & 0xffff) | ((point.y as u32 & 0xffff) << 16)) as LPARAM
}

unsafe fn settle(hwnd: HWND) {
    KillTimer(hwnd, TICK);
    with(|u| {
        u.ticking = false;
        u.scene.drag_marker = None;
    });
}

unsafe fn cancel_by_escape(hwnd: HWND, key: Key, before: &Layout) -> Result<(), String> {
    let start = key_point(hwnd, key)?;
    let end = insertion_end(hwnd);
    SendMessageW(hwnd, WM_LBUTTONDOWN, 1, mouse_lparam(start));
    SendMessageW(hwnd, WM_MOUSEMOVE, 1, mouse_lparam(end));
    SendMessageW(hwnd, WM_KEYDOWN, VK_ESCAPE as usize, 0);
    SendMessageW(hwnd, WM_LBUTTONUP, 0, mouse_lparam(end));
    settle(hwnd);
    ensure(fixture_layout()? == *before, "Esc 取消后布局发生变化")?;
    ensure(
        with(|u| u.gesture.dragging().is_none() && u.scene.drag_marker.is_none()) == Some(true),
        "Esc 取消后仍保留拖排状态",
    )
}

unsafe fn cancel_by_capture_loss(hwnd: HWND, key: Key, before: &Layout) -> Result<(), String> {
    let start = key_point(hwnd, key)?;
    let end = insertion_end(hwnd);
    SendMessageW(hwnd, WM_LBUTTONDOWN, 1, mouse_lparam(start));
    SendMessageW(hwnd, WM_MOUSEMOVE, 1, mouse_lparam(end));
    SendMessageW(hwnd, WM_CAPTURECHANGED, 0, 0);
    ReleaseCapture();
    SendMessageW(hwnd, WM_LBUTTONUP, 0, mouse_lparam(end));
    settle(hwnd);
    ensure(fixture_layout()? == *before, "丢捕获取消后布局发生变化")?;
    ensure(
        with(|u| u.gesture.dragging().is_none() && u.scene.drag_marker.is_none()) == Some(true),
        "丢捕获取消后仍保留拖排状态",
    )
}

unsafe fn reorder_to_end(hwnd: HWND, key: Key) -> Result<Layout, String> {
    let before = fixture_layout()?;
    let start = key_point(hwnd, key)?;
    let end = insertion_end(hwnd);
    SendMessageW(hwnd, WM_LBUTTONDOWN, 1, mouse_lparam(start));
    SendMessageW(hwnd, WM_MOUSEMOVE, 1, mouse_lparam(end));
    SendMessageW(hwnd, WM_LBUTTONUP, 0, mouse_lparam(end));
    settle(hwnd);
    let after = fixture_layout()?;
    let expected = after.order().len() - 1;
    ensure(
        after.position(key) == Some(expected),
        format!("拖排未把 {key:?} 保存到末位"),
    )?;
    ensure(after != before, "拖排没有形成持久化布局变化")?;
    Ok(after)
}

unsafe fn wait_for_file(path: &Path) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        if path.is_file() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(20));
    }
    Err(format!("等待 recorder 输出超时：{}", path.display()))
}

unsafe fn click_and_expect(hwnd: HWND, key: Key, cwd: &Path, expected: &str) -> Result<(), String> {
    let output = cwd.join("pin-fixture.argv");
    let _ = fs::remove_file(&output);
    let point = key_point(hwnd, key)?;
    SendMessageW(hwnd, WM_LBUTTONDOWN, 1, mouse_lparam(point));
    SendMessageW(hwnd, WM_LBUTTONUP, 0, mouse_lparam(point));
    wait_for_file(&output)?;
    let actual = fs::read_to_string(&output).map_err(|e| format!("读 recorder 输出：{e}"))?;
    ensure(
        actual == expected,
        format!("recorder 参数不符：期望 {expected:?}，实际 {actual:?}"),
    )
}

unsafe fn click_and_expect_no_launch(hwnd: HWND, key: Key, cwd: &Path) -> Result<(), String> {
    let output = cwd.join("pin-fixture.argv");
    let _ = fs::remove_file(&output);
    let point = key_point(hwnd, key)?;
    SendMessageW(hwnd, WM_LBUTTONDOWN, 1, mouse_lparam(point));
    SendMessageW(hwnd, WM_LBUTTONUP, 0, mouse_lparam(point));
    thread::sleep(Duration::from_millis(250));
    ensure(!output.exists(), "失效快捷方式仍启动了 recorder")
}

unsafe fn remove_pin(hwnd: HWND, key: Key) -> Result<(), String> {
    let id = with(|u| u.scene.handle(key)).flatten();
    let Some(id) = id else {
        return Err(format!("待移除的 {key:?} 已不在窗口布局"));
    };
    input::choice(hwnd, id, 204);
    ensure(
        fixture_layout()?.program(key).is_none(),
        format!("{key:?} 移除未落盘"),
    )
}

fn first_layout_record(report: &Path, layout: &Layout) -> Result<(), String> {
    append_report(
        report,
        "FIRST_LAYOUT_RELATIVE=local/HarborDesk/InteractiveDock/dock-pins-v3.json",
    )?;
    append_report(
        report,
        &format!("FIRST_LAYOUT_ORDER={}", describe_layout(layout)),
    )?;
    let json = fs::read_to_string(layout_file()?).map_err(|e| format!("读取首轮布局：{e}"))?;
    append_report(
        report,
        &format!("FIRST_LAYOUT_JSON={}", json.replace(['\r', '\n'], " ")),
    )
}

unsafe fn parent_round(hwnd: HWND, output: &Path, fixture: &Fixture) -> Result<(), String> {
    let report = output.join(REPORT);
    let drop = logical_point(hwnd, 202., 120.);
    native_drop(hwnd, &fixture.exe, drop)?;
    native_drop(hwnd, &fixture.one, logical_point(hwnd, 202., 120.))?;
    native_drop(hwnd, &fixture.two, logical_point(hwnd, 202., 120.))?;
    let layout = fixture_layout()?;
    verify_layout(&layout, fixture)?;
    first_layout_record(&report, &layout)?;
    append_report(
        &report,
        "PASS pin-drop: native HDROP EXE plus two .lnk files",
    )?;
    append_report(
        &report,
        "PASS pin-layout: same target kept independent argv/cwd identities",
    )?;

    // The second process receives a copy of this first-round layout. It does
    // not use the normal interactive EXE path; that remains an external check.
    let child = output.join("restart");
    ensure(!child.exists(), "重进输出目录必须尚不存在")?;
    let seed = layout_file()?;
    std::env::set_var(FIXTURE_ENV, &fixture.root);
    let status = Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
        .arg("--pin-drop-check")
        .arg(&child)
        .env(RESUME_ENV, &seed)
        .env(FIXTURE_ENV, &fixture.root)
        .creation_flags(0x0800_0000)
        .status()
        .map_err(|e| format!("启动重进 QA 进程：{e}"))?;
    ensure(status.success(), format!("重进 QA 进程失败：{status}"))?;
    let child_report = child.join(REPORT);
    ensure(child_report.is_file(), "重进 QA 证明文件缺失")?;
    append_report(
        &report,
        "PASS pin-reopen: fresh pin-drop process loaded copied first-round layout",
    )?;
    Ok(())
}

unsafe fn child_round(hwnd: HWND, output: &Path, fixture: &Fixture) -> Result<(), String> {
    let seed = PathBuf::from(std::env::var_os(RESUME_ENV).ok_or("重进 QA 缺少首轮布局种子")?);
    let dir = store::directory()?;
    fs::create_dir_all(&dir).map_err(|e| format!("创建重进配置目录：{e}"))?;
    fs::copy(&seed, dir.join(store::FILE)).map_err(|e| format!("复制首轮布局：{e}"))?;
    let loaded = refresh_from_disk()?;
    let (exe_key, one_key, two_key) = verify_layout(&loaded, fixture)?;
    let report = output.join(REPORT);
    append_report(
        &report,
        &format!("REOPEN_LAYOUT_ORDER={}", describe_layout(&loaded)),
    )?;
    append_report(
        &report,
        "PASS pin-reopen: copied first-round layout loaded in a fresh process",
    )?;

    with(|u| u.action_log = None).ok_or("无法启用真实点击路径")?;
    let before = loaded.clone();
    cancel_by_escape(hwnd, two_key, &before)?;
    append_report(
        &report,
        "PASS pin-drag: Esc cancels without changing layout",
    )?;
    cancel_by_capture_loss(hwnd, two_key, &before)?;
    append_report(
        &report,
        "PASS pin-drag: capture loss cancels without changing layout",
    )?;

    let after_move = reorder_to_end(hwnd, one_key)?;
    append_report(
        &report,
        &format!(
            "PASS pin-drag: reordered and persisted {}",
            describe_layout(&after_move)
        ),
    )?;
    click_and_expect(
        hwnd,
        one_key,
        &fixture.cwd_one,
        "--profile=WorkAlpha\n--session=one",
    )?;
    append_report(
        &report,
        "PASS pin-click: reordered shortcut launched recorder with its own argv/cwd",
    )?;

    // Change only the .lnk on disk. Program::launch must reject the changed
    // launch contract instead of following it or launching a fallback.
    write_shortcut(
        &fixture.two,
        &fixture.exe,
        LINK_TWO_CHANGED_ARGS,
        &fixture.cwd_two,
    )?;
    click_and_expect_no_launch(hwnd, two_key, &fixture.cwd_two)?;
    append_report(&report, "PASS pin-click: changed shortcut did not launch")?;

    remove_pin(hwnd, two_key)?;
    remove_pin(hwnd, exe_key)?;
    remove_pin(hwnd, one_key)?;
    ensure(
        fixture_layout()?.order().len() == 7,
        "移除全部 QA 固定项后仍有应用项",
    )?;
    append_report(
        &report,
        "PASS pin-remove: removed pins were absent and did not launch",
    )?;
    append_report(&report, "PASS pin-drop-check")?;
    Ok(())
}

pub(super) unsafe fn check(hwnd: HWND, output: &Path) -> Result<(), String> {
    let fixture = if std::env::var_os(RESUME_ENV).is_some() {
        fixture_from_env()?
    } else {
        let fixture = prepare_fixture(&output.join("fixture"))?;
        std::env::set_var(FIXTURE_ENV, &fixture.root);
        fixture
    };
    if std::env::var_os(RESUME_ENV).is_some() {
        child_round(hwnd, output, &fixture)
    } else {
        parent_round(hwnd, output, &fixture)
    }
}
