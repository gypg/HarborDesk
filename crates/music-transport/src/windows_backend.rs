#[cfg(windows)]
use crate::wake::{ActionSink, WakeGate};
use crate::{
    ButtonAvailability, PlaybackStatus, TransportAction, TransportBackend, TransportError,
    TransportSnapshot, WakeCallback,
};

#[cfg(windows)]
mod imp {
    use super::*;
    use std::{
        sync::mpsc::{self, Receiver, Sender, SyncSender, TryRecvError},
        thread::{self, JoinHandle},
    };
    use windows::{
        core::HSTRING,
        Foundation::TypedEventHandler,
        Media::Playback::{MediaPlayer, MediaPlayerAudioCategory},
        Media::{
            MediaPlaybackStatus as WinPlaybackStatus, MediaPlaybackType,
            SystemMediaTransportControls, SystemMediaTransportControlsButton,
            SystemMediaTransportControlsButtonPressedEventArgs,
        },
        Win32::{
            Foundation::HWND,
            System::WinRT::{
                ISystemMediaTransportControlsInterop, RoInitialize, RoUninitialize,
                RO_INIT_MULTITHREADED,
            },
        },
    };

    enum Command {
        Apply(TransportSnapshot, SyncSender<Result<(), String>>),
        Shutdown(SyncSender<Result<(), String>>),
    }

    /// Windows Runtime SMTC driver. WinRT objects and event tokens live on one
    /// dedicated MTA worker; callers only exchange owned snapshots and actions.
    pub struct WindowsBackend {
        commands: Option<Sender<Command>>,
        actions: Receiver<TransportAction>,
        wake_gate: WakeGate,
        worker: Option<JoinHandle<()>>,
    }

    impl WindowsBackend {
        pub fn new() -> Result<Self, TransportError> {
            Self::new_with_waker(None)
        }

        pub fn new_with_waker(waker: Option<WakeCallback>) -> Result<Self, TransportError> {
            Self::start(waker, None)
        }

        /// Acquire the classic desktop session on the owner thread, before
        /// waiting for the worker. The returned WinRT controls are agile.
        pub fn for_window(
            hwnd: isize,
            waker: Option<WakeCallback>,
        ) -> Result<Self, TransportError> {
            let _apartment = WinRtApartment::new()?;
            let interop = windows::core::factory::<
                SystemMediaTransportControls,
                ISystemMediaTransportControlsInterop,
            >()
            .map_err(|e| hresult_error("obtain desktop media interop", e))?;
            let controls = unsafe { interop.GetForWindow(HWND(hwnd as *mut _)) }
                .map_err(|e| hresult_error("obtain music window media session", e))?;
            Self::start(waker, Some(controls))
        }

        fn start(
            waker: Option<WakeCallback>,
            window_controls: Option<SystemMediaTransportControls>,
        ) -> Result<Self, TransportError> {
            let (commands, command_rx) = mpsc::channel();
            let (action_sink, actions, wake_gate) = ActionSink::channel(waker);
            let session_wake_gate = wake_gate.clone();
            let (ready_tx, ready_rx) = mpsc::sync_channel(1);
            let worker = thread::Builder::new()
                .name("harbordesk-smtc-session".into())
                .spawn(move || {
                    let session =
                        match NativeSession::new(action_sink, session_wake_gate, window_controls) {
                            Ok(session) => {
                                let _ = ready_tx.send(Ok(()));
                                session
                            }
                            Err(error) => {
                                let _ = ready_tx.send(Err(error.0));
                                return;
                            }
                        };
                    run_worker(session, command_rx);
                })
                .map_err(|error| {
                    TransportError(format!("start SMTC worker thread failed: {error}"))
                })?;

            match ready_rx.recv() {
                Ok(Ok(())) => Ok(Self {
                    commands: Some(commands),
                    actions,
                    wake_gate,
                    worker: Some(worker),
                }),
                Ok(Err(message)) => {
                    wake_gate.close();
                    let _ = worker.join();
                    Err(TransportError(message))
                }
                Err(error) => {
                    wake_gate.close();
                    let _ = worker.join();
                    Err(TransportError(format!(
                        "SMTC worker exited before initialization: {error}"
                    )))
                }
            }
        }

