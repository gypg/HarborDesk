//! Native Wi-Fi adapter. Only a user-initiated request opens a WLAN handle.
//! Ported behavior (not code): adapter selection, SSID decoding and the
//! available-network field mapping follow
//! `Lumedesktop-main/native-rebuild/platform/windows/control_center/network_controls.cpp`
//! (`Wlan`, `Utf8Name`, `Entries`).  Unlike that file, every failing call is
//! returned as a [`Problem`] instead of collapsing to an empty vector, and a
//! refresh starts a real `WlanScan` and waits for the ACM notification.

use crate::model::{
    classify_scan_control_error, classify_wlan_error, Problem, ScanWait, WifiNetwork,
};
use std::{
    ffi::c_void,
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering as AtomicOrdering},
        Arc,
    },
    time::{Duration, Instant},
};
/// How long the worker waits for the ACM scan-complete notification after
/// calling WlanScan.  It is shorter than the 6 s UI watchdog so that a
/// completed scan still reaches the window in the same request.
const SCAN_WAIT: Duration = Duration::from_secs(5);
// Two genuine scan completions on one adapter can have identical payloads.
const IGNORE_DUPLICATE_ACM_NOTICES: i32 = 0;

pub(super) struct WlanClient {
    handle: windows_sys::Win32::Foundation::HANDLE,
    interface: windows_sys::core::GUID,
    scan_event: windows_sys::Win32::Foundation::HANDLE,
    notification_context: Arc<NotificationContext>,
}

/// Passed to the ACM callback.  The callback may run on a WLAN service thread,
/// so it only stores a status and signals an event; it never touches the
/// window, the model or the list.
struct NotificationContext {
    interface: windows_sys::core::GUID,
    event: windows_sys::Win32::Foundation::HANDLE,
    /// Arm before WlanScan: an adapter can notify before that call returns.
    /// ACM reports events per interface, not per caller or request ID.
    armed: AtomicBool,
    /// `u32::MAX` means "no scan failure"; a real reason code may be 0.
    failure: AtomicU32,
}

impl NotificationContext {
    fn new(
        interface: windows_sys::core::GUID,
        event: windows_sys::Win32::Foundation::HANDLE,
    ) -> Self {
        Self {
            interface,
            event,
            armed: AtomicBool::new(false),
            failure: AtomicU32::new(u32::MAX),
        }
    }
}

unsafe extern "system" fn scan_callback(
    data: *mut windows_sys::Win32::NetworkManagement::WiFi::L2_NOTIFICATION_DATA,
    context: *mut c_void,
) {
    if data.is_null() || context.is_null() {
        return;
    }
    let data = unsafe { &*data };
    let context = unsafe { &*(context as *const NotificationContext) };
    // Only the adapter this client reads matters; other adapters' scans must
    // not complete or fail this request.
    if !guid_eq(&data.InterfaceGuid, &context.interface) {
        return;
    }
    if data.NotificationSource
        != windows_sys::Win32::NetworkManagement::WiFi::WLAN_NOTIFICATION_SOURCE_ACM
    {
        return;
    }
    if !context.armed.load(AtomicOrdering::Acquire) {
        return;
    }
    match data.NotificationCode as i32 {
        windows_sys::Win32::NetworkManagement::WiFi::wlan_notification_acm_scan_complete => unsafe {
            windows_sys::Win32::System::Threading::SetEvent(context.event);
        },
        windows_sys::Win32::NetworkManagement::WiFi::wlan_notification_acm_scan_fail => {
            // WLAN_REASON_CODE in pData; 0 means "no reason supplied".
            let reason = if data.pData.is_null() || data.dwDataSize < 4 {
                0
            } else {
                unsafe { *(data.pData as *const u32) }
            };
            context.failure.store(reason, AtomicOrdering::Release);
            unsafe {
                windows_sys::Win32::System::Threading::SetEvent(context.event);
            }
        }
        _ => {}
    }
}

fn guid_eq(a: &windows_sys::core::GUID, b: &windows_sys::core::GUID) -> bool {
    a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
}

