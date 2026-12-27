use super::*;
use harbor_activity_island::{player_program, MusicAction, PlayerControls, SystemMediaObserver};

#[derive(Default)]
pub(super) struct Playback {
    observer: Option<SystemMediaObserver>,
    bound: Vec<(WindowTarget, PlayerControls)>,
}

fn unique_window(windows: &[AppWindow], program: &str) -> Option<WindowTarget> {
    let mut matches = windows
        .iter()
        .filter(|window| player_program(&window.program) == Some(program));
    let target = matches.next()?.target;
    matches.next().is_none().then_some(target)
}

impl Playback {
    pub(super) fn update(&mut self, all: &[AppWindow], visible: &[AppWindow]) -> bool {
        let mut next = Vec::new();
        if visible
            .iter()
            .any(|window| player_program(&window.program).is_some())
        {
            if self.observer.is_none() {
                self.observer = SystemMediaObserver::start();
            }
            if let Some(observer) = &self.observer {
                for controls in observer.preview_players() {
                    if let Some(target) = unique_window(all, controls.program) {
                        if visible.iter().any(|window| window.target == target) {
                            next.push((target, controls));
                        }
                    }
                }
            }
        }
        if self.bound == next {
            return false;
        }
        self.bound = next;
        true
    }

    pub(super) fn row(&self, target: WindowTarget, card: WinRect, scale: f32) -> Option<Row> {
        let (_, controls) = self.bound.iter().find(|(current, _)| *current == target)?;
        let height = (31.0 * scale).round() as i32;
        if card.bottom - card.top < (105.0 * scale) as i32 {
            return None;
        }
        Some(Row {
            target,
            controls: *controls,
            card,
            height,
        })
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        if let Some(observer) = self.observer.take() {
            let _ = std::thread::Builder::new()
                .name("harbor-preview-media-stop".into())
                .spawn(move || drop(observer));
        }
    }
}

pub(super) struct Row {
    target: WindowTarget,
    controls: PlayerControls,
    card: WinRect,
    pub height: i32,
}

impl Row {
    pub fn buttons(&self) -> impl Iterator<Item = (Hit, WinRect)> + '_ {
        let count = self.controls.actions.iter().flatten().count() as i32;
        let width = (self.card.right - self.card.left).min(self.height * 4) / count.max(1);
        let start = self.card.left + (self.card.right - self.card.left - width * count) / 2;
        self.controls
            .actions
            .iter()
            .flatten()
            .enumerate()
            .map(move |(index, action)| {
                let left = start + index as i32 * width;
                let bottom = self.card.bottom - 2;
                let bounds = WinRect {
                    left,
                    top: bottom - self.height,
                    right: left + width,
                    bottom,
                };
                (
                    Hit::Media(self.target, self.controls.target, *action),
                    bounds,
                )
            })
    }
}

pub(super) fn perform(target: WindowTarget, ticket: u64, action: MusicAction) {
    let Some((observer, controls)) = STATE.with(|cell| {
        let state = cell.borrow();
        let playback = &state.gallery.as_ref()?.playback;
        let (_, controls) = playback
            .bound
            .iter()
            .find(|(window, controls)| *window == target && controls.target == ticket)?;
        Some((playback.observer.clone()?, *controls))
    }) else {
        return;
    };
    if target.is_current()
        && unique_window(&running_apps::overview_windows(), controls.program) == Some(target)
    {
        observer.preview_control(controls, action);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_window_requires_one_matching_executable_even_after_overview_filtering() {
        let window = |hwnd, program: &str| AppWindow {
            target: WindowTarget { hwnd, pid: 89 },
            title: "Spotify".into(),
            program: program.into(),
            minimized: false,
        };
        let first = window(1, "spotify.exe");
        let browser = window(2, "msedge.exe");
        assert_eq!(unique_window(&[browser.clone()], "spotify"), None);
        assert_eq!(
            unique_window(&[browser, first.clone()], "spotify"),
            Some(first.target)
        );
        assert_eq!(
            unique_window(&[first, window(3, "Spotify.exe")], "spotify"),
            None
        );
    }

    #[test]
    fn player_rows_share_hit_regions_and_drop_stale_clicks_on_track_change() {
        use crate::window::preview_qa::{isolated_desktop, test_windows};
        isolated_desktop(|| unsafe {
            let handle = test_windows(1)[0];
            let target = WindowTarget::capture(handle).unwrap();
            for classic in [false, true] {
                for scale in [1.0, 1.25, 1.5] {
                    let anchor =
                        super::super::tests::fixture(Edge::Bottom, scale, classic, 1440, 900);
                    present(0, anchor, super::super::tests::source(&[handle]), false);
                    let hwnd = STATE.with(|cell| cell.borrow().hwnd);
                    let point = STATE.with(|cell| {
                        let mut state = cell.borrow_mut();
                        let gallery = state.gallery.as_mut().unwrap();
                        gallery.playback.bound = vec![(
                            target,
                            PlayerControls {
                                program: "spotify",
                                target: 42,
                                actions: [None, Some(MusicAction::Pause), Some(MusicAction::Next)],
                            },
                        )];
                        let card = gallery.layout.cards[0];
                        let row = gallery.playback.row(target, card, scale).unwrap();
                        let buttons: Vec<_> = row.buttons().collect();
                        assert_eq!(buttons.len(), 2);
                        let mut point = 0;
                        for (hit, area) in buttons {
                            point = (((area.top + area.bottom) / 2) << 16
                                | (area.left + area.right) / 2)
                                as isize;
                            assert_eq!(gallery.hit(point), Some(hit));
                        }
                        point
                    });
                    InvalidateRect(hwnd, null(), 0);
                    UpdateWindow(hwnd);
                    accessibility::changed(hwnd);
                    super::super::tests::reader::check_player_buttons(hwnd);
                    SendMessageW(hwnd, WM_LBUTTONDOWN, 0, point);
                    STATE.with(|cell| {
                        let mut state = cell.borrow_mut();
                        assert!(state.renderer.is_some());
                        let gallery = state.gallery.as_mut().unwrap();
                        assert_eq!(
                            gallery.pressed,
                            Some(Hit::Media(target, 42, MusicAction::Next))
                        );
                        gallery.playback.bound[0].1.target = 43;
                        assert!(gallery.release(point).is_none());
                    });
                    ReleaseCapture();
                    hide();
                }
            }
            destroy();
            DestroyWindow(handle);
        });
    }
}
