//! Pure state and formatting for the read-only radio panel.
//!
//! Nothing here calls a Windows API.  The window layer feeds this module the
//! results of a background reader; tests feed it fixtures.  Every request has
//! a generation number and a result is applied only while its request is the
//! newest one for that page, so a slow old read cannot replace a new one.

use std::time::{Duration, Instant};

/// How long the UI waits before it reports a read as timed out.
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(6);

pub const WIFI_LIMIT: usize = 40;
pub const BLUETOOTH_LIMIT: usize = 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    Wifi,
    Bluetooth,
}

impl Page {
    pub const ALL: [Page; 2] = [Page::Wifi, Page::Bluetooth];

    pub fn title(self) -> &'static str {
        match self {
            Page::Wifi => "Wi-Fi",
            Page::Bluetooth => "蓝牙",
        }
    }

    /// Default Windows Settings page for the header link and empty state.
    pub fn settings_uri(self) -> &'static str {
        match self {
            Page::Wifi => "ms-settings:network-wifi",
            Page::Bluetooth => "ms-settings:bluetooth",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiNetwork {
    pub ssid: String,
    /// 0..=100 as reported by Native Wi-Fi.
    pub signal: u8,
    pub secured: bool,
    pub connected: bool,
    /// A saved profile exists for this network.
    pub known: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BtDevice {
    pub name: String,
    pub connected: bool,
    pub paired: bool,
}

/// A failed read is data, not an empty list.  Different failures need
/// different copy and different settings destinations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    /// Access denied (policy, consent, or capability).
    Denied,
    /// The local adapter enumeration completed without an adapter.
    NoAdapter,
    /// The system radio state or PnP explicitly reports disabled.
    Disabled,
    /// The system service is stopped, disabled, missing, or unreachable.
    ServiceUnavailable,
    /// Hardware exists but is not ready; this does not prove radio-off.
    NotReady,
    /// A scan is already running (WlanScan returned ERROR_BUSY); this request
    /// did not produce the list.
    ScanBusy,
    /// Scan notifications could not be set up; no list was read.
    ScanSetup(u32),
    /// A scan ran but the WLAN service reported a reason code for failure.
    ScanFailed(u32),
    /// The UI waited `FETCH_TIMEOUT` without a reply.
    TimedOut,
    /// The refresh request could not be delivered to the panel's worker.
    WorkerStopped,
    /// Any other error; the code is kept for the detail line.
    Failed(u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Wifi(Vec<WifiNetwork>),
    Bluetooth(Vec<BtDevice>),
    Problem(Problem),
}

/// Result of one WlanScan + notification wait.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScanWait {
    /// ACM reported scan-complete; the following list read succeeded and may
    /// be empty (a real empty result, not an error).
    Completed(Vec<WifiNetwork>),
    /// No scan-complete/fail notification arrived within the scan budget.
    TimedOut,
    /// `WlanScan` itself returned a Win32 error code (classified like any
    /// other WLAN call).
    Rejected(u32),
    /// ACM reported scan-fail.  The value is a WLAN reason code, not a Win32
    /// error, so it must not be run through the Win32 classifier.
    Failed(u32),
}

/// Map a finished scan wait to the value the panel applies.  Pure, so the
/// success / empty / timeout / denial branches are covered by offline tests
/// without opening a WLAN handle.
pub fn outcome_for_scan(wait: ScanWait) -> Outcome {
    match wait {
        ScanWait::Completed(networks) => Outcome::Wifi(networks),
        ScanWait::TimedOut => Outcome::Problem(Problem::TimedOut),
        ScanWait::Rejected(code) => Outcome::Problem(classify_wlan_error(code)),
        ScanWait::Failed(reason) => Outcome::Problem(Problem::ScanFailed(reason)),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadResult {
    pub page: Page,
    pub generation: u64,
    pub outcome: Outcome,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub page: Page,
    pub generation: u64,
}

#[derive(Clone, Debug)]
pub struct PageState<T> {
    /// Generation of the newest request for this page.
    pub generation: u64,
    pub loading: bool,
    /// At least one attempt has completed.
    pub settled: bool,
    pub items: Vec<T>,
    pub problem: Option<Problem>,
    started_at: Option<Instant>,
    awaiting_reply: bool,
    last_success_generation: Option<u64>,
}

impl<T> Default for PageState<T> {
    fn default() -> Self {
        Self {
            generation: 0,
            loading: false,
            settled: false,
            items: Vec::new(),
            problem: None,
            started_at: None,
            awaiting_reply: false,
            last_success_generation: None,
        }
    }
}

impl<T> PageState<T> {
    pub fn has_data(&self) -> bool {
        !self.items.is_empty()
    }

    /// True only when the last completed attempt succeeded with zero rows.
    /// Denied / no adapter / timeout are never reported as an empty list.
    pub fn is_empty_result(&self) -> bool {
        self.settled && !self.loading && self.problem.is_none() && self.items.is_empty()
    }

    pub fn started_at(&self) -> Option<Instant> {
        self.started_at
    }

    /// Includes a successful zero-row snapshot.
    pub fn has_snapshot(&self) -> bool {
        self.last_success_generation.is_some()
    }

    pub fn is_stale(&self) -> bool {
        self.has_snapshot() && (self.awaiting_reply || self.problem.is_some())
    }

    /// The UI watchdog does not cancel an OS call. A late reply may still arrive.
    pub fn awaiting_reply(&self) -> bool {
        self.awaiting_reply
    }
}

/// Text and history semantics shared with the control center.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Description {
    pub status: String,
    pub heading: &'static str,
    pub detail: String,
    pub retained_count: Option<usize>,
}

#[derive(Clone, Debug)]
pub struct PanelModel {
    page: Page,
    wifi: PageState<WifiNetwork>,
    bluetooth: PageState<BtDevice>,
    next_generation: u64,
}

impl PanelModel {
    pub fn new(page: Page) -> Self {
        Self {
            page,
            wifi: PageState::default(),
            bluetooth: PageState::default(),
            next_generation: 0,
        }
    }

    pub fn active_page(&self) -> Page {
        self.page
    }

    pub fn set_page(&mut self, page: Page) {
        self.page = page;
    }

    /// Explicit refresh only. Navigation calls `set_page` and never this method.
    pub fn refresh_active_at(&mut self, now: Instant) -> Option<Request> {
        (!self.loading(self.page)).then(|| self.begin_load_at(self.page, now))
    }

    pub fn wifi(&self) -> &PageState<WifiNetwork> {
        &self.wifi
    }

    pub fn bluetooth(&self) -> &PageState<BtDevice> {
        &self.bluetooth
    }

    /// Begin a read.  Existing rows stay visible while the new request is in
    /// flight; a newer request for the same page invalidates older replies.
    pub fn begin_load(&mut self, page: Page) -> Request {
        self.begin_load_at(page, Instant::now())
    }

    /// Same as `begin_load` with an injected clock for timeout tests.
    pub fn begin_load_at(&mut self, page: Page, now: Instant) -> Request {
        self.next_generation = self.next_generation.wrapping_add(1).max(1);
        let generation = self.next_generation;
        match page {
            Page::Wifi => {
                self.wifi.generation = generation;
                self.wifi.loading = true;
                self.wifi.problem = None;
                self.wifi.started_at = Some(now);
                self.wifi.awaiting_reply = true;
            }
            Page::Bluetooth => {
                self.bluetooth.generation = generation;
                self.bluetooth.loading = true;
                self.bluetooth.problem = None;
                self.bluetooth.started_at = Some(now);
                self.bluetooth.awaiting_reply = true;
            }
        }
        Request { page, generation }
    }

    /// Apply a worker result.  Returns false for a stale or duplicate reply;
    /// the visible state is then untouched.  A reply after the watchdog fired
    /// is accepted for the same generation and replaces the timeout card.
    pub fn apply(&mut self, result: LoadResult) -> bool {
        match result.page {
            Page::Wifi => {
                let outcome = result.outcome;
                apply_to(&mut self.wifi, result.generation, |state| match outcome {
                    Outcome::Wifi(items) => {
                        state.items = normalize_wifi(items);
                        state.problem = None;
                        state.last_success_generation = Some(result.generation);
                        true
                    }
                    Outcome::Problem(problem) => {
                        state.problem = Some(problem);
                        true
                    }
                    Outcome::Bluetooth(_) => false,
                })
            }
            Page::Bluetooth => {
                let outcome = result.outcome;
                apply_to(
                    &mut self.bluetooth,
                    result.generation,
                    |state| match outcome {
                        Outcome::Bluetooth(items) => {
                            state.items = normalize_bluetooth(items);
                            state.problem = None;
                            state.last_success_generation = Some(result.generation);
                            true
                        }
                        Outcome::Problem(problem) => {
                            state.problem = Some(problem);
                            true
                        }
                        Outcome::Wifi(_) => false,
                    },
                )
            }
        }
    }

    /// A disconnected worker is a failed refresh, not a zero-row hardware result.
    pub fn worker_stopped(&mut self, request: Request) -> bool {
        self.apply(LoadResult {
            page: request.page,
            generation: request.generation,
            outcome: Outcome::Problem(Problem::WorkerStopped),
        })
    }

    /// Mark a request as timed out once `FETCH_TIMEOUT` has elapsed.
    /// Returns the generation that timed out, if any.
    pub fn poll_timeout(&mut self, page: Page, now: Instant) -> Option<u64> {
        match page {
            Page::Wifi => poll_timeout_state(&mut self.wifi, now),
            Page::Bluetooth => poll_timeout_state(&mut self.bluetooth, now),
        }
    }

    pub fn any_loading(&self) -> bool {
        self.wifi.loading || self.bluetooth.loading
    }

    pub fn any_pending(&self) -> bool {
        self.wifi.awaiting_reply || self.bluetooth.awaiting_reply
    }

    pub fn describe(&self, page: Page) -> Description {
        let (has_snapshot, stale) = match page {
            Page::Wifi => (self.wifi.has_snapshot(), self.wifi.is_stale()),
            Page::Bluetooth => (self.bluetooth.has_snapshot(), self.bluetooth.is_stale()),
        };
        let count = self.row_count(page);
        let retained_count = (has_snapshot && stale).then_some(count);
        let history = retained_count
            .map(|n| format!(" · 保留上次 {n} 项"))
            .unwrap_or_default();
        let (status, heading, detail) = if self.loading(page) {
            (
                format!("正在读取{history}"),
                "正在读取",
                "可以切换页面，读取会在后台继续。".into(),
            )
        } else if let Some(problem) = self.problem(page) {
            (
                format!("{}{history}", problem_title(problem)),
                problem_title(problem),
                problem_detail(page, problem),
            )
        } else if !self.settled(page) {
            (
                "尚未读取 · 点刷新后查询".into(),
                "尚未读取",
                "点击刷新读取此页；切换页面只显示已有状态。".into(),
            )
        } else if self.is_empty_result(page) {
            (
                "读取成功 · 0 项".into(),
                empty_title(page),
                empty_detail(page).into(),
            )
        } else {
            (
                format!("读取成功 · {count} 项"),
                page.title(),
                footer_note(page).into(),
            )
        };
        Description {
            status,
            heading,
            detail,
            retained_count,
        }
    }

    pub fn loading(&self, page: Page) -> bool {
        match page {
            Page::Wifi => self.wifi.loading,
            Page::Bluetooth => self.bluetooth.loading,
        }
    }

    pub fn settled(&self, page: Page) -> bool {
        match page {
            Page::Wifi => self.wifi.settled,
            Page::Bluetooth => self.bluetooth.settled,
        }
    }

    pub fn problem(&self, page: Page) -> Option<Problem> {
        match page {
            Page::Wifi => self.wifi.problem,
            Page::Bluetooth => self.bluetooth.problem,
        }
    }

    pub fn is_empty_result(&self, page: Page) -> bool {
        match page {
            Page::Wifi => self.wifi.is_empty_result(),
            Page::Bluetooth => self.bluetooth.is_empty_result(),
        }
    }

    pub fn row_count(&self, page: Page) -> usize {
        match page {
            Page::Wifi => self.wifi.items.len(),
            Page::Bluetooth => self.bluetooth.items.len(),
        }
    }

    pub fn clear(&mut self, page: Page) {
        self.next_generation = self.next_generation.wrapping_add(1).max(1);
        let generation = self.next_generation;
        match page {
            Page::Wifi => {
                self.wifi = PageState {
                    generation,
                    ..PageState::default()
                };
            }
            Page::Bluetooth => {
                self.bluetooth = PageState {
                    generation,
                    ..PageState::default()
                };
            }
        }
    }
}

fn apply_to<T>(
    state: &mut PageState<T>,
    generation: u64,
    apply: impl FnOnce(&mut PageState<T>) -> bool,
) -> bool {
    if generation != state.generation {
        return false;
    }
    if !state.awaiting_reply {
        return false;
    }
    if !apply(state) {
        return false;
    }
    state.loading = false;
    state.awaiting_reply = false;
    state.settled = true;
    state.started_at = None;
    true
}

fn poll_timeout_state<T>(state: &mut PageState<T>, now: Instant) -> Option<u64> {
    if !state.loading {
        return None;
    }
    let elapsed = now
        .checked_duration_since(state.started_at?)
        .unwrap_or_default();
    if elapsed < FETCH_TIMEOUT {
        return None;
    }
    let generation = state.generation;
    state.loading = false;
    state.problem = Some(Problem::TimedOut);
    state.settled = true;
    state.started_at = None;
    Some(generation)
}

/// Merge duplicate BSS rows by SSID, put connected first, then strongest
/// signal.  Hidden networks (empty SSID) are skipped, matching the reference.
pub fn normalize_wifi(mut items: Vec<WifiNetwork>) -> Vec<WifiNetwork> {
    let mut merged: Vec<WifiNetwork> = Vec::new();
    for mut network in items.drain(..) {
        if network.ssid.is_empty() {
            continue;
        }
        network.signal = network.signal.min(100);
        if let Some(existing) = merged.iter_mut().find(|n| n.ssid == network.ssid) {
            existing.connected |= network.connected;
            existing.signal = existing.signal.max(network.signal);
            existing.known |= network.known;
            existing.secured |= network.secured;
        } else {
            merged.push(network);
        }
    }
    merged.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| b.signal.cmp(&a.signal))
            .then_with(|| a.ssid.to_lowercase().cmp(&b.ssid.to_lowercase()))
    });
    merged.truncate(WIFI_LIMIT);
    merged
}

