//! Real, permanently hidden HWNDs. No ScreenCapture value is constructed here.
use super::*;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    fs,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::System::{
    DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard},
    Memory::{GlobalLock, GlobalSize, GlobalUnlock},
};

const CF_UNICODETEXT: u32 = 13;
const EM_SETSEL_MESSAGE: u32 = 0x00b1;

fn require(condition: bool, message: &str) -> Result<(), String> {
    if condition {
        Ok(())
    } else {
        Err(format!("隐藏截图面板自检：{message}"))
    }
}

fn generated() -> RgbaImage {
    let mut bytes = Vec::new();
    for y in 0..80 {
        for x in 0..120 {
            bytes.extend_from_slice(&[x, y, 70, 255]);
        }
    }
    RgbaImage::new(120, 80, bytes).expect("fixture dimensions")
}

struct Capture {
    hwnd: Cell<HWND>,
    calls: Cell<usize>,
    hidden: Cell<bool>,
    last: Cell<Option<ScreenRect>>,
    replies: RefCell<VecDeque<Result<RgbaImage, String>>>,
}
impl Capture {
    fn new() -> Rc<Self> {
        Rc::new(Self {
            hwnd: Cell::new(0),
            calls: Cell::new(0),
            hidden: Cell::new(true),
            last: Cell::new(None),
            replies: RefCell::new(
                [
                    Ok(generated()),
                    Err("注入捕获失败".to_owned()),
                    Ok(RgbaImage::new(1, 1, vec![255; 4]).unwrap()),
                    Ok(generated()),
                ]
                .into(),
            ),
        })
    }
}
impl CaptureBackend for Capture {
    fn displays(&self) -> Result<Vec<Display>, String> {
        Ok(vec![
            Display {
                bounds: ScreenRect {
                    left: -120,
                    top: -20,
                    right: 0,
                    bottom: 60,
                },
                primary: true,
            },
            Display {
                bounds: ScreenRect {
                    left: 0,
                    top: 0,
                    right: 120,
                    bottom: 80,
                },
                primary: false,
            },
        ])
    }
    fn capture(&self, display: Display) -> Result<RgbaImage, String> {
        self.calls.set(self.calls.get() + 1);
        self.hidden
            .set(self.hidden.get() && unsafe { IsWindowVisible(self.hwnd.get()) } == 0);
        self.last.set(Some(display.bounds));
        self.replies
            .borrow_mut()
            .pop_front()
            .unwrap_or_else(|| Err("未安排捕获结果".to_owned()))
    }
}

type Replies = Rc<RefCell<VecDeque<Result<Option<PathBuf>, String>>>>;

fn create_fixture(
    capture: Rc<Capture>,
    replies: Replies,
    picks: Rc<Cell<usize>>,
) -> Result<Window, String> {
    let window = create_window(Ports {
        capture: capture.clone(),
        choose_png: Rc::new(move |_| {
            picks.set(picks.get() + 1);
            replies.borrow_mut().pop_front().unwrap_or(Ok(None))
        }),
        copy_image: Rc::new(|_, _| Err("注入剪贴板占用；请重试".to_owned())),
    })?;
    capture.hwnd.set(window.hwnd);
    // Explicit fixture geometry, never an actual monitor or device identifier.
    unsafe { SendMessageW(GetDlgItem(window.hwnd, DISPLAY), CB_SETCURSEL, 1, 0) };
    Ok(window)
}

fn click(hwnd: HWND, id: i32) {
    // Deliver the same command a native button emits, without BM_CLICK's
    // implicit focus/activation on a permanently hidden test window.
    unsafe { SendMessageW(hwnd, WM_COMMAND, id as usize, GetDlgItem(hwnd, id)) };
}
fn text(hwnd: HWND, id: i32) -> String {
    let mut value = vec![0u16; 4096];
    let n = unsafe { GetWindowTextW(GetDlgItem(hwnd, id), value.as_mut_ptr(), value.len() as i32) };
    String::from_utf16_lossy(&value[..n.max(0) as usize])
}
fn pump(hwnd: HWND) -> Result<(), String> {
    let mut msg: MSG = unsafe { zeroed() };
    while unsafe { PeekMessageW(&mut msg, hwnd, 0, 0, PM_REMOVE) } != 0 {
        if msg.message == WM_QUIT {
            unsafe { PostQuitMessage(msg.wParam as i32) };
            return Err("隐藏窗口意外发布退出消息".to_owned());
        }
        if !keyboard(hwnd, &msg) {
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
    Ok(())
}
fn wait(hwnd: HWND, mut done: impl FnMut() -> bool) -> Result<(), String> {
    let end = Instant::now() + Duration::from_secs(2);
    while !done() {
        pump(hwnd)?;
        require(Instant::now() < end, "等待隐藏窗口超时")?;
        thread::sleep(Duration::from_millis(2));
    }
    pump(hwnd)
}
fn mouse(canvas: HWND, msg: u32, p: Point) {
    let lp = ((p.y as u16 as u32) << 16) | (p.x as u16 as u32);
    unsafe { SendMessageW(canvas, msg, 0, lp as isize) };
}
fn drag(hwnd: HWND, a: Point, b: Point) -> Result<Rect, String> {
    let canvas = unsafe { GetDlgItem(hwnd, CANVAS) };
    let view = viewport(canvas).ok_or("预览没有坐标映射")?;
    let a = view.canvas_edge(a);
    let b = view.canvas_edge(b);
    let expected = Rect::from_points(view.image_edge(a), view.image_edge(b));
    mouse(canvas, WM_LBUTTONDOWN, a);
    mouse(canvas, WM_MOUSEMOVE, b);
    mouse(canvas, WM_LBUTTONUP, b);
    Ok(expected)
}

struct Temporary(PathBuf);
impl Temporary {
    fn new() -> Result<Self, String> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "临时文件时钟无效")?
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "harbor-capture-panel-{}-{time}-{id}",
            std::process::id()
        ));
        fs::create_dir(&dir).map_err(|e| format!("创建自检临时目录：{e}"))?;
        Ok(Self(dir))
    }
    fn count(&self) -> usize {
        fs::read_dir(&self.0).unwrap().count()
    }
}
impl Drop for Temporary {
    fn drop(&mut self) {
        // Only our own leaf files; no recursive deletion or computed parents.
        if let Ok(files) = fs::read_dir(&self.0) {
            for file in files.flatten() {
                let _ = fs::remove_file(file.path());
            }
        }
        let _ = fs::remove_dir(&self.0);
    }
}