impl WlanClient {
    pub(super) fn open() -> Result<Self, Problem> {
        unsafe {
            let mut handle: windows_sys::Win32::Foundation::HANDLE = 0;
            let mut negotiated = 0u32;
            let status = windows_sys::Win32::NetworkManagement::WiFi::WlanOpenHandle(
                2,
                std::ptr::null(),
                &mut negotiated,
                &mut handle,
            );
            if status != 0 {
                return Err(classify_wlan_error(status));
            }
            let mut list: *mut windows_sys::Win32::NetworkManagement::WiFi::WLAN_INTERFACE_INFO_LIST =
                std::ptr::null_mut();
            let status = windows_sys::Win32::NetworkManagement::WiFi::WlanEnumInterfaces(
                handle,
                std::ptr::null(),
                &mut list,
            );
            if status != 0 {
                windows_sys::Win32::NetworkManagement::WiFi::WlanCloseHandle(
                    handle,
                    std::ptr::null(),
                );
                return Err(classify_wlan_error(status));
            }
            if list.is_null() || (*list).dwNumberOfItems == 0 {
                if !list.is_null() {
                    windows_sys::Win32::NetworkManagement::WiFi::WlanFreeMemory(list.cast());
                }
                windows_sys::Win32::NetworkManagement::WiFi::WlanCloseHandle(
                    handle,
                    std::ptr::null(),
                );
                return Err(Problem::NoAdapter);
            }
            // Prefer a connected adapter, otherwise the first one.  This is
            // the behavior the reference implemented; the list covers all
            // adapters' visible networks in a later iteration.
            let count = (*list).dwNumberOfItems as usize;
            let entries = std::slice::from_raw_parts((*list).InterfaceInfo.as_ptr(), count);
            let mut chosen = None;
            let mut radio_off = false;
            let mut state_error = None;
            for entry in entries {
                match radio_is_on(handle, &entry.InterfaceGuid) {
                    Ok(true) => {
                        let connected = entry.isState
                            == windows_sys::Win32::NetworkManagement::WiFi::wlan_interface_state_connected;
                        if chosen.is_none() || connected {
                            chosen = Some(entry.InterfaceGuid);
                        }
                        if connected {
                            break;
                        }
                    }
                    Ok(false) => radio_off = true,
                    Err(problem) => {
                        state_error.get_or_insert(problem);
                    }
                }
            }
            windows_sys::Win32::NetworkManagement::WiFi::WlanFreeMemory(list.cast());
            let Some(chosen) = chosen else {
                windows_sys::Win32::NetworkManagement::WiFi::WlanCloseHandle(
                    handle,
                    std::ptr::null(),
                );
                return Err(state_error.unwrap_or(if radio_off {
                    Problem::Disabled
                } else {
                    Problem::NotReady
                }));
            };
            let mut client = Self {
                handle,
                interface: chosen,
                scan_event: 0,
                notification_context: Arc::new(NotificationContext::new(chosen, 0)),
            };
            // Registration failure is returned to the panel and `client` is
            // dropped with its WLAN handle, so the next explicit refresh opens
            // a fresh client and retries.  No cached list is relabeled as a
            // successful refresh.
            client.enable_notifications()?;
            Ok(client)
        }
    }

    /// Register for ACM scan notifications on this adapter.  Returns an error
    /// when the event cannot be created or notification registration is
    /// rejected; the refresh then fails visibly and the client is dropped.
    fn enable_notifications(&mut self) -> Result<(), Problem> {
        unsafe {
            use windows_sys::Win32::NetworkManagement::WiFi::*;
            let event = windows_sys::Win32::System::Threading::CreateEventW(
                std::ptr::null(),
                0, // auto-reset: one scan, one wait
                0,
                std::ptr::null(),
            );
            if event == 0 {
                return Err(classify_scan_control_error(
                    windows_sys::Win32::Foundation::GetLastError(),
                ));
            }
            self.scan_event = event;
            self.notification_context = Arc::new(NotificationContext::new(self.interface, event));
            let mut previous = 0u32;
            let status = WlanRegisterNotification(
                self.handle,
                WLAN_NOTIFICATION_SOURCE_ACM,
                IGNORE_DUPLICATE_ACM_NOTICES,
                Some(scan_callback),
                Arc::as_ptr(&self.notification_context).cast(),
                std::ptr::null(),
                &mut previous,
            );
            if status != 0 {
                windows_sys::Win32::Foundation::CloseHandle(event);
                self.scan_event = 0;
                self.notification_context = Arc::new(NotificationContext::new(self.interface, 0));
                return Err(classify_scan_control_error(status));
            }
            Ok(())
        }
    }

