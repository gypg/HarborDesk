use super::modern_menu::{self, Entry, Icon};
use super::{tr, with, HWND, POINT};
use crate::running_apps::{AppWindow, WindowTarget};
use harbor_app_preferences::Language;

pub(super) const CHOOSE: u32 = 226;
const PREVIOUS: u32 = 1;
const NEXT: u32 = 2;
const FIRST: u32 = 10;
const PAGE: usize = 6;

pub(super) struct WindowList {
    language: Language,
    windows: Vec<AppWindow>,
}

impl WindowList {
    pub(super) fn capture(slot: usize) -> Option<Self> {
        with(|ui| {
            let (_, windows) = ui.scene.preview(slot)?;
            (windows.len() > 1).then(|| Self {
                language: ui.prefs.language,
                windows: windows.to_vec(),
            })
        })?
    }

    fn label(&self) -> String {
        let title = tr(self.language, "选择窗口", "選擇視窗", "Choose window");
        format!("{title} ({})", self.windows.len())
    }

    pub(super) fn entry(&self) -> Entry {
        Entry::action(CHOOSE, self.label(), Icon::Layers)
    }

    pub(super) unsafe fn select(&self, owner: HWND, anchor: POINT) -> Option<WindowTarget> {
        let mut page = 0;
        let pages = self.windows.len().div_ceil(PAGE);
        loop {
            let mut entries = vec![Entry::Header(format!(
                "{} · {}/{pages}",
                self.label(),
                page + 1
            ))];
            let start = page * PAGE;
            for (index, window) in self.windows.iter().enumerate().skip(start).take(PAGE) {
                let state = if window.minimized {
                    tr(self.language, "已最小化 · ", "已最小化 · ", "Minimized · ")
                } else {
                    ""
                };
                let title = window
                    .title
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                let label = format!("{}. {state}{title}", index + 1);
                entries.push(Entry::action(FIRST + index as u32, label, Icon::Open));
            }
            if page > 0 {
                let label = tr(self.language, "上一页", "上一頁", "Previous page");
                entries.push(Entry::action(PREVIOUS, label, Icon::Layers));
            }
            if page + 1 < pages {
                let label = tr(self.language, "下一页", "下一頁", "Next page");
                entries.push(Entry::action(NEXT, label, Icon::Layers));
            }
            match modern_menu::show_with_pages(owner, anchor, entries, Some([PREVIOUS, NEXT])) {
                PREVIOUS if page > 0 => page -= 1,
                NEXT if page + 1 < pages => page += 1,
                command => {
                    let index = command.checked_sub(FIRST)? as usize;
                    let target = self.windows.get(index)?.target;
                    return target.is_current().then_some(target);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::preview_qa::{isolated_desktop, test_windows};
    use windows_sys::Win32::UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*};

    #[test]
    fn same_title_menu_targets_each_handle_and_rejects_a_closed_window() {
        isolated_desktop(|| unsafe {
            let handles = test_windows(PAGE + 1);
            let owner = handles[0];
            let windows = handles
                .iter()
                .map(|handle| AppWindow {
                    target: WindowTarget::capture(*handle).unwrap(),
                    program: "example.exe".into(),
                    title: "Same title".into(),
                    minimized: false,
                })
                .collect();
            let mut list = WindowList {
                language: Language::SimplifiedChinese,
                windows,
            };
            let choose = |list: &WindowList, keys: &[u16]| {
                for key in keys {
                    assert_ne!(PostMessageW(owner, WM_KEYDOWN, *key as usize, 0), 0);
                }
                list.select(owner, POINT { x: 40, y: 40 })
            };
            assert_eq!(list.label(), "选择窗口 (7)");
            let second = [VK_DOWN, VK_DOWN, VK_RETURN];
            assert_eq!(choose(&list, &second).unwrap().hwnd, handles[1]);
            list.language = Language::TraditionalChinese;
            assert_eq!(list.label(), "選擇視窗 (7)");
            assert_eq!(
                choose(&list, &[VK_NEXT, VK_DOWN, VK_RETURN]).unwrap().hwnd,
                handles[PAGE]
            );
            list.language = Language::English;
            assert_eq!(list.label(), "Choose window (7)");
            DestroyWindow(handles[1]);
            assert_eq!(choose(&list, &second), None);
            assert_eq!(choose(&list, &[VK_ESCAPE]), None);
            for handle in handles.into_iter().filter(|handle| IsWindow(*handle) != 0) {
                DestroyWindow(handle);
            }
        });
    }
}