fn geometry_check(hwnd: HWND) -> Result<(), String> {
    let mut area: RECT = unsafe { zeroed() };
    unsafe { GetClientRect(hwnd, &mut area) };
    let mut boxes = Vec::new();
    for (id, _) in geometry::layout(900, 680) {
        let mut r: RECT = unsafe { zeroed() };
        unsafe {
            GetWindowRect(GetDlgItem(hwnd, id), &mut r);
            MapWindowPoints(0, hwnd, (&mut r as *mut RECT).cast(), 2)
        };
        require(
            r.left >= 0
                && r.top >= 0
                && r.right <= area.right
                && r.bottom <= area.bottom
                && r.right > r.left
                && r.bottom > r.top,
            "原生控件越界或为空",
        )?;
        boxes.push(r);
    }
    for (i, a) in boxes.iter().enumerate() {
        for b in &boxes[i + 1..] {
            require(
                a.right <= b.left || b.right <= a.left || a.bottom <= b.top || b.bottom <= a.top,
                "原生控件重叠",
            )?;
        }
    }
    let dc = backend::MemoryDc(unsafe { CreateCompatibleDC(0) });
    let _font = backend::Selected::new(dc.0, (unsafe { state_mut(hwnd) }).unwrap().font)?;
    let mut metrics: TEXTMETRICW = unsafe { zeroed() };
    require(
        unsafe { GetTextMetricsW(dc.0, &mut metrics) } != 0
            && metrics.tmHeight <= px(24, dpi(hwnd)),
        "字体高于正文槽",
    )
}

fn memory_paint(hwnd: HWND) -> Result<(), String> {
    let canvas = unsafe { GetDlgItem(hwnd, CANVAS) };
    let mut area: RECT = unsafe { zeroed() };
    unsafe { GetClientRect(canvas, &mut area) };
    let dc = backend::MemoryDc(unsafe { CreateCompatibleDC(0) });
    let mut bits = std::ptr::null_mut();
    let bitmap = backend::Bitmap(unsafe {
        CreateDIBSection(
            0,
            &backend::bitmap_info(area.right as u32, area.bottom as u32),
            DIB_RGB_COLORS,
            &mut bits,
            0,
            0,
        )
    });
    require(
        dc.0 != 0 && bitmap.0 != 0 && !bits.is_null(),
        "创建内存绘制目标失败",
    )?;
    let _selected = backend::Selected::new(dc.0, bitmap.0)?;
    paint(canvas, dc.0);
    unsafe { GdiFlush() };
    let view = viewport(canvas).ok_or("内存绘制缺少预览")?;
    let p = view.canvas_edge(Point::new(60, 40));
    let offset = (p.y as usize * area.right as usize + p.x as usize) * 4;
    let bytes = unsafe {
        std::slice::from_raw_parts(
            bits.cast::<u8>(),
            area.right as usize * area.bottom as usize * 4,
        )
    };
    require(
        bytes[offset..offset + 3] != [0, 0, 0],
        "内存目标未绘制预览像素",
    )?;
    let baseline = bytes.to_vec();
    if let Some(s) = unsafe { state_mut(hwnd) } {
        s.session.begin(Point::new(20, 20));
        s.session.motion(Point::new(90, 60));
        s.rebuild_preview();
    }
    paint(canvas, dc.0);
    unsafe { GdiFlush() };
    let outlined = unsafe { std::slice::from_raw_parts(bits.cast::<u8>(), baseline.len()) };
    require(outlined != baseline, "拖动裁切没有绘制可见选区框")?;
    require(
        !unsafe { state_mut(hwnd) }
            .unwrap()
            .session
            .editor
            .as_ref()
            .unwrap()
            .can_undo(),
        "裁切预览错误提交历史",
    )?;
    cancel_gesture(hwnd);
    paint(canvas, dc.0);
    unsafe { GdiFlush() };
    let restored = unsafe { std::slice::from_raw_parts(bits.cast::<u8>(), baseline.len()) };
    require(restored == baseline, "取消裁切预览未恢复画面")
}

fn closed(window: &Window) -> Result<(), String> {
    require(!window.alive(), "关窗后仍保留状态指针")?;
    require(
        window.state().pending.is_none()
            && window.state().session.editor.is_none()
            && window.state().preview.is_none(),
        "关窗后保留计时器任务/图像",
    )
}

fn close_boundaries() -> Result<(), String> {
    let temp = Temporary::new()?;
    let capture = Capture::new();
    let pending = create_fixture(
        capture.clone(),
        Rc::new(RefCell::new(VecDeque::new())),
        Rc::new(Cell::new(0)),
    )?;
    click(pending.hwnd, CAPTURE);
    require(
        pending.state().pending.is_some(),
        "关闭用例未建立待捕获任务",
    )?;
    unsafe { SendMessageW(pending.hwnd, WM_CLOSE, 0, 0) };
    closed(&pending)?;
    require(capture.calls.get() == 0, "关闭待捕获窗口仍读取图像")?;
    drop(pending);

    // Simulate a modal dialog pumping a cross-thread WM_CLOSE before it
    // returns a path. The closing window may never publish that path.
    let path = temp.0.join("must-not-be-published.png");
    let window = create_window(Ports {
        capture: capture.clone(),
        choose_png: Rc::new(move |hwnd| {
            unsafe { SendMessageW(hwnd, WM_CLOSE, 0, 0) };
            Ok(Some(path.clone()))
        }),
        copy_image: Rc::new(|_, _| panic!("close boundary invoked clipboard")),
    })?;
    unsafe { state_mut(window.hwnd) }
        .unwrap()
        .session
        .accept_capture(generated());
    unsafe { state_mut(window.hwnd) }.unwrap().rebuild_preview();
    render(window.hwnd);
    click(window.hwnd, SAVE);
    closed(&window)?;
    require(temp.count() == 0, "另存对话框期间关闭仍发布了文件")?;
    drop(window);

    // A host quit signal is preserved once. Later Drop must not add a second.
    let window = create_fixture(
        capture,
        Rc::new(RefCell::new(VecDeque::new())),
        Rc::new(Cell::new(0)),
    )?;
    unsafe { PostQuitMessage(37) };
    owned_loop(&window)?;
    require(
        window.alive() && !window.state().quit_posted,
        "主循环退出错误销毁嵌入状态",
    )?;
    drop(window);
    let mut message: MSG = unsafe { zeroed() };
    require(
        unsafe { PeekMessageW(&mut message, 0, WM_QUIT, WM_QUIT, PM_REMOVE) } != 0
            && message.wParam == 37,
        "原有 WM_QUIT 没有正确保留",
    )?;
    require(
        unsafe { PeekMessageW(&mut message, 0, WM_QUIT, WM_QUIT, PM_NOREMOVE) } == 0,
        "销毁窗口重复发布 WM_QUIT",
    )
}

#[derive(Clone, Copy)]
enum CloseRoute {
    SynchronousClose,
    PostedClose,
    PostedEscape,
}