/// Names are display labels, not identities. Keep distinct same-name devices.
pub fn normalize_bluetooth(mut items: Vec<BtDevice>) -> Vec<BtDevice> {
    for device in &mut items {
        if device.name.is_empty() {
            device.name = "未命名设备".to_string();
        }
    }
    items.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| b.paired.cmp(&a.paired))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    items.truncate(BLUETOOTH_LIMIT);
    items
}

/// Numeric-code mapping shared by the reader and the tests.
pub fn classify_wlan_error(code: u32) -> Problem {
    match code {
        5 | 1244 | 1314 => Problem::Denied,
        170 => Problem::ScanBusy,
        1058 | 1060 | 1062 | 1722 => Problem::ServiceUnavailable,
        1168 => Problem::NoAdapter,
        2150899714 => Problem::Disabled,
        21 | 5023 => Problem::NotReady,
        121 | 258 | 1460 => Problem::TimedOut,
        other => Problem::Failed(other),
    }
}

pub fn classify_bluetooth_error(code: u32) -> Problem {
    match code {
        5 | 1244 | 1314 => Problem::Denied,
        21 | 5023 => Problem::NotReady,
        1058 | 1060 | 1062 | 1722 => Problem::ServiceUnavailable,
        121 | 258 | 1460 => Problem::TimedOut,
        // ERROR_NO_MORE_ITEMS is what BluetoothFindFirstRadio reports when no
        // radio is present, so it is an adapter absence, not a generic error.
        259 | 1168 => Problem::NoAdapter,
        other => Problem::Failed(other),
    }
}

