//! Bounded, transition-driven IPC. A reader opens only the two named objects
//! from an explicit ticket and pins that producer's process creation time.
//! Atomic bytes make a concurrent seqlock read well-defined even when a
//! producer changes a snapshot during the copy. Readers never map for writing.

use crate::{model::MAX_WIRE_BYTES, MusicSnapshot, MusicState, Profile, SourceIssue};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::atomic::AtomicU32 as Sequence;
use std::{
    mem::{size_of, zeroed},
    ptr::{null, NonNull},
    sync::atomic::{AtomicU8, Ordering},
};
use windows_sys::Win32::{
    Foundation::*,
    Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG},
    System::{Memory::*, Threading::*},
    UI::WindowsAndMessaging::{GetWindowThreadProcessId, PostMessageW, WM_APP},
};

pub(crate) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub(crate) struct Handle(pub HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

fn handle(value: HANDLE) -> Result<Handle, SourceIssue> {
    if value == 0 {
        Err(SourceIssue::Unavailable)
    } else {
        Ok(Handle(value))
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceBinding {
    version: u32,
    profile_key: String,
    process_id: u32,
    process_created: u64,
    nonce: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    control_window: Option<HWND>,
}

pub const MUSIC_ACTION: u32 = WM_APP + 0x4d3;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(usize)]
pub enum MusicAction {
    Previous = 1,
    Pause,
    Resume,
    Next,
}

fn stamp(nonce: &str, generation: u64, action: MusicAction) -> isize {
    let digest = Sha256::new().chain_update(nonce).chain_update(generation.to_le_bytes())
        .chain_update([action as u8]).finalize();
    isize::from_le_bytes(digest[..size_of::<isize>()].try_into().unwrap())
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct MusicControls {
    binding: SourceBinding,
    generation: u64,
    pub(crate) playing: bool,
}

impl MusicControls {
    pub(crate) fn post(&self, action: MusicAction) -> bool {
        let Some(window) = self.binding.control_window else { return false };
        let mut owner = 0;
        unsafe { GetWindowThreadProcessId(window, &mut owner) };
        if owner != self.binding.process_id {
            return false;
        }
        let Ok(process) = handle(unsafe {
            OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, owner)
        }) else { return false };
        if process_created(process.0) != Ok(self.binding.process_created)
            || unsafe { WaitForSingleObject(process.0, 0) } != WAIT_TIMEOUT {
            return false;
        }
        let tag = stamp(&self.binding.nonce, self.generation, action);
        unsafe { PostMessageW(window, MUSIC_ACTION, action as usize, tag) != 0 }
    }
}

impl SourceBinding {
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("binding serializes")
    }

    pub fn from_json(text: &str) -> Result<Self, SourceIssue> {
        if text.len() > 1024 {
            return Err(SourceIssue::Corrupt);
        }
        let value: Self = serde_json::from_str(text).map_err(|_| SourceIssue::Corrupt)?;
        value.validate()?;
        Ok(value)
    }

    fn validate(&self) -> Result<(), SourceIssue> {
        if self.version != 1
            || self.process_id == 0
            || self.process_created == 0
            || !hex(&self.profile_key, 64)
            || !hex(&self.nonce, 32)
        {
            return Err(SourceIssue::Corrupt);
        }
        Ok(())
    }

    fn names(&self) -> (Vec<u16>, Vec<u16>) {
        let base = format!(
            "Local\\HarborDesk.ActivityIsland.v1.{}.{}.{:016x}.{}",
            self.profile_key, self.process_id, self.process_created, self.nonce
        );
        (
            wide(&format!("{base}.state")),
            wide(&format!("{base}.changed")),
        )
    }
}

fn hex(s: &str, length: usize) -> bool {
    s.len() == length
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(crate) fn process_created(process: HANDLE) -> Result<u64, SourceIssue> {
    let (mut created, mut exit, mut kernel, mut user) =
        unsafe { (zeroed(), zeroed(), zeroed(), zeroed()) };
    if unsafe { GetProcessTimes(process, &mut created, &mut exit, &mut kernel, &mut user) } == 0 {
        return Err(SourceIssue::Unavailable);
    }
    Ok((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

#[repr(C)]
pub(crate) struct Slot {
    sequence: Sequence,
    length: Sequence,
    data: [AtomicU8; MAX_WIRE_BYTES],
}

impl Slot {
    pub(crate) fn write(&self, bytes: &[u8]) -> Result<(), SourceIssue> {
        if bytes.len() > MAX_WIRE_BYTES {
            return Err(SourceIssue::Corrupt);
        }
        let seq = self.sequence.load(Ordering::Acquire);
        if seq & 1 != 0 || seq > u32::MAX - 2 {
            return Err(SourceIssue::Reordered);
        }
        self.sequence.store(seq + 1, Ordering::SeqCst);
        for (cell, byte) in self.data.iter().zip(bytes) {
            cell.store(*byte, Ordering::Relaxed);
        }
        self.length.store(bytes.len() as u32, Ordering::Relaxed);
        self.sequence.store(seq + 2, Ordering::Release);
        Ok(())
    }

    pub(crate) fn read(&self) -> Result<(u32, Vec<u8>), SourceIssue> {
        // A busy producer cannot make the GUI spin. Its final SetEvent causes
        // a later read if all bounded attempts overlap publication.
        for _ in 0..3 {
            let before = self.sequence.load(Ordering::Acquire);
            if before == 0 || before & 1 != 0 {
                continue;
            }
            let length = self.length.load(Ordering::Relaxed) as usize;
            if length == 0 || length > MAX_WIRE_BYTES {
                return Err(SourceIssue::Corrupt);
            }
            let bytes = self.data[..length]
                .iter()
                .map(|c| c.load(Ordering::Relaxed))
                .collect();
            std::sync::atomic::fence(Ordering::SeqCst);
            let after = self.sequence.load(Ordering::Acquire);
            if before == after {
                return Ok((after, bytes));
            }
        }
        Err(SourceIssue::Busy)
    }
}

pub(crate) struct Mapping {
    view: NonNull<Slot>,
    _object: Handle,
}
impl Mapping {
    pub(crate) fn open(object: Handle, access: FILE_MAP) -> Result<Self, SourceIssue> {
        let view = unsafe { MapViewOfFile(object.0, access, 0, 0, size_of::<Slot>()) };
        let view = NonNull::new(view.Value.cast::<Slot>()).ok_or(SourceIssue::Unavailable)?;
        Ok(Self {
            view,
            _object: object,
        })
    }
    pub(crate) fn slot(&self) -> &Slot {
        unsafe { self.view.as_ref() }
    }
}
impl Drop for Mapping {
    fn drop(&mut self) {
        unsafe {
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                Value: self.view.as_ptr().cast(),
            });
        }
    }
}

/// Owned by the real local music player. Publish after successful player
/// transitions; unchanged snapshots neither write the mapping nor signal.
/// Drop publishes Closed. It creates no thread, timer, file or media session.
pub struct MusicPublisher {
    binding: SourceBinding,
    mapping: Mapping,
    event: Handle,
    last: MusicSnapshot,
    generation: u64,
    closed: bool,
}

impl MusicPublisher {
    pub fn new(profile: &Profile) -> Result<Self, SourceIssue> {
        let mut random = [0u8; 16];
        if unsafe {
            BCryptGenRandom(
                std::ptr::null_mut(),
                random.as_mut_ptr(),
                random.len() as u32,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        } < 0
        {
            return Err(SourceIssue::Unavailable);
        }
        let binding = SourceBinding {
            version: 1,
            profile_key: profile.key().into(),
            process_id: unsafe { GetCurrentProcessId() },
            process_created: process_created(unsafe { GetCurrentProcess() })?,
            nonce: random.iter().map(|b| format!("{b:02x}")).collect(),
            control_window: None,
        };
        let (name, event_name) = binding.names();
        let object = handle(unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                null(),
                PAGE_READWRITE,
                0,
                size_of::<Slot>() as u32,
                name.as_ptr(),
            )
        })?;
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            return Err(SourceIssue::Unavailable);
        }
        let event = handle(unsafe { CreateEventW(null(), 0, 0, event_name.as_ptr()) })?;
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            return Err(SourceIssue::Unavailable);
        }
        let mapping = Mapping::open(object, FILE_MAP_WRITE | FILE_MAP_READ)?;
        let last = MusicSnapshot::idle();
        mapping
            .slot()
            .write(&serde_json::to_vec(&last).map_err(|_| SourceIssue::Corrupt)?)?;
        Ok(Self {
            binding,
            mapping,
            event,
            last,
            generation: 0,
            closed: false,
        })
    }

    pub fn binding(&self) -> SourceBinding {
        self.binding.clone()
    }

    pub fn action(&self, code: usize, tag: isize) -> Option<MusicAction> {
        use MusicAction::*;
        if self.closed || !matches!(self.last.state, MusicState::Playing | MusicState::Paused) {
            return None;
        }
        let action = match code {
            1 => Previous,
            2 if self.last.state == MusicState::Playing => Pause,
            3 if self.last.state == MusicState::Paused => Resume,
            4 => Next,
            _ => return None,
        };
        (stamp(&self.binding.nonce, self.last.generation, action) == tag).then_some(action)
    }

    pub fn publish(&mut self, snapshot: MusicSnapshot) -> Result<bool, SourceIssue> {
        if self.closed {
            return Err(SourceIssue::Disconnected);
        }
        snapshot.validate()?;
        if snapshot.generation != 0 && snapshot.generation < self.generation {
            return Err(SourceIssue::Reordered);
        }
        if snapshot == self.last {
            return Ok(false);
        }
        let bytes = serde_json::to_vec(&snapshot).map_err(|_| SourceIssue::Corrupt)?;
        self.mapping.slot().write(&bytes)?;
        self.generation = self.generation.max(snapshot.generation);
        self.last = snapshot;
        if unsafe { SetEvent(self.event.0) } == 0 {
            return Err(SourceIssue::Unavailable);
        }
        Ok(true)
    }

    pub fn close(&mut self) -> Result<(), SourceIssue> {
        if self.closed {
            return Ok(());
        }
        let snapshot = MusicSnapshot {
            state: MusicState::Closed,
            ..MusicSnapshot::idle()
        };
        self.publish(snapshot)?;
        self.closed = true;
        Ok(())
    }
}
impl Drop for MusicPublisher {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

/// Read-only connection to exactly the supplied producer. The UI waits on
/// `event` and `process` in its message loop; there is no sampling worker.
pub struct MusicReader {
    mapping: Mapping,
    binding: SourceBinding,
    pub(crate) event: Handle,
    pub(crate) process: Handle,
    sequence: u32,
    generation: u64,
}

impl MusicReader {
    pub(crate) fn has_update(&self) -> bool {
        let sequence = self.mapping.slot().sequence.load(Ordering::Acquire);
        sequence > self.sequence && sequence & 1 == 0
    }