fn owned_close(route: CloseRoute) -> Result<(), String> {
    let (ready_tx, ready_rx) = mpsc::sync_channel(1);
    let (done_tx, done_rx) = mpsc::sync_channel(1);
    let ui = thread::Builder::new()
        .name("harbor-capture-hidden-loop".to_owned())
        .spawn(move || {
            let result = (|| {
                ime::prepare_hidden_worker()?;
                let _dpi = DpiScope::new();
                let _com = ComScope::new()?;
                let capture = Capture::new();
                let window = create_fixture(
                    capture.clone(),
                    Rc::new(RefCell::new(VecDeque::new())),
                    Rc::new(Cell::new(0)),
                )?;
                require(
                    unsafe { IsWindowVisible(window.hwnd) } == 0,
                    "跨线程测试窗口可见",
                )?;
                require(
                    unsafe { windows_sys::Win32::UI::Input::Ime::ImmGetDefaultIMEWnd(window.hwnd) }
                        == 0,
                    "隐藏消息循环创建了默认输入法窗口",
                )?;
                ready_tx
                    .send(window.hwnd)
                    .map_err(|_| "跨线程就绪接收器关闭")?;
                owned_loop(&window)?;
                closed(&window)?;
                require(window.state().quit_posted, "独立消息循环未发布自身 WM_QUIT")?;
                require(capture.calls.get() == 0, "关闭流程触发了捕获")?;
                let mut message: MSG = unsafe { zeroed() };
                require(
                    unsafe { PeekMessageW(&mut message, 0, WM_QUIT, WM_QUIT, PM_NOREMOVE) } == 0,
                    "退出后残留 WM_QUIT",
                )
            })();
            let _ = done_tx.send(result);
        })
        .map_err(|_| "无法启动隐藏消息循环线程")?;
    let hwnd = ready_rx
        .recv_timeout(Duration::from_secs(3))
        .map_err(|_| "隐藏消息循环没有就绪")?;
    let result = (|| {
        require(
            matches!(
                done_rx.recv_timeout(Duration::from_millis(50)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ),
            "消息循环未停在 GetMessage",
        )?;
        if matches!(route, CloseRoute::SynchronousClose) {
            let mut reply = 0usize;
            require(
                unsafe {
                    SendMessageTimeoutW(
                        hwnd,
                        WM_CLOSE,
                        0,
                        0,
                        SMTO_BLOCK | SMTO_ABORTIFHUNG,
                        1500,
                        &mut reply,
                    )
                } != 0,
                "同步跨线程关闭超时",
            )?;
        } else if matches!(route, CloseRoute::PostedClose) {
            require(
                unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) } != 0,
                "跨线程关闭投递失败",
            )?;
        } else {
            require(
                unsafe { PostMessageW(hwnd, WM_KEYDOWN, VK_ESCAPE as usize, 1) } != 0,
                "跨线程 Esc 投递失败",
            )?;
        }
        let result = done_rx
            .recv_timeout(Duration::from_secs(2))
            .map_err(|_| "窗口销毁后消息循环仍阻塞")?;
        result
    })();
    if result.is_err() {
        unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
        return result;
    }
    ui.join().map_err(|_| "隐藏循环线程异常退出".to_owned())?;
    result?;
    Ok(())
}

