#[cfg(windows)]
use crate::player::finite_seconds_to_millis;
use crate::{BackendError, BackendStatus, PlaybackBackend, Progress};
use std::{path::Path, time::Duration};

#[cfg(windows)]
mod imp {
    use super::*;
    use std::os::windows::ffi::OsStrExt;
    use std::{
        collections::VecDeque,
        fs::File,
        io::Write,
        sync::{Arc, Mutex, MutexGuard},
        thread,
        time::{Instant, SystemTime, UNIX_EPOCH},
    };
    use windows::{
        core::{implement, ComObject, Interface, BSTR},
        Win32::{
            Foundation::RPC_E_CHANGED_MODE,
            Media::{
                Audio::AudioCategory_Media,
                MediaFoundation::{
                    CLSID_MFMediaEngineClassFactory, IMFAttributes, IMFByteStream, IMFMediaEngine,
                    IMFMediaEngineClassFactory, IMFMediaEngineEx, IMFMediaEngineNotify,
                    IMFMediaEngineNotify_Impl, MFCreateAttributes, MFCreateMFByteStreamOnStreamEx,
                    MFShutdown, MFStartup, MF_MEDIA_ENGINE_AUDIOONLY,
                    MF_MEDIA_ENGINE_AUDIO_CATEGORY, MF_MEDIA_ENGINE_CALLBACK,
                    MF_MEDIA_ENGINE_ERR_DECODE, MF_MEDIA_ENGINE_ERR_SRC_NOT_SUPPORTED,
                    MF_MEDIA_ENGINE_EVENT_CANPLAY, MF_MEDIA_ENGINE_EVENT_ENDED,
                    MF_MEDIA_ENGINE_EVENT_ERROR, MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA,
                    MF_MEDIA_ENGINE_PRELOAD_METADATA, MF_VERSION,
                },
            },
            System::Com::{
                CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
                COINIT_MULTITHREADED, STGM_READ, STGM_SHARE_DENY_NONE,
            },
            UI::Shell::SHCreateStreamOnFileEx,
        },
    };

    const MAX_EVENT_QUEUE: usize = 64;

    #[derive(Default)]
    struct Events {
        queue: Mutex<VecDeque<u32>>,
    }

    impl Events {
        fn lock(&self) -> MutexGuard<'_, VecDeque<u32>> {
            self.queue.lock().unwrap_or_else(|e| e.into_inner())
        }

        fn reset(&self) {
            self.lock().clear();
        }

        fn push(&self, event: u32) {
            let mut queue = self.lock();
            if queue.len() == MAX_EVENT_QUEUE {
                queue.pop_front();
            }
            queue.push_back(event);
        }