    pub fn connect(profile: &Profile, binding: &SourceBinding) -> Result<Self, SourceIssue> {
        binding.validate()?;
        if binding.profile_key != profile.key() {
            return Err(SourceIssue::WrongProfile);
        }
        let process = handle(unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                0,
                binding.process_id,
            )
        })?;
        if process_created(process.0)? != binding.process_created {
            return Err(SourceIssue::WrongProcess);
        }
        if unsafe { WaitForSingleObject(process.0, 0) } != WAIT_TIMEOUT {
            return Err(SourceIssue::Disconnected);
        }
        let (name, event_name) = binding.names();
        let object = handle(unsafe { OpenFileMappingW(FILE_MAP_READ, 0, name.as_ptr()) })?;
        let mapping = Mapping::open(object, FILE_MAP_READ)?;
        let event =
            handle(unsafe { OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, 0, event_name.as_ptr()) })?;
        Ok(Self {
            mapping,
            binding: binding.clone(),
            event,
            process,
            sequence: 0,
            generation: 0,
        })
    }

    pub(crate) fn controls(&self, observation: &crate::Observation) -> Option<MusicControls> {
        let crate::Observation::Live(sample) = observation else { return None };
        self.binding.control_window?;
        matches!(sample.state, MusicState::Playing | MusicState::Paused).then(|| MusicControls {
            binding: self.binding.clone(),
            generation: sample.generation,
            playing: sample.state == MusicState::Playing,
        })
    }

    pub fn sample(&mut self) -> Result<MusicSnapshot, SourceIssue> {
        if unsafe { WaitForSingleObject(self.process.0, 0) } != WAIT_TIMEOUT {
            return Err(SourceIssue::Disconnected);
        }
        let (sequence, bytes) = self.mapping.slot().read()?;
        if sequence < self.sequence {
            return Err(SourceIssue::Reordered);
        }
        let sample = MusicSnapshot::decode(&bytes)?;
        if sample.generation != 0 && sample.generation < self.generation {
            return Err(SourceIssue::Reordered);
        }
        self.sequence = sequence;
        self.generation = self.generation.max(sample.generation);
        Ok(sample)
    }

    /// Blocking wait, useful for an explicitly owned integration host. A
    /// timeout returns false and performs no read. The native UI uses USER32's
    /// combined handle/message wait instead.
    pub fn wait_changed(&self, timeout_ms: u32) -> Result<bool, SourceIssue> {
        let handles = [self.process.0, self.event.0];
        match unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, timeout_ms) } {
            WAIT_OBJECT_0 => Err(SourceIssue::Disconnected),
            v if v == WAIT_OBJECT_0 + 1 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            _ => Err(SourceIssue::Unavailable),
        }
    }
}

