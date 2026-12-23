//! Native Windows Wi-Fi (WLAN API + WinRT Radio) and Bluetooth (BluetoothAPIs + WinRT Radio)
//! reader and quick-toggle backend for the Quick Control Center.

use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WifiNetworkItem {
    pub ssid: String,
    pub signal: u8,
    pub secured: bool,
    pub connected: bool,
    pub known: bool,
    pub profile_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WifiSummary {
    pub supported: bool,
    pub enabled: bool,
    pub adapter_name: String,
    pub connected_ssid: String,
    pub signal: u8,
    pub state_label: String,
    pub networks: Vec<WifiNetworkItem>,
    pub error: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BluetoothDeviceItem {
    pub name: String,
    pub address: String,
    pub connected: bool,
    pub paired: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BluetoothSummary {
    pub supported: bool,
    pub enabled: bool,
    pub state_label: String,
    pub connected_count: usize,
    pub primary_device: String,
    pub devices: Vec<BluetoothDeviceItem>,
    pub error: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RadioSummary {
    pub wifi: WifiSummary,
    pub bluetooth: BluetoothSummary,
}

impl Default for WifiSummary {
    fn default() -> Self {
        Self {
            supported: false,
            enabled: false,
            adapter_name: String::new(),
            connected_ssid: String::new(),
            signal: 0,
            state_label: "未检测到无线网卡".to_string(),
            networks: Vec::new(),
            error: String::new(),
        }
    }
}

impl Default for BluetoothSummary {
    fn default() -> Self {
        Self {
            supported: false,
            enabled: false,
            state_label: "未检测到蓝牙适配器".to_string(),
            connected_count: 0,
            primary_device: String::new(),
            devices: Vec::new(),
            error: String::new(),
        }
    }
}

impl Default for RadioSummary {
    fn default() -> Self {
        Self {
            wifi: WifiSummary::default(),
            bluetooth: BluetoothSummary::default(),
        }
    }
}

pub(crate) fn decode_ssid_bytes(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.trim().to_string(),
        Err(_) => String::from_utf8_lossy(bytes).trim().to_string(),
    }
}

pub(crate) fn format_bt_address(raw: u64) -> String {
    let b = raw.to_le_bytes();
    format!(
        "{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
        b[5], b[4], b[3], b[2], b[1], b[0]
    )
}

pub(crate) fn merge_and_sort_wifi(items: Vec<WifiNetworkItem>) -> Vec<WifiNetworkItem> {
    let mut out: Vec<WifiNetworkItem> = Vec::new();
    for item in items {
        if item.ssid.is_empty() {
            continue;
        }
        if let Some(existing) = out.iter_mut().find(|e| e.ssid == item.ssid) {
            if item.known && !existing.known {
                let prev_conn = existing.connected;
                let prev_sig = existing.signal;
                *existing = item;
                existing.connected |= prev_conn;
                existing.signal = existing.signal.max(prev_sig);
            } else {
                existing.connected |= item.connected;
                existing.signal = existing.signal.max(item.signal);
                existing.secured |= item.secured;
                if existing.profile_name.is_empty() && !item.profile_name.is_empty() {
                    existing.profile_name = item.profile_name;
                    existing.known = true;
                }
            }
        } else {
            out.push(item);
        }
    }
    out.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| b.known.cmp(&a.known))
            .then_with(|| b.signal.cmp(&a.signal))
            .then_with(|| a.ssid.cmp(&b.ssid))
    });
    out.truncate(20);
    out
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::ptr::{null, null_mut};
    use std::sync::{mpsc, Mutex, OnceLock};
    use windows::Devices::Radios::{Radio, RadioAccessStatus, RadioKind, RadioState};
    use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
    use windows_sys::Win32::Devices::Bluetooth::{
        BluetoothFindDeviceClose, BluetoothFindFirstDevice, BluetoothFindFirstRadio,
        BluetoothFindNextDevice, BluetoothFindRadioClose, BLUETOOTH_DEVICE_INFO,
        BLUETOOTH_DEVICE_SEARCH_PARAMS, BLUETOOTH_FIND_RADIO_PARAMS,
    };
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE};
    use windows_sys::Win32::NetworkManagement::WiFi::{
        dot11_BSS_type_infrastructure, wlan_connection_mode_profile,
        wlan_interface_state_connected, WlanCloseHandle, WlanConnect, WlanDisconnect,
        WlanEnumInterfaces, WlanFreeMemory, WlanGetAvailableNetworkList, WlanOpenHandle,
        WlanScan, WLAN_AVAILABLE_NETWORK_CONNECTED, WLAN_AVAILABLE_NETWORK_HAS_PROFILE,
        WLAN_AVAILABLE_NETWORK_LIST, WLAN_CONNECTION_PARAMETERS, WLAN_INTERFACE_INFO_LIST,
    };

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum RadioPower {
        Absent,
        On,
        Off,
    }

    type MtaTask = Box<dyn FnOnce() + Send + 'static>;

    fn mta_sender() -> &'static Mutex<mpsc::Sender<MtaTask>> {
        static SENDER: OnceLock<Mutex<mpsc::Sender<MtaTask>>> = OnceLock::new();
        SENDER.get_or_init(|| {
            let (tx, rx) = mpsc::channel::<MtaTask>();
            let _ = std::thread::Builder::new()
                .name("harbor-radio-mta".into())
                .spawn(move || {
                    unsafe {
                        let _ = RoInitialize(RO_INIT_MULTITHREADED);
                    }
                    while let Ok(task) = rx.recv() {
                        task();
                    }
                });
            Mutex::new(tx)
        })
    }

    fn run_in_mta<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
        let (res_tx, res_rx) = mpsc::sync_channel::<T>(1);
        let task: MtaTask = Box::new(move || {
            let val = f();
            let _ = res_tx.send(val);
        });
        let guard = mta_sender().lock().ok()?;
        guard.send(task).ok()?;
        drop(guard);
        res_rx.recv().ok()
    }

    fn radio_io_lock() -> &'static Mutex<()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(()))
    }

    fn query_winrt_radio_states() -> (RadioPower, RadioPower) {
        run_in_mta(|| {
            let mut wifi = RadioPower::Absent;
            let mut bt = RadioPower::Absent;
            let Ok(op) = Radio::GetRadiosAsync() else {
                return (wifi, bt);
            };
            let Ok(radios) = op.get() else {
                return (wifi, bt);
            };
            let count = radios.Size().unwrap_or(0);
            for idx in 0..count {
                let Ok(radio) = radios.GetAt(idx) else {
                    continue;
                };
                let Ok(kind) = radio.Kind() else {
                    continue;
                };
                let state = radio.State().unwrap_or(RadioState::Unknown);
                let mapped = if state == RadioState::On {
                    RadioPower::On
                } else {
                    RadioPower::Off
                };
                if kind == RadioKind::WiFi {
                    if wifi != RadioPower::On {
                        wifi = mapped;
                    }
                } else if kind == RadioKind::Bluetooth {
                    if bt != RadioPower::On {
                        bt = mapped;
                    }
                }
            }
            (wifi, bt)
        })
        .unwrap_or((RadioPower::Absent, RadioPower::Absent))
    }

    pub fn set_power(kind_str: &str, enabled: bool) -> Result<String, String> {
        let kind = match kind_str.trim().to_ascii_lowercase().as_str() {
            "wifi" => RadioKind::WiFi,
            "bluetooth" | "bt" => RadioKind::Bluetooth,
            _ => return Err("不支持的无线设备类型".into()),
        };
        let label = if kind == RadioKind::WiFi { "Wi-Fi" } else { "蓝牙" };
        let target = if enabled { RadioState::On } else { RadioState::Off };
        let res = run_in_mta(move || -> Result<(), String> {
            let radios = Radio::GetRadiosAsync()
                .map_err(|e| format!("无法查询系统无线电接口：{e}"))?
                .get()
                .map_err(|e| format!("读取系统无线电列表失败：{e}"))?;
            let count = radios.Size().unwrap_or(0);
            let mut found = false;
            for idx in 0..count {
                let Ok(radio) = radios.GetAt(idx) else {
                    continue;
                };
                if radio.Kind().ok() == Some(kind) {
                    found = true;
                    let status = radio
                        .SetStateAsync(target)
                        .map_err(|e| format!("切换{label}开关失败：{e}"))?
                        .get()
                        .map_err(|e| format!("等待{label}切换结果失败：{e}"))?;
                    if status != RadioAccessStatus::Allowed {
                        return Err(format!("系统拒绝切换{label}状态（请在系统隐私或网络设置中授权）"));
                    }
                }
            }
            if !found {
                return Err(format!("当前设备未检测到可用的{label}硬件"));
            }
            Ok(())
        })
        .ok_or_else(|| format!("执行{label}切换线程失败"))?;
        res?;
        Ok(format!("已{}{label}", if enabled { "开启" } else { "关闭" }))
    }

    struct WlanGuard {
        handle: HANDLE,
        iface_guid: windows_sys::core::GUID,
        adapter_name: String,
        iface_connected: bool,
    }

    impl WlanGuard {
        unsafe fn open() -> Result<Self, u32> {
            let mut version = 0u32;
            let mut handle: HANDLE = 0;
            let rc = WlanOpenHandle(2, null(), &mut version, &mut handle);
            if rc != 0 || handle == 0 {
                return Err(rc);
            }
            let mut list_ptr: *mut WLAN_INTERFACE_INFO_LIST = null_mut();
            let enum_rc = WlanEnumInterfaces(handle, null(), &mut list_ptr);
            if enum_rc != 0 || list_ptr.is_null() {
                WlanCloseHandle(handle, null());
                return Err(if enum_rc != 0 { enum_rc } else { 1168 });
            }
            let count = (*list_ptr).dwNumberOfItems as usize;
            if count == 0 {
                WlanFreeMemory(list_ptr.cast());
                WlanCloseHandle(handle, null());
                return Err(1168);
            }
            let items = std::slice::from_raw_parts((*list_ptr).InterfaceInfo.as_ptr(), count);
            let chosen = items
                .iter()
                .find(|it| it.isState == wlan_interface_state_connected)
                .unwrap_or(&items[0]);
            let guid = chosen.InterfaceGuid;
            let iface_connected = chosen.isState == wlan_interface_state_connected;
            let desc_end = chosen
                .strInterfaceDescription
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(chosen.strInterfaceDescription.len());
            let adapter_name =
                String::from_utf16_lossy(&chosen.strInterfaceDescription[..desc_end])
                    .trim()
                    .to_string();
            WlanFreeMemory(list_ptr.cast());
            Ok(Self {
                handle,
                iface_guid: guid,
                adapter_name,
                iface_connected,
            })
        }
    }

    impl Drop for WlanGuard {
        fn drop(&mut self) {
            if self.handle != 0 {
                unsafe {
                    WlanCloseHandle(self.handle, null());
                }
            }
        }
    }

    fn read_wifi(radio_power: RadioPower, trigger_scan: bool) -> WifiSummary {
        let mut summary = WifiSummary::default();
        let wlan = match unsafe { WlanGuard::open() } {
            Ok(w) => w,
            Err(code) => {
                if radio_power != RadioPower::Absent {
                    summary.supported = true;
                    summary.enabled = radio_power == RadioPower::On;
                    summary.state_label = if summary.enabled {
                        "已开启 · 未连接".to_string()
                    } else {
                        "已关闭".to_string()
                    };
                } else if code != 1168 && code != 1062 {
                    summary.error = format!("无法读取无线网卡（错误码 {code}）");
                }
                return summary;
            }
        };

        summary.supported = true;
        summary.adapter_name = wlan.adapter_name.clone();
        summary.enabled = match radio_power {
            RadioPower::Off => false,
            RadioPower::On | RadioPower::Absent => true,
        };

        if trigger_scan && summary.enabled {
            unsafe {
                let _ = WlanScan(wlan.handle, &wlan.iface_guid, null(), null(), null());
            }
            std::thread::sleep(std::time::Duration::from_millis(650));
        }

        if summary.enabled {
            let mut list_ptr: *mut WLAN_AVAILABLE_NETWORK_LIST = null_mut();
            let rc = unsafe {
                WlanGetAvailableNetworkList(
                    wlan.handle,
                    &wlan.iface_guid,
                    0,
                    null(),
                    &mut list_ptr,
                )
            };
            if rc == 0 && !list_ptr.is_null() {
                let count = unsafe { (*list_ptr).dwNumberOfItems as usize };
                let entries =
                    unsafe { std::slice::from_raw_parts((*list_ptr).Network.as_ptr(), count) };
                let mut raw_items = Vec::with_capacity(count);
                for entry in entries {
                    if entry.dot11BssType != dot11_BSS_type_infrastructure {
                        continue;
                    }
                    let len = (entry.dot11Ssid.uSSIDLength as usize).min(32);
                    if len == 0 {
                        continue;
                    }
                    let ssid = decode_ssid_bytes(&entry.dot11Ssid.ucSSID[..len]);
                    if ssid.is_empty() {
                        continue;
                    }
                    let prof_end = entry
                        .strProfileName
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(entry.strProfileName.len());
                    let profile_name =
                        String::from_utf16_lossy(&entry.strProfileName[..prof_end])
                            .trim()
                            .to_string();
                    let connected = (entry.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED) != 0;
                    let known = (entry.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE) != 0
                        && !profile_name.is_empty();
                    raw_items.push(WifiNetworkItem {
                        ssid,
                        signal: entry.wlanSignalQuality.min(100) as u8,
                        secured: entry.bSecurityEnabled != 0,
                        connected,
                        known,
                        profile_name,
                    });
                }
                unsafe {
                    WlanFreeMemory(list_ptr.cast());
                }
                summary.networks = merge_and_sort_wifi(raw_items);
            } else if rc == 5 {
                summary.error = "系统位置/Wi-Fi 权限受限，无法读取附近网络列表".to_string();
            }
        }

        if let Some(conn) = summary.networks.iter().find(|n| n.connected) {
            summary.connected_ssid = conn.ssid.clone();
            summary.signal = conn.signal;
            summary.state_label = format!("{} · {}%", conn.ssid, conn.signal);
        } else if !summary.enabled {
            summary.state_label = "已关闭".to_string();
        } else if wlan.iface_connected {
            summary.state_label = "已连接 WLAN".to_string();
        } else {
            summary.state_label = "已开启 · 未连接".to_string();
        }
        summary
    }

    pub fn connect_wifi_profile(profile_name: &str, ssid: &str) -> Result<String, String> {
        let profile = profile_name.trim();
        if profile.is_empty() {
            return Err(format!(
                "「{}」尚未在本机保存密码，请在系统 Wi-Fi 设置中首次输入密码连接",
                if ssid.trim().is_empty() { "该网络" } else { ssid.trim() }
            ));
        }
        let wlan = unsafe { WlanGuard::open() }
            .map_err(|code| format!("未找到可用无线网卡（错误码 {code}）"))?;
        let wide: Vec<u16> = profile.encode_utf16().chain(std::iter::once(0)).collect();
        let params = WLAN_CONNECTION_PARAMETERS {
            wlanConnectionMode: wlan_connection_mode_profile,
            strProfile: wide.as_ptr(),
            pDot11Ssid: null_mut(),
            pDesiredBssidList: null_mut(),
            dot11BssType: dot11_BSS_type_infrastructure,
            dwFlags: 0,
        };
        let rc = unsafe { WlanConnect(wlan.handle, &wlan.iface_guid, &params, null()) };
        if rc != 0 {
            return Err(format!("连接 Wi-Fi「{profile}」失败（错误码 {rc}）"));
        }
        std::thread::sleep(std::time::Duration::from_millis(550));
        Ok(format!("正在连接 Wi-Fi「{profile}」"))
    }

    pub fn disconnect_wifi() -> Result<String, String> {
        let wlan = unsafe { WlanGuard::open() }
            .map_err(|code| format!("未找到可用无线网卡（错误码 {code}）"))?;
        let rc = unsafe { WlanDisconnect(wlan.handle, &wlan.iface_guid, null()) };
        if rc != 0 {
            return Err(format!("断开 Wi-Fi 失败（错误码 {rc}）"));
        }
        std::thread::sleep(std::time::Duration::from_millis(260));
        Ok("已断开当前 Wi-Fi 连接".to_string())
    }

    fn read_bluetooth(radio_power: RadioPower) -> BluetoothSummary {
        let mut summary = BluetoothSummary::default();
        unsafe {
            let find_params = BLUETOOTH_FIND_RADIO_PARAMS {
                dwSize: std::mem::size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32,
            };
            let mut radio_handle: HANDLE = 0;
            let radio_find = BluetoothFindFirstRadio(&find_params, &mut radio_handle);
            let has_classic_radio = radio_find != 0;
            if has_classic_radio {
                BluetoothFindRadioClose(radio_find);
                if radio_handle != 0 {
                    CloseHandle(radio_handle);
                }
            }

            if !has_classic_radio && radio_power == RadioPower::Absent {
                return summary;
            }
            summary.supported = true;
            summary.enabled = match radio_power {
                RadioPower::On => true,
                RadioPower::Off => false,
                RadioPower::Absent => has_classic_radio,
            };

            let search = BLUETOOTH_DEVICE_SEARCH_PARAMS {
                dwSize: std::mem::size_of::<BLUETOOTH_DEVICE_SEARCH_PARAMS>() as u32,
                fReturnAuthenticated: 1,
                fReturnRemembered: 1,
                fReturnUnknown: 0,
                fReturnConnected: 1,
                fIssueInquiry: 0,
                cTimeoutMultiplier: 0,
                hRadio: 0,
            };
            let mut info: BLUETOOTH_DEVICE_INFO = std::mem::zeroed();
            info.dwSize = std::mem::size_of::<BLUETOOTH_DEVICE_INFO>() as u32;
            let dev_find = BluetoothFindFirstDevice(&search, &mut info);
            if dev_find != 0 {
                loop {
                    let end = info
                        .szName
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(info.szName.len());
                    let name = String::from_utf16_lossy(&info.szName[..end])
                        .trim()
                        .to_string();
                    let addr = format_bt_address(info.Address.Anonymous.ullLong);
                    let connected = info.fConnected != 0;
                    let paired = info.fRemembered != 0 || info.fAuthenticated != 0;
                    if !name.is_empty() && !summary.devices.iter().any(|d| d.address == addr) {
                        summary.devices.push(BluetoothDeviceItem {
                            name,
                            address: addr,
                            connected,
                            paired,
                        });
                    }
                    info = std::mem::zeroed();
                    info.dwSize = std::mem::size_of::<BLUETOOTH_DEVICE_INFO>() as u32;
                    if BluetoothFindNextDevice(dev_find, &mut info) == 0 {
                        let _ = GetLastError();
                        break;
                    }
                }
                BluetoothFindDeviceClose(dev_find);
            }
        }

        summary.devices.sort_by(|a, b| {
            b.connected
                .cmp(&a.connected)
                .then_with(|| a.name.cmp(&b.name))
        });
        summary.devices.truncate(24);
        summary.connected_count = summary.devices.iter().filter(|d| d.connected).count();
        if let Some(first_conn) = summary.devices.iter().find(|d| d.connected) {
            summary.primary_device = first_conn.name.clone();
        } else if let Some(first_paired) = summary.devices.first() {
            summary.primary_device = first_paired.name.clone();
        }

        summary.state_label = if !summary.enabled {
            "已关闭".to_string()
        } else if summary.connected_count > 0 {
            if summary.connected_count == 1 {
                summary.primary_device.clone()
            } else {
                format!("{} 等 {} 台已连接", summary.primary_device, summary.connected_count)
            }
        } else if !summary.devices.is_empty() {
            format!("已开启 · {} 台已配对", summary.devices.len())
        } else {
            "已开启 · 未连接".to_string()
        };
        summary
    }

    pub fn read_summary(scan_wifi: bool) -> RadioSummary {
        let _guard = radio_io_lock().lock().ok();
        let (wifi_power, bt_power) = query_winrt_radio_states();
        RadioSummary {
            wifi: read_wifi(wifi_power, scan_wifi),
            bluetooth: read_bluetooth(bt_power),
        }
    }
}