        fn command(
            &self,
            make: impl FnOnce(SyncSender<Result<(), String>>) -> Command,
        ) -> Result<(), TransportError> {
            let commands = self
                .commands
                .as_ref()
                .ok_or_else(|| TransportError("SMTC session is closed".into()))?;
            let (response_tx, response_rx) = mpsc::sync_channel(1);
            commands.send(make(response_tx)).map_err(|error| {
                TransportError(format!("send SMTC worker command failed: {error}"))
            })?;
            response_rx
                .recv()
                .map_err(|error| {
                    TransportError(format!("SMTC worker stopped before responding: {error}"))
                })?
                .map_err(TransportError)
        }
    }

    impl TransportBackend for WindowsBackend {
        fn apply(&mut self, snapshot: &TransportSnapshot) -> Result<(), TransportError> {
            self.command(|response| Command::Apply(snapshot.clone(), response))
        }

        fn poll_action(&mut self) -> Result<Option<TransportAction>, TransportError> {
            match self.actions.try_recv() {
                Ok(action) => Ok(Some(action)),
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => Ok(None),
            }
        }

        fn close(&mut self) -> Result<(), TransportError> {
            self.wake_gate.close();
            let result = if self.commands.is_some() {
                self.command(Command::Shutdown)
            } else {
                Ok(())
            };
            self.commands = None;
            if let Some(worker) = self.worker.take() {
                if worker.join().is_err() && result.is_ok() {
                    return Err(TransportError(
                        "SMTC worker thread panicked during shutdown".into(),
                    ));
                }
            }
            result
        }
    }

    impl Drop for WindowsBackend {
        fn drop(&mut self) {
            let _ = self.close();
        }
    }

    struct WinRtApartment {
        initialized: bool,
    }

    impl WinRtApartment {
        fn new() -> Result<Self, TransportError> {
            unsafe { RoInitialize(RO_INIT_MULTITHREADED) }
                .map_err(|error| hresult_error("initialize Windows Runtime MTA", error))?;
            Ok(Self { initialized: true })
        }
    }

    impl Drop for WinRtApartment {
        fn drop(&mut self) {
            if self.initialized {
                unsafe { RoUninitialize() };
                self.initialized = false;
            }
        }
    }

    struct NativeSession {
        _apartment: WinRtApartment,
        wake_gate: WakeGate,
        player: Option<MediaPlayer>,
        controls: Option<SystemMediaTransportControls>,
        button_token: Option<i64>,
        _button_handler: Option<
            TypedEventHandler<
                SystemMediaTransportControls,
                SystemMediaTransportControlsButtonPressedEventArgs,
            >,
        >,
    }

    impl NativeSession {
        fn new(
            actions: ActionSink,
            wake_gate: WakeGate,
            window_controls: Option<SystemMediaTransportControls>,
        ) -> Result<Self, TransportError> {
            let apartment = WinRtApartment::new()?;
            let (player, controls) = if let Some(controls) = window_controls {
                (None, controls)
            } else {
                let player = MediaPlayer::new().map_err(|error| {
                    hresult_error("activate Windows.Media.Playback.MediaPlayer", error)
                })?;
                player
                    .SetAutoPlay(false)
                    .map_err(|error| hresult_error("disable SMTC helper autoplay", error))?;
                // Media Foundation, not this metadata-only MediaPlayer, owns the audio.
                // The automatic command manager otherwise competes for play/pause.
                player
                    .CommandManager()
                    .and_then(|manager| manager.SetIsEnabled(false))
                    .map_err(|error| hresult_error("select manual SMTC commands", error))?;
                player
                    .SetAudioCategory(MediaPlayerAudioCategory::Media)
                    .map_err(|error| hresult_error("select SMTC music category", error))?;
                let controls = player.SystemMediaTransportControls().map_err(|error| {
                    hresult_error("obtain desktop SystemMediaTransportControls", error)
                })?;
                (Some(player), controls)
            };
            let callback_actions = actions.clone();
            let handler = TypedEventHandler::<
                SystemMediaTransportControls,
                SystemMediaTransportControlsButtonPressedEventArgs,
            >::new(move |_sender, args| {
                let Some(args) = args.as_ref() else {
                    return Ok(());
                };
                if let Some(action) = map_button(args.Button()?) {
                    callback_actions.enqueue(action);
                }
                Ok(())
            });
            let token = controls
                .ButtonPressed(&handler)
                .map_err(|error| hresult_error("register SMTC button handler", error))?;
            Ok(Self {
                _apartment: apartment,
                wake_gate,
                player,
                controls: Some(controls),
                button_token: Some(token),
                _button_handler: Some(handler),
            })
        }