pub(crate) fn self_check() -> Result<(), String> {
    let profile = Profile::open_in(
        std::env::temp_dir().join(format!("HarborIslandSelfCheck-{}", std::process::id())),
    )?;
    let mut source = MusicPublisher::new(&profile).map_err(|e| e.to_string())?;
    let mut reader =
        MusicReader::connect(&profile, &source.binding()).map_err(|e| e.to_string())?;
    if reader.sample() != Ok(MusicSnapshot::idle()) {
        return Err("活动通道初始状态失败".into());
    }
    source.close().map_err(|e| e.to_string())?;
    if !reader.wait_changed(200).map_err(|e| e.to_string())?
        || reader.sample().map_err(|e| e.to_string())?.state != MusicState::Closed
    {
        return Err("活动通道关闭通知失败".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(suffix: &str) -> Profile {
        Profile::open_in(
            std::env::temp_dir().join(format!("island-unit-{}-{suffix}", std::process::id())),
        )
        .unwrap()
    }
    fn playing(generation: u64) -> MusicSnapshot {
        MusicSnapshot {
            version: 1,
            generation,
            state: MusicState::Playing,
            title: Some("合成静音测试".into()),
            position_ms: Some(0),
            duration_ms: Some(1000),
        }
    }

    #[test]
    fn control_follows_exact_owner_generation_and_state() {
        let profile = profile("commands");
        let mut source = MusicPublisher::new(&profile).unwrap();
        source.publish(playing(4)).unwrap();
        let tag = stamp(&source.binding.nonce, 4, MusicAction::Pause);
        assert_eq!(source.action(2, tag), Some(MusicAction::Pause));
        assert_eq!(source.action(3, tag), None);
        assert_eq!(source.action(4, tag), None);
        source.publish(MusicSnapshot { state: MusicState::Paused, ..playing(4) }).unwrap();
        assert_eq!(source.action(2, tag), None);
        source.publish(playing(5)).unwrap();
        assert_eq!(source.action(2, tag), None);
        assert_eq!(source.action(2, stamp("another", 5, MusicAction::Pause)), None);
        source.close().unwrap();
        assert_eq!(source.action(4, stamp(&source.binding.nonce, 5, MusicAction::Next)), None);
    }

    #[test]
    fn local_observer_sees_new_sources_without_consuming_island_events() {
        let profile = profile("two-readers");
        let mut observer = crate::LocalMediaObserver::open(profile.clone()).unwrap();
        assert!(!observer.has_update());
        let mut source = MusicPublisher::new(&profile).unwrap();
        let mut reader = MusicReader::connect(&profile, &source.binding()).unwrap();
        let registration = MusicRegistration::new(&profile, &source.binding()).unwrap();
        assert!(observer.has_update());
        assert!(observer.poll().is_none());
        assert!(!observer.has_update());
        source.publish(playing(1)).unwrap();
        assert!(observer.has_update());
        observer.poll();
        assert!(!observer.has_update());
        assert!(reader.wait_changed(0).unwrap());
        assert_eq!(reader.sample().unwrap(), playing(1));
        source.publish(playing(2)).unwrap();
        assert!(reader.wait_changed(0).unwrap());
        assert!(observer.has_update());
        observer.poll();
        assert!(!observer.has_update());
        drop(registration);
        assert!(observer.has_update());
        assert!(observer.poll().is_none());
        source.publish(playing(3)).unwrap();
        assert!(!observer.has_update());
    }

    #[test]
    fn real_mapping_profile_lifecycle_and_no_same_value_notification() {
        let p = profile("lifecycle");
        let mut source = MusicPublisher::new(&p).unwrap();
        let ticket = SourceBinding::from_json(&source.binding().to_json()).unwrap();
        let mut reader = MusicReader::connect(&p, &ticket).unwrap();
        assert_eq!(reader.sample().unwrap(), MusicSnapshot::idle());
        assert!(!source.publish(MusicSnapshot::idle()).unwrap());
        assert!(!reader.wait_changed(0).unwrap());
        assert!(matches!(
            MusicReader::connect(&profile("other"), &ticket),
            Err(SourceIssue::WrongProfile)
        ));
        let mut stale = ticket.clone();
        stale.process_created += 1;
        assert!(matches!(
            MusicReader::connect(&p, &stale),
            Err(SourceIssue::WrongProcess)
        ));
        source.publish(playing(2)).unwrap();
        assert!(reader.wait_changed(100).unwrap());
        assert_eq!(reader.sample().unwrap(), playing(2));
        assert!(!source.publish(playing(2)).unwrap());
        assert!(!reader.wait_changed(0).unwrap());
        assert_eq!(source.publish(playing(1)), Err(SourceIssue::Reordered));
        drop(source);
        assert!(reader.wait_changed(100).unwrap());
        assert_eq!(reader.sample().unwrap().state, MusicState::Closed);
    }

    #[test]
    fn corrupt_future_busy_and_reordered_are_not_read_or_repaired_as_idle() {
        let p = profile("bad");
        let source = MusicPublisher::new(&p).unwrap();
        let mut reader = MusicReader::connect(&p, &source.binding()).unwrap();
        for (bytes, error) in [
            (b"{bad".as_slice(), SourceIssue::Corrupt),
            (
                b"{\"version\":2,\"new\":true}".as_slice(),
                SourceIssue::FutureVersion,
            ),
        ] {
            source.mapping.slot().write(bytes).unwrap();
            let before = source.mapping.slot().read().unwrap();
            assert_eq!(reader.sample(), Err(error));
            assert_eq!(source.mapping.slot().read().unwrap(), before);
        }
        source.mapping.slot().sequence.store(99, Ordering::Release);
        assert_eq!(reader.sample(), Err(SourceIssue::Busy));
        source.mapping.slot().sequence.store(100, Ordering::Release);
        source
            .mapping
            .slot()
            .write(&serde_json::to_vec(&playing(3)).unwrap())
            .unwrap();
        assert_eq!(reader.sample().unwrap(), playing(3));
        source.mapping.slot().sequence.store(2, Ordering::Release);
        assert_eq!(reader.sample(), Err(SourceIssue::Reordered));
    }

    #[test]
    fn concurrent_atomic_slot_copies_are_whole_and_bounded() {
        let slot = std::sync::Arc::new(Slot {
            sequence: Sequence::new(0),
            length: Sequence::new(0),
            data: std::array::from_fn(|_| AtomicU8::new(0)),
        });
        let producer = slot.clone();
        let thread = std::thread::spawn(move || {
            for generation in 1..=2000 {
                producer
                    .write(&serde_json::to_vec(&playing(generation)).unwrap())
                    .unwrap();
            }
        });
        for _ in 0..2000 {
            match slot.read() {
                Ok((_, bytes)) => {
                    MusicSnapshot::decode(&bytes).unwrap();
                }
                Err(SourceIssue::Busy) => {}
                other => panic!("unexpected concurrent result {other:?}"),
            }
        }
        thread.join().unwrap();
        assert_eq!(
            MusicSnapshot::decode(&slot.read().unwrap().1)
                .unwrap()
                .generation,
            2000
        );
    }

    #[test]
    fn binding_rejects_bad_fields_and_object_name_injection() {
        let source = MusicPublisher::new(&profile("ticket")).unwrap();
        let mut v = serde_json::to_value(source.binding()).unwrap();
        v["nonce"] = "../other".into();
        assert!(SourceBinding::from_json(&v.to_string()).is_err());
        assert!(SourceBinding::from_json("{}").is_err());
        let mut v = serde_json::to_value(source.binding()).unwrap();
        v["extra"] = true.into();
        assert!(SourceBinding::from_json(&v.to_string()).is_err());
    }

    #[test]
    fn idle_does_not_erase_generation_high_water_mark() {
        let p = profile("generation");
        let mut source = MusicPublisher::new(&p).unwrap();
        let mut reader = MusicReader::connect(&p, &source.binding()).unwrap();
        source.publish(playing(5)).unwrap();
        reader.sample().unwrap();
        source.publish(MusicSnapshot::idle()).unwrap();
        reader.sample().unwrap();
        assert_eq!(source.publish(playing(4)), Err(SourceIssue::Reordered));
        source
            .mapping
            .slot()
            .write(&serde_json::to_vec(&playing(4)).unwrap())
            .unwrap();
        assert_eq!(reader.sample(), Err(SourceIssue::Reordered));
        source.publish(playing(6)).unwrap();
        assert_eq!(reader.sample().unwrap(), playing(6));
    }
}

/// Profile-only rendezvous. It holds an explicit process ticket, never music
/// data or a disk path. One source owns the named lease. The one island waits
/// on this auto-reset event even before the music process exists.
pub(crate) struct MusicDirectory {
    mapping: Mapping,
    pub(crate) event: Handle,
    profile: Profile,
}

impl MusicDirectory {
    pub(crate) fn revision(&self) -> u32 {
        self.mapping.slot().sequence.load(Ordering::Acquire)
    }

    pub(crate) fn open(profile: &Profile) -> Result<Self, SourceIssue> {
        let name = format!(
            "Local\\HarborDesk.ActivityIsland.v1.{}.music-directory",
            profile.key()
        );
        let object = handle(unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                null(),
                PAGE_READWRITE,
                0,
                size_of::<Slot>() as u32,
                wide(&name).as_ptr(),
            )
        })?;
        let mapping = Mapping::open(object, FILE_MAP_READ)?;
        let event = handle(unsafe {
            CreateEventW(null(), 0, 0, wide(&format!("{name}.changed")).as_ptr())
        })?;
        Ok(Self {
            mapping,
            event,
            profile: profile.clone(),
        })
    }
    pub(crate) fn binding(&self) -> Result<Option<SourceBinding>, SourceIssue> {
        if self.revision() == 0 {
            return Ok(None);
        }
        let (_, bytes) = self.mapping.slot().read()?;
        let value: Option<SourceBinding> =
            serde_json::from_slice(&bytes).map_err(|_| SourceIssue::Corrupt)?;
        if let Some(ticket) = &value {
            ticket.validate()?;
            if ticket.profile_key != self.profile.key() {
                return Err(SourceIssue::WrongProfile);
            }
        }
        Ok(value)
    }
}

