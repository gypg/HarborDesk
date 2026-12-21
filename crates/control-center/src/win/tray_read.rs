//! One worker, and a separate last-successful snapshot. A failed fetch is not a new empty list.
use harbor_tray_bridge::TrayIssue;
use harbor_tray_bridge::{Identity, TrayItem};
use std::{
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};
type Reply = Result<Vec<String>, TrayIssue>;
#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Reading,
    Late,
    Ready,
    Error(TrayIssue),
}
#[derive(Default)]
pub(super) struct TrayRead {
    pending: Option<(Receiver<Reply>, Instant)>,
    phase: Phase,
    last_good: Option<Vec<String>>,
    identities: Vec<TrayItem>,
    native_pending: Option<(Receiver<Result<Vec<TrayItem>, TrayIssue>>, Instant)>,
}
pub(super) struct Description {
    pub status: String,
    pub heading: &'static str,
    pub detail: String,
}
impl TrayRead {
    pub fn busy(&self) -> bool {
        self.pending.is_some() || self.native_pending.is_some()
    }
    pub fn identity(&self, name: &str, ordinal: usize) -> Option<Identity> {
        if !matches!(self.phase, Phase::Ready) { return None; }
        self.identities.iter()
            .filter(|item| crate::model::display_name(&item.name, 256).trim() == name)
            .nth(ordinal.checked_sub(1)?)?.identity.clone()
    }
    pub fn start_native(&mut self) -> Result<(), String> {
        if self.busy() { return Ok(()); }
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new().name("tray-identities".into())
            .spawn(move || { let _ = tx.send(harbor_tray_bridge::read_items()); })
            .map_err(|e| format!("无法启动托盘身份读取：{e}"))?;
        self.native_pending = Some((rx, Instant::now()));
        self.phase = Phase::Reading;
        Ok(())
    }
    pub fn finish_native(&mut self, reply: Result<Vec<TrayItem>, TrayIssue>) {
        self.native_pending = None;
        match reply {
            Ok(items) => {
                self.finish(Ok(items.iter().map(|i| i.name.clone()).collect()));
                if matches!(self.phase, Phase::Ready) { self.identities = items; }
            }
            Err(e) => self.finish(Err(e)),
        }
    }
    pub fn stale_detail(&self) -> Option<&str> {
        if self.items().is_empty() {
            return None;
        }
        match &self.phase {
            Phase::Error(TrayIssue::Unavailable(e) | TrayIssue::Failed(e)) => Some(e),
            Phase::Late => Some("Windows 尚未响应。你可以先浏览上次的列表。"),
            _ => None,
        }
    }
    pub fn items(&self) -> &[String] {
        self.last_good.as_deref().unwrap_or(&[])
    }
    pub fn describe(&self) -> Description {
        let n = self.items().len();
        let stale = self
            .last_good
            .as_ref()
            .map(|_| format!(" · 保留上次 {n} 项"))
            .unwrap_or_default();
        let (status, heading, detail) = match &self.phase {
            Phase::Idle => (
                "尚未读取".into(),
                "查看通知区域",
                "点下方「刷新列表」读取 Windows 提供的项目名称。".into(),
            ),
            Phase::Reading => (
                format!("正在刷新{stale}"),
                "正在读取通知区域",
                "可以切换页面，读取会在后台继续。".into(),
            ),
            Phase::Late => (
                format!("读取超时{stale}"),
                "Windows 尚未响应",
                "仍在等待本次读取。你也可以直接打开系统托盘。".into(),
            ),
            Phase::Ready if n == 0 => (
                "已读取 · 0 项".into(),
                "没有可列出的项目",
                "Windows 已响应，本次没有返回项目。".into(),
            ),
            Phase::Ready => (
                format!("已读取 · {n} 项"),
                "通知区域",
                "在列表中选择名称；实际图标和应用菜单在系统托盘中。".into(),
            ),
            Phase::Error(TrayIssue::Unavailable(e)) => (
                format!("系统未提供列表{stale}"),
                "此托盘未公开列表",
                e.clone(),
            ),
            Phase::Error(TrayIssue::Failed(e)) => {
                (format!("刷新失败{stale}"), "未能完成读取", e.clone())
            }
        };
        Description {
            status,
            heading,
            detail,
        }
    }
    pub fn start(&mut self, read: impl FnOnce() -> Reply + Send + 'static) -> Result<(), String> {
        if self.busy() {
            return Ok(());
        }
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("tray-accessibility".into())
            .spawn(move || {
                let _ = tx.send(read());
            })
            .map_err(|e| format!("无法启动托盘读取：{e}"))?;
        self.pending = Some((rx, Instant::now()));
        self.phase = Phase::Reading;
        Ok(())
    }
    pub fn finish(&mut self, result: Reply) {
        self.pending = None;
        self.native_pending = None;
        self.identities.clear();
        match result {
            Ok(input) => {
                let had_entries = !input.is_empty();
                let rows: Vec<_> = input
                    .iter()
                    .map(|s| crate::model::display_name(s, 256).trim().to_owned())
                    .filter(|s| !s.is_empty())
                    .take(64)
                    .collect();
                if rows.is_empty() && had_entries {
                    self.phase = Phase::Error(TrayIssue::Unavailable(
                        "项目存在，但 Windows 没有给出可显示的名称。".into(),
                    ));
                } else {
                    self.last_good = Some(rows);
                    self.phase = Phase::Ready;
                }
            }
            Err(e) => self.phase = Phase::Error(e),
        }
    }
    pub fn poll(&mut self, now: Instant) -> bool {
        if let Some((rx, at)) = &self.native_pending {
            match rx.try_recv() {
                Ok(reply) => self.finish_native(reply),
                Err(TryRecvError::Disconnected) => self.finish_native(Err(TrayIssue::Failed(
                    "身份读取线程已退出，可重新刷新。".into()))),
                Err(TryRecvError::Empty) => {
                    if matches!(self.phase, Phase::Late)
                        || now.saturating_duration_since(*at) < Duration::from_secs(4) {
                        return false;
                    }
                    self.phase = Phase::Late;
                }
            }
            return true;
        }
        let Some((rx, at)) = &self.pending else {
            return false;
        };
        match rx.try_recv() {
            Ok(r) => self.finish(r),
            Err(TryRecvError::Disconnected) => self.finish(Err(TrayIssue::Failed(
                "读取线程已退出，可重新刷新。".into(),
            ))),
            Err(TryRecvError::Empty) => {
                if matches!(self.phase, Phase::Late)
                    || now.saturating_duration_since(*at) < Duration::from_secs(4)
                {
                    return false;
                }
                self.phase = Phase::Late;
            }
        }
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timeout_is_not_empty_and_a_stuck_provider_is_not_started_twice() {
        let (release, gate) = mpsc::channel();
        let mut t = TrayRead::default();
        t.start(move || {
            gate.recv().unwrap();
            Ok(vec!["测试按钮".into()])
        })
        .unwrap();
        assert!(t.poll(Instant::now() + Duration::from_secs(5)));
        assert_eq!(t.describe().status, "读取超时");
        assert!(t.busy());
        t.start(|| panic!("second provider after timeout")).unwrap();
        release.send(()).unwrap();
        let until = Instant::now() + Duration::from_secs(2);
        while t.busy() && Instant::now() < until {
            t.poll(Instant::now());
            std::thread::yield_now();
        }
        assert!(!t.busy());
        assert_eq!(t.items(), ["测试按钮"]);
        assert_eq!(t.describe().status, "已读取 · 1 项");
    }
    #[test]
    fn refresh_keeps_last_snapshot_while_waiting_and_after_error() {
        let mut t = TrayRead::default();
        t.finish(Ok(vec!["上次项目".into()]));
        let (allow, rx) = mpsc::channel::<()>();
        t.start(move || {
            rx.recv().unwrap();
            Err(TrayIssue::Failed("测试错误".into()))
        })
        .unwrap();
        assert_eq!(t.items(), ["上次项目"]);
        assert!(t.describe().status.contains("保留上次 1 项"));
        t.start(|| panic!("duplicate read")).unwrap();
        assert!(t.poll(Instant::now() + Duration::from_secs(5)));
        assert!(t.busy());
        assert_eq!(t.describe().heading, "Windows 尚未响应");
        assert!(!t.poll(Instant::now() + Duration::from_secs(6)));
        allow.send(()).unwrap();
        let until = Instant::now() + Duration::from_secs(2);
        while t.busy() && Instant::now() < until {
            t.poll(Instant::now());
            std::thread::yield_now();
        }
        assert!(!t.busy());
        assert_eq!(t.items(), ["上次项目"]);
        assert_eq!(t.describe().status, "刷新失败 · 保留上次 1 项");
    }
    #[test]
    fn successful_empty_replaces_even_a_stale_snapshot() {
        let mut t = TrayRead::default();
        assert_eq!(t.describe().status, "尚未读取");
        t.finish(Ok(vec!["音频".into()]));
        t.finish(Err(TrayIssue::Unavailable("系统接口不存在".into())));
        assert_eq!(t.items(), ["音频"]);
        assert!(t.describe().status.starts_with("系统未提供列表"));
        t.finish(Ok(vec![]));
        assert!(t.items().is_empty());
        assert_eq!(t.describe().status, "已读取 · 0 项");
    }
    #[test]
    fn unlabelled_is_not_empty_and_duplicates_keep_their_order() {
        let mut t = TrayRead::default();
        t.finish(Ok(vec!["  音量\r\n".into(), "音量".into()]));
        t.finish(Ok(vec!["\u{202e} \t".into()]));
        assert_eq!(t.items(), ["音量", "音量"]);
        assert_eq!(t.describe().heading, "此托盘未公开列表");
        t.finish(Ok((0..128).map(|i| format!("item-{i}")).collect()));
        assert_eq!(t.items().len(), 64);
        assert_eq!(t.items()[63], "item-63");
    }
    #[test]
    fn tray_names_keep_up_to_256_unicode_scalars_including_surrogate_pairs() {
        let raw = format!("{}suffix", "🎵".repeat(260));
        let expected = "🎵".repeat(256);
        let mut t = TrayRead::default();
        t.finish(Ok(vec![raw]));
        assert_eq!(t.items(), [expected]);
    }
}
