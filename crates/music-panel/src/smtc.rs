//! The OS gets the active file's name, never its full path or the selected row.
//! SMTC wakes the GUI by posting an empty message; the sender does not supply a command.
use crate::{AudioTransport, MusicQueue};
use harbor_music_playback::PlaybackStatus as Player;
use harbor_music_transport::{
    ButtonAvailability, PlaybackStatus as System, TrackInfo, TransportAction as Action,
    TransportError, WindowsTransport,
};
use std::sync::Arc;
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub(super) const WAKE: u32 = WM_APP + 0x35;

#[derive(Default)]
pub(super) struct MediaControls {
    session: Option<WindowsTransport>,
    failed_generation: Option<u64>,
    warning: Option<String>,
}

impl MediaControls {
    pub fn warning(&self) -> Option<&str> {
        self.warning.as_deref()
    }

    fn failed(&mut self, generation: u64, error: TransportError) {
        self.session.take();
        self.failed_generation = Some(generation);
        self.warning = Some(format!("系统媒体控制不可用：{error}"));
    }

    pub fn sync<P: AudioTransport>(&mut self, hwnd: isize, queue: &MusicQueue<P>) {
        let generation = queue.playback_generation();
        let Some(track) = queue
            .active_id()
            .and_then(|id| queue.tracks().iter().find(|t| t.id() == id))
        else {
            *self = Self::default();
            return;
        };
        if self.failed_generation == Some(generation) {
            return;
        }
        let status = queue.playback_status();
        // An idle panel, imports, or a file that never decodes should not take a media session.
        if self.session.is_none() && !matches!(status, Player::Playing | Player::Paused) {
            return;
        }
        let (state, buttons) = publication(status, queue.tracks().len());
        let result = (|| {
            let info = TrackInfo::new(track.title(), None, None)?;
            let session = match &mut self.session {
                Some(session) => session,
                slot @ None => slot.insert(WindowsTransport::for_window(
                    hwnd,
                    Some(Arc::new(move || {
                        unsafe { PostMessageW(hwnd, WAKE, 0, 0) };
                    })),
                )?),
            };
            session.publish_playback(info, state, buttons)
        })();
        match result {
            Ok(()) => {
                self.warning = None;
                self.failed_generation = None;
            }
            Err(error) => self.failed(generation, error),
        }
    }

    pub fn dispatch_one<P: AudioTransport>(&mut self, queue: &mut MusicQueue<P>) -> bool {
        let Some(session) = self.session.as_mut() else {
            return false;
        };
        let action = match session.poll_action() {
            Ok(Some(action)) => action,
            Ok(None) => return false,
            Err(e) => {
                self.failed(queue.playback_generation(), e);
                return true;
            }
        };
        let result = match (action, queue.playback_status()) {
            (Action::Play, Player::Paused) | (Action::Pause, Player::Playing) => {
                queue.toggle_pause()
            }
            (Action::Next, _) => queue.navigate_playing(true),
            (Action::Previous, _) => queue.navigate_playing(false),
            (Action::Stop, _) => {
                queue.close();
                queue.show_error("已停止播放。");
                Ok(())
            }
            _ => Ok(()),
        };
        if let Err(e) = result {
            queue.show_error(e);
        }
        true
    }
}

fn publication(status: Player, count: usize) -> (System, ButtonAvailability) {
    let state = match status {
        Player::Playing => System::Playing,
        Player::Paused => System::Paused,
        _ => System::Stopped,
    };
    (
        state,
        ButtonAvailability {
            play: status == Player::Paused,
            pause: status == Player::Playing,
            next: count > 1,
            previous: count > 1,
            stop: true,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn commands_follow_actual_playback_and_queue_size() {
        let (state, buttons) = publication(Player::Paused, 1);
        assert_eq!(state, System::Paused);
        assert!(
            buttons.play && buttons.stop && !buttons.pause && !buttons.next && !buttons.previous
        );
        let (state, buttons) = publication(Player::Playing, 2);
        assert_eq!(state, System::Playing);
        assert!(!buttons.play && buttons.pause && buttons.next && buttons.previous);
        let (_, buttons) = publication(Player::Loading, 2);
        assert!(!buttons.play && !buttons.pause);
    }
}