pub struct MusicRegistration {
    directory: MusicDirectory,
    writer: Mapping,
    lease: Handle,
}
impl MusicRegistration {
    pub fn attach_window(&self, window: HWND) -> Result<(), SourceIssue> {
        let mut binding = self.directory.binding()?.ok_or(SourceIssue::Disconnected)?;
        let mut owner = 0;
        unsafe { GetWindowThreadProcessId(window, &mut owner) };
        if owner != binding.process_id || owner != unsafe { GetCurrentProcessId() } {
            return Err(SourceIssue::WrongProcess);
        }
        binding.control_window = Some(window);
        self.writer.slot().write(&serde_json::to_vec(&binding).map_err(|_| SourceIssue::Corrupt)?)?;
        if unsafe { SetEvent(self.directory.event.0) } == 0 {
            return Err(SourceIssue::Unavailable);
        }
        Ok(())
    }

    pub fn new(profile: &Profile, binding: &SourceBinding) -> Result<Self, SourceIssue> {
        binding.validate()?;
        if profile.key() != binding.profile_key {
            return Err(SourceIssue::WrongProfile);
        }
        let base = format!(
            "Local\\HarborDesk.ActivityIsland.v1.{}.music-directory",
            profile.key()
        );
        let lease =
            handle(unsafe { CreateMutexW(null(), 1, wide(&format!("{base}.owner")).as_ptr()) })?;
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            return Err(SourceIssue::Busy);
        }
        let directory = MusicDirectory::open(profile)?;
        let object = handle(unsafe {
            OpenFileMappingW(FILE_MAP_READ | FILE_MAP_WRITE, 0, wide(&base).as_ptr())
        })?;
        let writer = Mapping::open(object, FILE_MAP_READ | FILE_MAP_WRITE)?;
        let result = Self {
            directory,
            writer,
            lease,
        };
        result
            .writer
            .slot()
            .write(&serde_json::to_vec(&Some(binding)).map_err(|_| SourceIssue::Corrupt)?)?;
        if unsafe { SetEvent(result.directory.event.0) } == 0 {
            return Err(SourceIssue::Unavailable);
        }
        Ok(result)
    }
}
impl Drop for MusicRegistration {
    fn drop(&mut self) {
        let _ = self.writer.slot().write(b"null");
        unsafe {
            SetEvent(self.directory.event.0);
            ReleaseMutex(self.lease.0);
        }
    }
}