        fn take(&self) -> Vec<u32> {
            self.lock().drain(..).collect()
        }
    }

    #[implement(IMFMediaEngineNotify)]
    struct NotifyImpl {
        events: Arc<Events>,
    }

    impl IMFMediaEngineNotify_Impl for NotifyImpl_Impl {
        fn EventNotify(
            &self,
            event: u32,
            _param1: usize,
            _param2: u32,
        ) -> windows::core::Result<()> {
            self.events.push(event);
            Ok(())
        }
    }

    pub struct WindowsBackend {
        factory: Option<IMFMediaEngineClassFactory>,
        engine: Option<IMFMediaEngine>,
        _notify: Option<ComObject<NotifyImpl>>,
        events: Arc<Events>,
        com_initialized_here: bool,
        mf_started: bool,
        stream_source: Option<harbor_online_music::stream::Source>,
    }

    impl WindowsBackend {
        pub fn new() -> Result<Self, BackendError> {
            let init_result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let com_initialized_here = if init_result.is_ok() {
                true
            } else if init_result == RPC_E_CHANGED_MODE {
                false
            } else {
                return Err(win_error("initialize COM", init_result));
            };

            if let Err(error) = unsafe { MFStartup(MF_VERSION, 0) } {
                if com_initialized_here {
                    unsafe { CoUninitialize() };
                }
                return Err(win_error("start Media Foundation", error));
            }

            let factory = match unsafe {
                CoCreateInstance::<_, IMFMediaEngineClassFactory>(
                    &CLSID_MFMediaEngineClassFactory,
                    None,
                    CLSCTX_INPROC_SERVER,
                )
            } {
                Ok(factory) => factory,
                Err(error) => {
                    unsafe {
                        let _ = MFShutdown();
                        if com_initialized_here {
                            CoUninitialize();
                        }
                    }
                    return Err(win_error("create Media Foundation audio engine", error));
                }
            };

            Ok(Self {
                factory: Some(factory),
                engine: None,
                _notify: None,
                events: Arc::new(Events::default()),
                com_initialized_here,
                mf_started: true,
                stream_source: None,
            })
        }

        fn create_engine(&mut self) -> Result<IMFMediaEngine, BackendError> {
            let events = Arc::new(Events::default());
            self.events = events.clone();
            let callback = ComObject::new(NotifyImpl { events });
            let callback_interface: IMFMediaEngineNotify = callback.to_interface();
            let mut attributes: Option<IMFAttributes> = None;
            unsafe { MFCreateAttributes(&mut attributes, 4) }
                .map_err(|error| win_error("create media attributes", error))?;
            let attributes = attributes.ok_or_else(|| {
                BackendError("Windows Media Foundation returned no media attributes".into())
            })?;
            unsafe {
                attributes
                    .SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &callback_interface)
                    .map_err(|error| win_error("install media event callback", error))?;
                attributes
                    .SetUINT32(
                        &MF_MEDIA_ENGINE_AUDIO_CATEGORY,
                        AudioCategory_Media.0 as u32,
                    )
                    .map_err(|error| win_error("select media audio category", error))?;
            }
            let engine = unsafe {
                self.factory
                    .as_ref()
                    .ok_or_else(|| BackendError("Windows media runtime is closed".into()))?
                    .CreateInstance(MF_MEDIA_ENGINE_AUDIOONLY.0 as u32, &attributes)
            }
            .map_err(|error| win_error("create audio playback engine", error))?;
            unsafe {
                engine
                    .SetAutoPlay(false)
                    .map_err(|error| win_error("disable automatic playback", error))?;
                engine
                    .SetLoop(false)
                    .map_err(|error| win_error("disable looping", error))?;
            }
            self._notify = Some(callback);
            Ok(engine)
        }

        fn engine(&self) -> Result<&IMFMediaEngine, BackendError> {
            self.engine
                .as_ref()
                .ok_or_else(|| BackendError("no audio source is open".into()))
        }

        fn native_status(&mut self) -> Result<BackendStatus, BackendError> {
            if let Some(failure)=self.stream_source.as_ref().and_then(|s|s.stats().failure){
                return Ok(BackendStatus{ready:false,ended:false,failure:Some(failure.to_string())});
            }
            let engine = self.engine()?;
            let events = self.events.take();
            let event_error = events
                .iter()
                .any(|event| *event == MF_MEDIA_ENGINE_EVENT_ERROR.0 as u32);
            let ready_state = unsafe { engine.GetReadyState() };
            let ended = unsafe { engine.IsEnded().as_bool() }
                || events
                    .iter()
                    .any(|event| *event == MF_MEDIA_ENGINE_EVENT_ENDED.0 as u32);

            if event_error {
                let detail = unsafe { engine.GetError() }
                    .ok()
                    .map(|error| unsafe { error.GetErrorCode() })
                    .unwrap_or_default();
                let message = match detail as i32 {
                    value if value == MF_MEDIA_ENGINE_ERR_SRC_NOT_SUPPORTED.0 => {
                        "Windows Media Foundation has no decoder for this file."
                    }
                    value if value == MF_MEDIA_ENGINE_ERR_DECODE.0 => {
                        "Windows Media Foundation could not decode this file."
                    }
                    _ => "Windows Media Foundation failed to load or play this file.",
                };
                return Ok(BackendStatus {
                    ready: false,
                    ended: false,
                    failure: Some(message.into()),
                });
            }

            if ready_state >= 1 && !unsafe { engine.HasAudio().as_bool() } {
                return Ok(BackendStatus {
                    ready: false,
                    ended: false,
                    failure: Some("The selected file contains no playable audio stream.".into()),
                });
            }

            let _metadata_event = events.iter().any(|event| {
                *event == MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA.0 as u32
                    || *event == MF_MEDIA_ENGINE_EVENT_CANPLAY.0 as u32
            });
            Ok(BackendStatus {
                ready: ready_state >= 1,
                ended,
                failure: None,
            })
        }

        fn shutdown_engine(&mut self) {
            if let Some(source)=self.stream_source.take(){source.cancel();}
            if let Some(engine) = self.engine.take() {
                unsafe {
                    let _ = engine.Shutdown();
                }
            }
            self._notify = None;
            self.events.reset();
        }
    }

    impl PlaybackBackend for WindowsBackend {
        fn stream_stats(&self)->Option<harbor_online_music::stream::Stats>{self.stream_source.as_ref().map(|s|s.stats())}
        fn open_stream(&mut self, source:harbor_online_music::stream::Source)->Result<(),BackendError> {
            self.close();
            let hint=BSTR::from(format!("file:///harbor-owned-http.{}",source.extension()).as_str());
            self.stream_source=Some(source.clone());
            let result=(||->Result<IMFMediaEngine,BackendError>{
                let engine=self.create_engine()?;
                // Own the engine before loading so every failure runs Shutdown.
                self.engine=Some(engine.clone());
                let stream=crate::http_stream::create(source);
                let bytes=unsafe{MFCreateMFByteStreamOnStreamEx(&stream)}.map_err(|e|win_error("HTTP byte stream",e))?;
                let ex:IMFMediaEngineEx=engine.cast().map_err(|e|win_error("HTTP engine interface",e))?;
                unsafe{engine.SetPreload(MF_MEDIA_ENGINE_PRELOAD_METADATA)}.map_err(|e|win_error("HTTP metadata",e))?;
                unsafe{ex.SetSourceFromByteStream(&bytes,&hint)}.map_err(|e|win_error("HTTP media source",e))?;
                Ok(engine)
            })();
            match result{Ok(engine)=>{self.engine=Some(engine);Ok(())},Err(e)=>{self.shutdown_engine();Err(e)}}
        }
        fn open(&mut self, path: &Path) -> Result<(), BackendError> {
            self.close();
            let canonical = path
                .canonicalize()
                .map_err(|_| BackendError("the selected audio file is unavailable".into()))?;
            let engine = self.create_engine()?;
            let mut wide_path: Vec<u16> = canonical.as_os_str().encode_wide().collect();
            wide_path.push(0);
            let stream = match unsafe {
                SHCreateStreamOnFileEx(
                    windows::core::PCWSTR(wide_path.as_ptr()),
                    STGM_READ.0 | STGM_SHARE_DENY_NONE.0,
                    0,
                    false,
                    None,
                )
            } {
                Ok(stream) => stream,
                Err(error) => {
                    unsafe {
                        let _ = engine.Shutdown();
                    }
                    self._notify = None;
                    return Err(win_error("open selected local audio file", error));
                }
            };
            let byte_stream: IMFByteStream =
                match unsafe { MFCreateMFByteStreamOnStreamEx(&stream) } {
                    Ok(stream) => stream,
                    Err(error) => {
                        unsafe {
                            let _ = engine.Shutdown();
                        }
                        self._notify = None;
                        return Err(win_error("create local audio byte stream", error));
                    }
                };
            let engine_ex: IMFMediaEngineEx = match engine.cast() {
                Ok(engine_ex) => engine_ex,
                Err(error) => {
                    unsafe {
                        let _ = engine.Shutdown();
                    }
                    self._notify = None;
                    return Err(win_error("query byte-stream audio engine", error));
                }
            };
            if let Err(error) = unsafe { engine.SetPreload(MF_MEDIA_ENGINE_PRELOAD_METADATA) } {
                unsafe {
                    let _ = engine.Shutdown();
                }
                self._notify = None;
                return Err(win_error("request audio metadata", error));
            }
            let source = BSTR::from(media_hint_url(&canonical).as_str());
            if let Err(error) = unsafe { engine_ex.SetSourceFromByteStream(&byte_stream, &source) }
            {
                unsafe {
                    let _ = engine.Shutdown();
                }
                self._notify = None;
                return Err(win_error("set local audio byte stream", error));
            }
            // SetSourceFromByteStream already starts loading. Load() would discard the stream
            // and try to resolve its format-hint URL as a separate file.
            self.engine = Some(engine);
            Ok(())
        }

        fn play(&mut self) -> Result<(), BackendError> {
            let engine = self.engine()?;
            if unsafe { engine.IsEnded().as_bool() } {
                unsafe { engine.SetCurrentTime(0.0) }
                    .map_err(|error| win_error("rewind audio", error))?;
            }
            unsafe { engine.Play() }.map_err(|error| win_error("start audio playback", error))
        }

        fn pause(&mut self) -> Result<(), BackendError> {
            unsafe { self.engine()?.Pause() }
                .map_err(|error| win_error("pause audio playback", error))
        }

        fn stop(&mut self) -> Result<(), BackendError> {
            let engine = self.engine()?;
            unsafe { engine.Pause() }.map_err(|error| win_error("stop audio playback", error))?;
            unsafe { engine.SetCurrentTime(0.0) }
                .map_err(|error| win_error("rewind stopped audio", error))
        }

        fn progress(&mut self) -> Result<Progress, BackendError> {
            let engine = self.engine()?;
            let position = finite_seconds_to_duration(unsafe { engine.GetCurrentTime() });
            let duration = finite_seconds_to_duration(unsafe { engine.GetDuration() });
            Ok(Progress {
                position,
                duration: (!duration.is_zero()).then_some(duration),
            })
        }

        fn position_ms(&mut self) -> Option<u64> {
            let engine = self.engine.as_ref()?;
            if unsafe { engine.GetReadyState() } < 1
                || !unsafe { engine.HasAudio().as_bool() }
                || unsafe { engine.GetError() }
                    .ok()
                    .is_some_and(|error| unsafe { error.GetErrorCode() } != 0)
            {
                return None;
            }
            finite_seconds_to_millis(unsafe { engine.GetCurrentTime() })
        }

        fn status(&mut self) -> Result<BackendStatus, BackendError> {
            self.native_status()
        }

        fn close(&mut self) {
            self.shutdown_engine();
        }
    }

    impl Drop for WindowsBackend {
        fn drop(&mut self) {
            self.shutdown_engine();
            self.factory = None;
            if self.mf_started {
                unsafe {
                    let _ = MFShutdown();
                }
                self.mf_started = false;
            }
            if self.com_initialized_here {
                unsafe { CoUninitialize() };
                self.com_initialized_here = false;
            }
        }
    }

    fn finite_seconds_to_duration(seconds: f64) -> Duration {
        if !seconds.is_finite() || seconds <= 0.0 {
            Duration::ZERO
        } else {
            Duration::try_from_secs_f64(seconds).unwrap_or(Duration::MAX)
        }
    }

    fn media_hint_url(path: &Path) -> String {
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .filter(|extension| {
                !extension.is_empty()
                    && extension.len() <= 8
                    && extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
            })
            .map(str::to_ascii_lowercase)
            .unwrap_or_else(|| "audio".into());
        format!("file:///harbordock-selected-track.{extension}")
    }

    fn win_error(operation: &str, error: impl std::fmt::Display) -> BackendError {
        BackendError(format!("{operation} failed: {error}"))
    }

    pub fn self_check() -> Result<(), String> {
        let directory = std::env::temp_dir().join(format!(
            "harbor-music-playback-self-check-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir(&directory)
            .map_err(|_| "create silent-WAV test folder failed".to_string())?;
        let path = directory.join("初次 播放 #100%.wav");
        let broken_path = directory.join("synthetic-corrupt-audio.wav");
        let next_path = directory.join("第二首 选择 #50%.wav");
        let result = run_native_check(&path, &next_path);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&broken_path);
        let _ = std::fs::remove_file(&next_path);
        let _ = std::fs::remove_dir(&directory);
        result
    }

    fn run_native_check(path: &Path, next_path: &Path) -> Result<(), String> {
        write_silent_pcm_wav(path, 1_200)
            .map_err(|_| "write synthetic silent PCM WAV failed".to_string())?;
        write_silent_pcm_wav(next_path, 450)
            .map_err(|_| "write second synthetic silent PCM WAV failed".to_string())?;
        let mut player = crate::Playback::new().map_err(|error| error.to_string())?;
        if player.position_ms().is_some() {
            return Err("native empty player exposed a position".into());
        }
        let broken_path = path.with_file_name("synthetic-corrupt-audio.wav");
        std::fs::write(&broken_path, b"not a RIFF/WAVE media file")
            .map_err(|_| "write synthetic corrupt media fixture failed".to_string())?;
        match player.open(&broken_path) {
            Ok(broken_generation) => {
                wait_for_failure(&mut player, broken_generation, Duration::from_secs(5))?;
            }
            Err(_) => {}
        }
        if player.position_ms().is_some() {
            return Err("native failed source exposed a position".into());
        }
        std::fs::remove_file(&broken_path)
            .map_err(|_| "remove synthetic corrupt media fixture failed".to_string())?;

        let generation = player.open(path).map_err(|error| error.to_string())?;
        if player.position_ms().is_some() {
            return Err("native source exposed a position before Ready".into());
        }
        wait_for_event(&mut player, generation, Duration::from_secs(8), |kind| {
            matches!(kind, crate::PlaybackEventKind::Ready)
        })?;
        let ready_ms = player
            .position_ms()
            .ok_or("native ready position was unavailable")?;

        player.play().map_err(|error| error.to_string())?;
        thread::sleep(Duration::from_millis(180));
        let moving = player.progress().map_err(|error| error.to_string())?;
        if moving.position < Duration::from_millis(50) {
            return Err("native playback position did not advance".into());
        }
        let moving_ms = player
            .position_ms()
            .ok_or("native playing position was unavailable")?;
        if moving_ms < ready_ms.saturating_add(50) {
            return Err(format!(
                "native position_ms did not advance: {ready_ms} -> {moving_ms}"
            ));
        }

        player.pause().map_err(|error| error.to_string())?;
        let paused_ms = player
            .position_ms()
            .ok_or("native paused position was unavailable")?;
        let paused = player
            .progress()
            .map_err(|error| error.to_string())?
            .position;
        thread::sleep(Duration::from_millis(120));
        let held = player
            .progress()
            .map_err(|error| error.to_string())?
            .position;
        if held.saturating_sub(paused) > Duration::from_millis(80) {
            return Err("native pause did not hold playback position".into());
        }
        let held_ms = player
            .position_ms()
            .ok_or("native held position was unavailable")?;
        if held_ms.abs_diff(paused_ms) > 80 {
            return Err(format!(
                "native position_ms moved while paused: {paused_ms} -> {held_ms}"
            ));
        }

        player.resume().map_err(|error| error.to_string())?;
        thread::sleep(Duration::from_millis(100));
        let resumed_ms = player
            .position_ms()
            .ok_or("native resumed position was unavailable")?;
        if resumed_ms <= held_ms {
            return Err(format!(
                "native position_ms did not resume: {held_ms} -> {resumed_ms}"
            ));
        }
        player.stop().map_err(|error| error.to_string())?;
        let stopped_ms = player
            .position_ms()
            .ok_or("native stopped position was unavailable")?;
        if stopped_ms > 100 {
            return Err(format!(
                "native stopped position_ms was not near zero: {stopped_ms}"
            ));
        }
        if player
            .progress()
            .map_err(|error| error.to_string())?
            .position
            > Duration::from_millis(100)
        {
            return Err("native stop did not reset playback position".into());
        }

        player.play().map_err(|error| error.to_string())?;
        wait_for_event(&mut player, generation, Duration::from_secs(4), |kind| {
            matches!(kind, crate::PlaybackEventKind::Ended)
        })?;
        if player.status() != crate::PlaybackStatus::Ended {
            return Err("native natural completion state was not Ended".into());
        }

        let next_generation = player.open(next_path).map_err(|error| error.to_string())?;
        wait_for_event(
            &mut player,
            next_generation,
            Duration::from_secs(8),
            |kind| matches!(kind, crate::PlaybackEventKind::Ready),
        )?;
        player.play().map_err(|error| error.to_string())?;
        wait_for_event(
            &mut player,
            next_generation,
            Duration::from_secs(4),
            |kind| matches!(kind, crate::PlaybackEventKind::Ended),
        )?;

        player.close();
        if player.status() != crate::PlaybackStatus::Empty {
            return Err("native close did not clear the selected source".into());
        }
        if player.position_ms().is_some() {
            return Err("native closed player exposed a position".into());
        }
        drop(player);
        std::fs::rename(path, path.with_extension("released.wav"))
            .map_err(|_| "the synthetic source remained locked after close".to_string())?;
        std::fs::remove_file(path.with_extension("released.wav"))
            .map_err(|_| "remove released synthetic source failed".to_string())?;
        println!(
            "synthetic PCM position_ms: ready={ready_ms}, playing={moving_ms}, paused={paused_ms}, held={held_ms}, resumed={resumed_ms}, stopped={stopped_ms}, closed=None"
        );
        Ok(())
    }

    fn wait_for_event(
        player: &mut crate::Playback,
        generation: u64,
        timeout: Duration,
        accept: impl Fn(&crate::PlaybackEventKind) -> bool,
    ) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(event) = player.poll().map_err(|error| error.to_string())? {
                if event.generation != generation {
                    continue;
                }
                match event.kind {
                    crate::PlaybackEventKind::Failed(message) => return Err(message),
                    kind if accept(&kind) => return Ok(()),
                    _ => {}
                }
            }
            if Instant::now() >= deadline {
                return Err("timed out waiting for the Windows media runtime".into());
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn wait_for_failure(
        player: &mut crate::Playback,
        generation: u64,
        timeout: Duration,
    ) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(event) = player.poll().map_err(|error| error.to_string())? {
                if event.generation != generation {
                    continue;
                }
                match event.kind {
                    crate::PlaybackEventKind::Failed(_) => return Ok(()),
                    crate::PlaybackEventKind::Ready => {
                        return Err("the synthetic corrupt media unexpectedly loaded".into());
                    }
                    crate::PlaybackEventKind::Ended => {}
                }
            }
            if Instant::now() >= deadline {
                return Err("timed out waiting for the corrupt-media decode error".into());
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn write_silent_pcm_wav(path: &Path, duration_ms: u32) -> std::io::Result<()> {
        const RATE: u32 = 16_000;
        const CHANNELS: u16 = 1;
        const BITS: u16 = 16;
        let frames = RATE * duration_ms / 1_000;
        let payload_bytes = frames * u32::from(CHANNELS) * u32::from(BITS / 8);
        let mut output = File::create(path)?;
        output.write_all(b"RIFF")?;
        output.write_all(&(36 + payload_bytes).to_le_bytes())?;
        output.write_all(b"WAVEfmt ")?;
        output.write_all(&16u32.to_le_bytes())?;
        output.write_all(&1u16.to_le_bytes())?;
        output.write_all(&CHANNELS.to_le_bytes())?;
        output.write_all(&RATE.to_le_bytes())?;
        output.write_all(&(RATE * u32::from(CHANNELS) * u32::from(BITS / 8)).to_le_bytes())?;
        output.write_all(&(CHANNELS * (BITS / 8)).to_le_bytes())?;
        output.write_all(&BITS.to_le_bytes())?;
        output.write_all(b"data")?;
        output.write_all(&payload_bytes.to_le_bytes())?;
        let silence = [0u8; 16 * 1024];
        let mut left = payload_bytes as usize;
        while left > 0 {
            let count = left.min(silence.len());
            output.write_all(&silence[..count])?;
            left -= count;
        }
        output.flush()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn media_hint_preserves_only_a_simple_extension_not_path_characters() {
            let input = std::path::PathBuf::from(r"C:\Media Library\雪 #50%.wav");
            assert_eq!(
                media_hint_url(&input),
                "file:///harbordock-selected-track.wav"
            );
            assert_eq!(
                media_hint_url(Path::new("C:/音乐/选择 #50%.m4a")),
                "file:///harbordock-selected-track.m4a"
            );
            assert_eq!(
                media_hint_url(Path::new("C:/folder/音频.#%.$")),
                "file:///harbordock-selected-track.audio"
            );
        }

        #[test]
        fn synthetic_wav_header_is_pcm_and_all_samples_are_silent() {
            let path = std::env::temp_dir()
                .join(format!("harbor-silent-wav-test-{}.wav", std::process::id()));
            write_silent_pcm_wav(&path, 100).unwrap();
            let bytes = std::fs::read(&path).unwrap();
            assert_eq!(&bytes[..4], b"RIFF");
            assert_eq!(&bytes[8..16], b"WAVEfmt ");
            assert_eq!(u16::from_le_bytes([bytes[20], bytes[21]]), 1);
            assert_eq!(
                u32::from_le_bytes(bytes[24..28].try_into().unwrap()),
                16_000
            );
            assert_eq!(&bytes[36..40], b"data");
            assert!(bytes[44..].iter().all(|byte| *byte == 0));
            std::fs::remove_file(path).unwrap();
        }
    }
}

#[cfg(windows)]
pub use imp::{self_check, WindowsBackend};

#[cfg(not(windows))]
mod imp {
    use super::*;

    pub struct WindowsBackend;

    impl WindowsBackend {
        pub fn new() -> Result<Self, BackendError> {
            Err(BackendError(
                "Windows Media Foundation playback requires Windows".into(),
            ))
        }
    }

    impl PlaybackBackend for WindowsBackend {
        fn open(&mut self, _: &Path) -> Result<(), BackendError> {
            Err(unsupported())
        }
        fn play(&mut self) -> Result<(), BackendError> {
            Err(unsupported())
        }
        fn pause(&mut self) -> Result<(), BackendError> {
            Err(unsupported())
        }
        fn stop(&mut self) -> Result<(), BackendError> {
            Err(unsupported())
        }
        fn progress(&mut self) -> Result<Progress, BackendError> {
            Err(unsupported())
        }
        fn position_ms(&mut self) -> Option<u64> {
            None
        }
        fn status(&mut self) -> Result<BackendStatus, BackendError> {
            Err(unsupported())
        }
        fn close(&mut self) {}
    }

    fn unsupported() -> BackendError {
        BackendError("Windows Media Foundation playback requires Windows".into())
    }

    pub fn self_check() -> Result<(), String> {
        Err(unsupported().to_string())
    }
}

#[cfg(not(windows))]
pub use imp::{self_check, WindowsBackend};