    /// Read the interface's current list only after Windows accepted a scan
    /// and a completion was observed, not on timeout or rejection.
    pub(super) fn scan_and_read(&mut self) -> Result<ScanWait, Problem> {
        unsafe {
            use windows_sys::Win32::NetworkManagement::WiFi::*;
            // Passive query: classify RF-kill before the explicit refresh scan.
            if !radio_is_on(self.handle, &self.interface)? {
                return Err(Problem::Disabled);
            }
            // `open` only succeeds after notification registration, so this
            // is an invariant check, not a degraded path.  Reading the cached
            // list here would mislabel old data as a completed refresh.
            if self.scan_event == 0 {
                return Err(Problem::ScanSetup(
                    windows_sys::Win32::Foundation::ERROR_INVALID_HANDLE,
                ));
            }
            // Discard an already signalled event before arming this wait.
            // ACM does not distinguish concurrent network clients on this interface.
            self.notification_context
                .armed
                .store(false, AtomicOrdering::Release);
            self.notification_context
                .failure
                .store(u32::MAX, AtomicOrdering::Release);
            if windows_sys::Win32::System::Threading::ResetEvent(self.scan_event) == 0 {
                return Err(classify_scan_control_error(
                    windows_sys::Win32::Foundation::GetLastError(),
                ));
            }
            self.notification_context
                .armed
                .store(true, AtomicOrdering::Release);
            let started = WlanScan(
                self.handle,
                &self.interface,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
            );
            // ERROR_BUSY means a scan started before this request is still
            // running.  Its completion notification cannot be attributed to
            // this request, so report the refusal instead of reading a list
            // and labeling it as this refresh.  Any other error is reported
            // the same way; neither is ever turned into an empty list.
            if started != 0 {
                self.notification_context
                    .armed
                    .store(false, AtomicOrdering::Release);
                return Ok(ScanWait::Rejected(started));
            }
            let deadline = Instant::now() + SCAN_WAIT;
            loop {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    self.notification_context
                        .armed
                        .store(false, AtomicOrdering::Release);
                    return Ok(ScanWait::TimedOut);
                }
                let wait_ms = remaining.as_millis().min(u32::MAX as u128) as u32;
                let waited = match windows_sys::Win32::System::Threading::WaitForSingleObject(
                    self.scan_event,
                    wait_ms,
                ) {
                    windows_sys::Win32::Foundation::WAIT_OBJECT_0 => true,
                    windows_sys::Win32::Foundation::WAIT_TIMEOUT => false,
                    other => {
                        self.notification_context
                            .armed
                            .store(false, AtomicOrdering::Release);
                        return Ok(ScanWait::Rejected(if other == u32::MAX {
                            windows_sys::Win32::Foundation::GetLastError()
                        } else {
                            other
                        }));
                    }
                };
                if waited {
                    self.notification_context
                        .armed
                        .store(false, AtomicOrdering::Release);
                    let failure = self
                        .notification_context
                        .failure
                        .load(AtomicOrdering::Acquire);
                    if failure != u32::MAX {
                        return Ok(ScanWait::Failed(failure));
                    }
                    return Ok(ScanWait::Completed(self.read_networks()?));
                }
            }
        }
    }

    fn read_networks(&mut self) -> Result<Vec<WifiNetwork>, Problem> {
        unsafe {
            use windows_sys::Win32::NetworkManagement::WiFi::*;
            let mut list: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
            let status = WlanGetAvailableNetworkList(
                self.handle,
                &self.interface,
                0,
                std::ptr::null(),
                &mut list,
            );
            if status != 0 {
                return Err(classify_wlan_error(status));
            }
            if list.is_null() {
                return Err(Problem::Failed(0));
            }
            let count = (*list).dwNumberOfItems as usize;
            let entries = std::slice::from_raw_parts((*list).Network.as_ptr(), count);
            let mut out = Vec::with_capacity(count);
            for item in entries {
                if item.dot11Ssid.uSSIDLength == 0
                    || item.dot11Ssid.uSSIDLength > 32
                    || item.dot11BssType != dot11_BSS_type_infrastructure
                {
                    continue;
                }
                let bytes = &item.dot11Ssid.ucSSID[..item.dot11Ssid.uSSIDLength as usize];
                out.push(WifiNetwork {
                    ssid: ssid_to_string(bytes),
                    signal: item.wlanSignalQuality.min(100) as u8,
                    secured: item.bSecurityEnabled != 0,
                    connected: item.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0,
                    known: item.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE != 0
                        && item.strProfileName[0] != 0,
                });
            }
            WlanFreeMemory(list.cast());
            Ok(out)
        }
    }
}