fn workflow() -> Result<(), String> {
    let _com = ComScope::new()?;
    let _dpi = DpiScope::new();
    let foreground = unsafe { GetForegroundWindow() };
    let temp = Temporary::new()?;
    let capture = Capture::new();
    let picks = Rc::new(Cell::new(0));
    let target = temp.0.join("合成截图🖼.png");
    let responses = Rc::new(RefCell::new(VecDeque::from([
        Ok(None),
        Err("注入对话框失败".to_owned()),
        Ok(Some(target.clone())),
        Ok(Some(target.clone())),
        Ok(Some(temp.0.join("missing-parent").join("not-written.png"))),
    ])));
    let window = create_fixture(capture.clone(), responses, picks.clone())?;
    let hwnd = window.hwnd;
    require(unsafe { IsWindowVisible(hwnd) } == 0, "初始窗口意外可见")?;
    require(
        capture.calls.get() == 0 && window.state().session.editor.is_none() && temp.count() == 0,
        "初始窗口抓屏或写文件",
    )?;
    for id in EDIT_CONTROLS {
        require(
            unsafe { IsWindowEnabled(GetDlgItem(hwnd, *id)) } == 0,
            "空面板启用编辑或另存",
        )?;
    }
    click(hwnd, SAVE);
    require(picks.get() == 0, "空面板打开了另存对话框")?;
    geometry_check(hwnd)?;
    for (w, h) in [(680, 540), (1100, 800)] {
        unsafe {
            SetWindowPos(
                hwnd,
                0,
                0,
                0,
                px(w, dpi(hwnd)),
                px(h, dpi(hwnd)),
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
        geometry_check(hwnd)?;
    }
    click(hwnd, CAPTURE);
    require(
        window.state().pending.is_some() && capture.calls.get() == 0,
        "捕获没有等待隐藏刷新",
    )?;
    click(hwnd, CAPTURE);
    require(capture.calls.get() == 0, "忙时重复捕获")?;
    wait(hwnd, || window.state().pending.is_none())?;
    require(
        capture.calls.get() == 1 && capture.hidden.get(),
        "捕获未在隐藏状态完成",
    )?;
    require(
        window.state().session.editor.as_ref().unwrap().source() == &generated(),
        "捕获 RGBA 改变",
    )?;
    require(temp.count() == 0, "捕获自动保存原图")?;
    memory_paint(hwnd)?;
    extended_tools(hwnd)?;

    click(hwnd, RECTANGLE);
    let mut enter: MSG = unsafe { zeroed() };
    enter.hwnd = unsafe { GetDlgItem(hwnd, ARROW) };
    enter.message = WM_KEYDOWN;
    enter.wParam = VK_RETURN as usize;
    require(
        keyboard(hwnd, &enter) && window.state().session.tool == Tool::Arrow,
        "按钮 Enter 未经原生预处理触发",
    )?;
    click(hwnd, RECTANGLE);
    drag(hwnd, Point::new(10, 10), Point::new(85, 65))?;
    require(
        window
            .state()
            .session
            .editor
            .as_ref()
            .unwrap()
            .annotations()
            .len()
            == 1,
        "鼠标矩形未提交",
    )?;
    require(key_command(hwnd, 0x5a, true, false), "撤销键未处理")?;
    require(
        window
            .state()
            .session
            .editor
            .as_ref()
            .unwrap()
            .annotations()
            .is_empty(),
        "撤销后仍有标注",
    )?;
    key_command(hwnd, 0x5a, true, true);
    require(
        window
            .state()
            .session
            .editor
            .as_ref()
            .unwrap()
            .annotations()
            .len()
            == 1,
        "Ctrl+Shift+Z 未重做",
    )?;
    key_command(hwnd, 0x5a, true, false);
    key_command(hwnd, 0x59, true, false);
    require(
        window
            .state()
            .session
            .editor
            .as_ref()
            .unwrap()
            .annotations()
            .len()
            == 1,
        "Ctrl+Y 未重做",
    )?;

    click(hwnd, ARROW);
    for (id, selected) in [(COLOR, 3usize), (WIDTH, 4usize)] {
        let combo = unsafe { GetDlgItem(hwnd, id) };
        unsafe {
            SendMessageW(combo, CB_SETCURSEL, selected, 0);
            SendMessageW(
                hwnd,
                WM_COMMAND,
                id as usize | ((CBN_SELCHANGE as usize) << 16),
                combo,
            );
        }
    }
    require(
        window.state().session.color == 3 && window.state().session.width == 4,
        "下拉选择未设置颜色或线宽",
    )?;
    let canvas = unsafe { GetDlgItem(hwnd, CANVAS) };
    let view = viewport(canvas).unwrap();
    mouse(canvas, WM_LBUTTONDOWN, view.canvas_edge(Point::new(20, 20)));
    mouse(canvas, WM_MOUSEMOVE, view.canvas_edge(Point::new(90, 50)));
    require(window.state().session.gesture.is_some(), "箭头手势未开始")?;
    key_command(hwnd, VK_ESCAPE, false, false);
    require(
        window.alive() && window.state().session.gesture.is_none(),
        "Esc 未取消手势或错误关窗",
    )?;
    mouse(canvas, WM_LBUTTONDOWN, view.canvas_edge(Point::new(25, 25)));
    unsafe { SendMessageW(canvas, WM_CAPTURECHANGED, 0, 0) };
    require(
        window.state().session.gesture.is_none(),
        "失去鼠标捕获未取消手势",
    )?;
    drag(hwnd, Point::new(20, 25), Point::new(90, 50))?;
    require(
        window
            .state()
            .session
            .editor
            .as_ref()
            .unwrap()
            .annotations()
            .len()
            == 2,
        "箭头未提交",
    )?;
    click(hwnd, CROP);
    let expected = drag(hwnd, Point::new(110, 75), Point::new(5, 5))?;
    require(
        window.state().session.editor.as_ref().unwrap().crop() == expected,
        "反向框选裁切坐标错误",
    )?;
    let kept = window
        .state()
        .session
        .editor
        .as_ref()
        .unwrap()
        .render()
        .map_err(|e| e.to_string())?;

    // Changing the chosen display routes only that geometry. Failure keeps all
    // prior pixels, crop and history, and makes the reason visible in-window.
    unsafe { SendMessageW(GetDlgItem(hwnd, DISPLAY), CB_SETCURSEL, 2, 0) };
    click(hwnd, CAPTURE);
    wait(hwnd, || window.state().pending.is_none())?;
    require(
        text(hwnd, STATUS).contains("注入捕获失败"),
        "捕获失败原因不可见",
    )?;
    require(
        capture.last.get()
            == Some(ScreenRect {
                left: 0,
                top: 0,
                right: 120,
                bottom: 80,
            }),
        "所选显示器未路由",
    )?;
    require(
        window
            .state()
            .session
            .editor
            .as_ref()
            .unwrap()
            .render()
            .unwrap()
            == kept,
        "失败清空了旧图或编辑",
    )?;
    click(hwnd, CAPTURE);
    wait(hwnd, || window.state().pending.is_none())?;
    require(
        text(hwnd, STATUS).contains("尺寸与显示器不符"),
        "注入错误尺寸没有可见说明",
    )?;
    require(
        window
            .state()
            .session
            .editor
            .as_ref()
            .unwrap()
            .render()
            .unwrap()
            == kept,
        "错误尺寸替换了先前的编辑",
    )?;

    let hash = kept.rgba().to_vec();
    click(hwnd, SAVE);
    require(
        picks.get() == 1 && temp.count() == 0 && text(hwnd, STATUS).contains("取消"),
        "取消另存写了文件",
    )?;
    click(hwnd, SAVE);
    require(
        temp.count() == 0 && text(hwnd, STATUS).contains("注入对话框失败"),
        "对话框失败未保留编辑",
    )?;
    key_command(hwnd, 0x53, true, false);
    let bytes = fs::read(&target).map_err(|e| format!("读取合成导出：{e}"))?;
    require(bytes.starts_with(b"\x89PNG\r\n\x1a\n"), "另存输出不是 PNG")?;
    require(
        u32::from_be_bytes(bytes[16..20].try_into().unwrap()) == kept.width()
            && u32::from_be_bytes(bytes[20..24].try_into().unwrap()) == kept.height(),
        "另存尺寸与裁切不符",
    )?;
    click(hwnd, SAVE);
    require(
        fs::read(&target).unwrap() == bytes && text(hwnd, STATUS).contains("目标已存在"),
        "另存覆盖了已有目标",
    )?;
    click(hwnd, SAVE);
    require(
        temp.count() == 1 && text(hwnd, STATUS).contains("另存失败"),
        "失败另存留下半文件",
    )?;
    require(
        window
            .state()
            .session
            .editor
            .as_ref()
            .unwrap()
            .render()
            .unwrap()
            .rgba()
            == hash,
        "另存更改了编辑像素",
    )?;
    require(
        window.state().session.editor.as_ref().unwrap().can_undo(),
        "另存丢失撤销历史",
    )?;
    click(hwnd, RESET_CROP);
    require(
        window.state().session.editor.as_ref().unwrap().crop() == Rect::new(0, 0, 120, 80),
        "完整画面未恢复",
    )?;
    click(hwnd, CAPTURE);
    wait(hwnd, || window.state().pending.is_none())?;
    require(
        capture.calls.get() == 4
            && window
                .state()
                .session
                .editor
                .as_ref()
                .unwrap()
                .render()
                .unwrap()
                == generated()
            && !window.state().session.editor.as_ref().unwrap().can_undo(),
        "重试捕获未重建新的编辑会话",
    )?;

    click(hwnd, CAPTURE);
    require(window.state().pending.is_some(), "捕获取消测试未准备好")?;
    key_command(hwnd, VK_ESCAPE, false, false);
    require(
        window.alive() && window.state().pending.is_none(),
        "Esc 未取消等待中的捕获",
    )?;
    unsafe { SendMessageW(hwnd, WM_TIMER, CAPTURE_TIMER, 0) };
    require(capture.calls.get() == 4, "取消后仍执行捕获")?;
    require(unsafe { IsWindowVisible(hwnd) } == 0, "隐藏自检显示了窗口")?;
    require(
        unsafe { GetForegroundWindow() } == foreground,
        "隐藏编辑自检改变前台",
    )?;
    key_command(hwnd, VK_ESCAPE, false, false);
    closed(&window)?;
    let mut message: MSG = unsafe { zeroed() };
    require(
        unsafe { PeekMessageW(&mut message, 0, WM_QUIT, WM_QUIT, PM_NOREMOVE) } == 0,
        "不拥有消息循环的隐藏窗口残留退出消息",
    )?;
    Ok(())
}

fn native_clipboard_text(owner: HWND) -> Result<String, String> {
    if unsafe { OpenClipboard(owner) } == 0 {
        return Err("原生 EDIT 复验无法打开隔离剪贴板".to_owned());
    }
    let result = (|| {
        let handle = unsafe { GetClipboardData(CF_UNICODETEXT) } as HGLOBAL;
        if handle.is_null() {
            return Err("原生 EDIT Ctrl+C 未生成 Unicode 文本格式".to_owned());
        }
        let size = unsafe { GlobalSize(handle) };
        if !(2..=1_048_576).contains(&size) || size % std::mem::size_of::<u16>() != 0 {
            return Err("原生 EDIT 剪贴板文本大小无效".to_owned());
        }
        let value = unsafe { GlobalLock(handle) };
        if value.is_null() {
            return Err("原生 EDIT 剪贴板文本无法锁定".to_owned());
        }
        let units = unsafe {
            std::slice::from_raw_parts(value.cast::<u16>(), size / std::mem::size_of::<u16>())
        };
        let text = units
            .iter()
            .position(|&unit| unit == 0)
            .ok_or_else(|| "原生 EDIT 剪贴板文本没有终止符".to_owned())
            .and_then(|end| {
                String::from_utf16(&units[..end])
                    .map_err(|_| "原生 EDIT 剪贴板文本不是有效 UTF-16".to_owned())
            });
        unsafe { GlobalUnlock(handle) };
        text
    })();
    if unsafe { CloseClipboard() } == 0 {
        return Err("原生 EDIT 复验关闭隔离剪贴板失败".to_owned());
    }
    result
}

struct ThreadKeyboardState([u8; 256]);
impl ThreadKeyboardState {
    fn control() -> Result<Self, String> {
        let mut saved = [0u8; 256];
        if unsafe { GetKeyboardState(saved.as_mut_ptr()) } == 0 {
            return Err(system_error("保存自检线程键盘状态"));
        }
        let mut keys = [0u8; 256];
        keys[VK_CONTROL as usize] = 0x80;
        keys[VK_LCONTROL as usize] = 0x80;
        if unsafe { SetKeyboardState(keys.as_ptr()) } == 0 {
            return Err(system_error("设置自检线程 Ctrl 状态"));
        }
        Ok(Self(saved))
    }
}
impl Drop for ThreadKeyboardState {
    fn drop(&mut self) {
        unsafe { SetKeyboardState(self.0.as_ptr()) };
    }
}

fn native_ctrl_key(hwnd: HWND, key: usize) -> Result<bool, String> {
    let _keys = ThreadKeyboardState::control()?;
    let mut msg: MSG = unsafe { zeroed() };
    msg.hwnd = unsafe { GetFocus() };
    msg.message = WM_KEYDOWN;
    msg.wParam = key;
    msg.lParam = 1;
    let handled = keyboard(hwnd, &msg);
    if !handled && unsafe { IsDialogMessageW(hwnd, &msg) } == 0 {
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    pump(hwnd)?;
    Ok(handled)
}

fn native_edit_focus_contract(hwnd: HWND) -> Result<(), String> {
    let canvas = unsafe { GetDlgItem(hwnd, CANVAS) };
    let input = unsafe { GetDlgItem(hwnd, TEXT_INPUT) };
    let view = viewport(canvas).ok_or("原生 EDIT 复验没有预览坐标映射")?;
    click(hwnd, TEXT);
    mouse(canvas, WM_LBUTTONDOWN, view.canvas_edge(Point::new(12, 12)));
    let value = "截图 中文 🖼\r\nHarborDock";
    unsafe { SetWindowTextW(input, wide(value).as_ptr()) };
    unsafe {
        SendMessageW(
            hwnd,
            WM_COMMAND,
            TEXT_INPUT as usize | ((EN_CHANGE as usize) << 16),
            input,
        )
    };
    let preview = (unsafe { state_mut(hwnd) })
        .unwrap()
        .session
        .editor
        .as_ref()
        .unwrap()
        .render_preview(
            (unsafe { state_mut(hwnd) })
                .unwrap()
                .text_preview
                .clone()
                .ok_or("原生 EDIT 复验没有文字预览")?,
        )
        .map_err(|e| e.to_string())?;
    unsafe { SetFocus(input) };
    require(
        unsafe { GetFocus() } == input,
        "原生 EDIT 复验没有把焦点交给文字控件",
    )?;

    // Only this verified private-station thread changes its keyboard state.
    // Dispatch the actual Ctrl+C WM_KEYDOWN through the production router and
    // native EDIT, rather than substituting a direct WM_COPY command.
    let copy_calls = Rc::new(Cell::new(0));
    let copy_count = copy_calls.clone();
    let previous_copy = (unsafe { state_mut(hwnd) })
        .unwrap()
        .ports
        .copy_image
        .clone();
    (unsafe { state_mut(hwnd) }).unwrap().ports.copy_image = Rc::new(move |_, _| {
        copy_count.set(copy_count.get() + 1);
        Ok(())
    });
    let copy_result = (|| {
        clipboard::verify_test_isolation()?;
        unsafe { SendMessageW(input, EM_SETSEL_MESSAGE, 0, 8) };
        require(
            !native_ctrl_key(hwnd, 0x43)?,
            "原生 EDIT 焦点的 Ctrl+C 被父窗口截获",
        )?;
        require(copy_calls.get() == 0, "原生 EDIT Ctrl+C 调用了画布复制端口")?;
        require(
            native_clipboard_text(input)? == "截图 中文 🖼"
                && text(hwnd, TEXT_INPUT) == value
                && (unsafe { state_mut(hwnd) })
                    .unwrap()
                    .session
                    .text_origin
                    .is_some(),
            "原生 EDIT Ctrl+C 没有复制选中文本",
        )
    })();
    (unsafe { state_mut(hwnd) }).unwrap().ports.copy_image = previous_copy;
    copy_result?;

    let save_calls = Rc::new(Cell::new(0));
    let save_count = save_calls.clone();
    let committed_at_chooser = Rc::new(Cell::new(false));
    let committed = committed_at_chooser.clone();
    let expected = RgbaImage::new(preview.width(), preview.height(), preview.rgba().to_vec())
        .map_err(|e| e.to_string())?;
    let temp = Temporary::new()?;
    let target = temp.0.join("EDIT文字🖼.png");
    let chosen_path = target.clone();
    let previous_chooser = (unsafe { state_mut(hwnd) })
        .unwrap()
        .ports
        .choose_png
        .clone();
    (unsafe { state_mut(hwnd) }).unwrap().ports.choose_png = Rc::new(move |owner| {
        save_count.set(save_count.get() + 1);
        let state = unsafe { state_mut(owner) }.ok_or("另存入口状态失效")?;
        committed.set(
            state.session.text_origin.is_none()
                && state.session.editor.as_ref().unwrap().render().unwrap() == expected,
        );
        Ok(Some(chosen_path.clone()))
    });
    let save_result = (|| {
        require(unsafe { GetFocus() } == input, "另存前 EDIT 焦点丢失")?;
        require(
            native_ctrl_key(hwnd, 0x53)?,
            "原生 EDIT 焦点的 Ctrl+S 没有进入保存消息路径",
        )?;
        let mut encoded = Vec::new();
        harbor_capture_editor::write_png(&preview, &mut encoded).map_err(|e| e.to_string())?;
        require(
            save_calls.get() == 1
                && committed_at_chooser.get()
                && (unsafe { state_mut(hwnd) })
                    .unwrap()
                    .session
                    .text_origin
                    .is_none()
                && fs::read(&target).map_err(|e| e.to_string())? == encoded
                && (unsafe { state_mut(hwnd) })
                    .unwrap()
                    .session
                    .editor
                    .as_ref()
                    .unwrap()
                    .render()
                    .unwrap()
                    == preview,
            "原生 EDIT Ctrl+S 未先提交文字再另存准确的 PNG",
        )
    })();
    (unsafe { state_mut(hwnd) }).unwrap().ports.choose_png = previous_chooser;
    save_result?;
    println!("{{\"native_edit\":\"pass\",\"focus\":\"EDIT\",\"ctrl_c\":\"native-selected-unicode\",\"image_copy_calls\":{},\"ctrl_s\":\"commit-before-chooser-and-exact-png\",\"chooser_calls\":{}}}", copy_calls.get(), save_calls.get());
    Ok(())
}

fn extended_tools(hwnd: HWND) -> Result<(), String> {
    let original = (unsafe { state_mut(hwnd) })
        .unwrap()
        .session
        .editor
        .as_ref()
        .unwrap()
        .render()
        .unwrap();
    for (id, key, tool) in [
        (PEN, 0x42, Tool::Pen),
        (HIGHLIGHTER, 0x48, Tool::Highlighter),
        (MOSAIC, 0x4d, Tool::Mosaic),
    ] {
        click(hwnd, id);
        require(
            (unsafe { state_mut(hwnd) }).unwrap().session.tool == tool,
            "新增工具按钮没有切换",
        )?;
        key_command(hwnd, key, false, false);
        drag(hwnd, Point::new(20, 30), Point::new(85, 45))?;
        let editor = (unsafe { state_mut(hwnd) })
            .unwrap()
            .session
            .editor
            .as_ref()
            .unwrap();
        require(!editor.annotations().is_empty(), "新增工具未提交笔迹")?;
        let committed = editor.render().unwrap();
        click(hwnd, UNDO);
        require(
            (unsafe { state_mut(hwnd) })
                .unwrap()
                .session
                .editor
                .as_ref()
                .unwrap()
                .render()
                .unwrap()
                == original,
            "新增工具未以一笔撤销",
        )?;
        click(hwnd, REDO);
        require(
            (unsafe { state_mut(hwnd) })
                .unwrap()
                .session
                .editor
                .as_ref()
                .unwrap()
                .render()
                .unwrap()
                == committed,
            "新增工具重做像素不一致",
        )?;
        click(hwnd, UNDO);
    }
    click(hwnd, PEN);
    drag(hwnd, Point::new(20, 30), Point::new(85, 45))?;
    click(hwnd, ERASER);
    key_command(hwnd, 0x45, false, false);
    drag(hwnd, Point::new(20, 30), Point::new(85, 45))?;
    require(
        (unsafe { state_mut(hwnd) })
            .unwrap()
            .session
            .editor
            .as_ref()
            .unwrap()
            .render()
            .unwrap()
            == original,
        "橡皮没有恢复源图像素",
    )?;
    click(hwnd, UNDO);
    click(hwnd, UNDO);

    key_command(hwnd, 0x54, false, false);
    let canvas = unsafe { GetDlgItem(hwnd, CANVAS) };
    let view = viewport(canvas).unwrap();
    mouse(canvas, WM_LBUTTONDOWN, view.canvas_edge(Point::new(5, 5)));
    let input = unsafe { GetDlgItem(hwnd, TEXT_INPUT) };
    let value = "截图 中文 🖼\r\nHarborDock";
    unsafe { SetWindowTextW(input, wide(value).as_ptr()) };
    // Drive the edit control's normal parent notification after assigning its
    // Unicode fixture content; actual keyboard/IME input emits this event.
    unsafe {
        SendMessageW(
            hwnd,
            WM_COMMAND,
            TEXT_INPUT as usize | ((EN_CHANGE as usize) << 16),
            input,
        )
    };
    require(
        text(hwnd, TEXT_INPUT) == value,
        "原生 EDIT 未保留 Unicode UTF-16 文本",
    )?;
    let preview = (unsafe { state_mut(hwnd) })
        .unwrap()
        .session
        .editor
        .as_ref()
        .unwrap()
        .render_preview(
            (unsafe { state_mut(hwnd) })
                .unwrap()
                .text_preview
                .clone()
                .ok_or("文字没有预览")?,
        )
        .unwrap();
    require(preview != original, "Unicode 文字没有可见像素")?;
    let mut key: MSG = unsafe { zeroed() };
    key.hwnd = input;
    key.message = WM_KEYDOWN;
    for shortcut in [0x5a, 0x59] {
        key.wParam = shortcut;
        require(
            !keyboard_with_modifiers(hwnd, &key, true, false)
                && (unsafe { state_mut(hwnd) })
                    .unwrap()
                    .session
                    .editor
                    .as_ref()
                    .unwrap()
                    .annotations()
                    .is_empty(),
            "文字 EDIT 的 Ctrl+Z/Y 被截获为画布历史",
        )?;
    }
    // Verify Ctrl+A inside native multiline EDIT selects all UTF-16 units without
    // triggering the Arrow tool hotkey.
    key.wParam = 0x41;
    let edit_select_all = keyboard_with_modifiers(hwnd, &key, true, false);
    let mut sel_start: u32 = 99;
    let mut sel_end: u32 = 0;
    unsafe {
        SendMessageW(
            input,
            0x00B0, // EM_GETSEL
            (&mut sel_start as *mut u32) as usize,
            (&mut sel_end as *mut u32) as isize,
        );
    }
    require(
        edit_select_all
            && sel_start == 0
            && sel_end as usize == value.encode_utf16().count()
            && (unsafe { state_mut(hwnd) }).unwrap().session.tool == Tool::Text,
        "文字 EDIT 的 Ctrl+A 未全选 UTF-16 文本或误触发工具快捷键",
    )?;
    key.wParam = 0x42;
    require(
        !keyboard_with_modifiers(hwnd, &key, false, false)
            && (unsafe { state_mut(hwnd) }).unwrap().session.tool == Tool::Text,
        "文字输入误触发画笔快捷键",
    )?;
    let copy_calls = Rc::new(Cell::new(0));
    let copy_count = copy_calls.clone();
    let previous_copy = (unsafe { state_mut(hwnd) })
        .unwrap()
        .ports
        .copy_image
        .clone();
    (unsafe { state_mut(hwnd) }).unwrap().ports.copy_image = Rc::new(move |_, _| {
        copy_count.set(copy_count.get() + 1);
        Ok(())
    });
    key.wParam = 0x43;
    let edit_copied = keyboard_with_modifiers(hwnd, &key, true, false);
    (unsafe { state_mut(hwnd) }).unwrap().ports.copy_image = previous_copy;
    require(
        !edit_copied
            && copy_calls.get() == 0
            && text(hwnd, TEXT_INPUT) == value
            && (unsafe { state_mut(hwnd) })
                .unwrap()
                .session
                .text_origin
                .is_some(),
        "文字 EDIT 的 Ctrl+C 未留给原生选区复制",
    )?;

    let save_calls = Rc::new(Cell::new(0));
    let save_count = save_calls.clone();
    let previous_chooser = (unsafe { state_mut(hwnd) })
        .unwrap()
        .ports
        .choose_png
        .clone();
    (unsafe { state_mut(hwnd) }).unwrap().ports.choose_png = Rc::new(move |_| {
        save_count.set(save_count.get() + 1);
        Ok(None)
    });
    key.wParam = 0x53;
    let edit_saved = keyboard_with_modifiers(hwnd, &key, true, false);
    (unsafe { state_mut(hwnd) }).unwrap().ports.choose_png = previous_chooser;
    require(
        edit_saved
            && save_calls.get() == 1
            && (unsafe { state_mut(hwnd) })
                .unwrap()
                .session
                .text_origin
                .is_none()
            && text(hwnd, STATUS).contains("已取消另存")
            && (unsafe { state_mut(hwnd) })
                .unwrap()
                .session
                .editor
                .as_ref()
                .unwrap()
                .render()
                .unwrap()
                == preview,
        "文字 EDIT 的 Ctrl+S 未先提交标注再进入另存流程",
    )?;
    key.hwnd = unsafe { GetDlgItem(hwnd, CANVAS) };
    key.wParam = 0x5a;
    require(
        keyboard_with_modifiers(hwnd, &key, true, false)
            && (unsafe { state_mut(hwnd) })
                .unwrap()
                .session
                .editor
                .as_ref()
                .unwrap()
                .render()
                .unwrap()
                == original,
        "画布焦点 Ctrl+Z 未撤销文字标注",
    )?;
    key.wParam = 0x59;
    require(
        keyboard_with_modifiers(hwnd, &key, true, false)
            && (unsafe { state_mut(hwnd) })
                .unwrap()
                .session
                .editor
                .as_ref()
                .unwrap()
                .render()
                .unwrap()
                == preview,
        "画布焦点 Ctrl+Y 未重做文字标注",
    )?;
    key_command(hwnd, 0x54, false, false);
    mouse(canvas, WM_LBUTTONDOWN, view.canvas_edge(Point::new(8, 8)));
    require(
        (unsafe { state_mut(hwnd) })
            .unwrap()
            .session
            .text_origin
            .is_some(),
        "Esc 自检未建立待输入文字状态",
    )?;
    key.hwnd = input;
    key.wParam = VK_ESCAPE as usize;
    require(
        keyboard_with_modifiers(hwnd, &key, false, false)
            && (unsafe { state_mut(hwnd) })
                .unwrap()
                .session
                .text_origin
                .is_none()
            && (unsafe { state_mut(hwnd) })
                .unwrap()
                .session
                .editor
                .as_ref()
                .unwrap()
                .render()
                .unwrap()
                == preview,
        "文字 EDIT 的 Esc 未取消待输入文字并保留已提交历史",
    )?;
    require(
        (unsafe { state_mut(hwnd) })
            .unwrap()
            .session
            .editor
            .as_ref()
            .unwrap()
            .render()
            .unwrap()
            == preview,
        "文字提交与预览不一致",
    )?;
    click(hwnd, UNDO);
    click(hwnd, REDO);
    require(
        (unsafe { state_mut(hwnd) })
            .unwrap()
            .session
            .editor
            .as_ref()
            .unwrap()
            .render()
            .unwrap()
            == preview,
        "文字重做丢失 Unicode 像素",
    )?;
    click(hwnd, UNDO);
    click(hwnd, COPY);
    require(
        text(hwnd, STATUS).contains("注入剪贴板占用"),
        "剪贴板占用没有显示可重试结果",
    )?;
    require(
        (unsafe { state_mut(hwnd) })
            .unwrap()
            .session
            .editor
            .as_ref()
            .unwrap()
            .can_redo(),
        "复制失败更改了重做历史",
    )?;

    let calls = Rc::new(Cell::new(0));
    let count = calls.clone();
    let expected = original.rgba().to_vec();
    (unsafe { state_mut(hwnd) }).unwrap().ports.copy_image = Rc::new(move |_, image| {
        if image.rgba() != expected {
            return Err("复制像素不是当前已提交图像".to_owned());
        }
        count.set(count.get() + 1);
        Ok(())
    });
    key.hwnd = unsafe { GetDlgItem(hwnd, CANVAS) };
    key.wParam = 0x43;
    require(
        keyboard_with_modifiers(hwnd, &key, true, false)
            && calls.get() == 1
            && text(hwnd, STATUS).contains("已复制"),
        "画布焦点 Ctrl+C 没有调用显式图像复制端口",
    )?;
    require(
        (unsafe { state_mut(hwnd) })
            .unwrap()
            .session
            .editor
            .as_ref()
            .unwrap()
            .can_redo(),
        "复制成功更改了重做历史",
    )?;
    // Reset only this injected test session so the legacy workflow starts at
    // the same pristine pixels/history and retains all its existing assertions.
    (unsafe { state_mut(hwnd) })
        .unwrap()
        .session
        .accept_capture(generated());
    (unsafe { state_mut(hwnd) }).unwrap().rebuild_preview();
    click(hwnd, CROP);
    Ok(())
}

fn region_capture_boundaries() -> Result<(), String> {
    let capture = Rc::new(Capture {
        hwnd: Cell::new(0),
        calls: Cell::new(0),
        hidden: Cell::new(true),
        last: Cell::new(None),
        replies: RefCell::new(
            [Ok(generated()), Ok(generated()), Ok(generated())].into(),
        ),
    });
    let window = create_fixture(
        capture.clone(),
        Rc::new(RefCell::new(VecDeque::new())),
        Rc::new(Cell::new(0)),
    )?;
    let hwnd = window.hwnd;
    // Select display 1: negative-origin primary (-120, -20, 0, 60) => 120 x 80.
    unsafe { SendMessageW(GetDlgItem(hwnd, DISPLAY), CB_SETCURSEL, 1, 0) };
    // Seed an existing edit to prove cancelling region capture preserves it.
    let make_sentinel = || RgbaImage::new(4, 4, [11u8, 22, 33, 255].repeat(16)).unwrap();
    unsafe { state_mut(hwnd) }
        .unwrap()
        .session
        .accept_capture(make_sentinel());
    unsafe { state_mut(hwnd) }.unwrap().rebuild_preview();
    render(hwnd);

    // 1. Trigger region capture -> frozen hidden overlay -> paint check -> Esc cancel.
    click(hwnd, REGION_CAPTURE);
    wait(hwnd, || window.state().pending.is_none())?;
    let overlay = window.state().region_overlay;
    require(overlay != 0 && unsafe { IsWindow(overlay) } != 0, "区域截图未创建原生遮罩窗口")?;
    require(unsafe { IsWindowVisible(overlay) } == 0, "隐藏自检的区域遮罩意外可见")?;
    require(window.state().busy(), "区域截图进行中未进入忙态")?;
    // Drag a tentative selection and verify dimmed vs spotlight painting in memory DC.
    mouse(overlay, WM_LBUTTONDOWN, Point::new(20, 15));
    mouse(overlay, WM_MOUSEMOVE, Point::new(90, 60));
    {
        let dc = backend::MemoryDc(unsafe { CreateCompatibleDC(0) });
        let mut bits = std::ptr::null_mut();
        let bmp = backend::Bitmap(unsafe {
            CreateDIBSection(
                0,
                &backend::bitmap_info(120, 80),
                DIB_RGB_COLORS,
                &mut bits,
                0,
                0,
            )
        });
        require(dc.0 != 0 && bmp.0 != 0 && !bits.is_null(), "创建区域遮罩内存目标失败")?;
        let _sel = backend::Selected::new(dc.0, bmp.0)?;
        region_overlay::paint_overlay_to_dc(overlay, dc.0);
        unsafe { GdiFlush() };
        let frame = unsafe { std::slice::from_raw_parts(bits.cast::<u8>(), 120 * 80 * 4) };
        // Pixel (5, 5) outside selection is dimmed; pixel (55, 50) inside is bright
        // and unobstructed by the HUD pill.
        let out_px = &frame[(5 * 120 + 5) * 4..][..3];
        let in_px = &frame[(50 * 120 + 55) * 4..][..3];
        // Source (55, 50) has RGBA=[55, 50, 70, 255] => BGRA=[70, 50, 55].
        require(in_px == [70, 50, 55], "区域遮罩选区内未保留原图高亮像素")?;
        // Source (5, 5) has B=70 => dimmed 70*145/255 = 39.
        require(out_px[0] < 60, "区域遮罩选区外未压暗背景")?;
    }
    unsafe { SendMessageW(overlay, WM_KEYDOWN, VK_ESCAPE as usize, 1) };
    require(
        window.state().region_overlay == 0 && unsafe { IsWindow(overlay) } == 0,
        "Esc 未销毁区域遮罩",
    )?;
    require(
        window
            .state()
            .session
            .editor
            .as_ref()
            .unwrap()
            .source()
            == &make_sentinel(),
        "取消区域截图破坏了先前的编辑",
    )?;

    // 2. Trigger region capture again -> reverse drag (90, 60) -> (20, 15) -> commit.
    click(hwnd, REGION_CAPTURE);
    wait(hwnd, || window.state().pending.is_none())?;
    let overlay2 = window.state().region_overlay;
    require(overlay2 != 0, "第二次区域截图未创建遮罩")?;
    mouse(overlay2, WM_LBUTTONDOWN, Point::new(90, 60));
    mouse(overlay2, WM_MOUSEMOVE, Point::new(20, 15));
    mouse(overlay2, WM_LBUTTONUP, Point::new(20, 15));
    require(
        window.state().region_overlay == 0 && unsafe { IsWindow(overlay2) } == 0,
        "提交区域截图后遮罩未关闭",
    )?;
    let cropped_editor = window
        .state()
        .session
        .editor
        .as_ref()
        .unwrap();
    let cropped = cropped_editor.source();
    require(cropped.dimensions() == (70, 45), "区域截图提交尺寸错误")?;
    require(
        cropped.pixel(0, 0) == Some([20, 15, 70, 255])
            && cropped.pixel(69, 44) == Some([89, 59, 70, 255]),
        "区域截图提交像素与物理源区不符",
    )?;
    require(
        text(hwnd, STATUS).contains("-100, -5"),
        "负原点显示器区域截图物理坐标未正确换算",
    )?;

    // 3. Closing owner while region overlay is active must destroy overlay cleanly.
    click(hwnd, REGION_CAPTURE);
    wait(hwnd, || window.state().pending.is_none())?;
    let overlay3 = window.state().region_overlay;
    require(overlay3 != 0 && unsafe { IsWindow(overlay3) } != 0, "第三次区域遮罩未创建")?;
    unsafe { SendMessageW(hwnd, WM_CLOSE, 0, 0) };
    require(unsafe { IsWindow(overlay3) } == 0, "关闭宿主窗口未清理活动区域遮罩")?;
    closed(&window)
}

pub(super) fn exercise() -> Result<(), String> {
    // Use generated pixels and commands on never-shown windows. Nothing
    // activates a window, captures the mouse, or changes a desktop binding.
    let foreground = unsafe { GetForegroundWindow() };
    let ui = thread::Builder::new()
        .name("harbor-capture-hidden-workflow".to_owned())
        .spawn(|| {
            ime::prepare_hidden_worker()?;
            let _com = ComScope::new()?;
            workflow()?;
            region_capture_boundaries()?;
            close_boundaries()
        })
        .map_err(|_| "无法启动隐藏自检线程".to_owned())?;
    ui.join().map_err(|_| "隐藏自检线程异常退出".to_owned())??;
    for route in [
        CloseRoute::SynchronousClose,
        CloseRoute::PostedClose,
        CloseRoute::PostedEscape,
    ] {
        owned_close(route)?;
    }
    require(
        unsafe { GetForegroundWindow() } == foreground,
        "隐藏自检关闭后改变前台窗口",
    )
}

pub(super) fn native_edit_exercise() -> Result<(), String> {
    clipboard::verify_test_isolation()?;
    ime::prepare_hidden_worker()?;
    let _com = ComScope::new()?;
    let _dpi = DpiScope::new();
    let capture = Capture::new();
    let window = create_fixture(
        capture.clone(),
        Rc::new(RefCell::new(VecDeque::new())),
        Rc::new(Cell::new(0)),
    )?;
    let hwnd = window.hwnd;
    unsafe { state_mut(hwnd) }
        .unwrap()
        .session
        .accept_capture(generated());
    unsafe { state_mut(hwnd) }.unwrap().rebuild_preview();
    render(hwnd);
    // Visible only inside the verified noninteractive station; never switched
    // onto the user's input desktop. Visibility permits actual EDIT focus.
    unsafe {
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetActiveWindow(hwnd);
    }
    native_edit_focus_contract(hwnd)?;
    require(capture.calls.get() == 0, "原生 EDIT 复验误调用屏幕捕获")?;
    unsafe { SendMessageW(hwnd, WM_CLOSE, 0, 0) };
    closed(&window)
}

#[cfg(test)]
mod tests {
    #[test]
    fn dib_capture_channel_conversion_is_top_down_and_opaque() {
        let mut rgba = Vec::new();
        super::backend::append_rgba(&mut rgba, &[3, 2, 1, 0, 6, 5, 4, 99]);
        assert_eq!(rgba, [1, 2, 3, 255, 4, 5, 6, 255]);
        let info = super::backend::bitmap_info(2, 3);
        assert_eq!(info.bmiHeader.biHeight, -3);
    }
}