pub fn read_radio_summary(scan_wifi: bool) -> RadioSummary {
    #[cfg(windows)]
    {
        imp::read_summary(scan_wifi)
    }
    #[cfg(not(windows))]
    {
        let _ = scan_wifi;
        RadioSummary::default()
    }
}

pub fn set_radio_power(kind: &str, enabled: bool) -> Result<String, String> {
    #[cfg(windows)]
    {
        imp::set_power(kind, enabled)
    }
    #[cfg(not(windows))]
    {
        let _ = (kind, enabled);
        Err("仅 Windows 支持开关 Wi-Fi 与蓝牙".into())
    }
}

pub fn connect_wifi(profile_name: &str, ssid: &str) -> Result<String, String> {
    #[cfg(windows)]
    {
        imp::connect_wifi_profile(profile_name, ssid)
    }
    #[cfg(not(windows))]
    {
        let _ = (profile_name, ssid);
        Err("仅 Windows 支持连接 Wi-Fi".into())
    }
}

pub fn disconnect_wifi() -> Result<String, String> {
    #[cfg(windows)]
    {
        imp::disconnect_wifi()
    }
    #[cfg(not(windows))]
    {
        Err("仅 Windows 支持断开 Wi-Fi".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wifi_dedup_prioritizes_connected_known_and_strongest_signal() {
        let list = merge_and_sort_wifi(vec![
            WifiNetworkItem {
                ssid: "Office".into(),
                signal: 45,
                secured: true,
                connected: false,
                known: false,
                profile_name: String::new(),
            },
            WifiNetworkItem {
                ssid: "Office".into(),
                signal: 82,
                secured: true,
                connected: false,
                known: true,
                profile_name: "Office".into(),
            },
            WifiNetworkItem {
                ssid: "Xiaomi-6666_5G".into(),
                signal: 95,
                secured: true,
                connected: true,
                known: true,
                profile_name: "Xiaomi-6666_5G".into(),
            },
            WifiNetworkItem {
                ssid: "Guest".into(),
                signal: 99,
                secured: false,
                connected: false,
                known: false,
                profile_name: String::new(),
            },
        ]);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].ssid, "Xiaomi-6666_5G");
        assert!(list[0].connected);
        assert_eq!(list[1].ssid, "Office");
        assert_eq!(list[1].signal, 82);
        assert!(list[1].known);
        assert_eq!(list[2].ssid, "Guest");
    }

    #[test]
    fn formats_bluetooth_address_in_big_endian_hex() {
        assert_eq!(format_bt_address(0x0000_6468_76C5_DDC7), "64:68:76:C5:DD:C7");
    }

    #[test]
    fn live_radio_summary_reads_without_panicking() {
        let summary = read_radio_summary(false);
        assert!(summary.wifi.signal <= 100);
        assert!(summary.wifi.networks.len() <= 20);
        assert!(summary.bluetooth.devices.len() <= 24);
    }
}