impl Drop for WlanClient {
    fn drop(&mut self) {
        if self.handle != 0 {
            unsafe {
                // Deregister before destroying the event the callback uses.
                if self.scan_event != 0 {
                    windows_sys::Win32::NetworkManagement::WiFi::WlanRegisterNotification(
                        self.handle,
                        windows_sys::Win32::NetworkManagement::WiFi::WLAN_NOTIFICATION_SOURCE_NONE,
                        0,
                        None,
                        std::ptr::null(),
                        std::ptr::null(),
                        std::ptr::null_mut(),
                    );
                }
                windows_sys::Win32::NetworkManagement::WiFi::WlanCloseHandle(
                    self.handle,
                    std::ptr::null(),
                );
                if self.scan_event != 0 {
                    windows_sys::Win32::Foundation::CloseHandle(self.scan_event);
                    self.scan_event = 0;
                }
            }
        }
    }
}

/// Read software/hardware RF state for one interface without starting a scan.
fn radio_is_on(
    handle: windows_sys::Win32::Foundation::HANDLE,
    interface: &windows_sys::core::GUID,
) -> Result<bool, Problem> {
    unsafe {
        use windows_sys::Win32::NetworkManagement::WiFi::*;
        let mut size = 0u32;
        let mut data: *mut c_void = std::ptr::null_mut();
        let mut value_type = 0;
        let status = WlanQueryInterface(
            handle,
            interface,
            wlan_intf_opcode_radio_state,
            std::ptr::null(),
            &mut size,
            &mut data,
            &mut value_type,
        );
        if status != 0 {
            return Err(classify_wlan_error(status));
        }
        if data.is_null() {
            return Err(Problem::NotReady);
        }
        let data_bytes = std::slice::from_raw_parts(
            data.cast::<u8>(),
            (size as usize).min(std::mem::size_of::<WLAN_RADIO_STATE>()),
        );
        let answer = rf_state(data_bytes);
        WlanFreeMemory(data);
        answer
    }
}

fn rf_state(bytes: &[u8]) -> Result<bool, Problem> {
    use std::mem::{offset_of, size_of};
    use windows_sys::Win32::NetworkManagement::WiFi::*;
    let word = |i| {
        bytes
            .get(i..i + 4)
            .and_then(|b| b.try_into().ok())
            .map(i32::from_le_bytes)
            .ok_or(Problem::NotReady)
    };
    let count = word(offset_of!(WLAN_RADIO_STATE, dwNumberOfPhys))?;
    if !(1..=WLAN_MAX_PHY_INDEX as i32).contains(&count) {
        return Err(Problem::NotReady);
    }
    let base = offset_of!(WLAN_RADIO_STATE, PhyRadioState);
    let step = size_of::<WLAN_PHY_RADIO_STATE>();
    if bytes.len() < base + step * count as usize {
        return Err(Problem::NotReady);
    }
    let mut all_off = true;
    for i in 0..count as usize {
        let phy = base + i * step;
        let sw = word(phy + offset_of!(WLAN_PHY_RADIO_STATE, dot11SoftwareRadioState))?;
        let hw = word(phy + offset_of!(WLAN_PHY_RADIO_STATE, dot11HardwareRadioState))?;
        if sw == dot11_radio_state_on && hw == dot11_radio_state_on {
            return Ok(true);
        }
        all_off &= sw == dot11_radio_state_off || hw == dot11_radio_state_off;
    }
    if all_off {
        Ok(false)
    } else {
        Err(Problem::NotReady)
    }
}