        fn apply(&self, snapshot: &TransportSnapshot) -> Result<(), TransportError> {
            let controls = self
                .controls
                .as_ref()
                .ok_or_else(|| TransportError("SMTC controls are closed".into()))?;
            controls
                .SetIsEnabled(snapshot.enabled)
                .map_err(|error| hresult_error("set SMTC enabled state", error))?;
            let buttons =
                effective_buttons(snapshot.enabled, snapshot.track.is_some(), snapshot.buttons);
            set_buttons(controls, buttons)?;
            controls
                .SetPlaybackStatus(map_status(snapshot.status))
                .map_err(|error| hresult_error("synchronize SMTC playback status", error))?;
            let updater = controls
                .DisplayUpdater()
                .map_err(|error| hresult_error("obtain SMTC display updater", error))?;
            match snapshot.track.as_ref() {
                Some(track) => {
                    updater
                        .SetType(MediaPlaybackType::Music)
                        .map_err(|error| hresult_error("set SMTC media type", error))?;
                    let properties = updater
                        .MusicProperties()
                        .map_err(|error| hresult_error("obtain SMTC music properties", error))?;
                    properties
                        .SetTitle(&HSTRING::from(track.title()))
                        .map_err(|error| hresult_error("set SMTC track title", error))?;
                    properties
                        .SetArtist(&HSTRING::from(track.artist().unwrap_or_default()))
                        .map_err(|error| hresult_error("set SMTC track artist", error))?;
                    properties
                        .SetAlbumTitle(&HSTRING::from(track.album().unwrap_or_default()))
                        .map_err(|error| hresult_error("set SMTC album title", error))?;
                }
                None => updater
                    .ClearAll()
                    .map_err(|error| hresult_error("clear SMTC track display", error))?,
            }
            updater
                .Update()
                .map_err(|error| hresult_error("publish SMTC display metadata", error))
        }

        fn shutdown(&mut self) -> Result<(), TransportError> {
            self.wake_gate.close();
            let mut first_error = None;
            if let (Some(controls), Some(token)) = (&self.controls, self.button_token.take()) {
                if let Err(error) = controls.RemoveButtonPressed(token) {
                    first_error
                        .get_or_insert_with(|| hresult_error("remove SMTC button handler", error));
                }
            }
            self._button_handler = None;
            if let Some(controls) = self.controls.as_ref() {
                for (stage, result) in [
                    (
                        "disable SMTC controls during shutdown",
                        controls.SetIsEnabled(false),
                    ),
                    (
                        "close SMTC playback status",
                        controls.SetPlaybackStatus(WinPlaybackStatus::Closed),
                    ),
                ] {
                    if let Err(error) = result {
                        first_error.get_or_insert_with(|| hresult_error(stage, error));
                    }
                }
                if let Ok(updater) = controls.DisplayUpdater() {
                    if let Err(error) = updater.ClearAll().and_then(|_| updater.Update()) {
                        first_error.get_or_insert_with(|| {
                            hresult_error("clear SMTC session display", error)
                        });
                    }
                }
            }
            self.controls = None;
            if let Some(player) = self.player.take() {
                if let Err(error) = player.Close() {
                    first_error
                        .get_or_insert_with(|| hresult_error("close SMTC media session", error));
                }
            }
            first_error.map_or(Ok(()), Err)
        }
    }

