use harbor_radio_panel::model::{LoadResult, Page, PanelModel, Request};
use std::time::Instant;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Tab {
    Home,
    Wifi,
    Bluetooth,
    Tray,
}
impl Tab {
    pub(crate) fn radio(self) -> Option<Page> {
        match self {
            Self::Wifi => Some(Page::Wifi),
            Self::Bluetooth => Some(Page::Bluetooth),
            _ => None,
        }
    }
}
pub(crate) struct Center {
    pub tab: Tab,
    pub radio: PanelModel,
}
pub(crate) struct View {
    pub title: &'static str,
    pub summary: String,
    pub body: String,
}
impl Center {
    pub fn new() -> Self {
        Self {
            tab: Tab::Home,
            radio: PanelModel::new(Page::Wifi),
        }
    }
    pub fn refresh(&mut self, now: Instant) -> Option<Request> {
        let p = self.tab.radio()?;
        (!self.radio.loading(p)).then(|| self.radio.begin_load_at(p, now))
    }
    pub fn apply(&mut self, result: LoadResult) -> bool {
        self.radio.apply(result)
    }
    fn status(&self, p: Page) -> String {
        self.radio.describe(p).status
    }
    pub fn view(&self) -> View {
        match self.tab {
            Tab::Home => View {
                title: "控制中心", summary: "在这里查看网络和设备，或转到 Windows 原生托盘。".into(),
                body: format!("Wi-Fi\r\n{}\r\n\r\n经典蓝牙\r\n{}\r\n\r\n系统托盘\r\n图标与右键菜单由 Windows 管理。", self.status(Page::Wifi),self.status(Page::Bluetooth)),
            },
            Tab::Tray => View {
                title:"系统托盘", summary:"按需读取可访问的名称，操作与原有菜单交给 Windows。".into(),
                body:"点击「聚焦托盘」或按 Win+B 可进入通知区域。用方向键选择图标；Enter 打开，Shift+F10 显示该应用支持的菜单。".into(),
            },
            tab => {
                let p = tab.radio().expect("radio tab");
                let state=self.radio.describe(p);
                let rows:Vec<_>=match p {
                        Page::Wifi=>self.radio.wifi().items.iter().map(|n|format!("{}  ·  {}%  ·  {}{}",name(&n.ssid),n.signal,if n.secured{"加密"}else{"开放"},if n.connected{"  ·  已连接"}else{""})).collect(),
                        Page::Bluetooth=>self.radio.bluetooth().items.iter().map(|d|format!("{}  ·  {}",name(&d.name),if d.connected{"已连接"}else if d.paired{"已配对"}else{"可见"})).collect(),
                    };
                let body = if rows.is_empty() {
                    format!("{}\r\n{}", state.heading, state.detail)
                } else if state.retained_count.is_some() {
                    format!("{}\r\n\r\n上次成功读取：\r\n{}", state.detail, rows.join("\r\n"))
                } else { rows.join("\r\n") };
                View {title:if p==Page::Wifi {"Wi-Fi 网络"}else{"经典蓝牙设备"},summary:state.status,body}
            }
        }
    }
}
pub(crate) fn name(raw: &str) -> String {
    display_name(raw, 120)
}
/// Radio labels keep their 120-character provider budget; MSAA tray names allow 256.
pub(crate) fn display_name(raw: &str, max_chars: usize) -> String {
    raw.chars()
        .map(|c| {
            if c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}') {
                ' '
            } else {
                c
            }
        })
        .take(max_chars)
        .collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    use harbor_radio_panel::model::{BtDevice, Outcome, Problem, FETCH_TIMEOUT};
    #[test]
    fn failed_refresh_keeps_the_successful_rows_visible_and_marks_them_as_old() {
        let mut c = Center::new();
        c.tab = Tab::Bluetooth;
        let request = c.refresh(Instant::now()).unwrap();
        c.apply(LoadResult {
            page: request.page,
            generation: request.generation,
            outcome: Outcome::Bluetooth(vec![BtDevice {
                name: "测试耳机".into(),
                connected: false,
                paired: true,
            }]),
        });
        let next = c.refresh(Instant::now()).unwrap();
        c.apply(LoadResult {
            page: next.page,
            generation: next.generation,
            outcome: Outcome::Problem(Problem::Denied),
        });
        let v = c.view();
        assert!(v.summary.contains("没有读取权限") && v.summary.contains("保留上次 1 项"));
        assert!(v.body.contains("上次成功读取") && v.body.contains("测试耳机"));
    }
    #[test]
    fn display_name_limits_unicode_scalars_and_removes_controls_and_bidi_overrides() {
        let source = format!("{}\u{202e}hidden\r\n", "🎵".repeat(260));
        let got = display_name(&source, 256);
        assert_eq!(got.chars().count(), 256);
        assert_eq!(got, "🎵".repeat(256));
        assert_eq!(name("line\nname\u{2066}x\u{2069}"), "line name x ");
    }
    #[test]
    fn browsing_tabs_is_read_free_and_only_radio_pages_have_refresh() {
        let mut c = Center::new();
        for tab in [Tab::Home, Tab::Wifi, Tab::Bluetooth, Tab::Tray] {
            c.tab = tab;
            let _ = c.view();
            assert!(!c.radio.any_loading());
            assert!(!c.radio.settled(Page::Wifi));
            assert!(!c.radio.settled(Page::Bluetooth));
        }
        assert!(c.refresh(Instant::now()).is_none());
    }
    #[test]
    fn results_are_page_scoped_and_timeouts_do_not_look_empty() {
        let now = Instant::now();
        let mut c = Center::new();
        c.tab = Tab::Wifi;
        let w = c.refresh(now).unwrap();
        assert!(c.refresh(now).is_none());
        c.tab = Tab::Bluetooth;
        let b = c.refresh(now).unwrap();
        assert!(c.apply(LoadResult {
            page: b.page,
            generation: b.generation,
            outcome: Outcome::Bluetooth(vec![BtDevice {
                name: "Test\r\n音箱".into(),
                connected: true,
                paired: true
            }])
        }));
        assert!(c.view().body.contains("Test  音箱  ·  已连接"));
        assert_eq!(
            c.radio.poll_timeout(w.page, now + FETCH_TIMEOUT),
            Some(w.generation)
        );
        c.tab = Tab::Wifi;
        assert_eq!(c.view().summary, "读取超时");
        let next = c.refresh(now + FETCH_TIMEOUT).unwrap();
        assert!(!c.apply(LoadResult {
            page: w.page,
            generation: w.generation,
            outcome: Outcome::Wifi(vec![])
        }));
        assert!(c.apply(LoadResult {
            page: next.page,
            generation: next.generation,
            outcome: Outcome::Problem(Problem::Denied)
        }));
        assert_eq!(c.view().summary, "没有读取权限");
    }
}