/// SSIDs are raw 802.11 bytes, not guaranteed UTF-8.  Try strict UTF-8 first
/// then the ANSI code page, so Chinese and legacy names both render.
fn ssid_to_string(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_string();
    }
    unsafe {
        use windows_sys::Win32::Globalization::*;
        let needed = MultiByteToWideChar(
            CP_ACP,
            0,
            bytes.as_ptr(),
            bytes.len() as i32,
            std::ptr::null_mut(),
            0,
        );
        if needed <= 0 {
            return String::from_utf8_lossy(bytes).into_owned();
        }
        let mut wide = vec![0u16; needed as usize];
        let written = MultiByteToWideChar(
            CP_ACP,
            0,
            bytes.as_ptr(),
            bytes.len() as i32,
            wide.as_mut_ptr(),
            needed,
        );
        if written <= 0 {
            return String::from_utf8_lossy(bytes).into_owned();
        }
        wide.truncate(written as usize);
        String::from_utf16_lossy(&wide)
    }
}

#[cfg(test)]
mod radio_contract {
    use super::*;

    #[test]
    fn rf_reports_distinguish_short_unknown_disabled_and_active_states() {
        use windows_sys::Win32::NetworkManagement::WiFi::{
            dot11_radio_state_off as off, dot11_radio_state_on as on,
            dot11_radio_state_unknown as unknown,
        };
        fn sample(phys: &[(i32, i32)]) -> Vec<u8> {
            let mut b = (phys.len() as u32).to_le_bytes().to_vec();
            for (i, (s, h)) in phys.iter().enumerate() {
                b.extend_from_slice(&(i as u32).to_le_bytes());
                b.extend_from_slice(&s.to_le_bytes());
                b.extend_from_slice(&h.to_le_bytes());
            }
            b
        }
        assert_eq!(rf_state(&sample(&[(on, on)])), Ok(true));
        assert_eq!(rf_state(&sample(&[(on, off), (off, on)])), Ok(false));
        assert_eq!(
            rf_state(&sample(&[(on, off), (unknown, on)])),
            Err(Problem::NotReady)
        );
        assert_eq!(rf_state(&sample(&[(off, on), (on, on)])), Ok(true));
        assert_eq!(rf_state(&sample(&[(on, on)])[..8]), Err(Problem::NotReady));
    }

    #[test]
    fn two_identical_scan_completions_wake_two_refreshes() {
        use windows_sys::Win32::{
            Foundation::{CloseHandle, WAIT_OBJECT_0},
            NetworkManagement::WiFi::{
                wlan_notification_acm_scan_complete, L2_NOTIFICATION_DATA,
                WLAN_NOTIFICATION_SOURCE_ACM,
            },
            System::Threading::{CreateEventW, WaitForSingleObject},
        };
        // Local auto-reset event; the two notifications are synthetic. Never register with WLAN.
        unsafe {
            let event = CreateEventW(std::ptr::null(), 0, 0, std::ptr::null());
            assert_ne!(event, 0);
            let guid = windows_sys::core::GUID::from_u128(17);
            let context = NotificationContext::new(guid, event);
            let mut data: L2_NOTIFICATION_DATA = std::mem::zeroed();
            data.InterfaceGuid = guid;
            data.NotificationSource = WLAN_NOTIFICATION_SOURCE_ACM;
            data.NotificationCode = wlan_notification_acm_scan_complete as u32;
            let results: Vec<_> = (0..2)
                .map(|n| {
                    context.armed.store(true, AtomicOrdering::Release);
                    // WlanRegisterNotification suppresses a notification identical to the previous one when requested.
                    if n == 0 || IGNORE_DUPLICATE_ACM_NOTICES == 0 {
                        scan_callback(
                            &mut data,
                            (&context as *const NotificationContext).cast_mut().cast(),
                        );
                    }
                    let observed = WaitForSingleObject(event, 0);
                    context.armed.store(false, AtomicOrdering::Release);
                    observed
                })
                .collect();
            CloseHandle(event);
            assert_eq!(results, [WAIT_OBJECT_0, WAIT_OBJECT_0]);
        }
    }
}
