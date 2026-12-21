//! 每个显式操作至多一个后台消费者；超时后继续等待同一个提供者。
use harbor_tray_bridge::{Identity, Operation, TrayIssue};
use std::{sync::mpsc::{self, Receiver, TryRecvError}, time::{Duration, Instant}};

#[derive(Default)]
pub(super) struct Pending {
    active: Option<(Receiver<Result<(), TrayIssue>>, Instant, Operation)>,
    timed_out: bool,
}
impl Pending {
    pub fn busy(&self) -> bool { self.active.is_some() }
    pub fn start(&mut self, identity: Identity, operation: Operation) -> Result<(), String> {
        if self.busy() { return Err("仍在等待上一次托盘操作。".into()); }
        let (tx, rx) = mpsc::channel();
        let desktop=unsafe { windows_sys::Win32::System::StationsAndDesktops::GetThreadDesktop(
            windows_sys::Win32::System::Threading::GetCurrentThreadId()) };
        std::thread::Builder::new().name("tray-native-action".into()).spawn(move || {
            if desktop==0 || unsafe { windows_sys::Win32::System::StationsAndDesktops::SetThreadDesktop(desktop) }==0 {
                let _=tx.send(Err(TrayIssue::Failed("无法将原生操作连接到调用方桌面。".into())));
                return;
            }
            let _ = tx.send(harbor_tray_bridge::operate(&identity, operation));
        }).map_err(|e| format!("无法启动托盘操作：{e}"))?;
        self.active = Some((rx, Instant::now(), operation));
        self.timed_out = false;
        Ok(())
    }
    pub fn poll(&mut self, now: Instant) -> Option<String> {
        let (rx, at, operation) = self.active.as_ref()?;
        let message = match rx.try_recv() {
            Ok(Ok(())) => match operation {
                Operation::Focus => "已聚焦选中的系统托盘项目。".to_owned(),
                Operation::ContextMenu => "Windows 已接受选中项目的原菜单请求。".to_owned(),
            },
            Ok(Err(e)) => e.to_string(),
            Err(TryRecvError::Disconnected) => "托盘操作线程已退出，请刷新后重试。".into(),
            Err(TryRecvError::Empty) => {
                if self.timed_out || now.saturating_duration_since(*at) < Duration::from_secs(4) { return None; }
                self.timed_out = true;
                return Some("原生托盘操作超时，仍在等待 Windows。".into());
            }
        };
        self.active = None;
        Some(message)
    }
}