/// Registration / event failures happen after an interface was already
/// enumerated, so they are not proof that no adapter exists.  Keep the raw
/// code visible (the user can retry with the next manual refresh); only an
/// explicit access denial gets the dedicated permission copy.
pub fn classify_scan_control_error(code: u32) -> Problem {
    match code {
        5 | 1244 | 1314 => Problem::Denied,
        other => Problem::ScanSetup(other),
    }
}

/// Settings destination appropriate to the failure, not just to the page.
pub fn settings_uri_for(page: Page, problem: Option<Problem>) -> &'static str {
    match (page, problem) {
        (Page::Wifi, Some(Problem::Denied)) => "ms-settings:privacy-location",
        (
            Page::Wifi,
            Some(
                Problem::NoAdapter
                | Problem::Disabled
                | Problem::ServiceUnavailable
                | Problem::NotReady,
            ),
        ) => "ms-settings:network-status",
        (Page::Wifi, _) => "ms-settings:network-wifi",
        (Page::Bluetooth, Some(Problem::Denied)) => "ms-settings:privacy-radios",
        (Page::Bluetooth, _) => "ms-settings:bluetooth",
    }
}

pub fn problem_title(problem: Problem) -> &'static str {
    match problem {
        Problem::Denied => "没有读取权限",
        Problem::NoAdapter => "未检测到适配器",
        Problem::Disabled => "无线功能已关闭",
        Problem::ServiceUnavailable => "无线服务不可用",
        Problem::NotReady => "适配器尚未就绪",
        Problem::ScanBusy => "已有扫描在进行中",
        Problem::ScanSetup(_) => "无法开始扫描",
        Problem::ScanFailed(_) => "扫描未完成",
        Problem::TimedOut => "读取超时",
        Problem::WorkerStopped => "读取线程已退出",
        Problem::Failed(_) => "读取失败",
    }
}