#[cfg(test)]
mod directory_tests {
    use super::*;
    #[test]
    fn late_source_restart_profiles_and_exclusive_owner() {
        let p = Profile::open_in(
            std::env::temp_dir().join(format!("island-directory-{}", std::process::id())),
        )
        .unwrap();
        let directory = MusicDirectory::open(&p).unwrap();
        assert_eq!(directory.binding().unwrap(), None);
        let source = MusicPublisher::new(&p).unwrap();
        let registration = MusicRegistration::new(&p, &source.binding()).unwrap();
        assert_eq!(directory.binding().unwrap(), Some(source.binding()));
        assert!(matches!(
            MusicRegistration::new(&p, &source.binding()),
            Err(SourceIssue::Busy)
        ));
        let other = Profile::open_in(std::env::temp_dir().join("island-directory-other")).unwrap();
        assert!(matches!(
            MusicRegistration::new(&other, &source.binding()),
            Err(SourceIssue::WrongProfile)
        ));
        assert_eq!(
            MusicDirectory::open(&other).unwrap().binding().unwrap(),
            None
        );
        drop(registration);
        assert_eq!(directory.binding().unwrap(), None);
        drop(source);
        let source2 = MusicPublisher::new(&p).unwrap();
        let _registration2 = MusicRegistration::new(&p, &source2.binding()).unwrap();
        assert_eq!(directory.binding().unwrap(), Some(source2.binding()));
    }