    impl Drop for NativeSession {
        fn drop(&mut self) {
            let _ = self.shutdown();
        }
    }

    fn run_worker(mut session: NativeSession, commands: Receiver<Command>) {
        while let Ok(command) = commands.recv() {
            match command {
                Command::Apply(snapshot, response) => {
                    let result = session.apply(&snapshot).map_err(|error| error.0);
                    let _ = response.send(result);
                }
                Command::Shutdown(response) => {
                    let result = session.shutdown().map_err(|error| error.0);
                    let _ = response.send(result);
                    break;
                }
            }
        }
    }

    fn set_buttons(
        controls: &SystemMediaTransportControls,
        buttons: ButtonAvailability,
    ) -> Result<(), TransportError> {
        for (stage, result) in [
            (
                "set SMTC play availability",
                controls.SetIsPlayEnabled(buttons.play),
            ),
            (
                "set SMTC pause availability",
                controls.SetIsPauseEnabled(buttons.pause),
            ),
            (
                "set SMTC previous availability",
                controls.SetIsPreviousEnabled(buttons.previous),
            ),
            (
                "set SMTC next availability",
                controls.SetIsNextEnabled(buttons.next),
            ),
            (
                "set SMTC stop availability",
                controls.SetIsStopEnabled(buttons.stop),
            ),
        ] {
            result.map_err(|error| hresult_error(stage, error))?;
        }
        Ok(())
    }

    fn effective_buttons(
        enabled: bool,
        has_track: bool,
        requested: ButtonAvailability,
    ) -> ButtonAvailability {
        if enabled && has_track {
            requested
        } else {
            ButtonAvailability::default()
        }
    }

    fn map_status(status: PlaybackStatus) -> WinPlaybackStatus {
        match status {
            PlaybackStatus::Closed => WinPlaybackStatus::Closed,
            PlaybackStatus::Stopped => WinPlaybackStatus::Stopped,
            PlaybackStatus::Playing => WinPlaybackStatus::Playing,
            PlaybackStatus::Paused => WinPlaybackStatus::Paused,
        }
    }

    fn map_button(button: SystemMediaTransportControlsButton) -> Option<TransportAction> {
        match button {
            SystemMediaTransportControlsButton::Play => Some(TransportAction::Play),
            SystemMediaTransportControlsButton::Pause => Some(TransportAction::Pause),
            SystemMediaTransportControlsButton::Previous => Some(TransportAction::Previous),
            SystemMediaTransportControlsButton::Next => Some(TransportAction::Next),
            SystemMediaTransportControlsButton::Stop => Some(TransportAction::Stop),
            _ => None,
        }
    }

    fn hresult_error(stage: &str, error: windows::core::Error) -> TransportError {
        TransportError(format!(
            "{stage} failed (HRESULT 0x{:08X}): {error}",
            error.code().0 as u32
        ))
    }
}

#[cfg(windows)]
pub use imp::WindowsBackend;

#[cfg(not(windows))]
pub struct WindowsBackend;

#[cfg(not(windows))]
impl WindowsBackend {
    pub fn new() -> Result<Self, TransportError> {
        Err(TransportError(
            "Windows System Media Transport Controls require Windows".into(),
        ))
    }

    pub fn new_with_waker(_: Option<WakeCallback>) -> Result<Self, TransportError> {
        Self::new()
    }
}

#[cfg(not(windows))]
impl TransportBackend for WindowsBackend {
    fn apply(&mut self, _: &TransportSnapshot) -> Result<(), TransportError> {
        Err(TransportError(
            "Windows System Media Transport Controls require Windows".into(),
        ))
    }

    fn poll_action(&mut self) -> Result<Option<TransportAction>, TransportError> {
        Err(TransportError(
            "Windows System Media Transport Controls require Windows".into(),
        ))
    }

    fn close(&mut self) -> Result<(), TransportError> {
        Ok(())
    }
}