pub fn problem_detail(page: Page, problem: Problem) -> String {
    match problem {
        Problem::Denied => match page {
            Page::Wifi => "Windows 拒绝了无线网络列表读取。请检查位置权限或组织策略。".into(),
            Page::Bluetooth => "Windows 拒绝了蓝牙设备列表读取。请检查系统权限。".into(),
        },
        Problem::NoAdapter => match page {
            Page::Wifi => "系统没有枚举到可用的无线网卡。".into(),
            Page::Bluetooth => "系统没有枚举到本地经典蓝牙适配器。".into(),
        },
        Problem::Disabled => match page {
            Page::Wifi => "系统报告 Wi-Fi 软件或硬件无线电已关闭。".into(),
            Page::Bluetooth => "系统报告蓝牙适配器已禁用。".into(),
        },
        Problem::ServiceUnavailable => "Windows 无线服务未运行、已禁用或暂时不可访问。可稍后刷新。".into(),
        Problem::NotReady => "系统报告适配器尚未就绪。保留上次读取结果，可稍后刷新。".into(),
        Problem::ScanBusy => match page {
            Page::Wifi => {
                "上一次 Wi-Fi 扫描仍在进行。为避免把旧结果当作本次刷新，本次未读取列表；请稍后再刷新。"
                    .into()
            }
            Page::Bluetooth => "上一次蓝牙读取仍在进行，请稍后重试。".into(),
        },
        Problem::ScanSetup(code) => match page {
            Page::Wifi => format!(
                "无法订阅 Wi-Fi 扫描完成通知（错误 0x{code:08X}）。列表未刷新；请重试或打开 Windows 设置检查 WLAN 服务。"
            ),
            Page::Bluetooth => format!("无法开始蓝牙读取（错误 0x{code:08X}）。"),
        },
        Problem::ScanFailed(reason) => match page {
            Page::Wifi => format!(
                "Wi-Fi 扫描返回原因码 0x{reason:08X}。列表未更新；可再次刷新或打开 Windows 设置。"
            ),
            Page::Bluetooth => format!("蓝牙扫描返回原因码 0x{reason:08X}。"),
        },
        Problem::TimedOut => {
            "6 秒内没有收到系统回复。后台操作可能仍在等待，窗口可以继续使用或直接关闭。".into()
        }
        Problem::Failed(code) => format!("系统返回错误 0x{code:08X}。"),
        Problem::WorkerStopped => "列表未更新。关闭并重新打开面板即可重新启动读取线程。".into(),
    }
}