    #[test]
    fn corrupt_future_directory_is_preserved_then_legitimate_source_recovers() {
        let p = Profile::open_in(
            std::env::temp_dir().join(format!("island-directory-corrupt-{}", std::process::id())),
        )
        .unwrap();
        let directory = MusicDirectory::open(&p).unwrap();
        let base = format!(
            "Local\\HarborDesk.ActivityIsland.v1.{}.music-directory",
            p.key()
        );
        let object = handle(unsafe {
            OpenFileMappingW(FILE_MAP_READ | FILE_MAP_WRITE, 0, wide(&base).as_ptr())
        })
        .unwrap();
        let writer = Mapping::open(object, FILE_MAP_READ | FILE_MAP_WRITE).unwrap();
        for bytes in [
            b"broken".as_slice(),
            br#"{"version":99,"foreign":true}"#.as_slice(),
        ] {
            writer.slot().write(bytes).unwrap();
            let original = writer.slot().read().unwrap();
            assert!(directory.binding().is_err());
            assert_eq!(writer.slot().read().unwrap(), original);
        }
        let source = MusicPublisher::new(&p).unwrap();
        let registration = MusicRegistration::new(&p, &source.binding()).unwrap();
        assert_eq!(directory.binding().unwrap(), Some(source.binding()));
        drop(registration);
        assert_eq!(directory.binding().unwrap(), None);
    }
}