pub fn empty_title(page: Page) -> &'static str {
    match page {
        Page::Wifi => "没有可见的 Wi-Fi 网络",
        Page::Bluetooth => "没有已配对或已连接的设备",
    }
}

pub fn empty_detail(page: Page) -> &'static str {
    match page {
        Page::Wifi => "适配器当前没有返回扫描结果。可以打开 Windows 设置检查适配器和网络状态。",
        Page::Bluetooth => {
            "经典蓝牙列表为空。请先在 Windows 设置中配对设备；此面板不扫描未配对设备，也不包含 BLE。"
        }
    }
}

pub fn footer_note(page: Page) -> &'static str {
    match page {
        Page::Wifi => "点击刷新才扫描 Wi-Fi。切页只显示已有状态。",
        Page::Bluetooth => "经典蓝牙：只列出已配对/已连接设备，不含 BLE。不配对、不连接、不断开。",
    }
}

pub fn count_label(page: Page, count: usize) -> String {
    match page {
        Page::Wifi => format!("{count} 个网络"),
        Page::Bluetooth => format!("{count} 台设备"),
    }
}

pub fn signal_label(signal: u8) -> String {
    format!("{signal}%")
}

pub fn security_label(secured: bool) -> &'static str {
    if secured {
        "已加密"
    } else {
        "开放"
    }
}

pub fn connection_label(page: Page, connected: bool, paired: bool) -> &'static str {
    match page {
        Page::Wifi => {
            if connected {
                "已连接"
            } else {
                ""
            }
        }
        Page::Bluetooth => {
            if connected {
                "已连接"
            } else if paired {
                "已配对"
            } else {
                ""
            }
        }
    }
}

/// Offline checks used by `harbor_radio_panel::self_check`.  No system calls.
pub fn self_check() -> Result<(), String> {
    use std::time::{Duration, Instant};

    let start = Instant::now();
    let mut model = PanelModel::new(Page::Wifi);
    let first = model.begin_load_at(Page::Wifi, start);
    let second = model.begin_load_at(Page::Wifi, start);
    assert!(second.generation > first.generation);
    // Older reply must not land after a newer request.
    if model.apply(LoadResult {
        page: Page::Wifi,
        generation: first.generation,
        outcome: Outcome::Wifi(vec![WifiNetwork {
            ssid: "old".into(),
            signal: 10,
            secured: false,
            connected: false,
            known: false,
        }]),
    }) {
        return Err("stale Wi-Fi reply was applied".into());
    }
    if !model.apply(LoadResult {
        page: Page::Wifi,
        generation: second.generation,
        outcome: Outcome::Wifi(vec![WifiNetwork {
            ssid: "new".into(),
            signal: 60,
            secured: true,
            connected: true,
            known: true,
        }]),
    }) {
        return Err("current Wi-Fi reply was rejected".into());
    }
    if model.row_count(Page::Wifi) != 1 || model.wifi().items[0].ssid != "new" {
        return Err("Wi-Fi item was not applied".into());
    }
    // A duplicate reply after a normal result is ignored.
    if model.apply(LoadResult {
        page: Page::Wifi,
        generation: second.generation,
        outcome: Outcome::Wifi(Vec::new()),
    }) {
        return Err("duplicate Wi-Fi reply was applied".into());
    }
    if model.row_count(Page::Wifi) != 1 {
        return Err("duplicate Wi-Fi reply erased the list".into());
    }

    // Denied is not empty.
    let denied = model.begin_load_at(Page::Wifi, start);
    if !model.apply(LoadResult {
        page: Page::Wifi,
        generation: denied.generation,
        outcome: Outcome::Problem(classify_wlan_error(5)),
    }) {
        return Err("denied result was rejected".into());
    }
    if model.is_empty_result(Page::Wifi) || model.problem(Page::Wifi) != Some(Problem::Denied) {
        return Err("denied was shown as empty".into());
    }
    if settings_uri_for(Page::Wifi, model.problem(Page::Wifi)) != "ms-settings:privacy-location" {
        return Err("denied settings link is wrong".into());
    }

    // A genuine empty list is distinct from a failure.
    let empty = model.begin_load_at(Page::Wifi, start);
    if !model.apply(LoadResult {
        page: Page::Wifi,
        generation: empty.generation,
        outcome: Outcome::Wifi(Vec::new()),
    }) {
        return Err("empty result was rejected".into());
    }
    if !model.is_empty_result(Page::Wifi) || model.problem(Page::Wifi).is_some() {
        return Err("empty list was not recognized".into());
    }

    // Timeout, then a late reply for the same generation replaces the card.
    let slow = model.begin_load_at(Page::Bluetooth, start);
    let timed = model.poll_timeout(
        Page::Bluetooth,
        start + FETCH_TIMEOUT - Duration::from_millis(1),
    );
    if timed.is_some() {
        return Err("timeout fired before the deadline".into());
    }
    let timed = model.poll_timeout(Page::Bluetooth, start + FETCH_TIMEOUT);
    if timed != Some(slow.generation) || model.problem(Page::Bluetooth) != Some(Problem::TimedOut) {
        return Err("timeout was not recorded".into());
    }
    if !model.apply(LoadResult {
        page: Page::Bluetooth,
        generation: slow.generation,
        outcome: Outcome::Bluetooth(vec![BtDevice {
            name: "耳机".into(),
            connected: true,
            paired: true,
        }]),
    }) {
        return Err("late Bluetooth reply was rejected".into());
    }
    if model.problem(Page::Bluetooth).is_some() || model.row_count(Page::Bluetooth) != 1 {
        return Err("late Bluetooth reply did not replace the timeout".into());
    }

    // Ordering and de-duplication use fixtures, not a system list.
    let normalized = normalize_wifi(vec![
        WifiNetwork {
            ssid: "b".into(),
            signal: 40,
            secured: false,
            connected: false,
            known: false,
        },
        WifiNetwork {
            ssid: "a".into(),
            signal: 70,
            secured: true,
            connected: false,
            known: true,
        },
        WifiNetwork {
            ssid: "b".into(),
            signal: 88,
            secured: true,
            connected: true,
            known: true,
        },
        WifiNetwork {
            ssid: String::new(),
            signal: 99,
            secured: false,
            connected: false,
            known: false,
        },
    ]);
    if normalized.len() != 2
        || normalized[0].ssid != "b"
        || normalized[0].signal != 88
        || !normalized[0].connected
    {
        return Err("Wi-Fi normalization is wrong".into());
    }

    let bluetooth = normalize_bluetooth(vec![
        BtDevice {
            name: "键盘".into(),
            connected: false,
            paired: true,
        },
        BtDevice {
            name: "鼠标".into(),
            connected: true,
            paired: true,
        },
        BtDevice {
            name: "".into(),
            connected: false,
            paired: false,
        },
    ]);
    if bluetooth[0].name != "鼠标"
        || !bluetooth[0].connected
        || bluetooth[1].name != "键盘"
        || bluetooth[2].name != "未命名设备"
    {
        return Err("Bluetooth normalization is wrong".into());
    }

    if classify_wlan_error(1062) != Problem::ServiceUnavailable
        || classify_wlan_error(5023) != Problem::NotReady
        || classify_wlan_error(0x80342002) != Problem::Disabled
        || classify_wlan_error(1234) != Problem::Failed(1234)
        || classify_bluetooth_error(5) != Problem::Denied
    {
        return Err("error classification is wrong".into());
    }
    // Scan-wait mapping: completed(empty) is data, timeout and failure are
    // problems; no branch may turn an error into a successful empty list.
    if outcome_for_scan(ScanWait::Completed(Vec::new())) != Outcome::Wifi(Vec::new())
        || outcome_for_scan(ScanWait::TimedOut) != Outcome::Problem(Problem::TimedOut)
        || outcome_for_scan(ScanWait::Rejected(5)) != Outcome::Problem(Problem::Denied)
        || outcome_for_scan(ScanWait::Failed(3)) != Outcome::Problem(Problem::ScanFailed(3))
    {
        return Err("scan-wait mapping is wrong".into());
    }
    Ok(())
}
