//! 只读真实现场，原始 API 结果和生产消费者呈现一起落盘。
use super::*;
use windows_sys::Win32::{Devices::Bluetooth::*, NetworkManagement::WiFi::*};

fn quoted(value: &str) -> String {
    let mut text = String::from("\"");
    for c in value.chars() {
        match c {
            '"' => text.push_str("\\\""), '\\' => text.push_str("\\\\"),
            '\n' => text.push_str("\\n"), '\r' => text.push_str("\\r"), '\t' => text.push_str("\\t"),
            c if c.is_control() => text.push_str(&format!("\\u{:04x}", c as u32)),
            c => text.push(c),
        }
    }
    text.push('"'); text
}
unsafe fn raw_wifi() -> String {
    let mut version = 0; let mut handle = 0;
    let open = WlanOpenHandle(2, null(), &mut version, &mut handle);
    if open != 0 { return format!("{{\"source\":\"WlanOpenHandle\",\"code\":{open}}}"); }
    let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
    let code = WlanEnumInterfaces(handle, null(), &mut list);
    let mut interfaces = Vec::new();
    if code == 0 && !list.is_null() {
        let count = (*list).dwNumberOfItems.min(64) as usize;
        let rows = std::slice::from_raw_parts(std::ptr::addr_of!((*list).InterfaceInfo).cast::<WLAN_INTERFACE_INFO>(), count);
        for row in rows {
            let mut networks: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
            let read = WlanGetAvailableNetworkList(handle, &row.InterfaceGuid, 0, null(), &mut networks);
            let n = if read == 0 && !networks.is_null() { (*networks).dwNumberOfItems } else { 0 };
            interfaces.push(format!("{{\"state\":{},\"source\":\"WlanGetAvailableNetworkList\",\"code\":{read},\"raw_count\":{n}}}", row.isState));
            if !networks.is_null() { WlanFreeMemory(networks.cast()); }
        }
    }
    if !list.is_null() { WlanFreeMemory(list.cast()); }
    WlanCloseHandle(handle, null());
    format!("{{\"source\":\"WlanEnumInterfaces\",\"code\":{code},\"interfaces\":[{}]}}", interfaces.join(","))
}
unsafe fn raw_bluetooth() -> String {
    let params = BLUETOOTH_FIND_RADIO_PARAMS { dwSize:size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32 };
    let mut radio = 0;
    let find = BluetoothFindFirstRadio(&params, &mut radio);
    if find == 0 { return format!("{{\"source\":\"BluetoothFindFirstRadio\",\"code\":{}}}", GetLastError()); }
    BluetoothFindRadioClose(find);
    if radio != 0 { CloseHandle(radio); }
    let search = BLUETOOTH_DEVICE_SEARCH_PARAMS {
        dwSize:size_of::<BLUETOOTH_DEVICE_SEARCH_PARAMS>() as u32,
        fReturnAuthenticated:1, fReturnRemembered:1, fReturnUnknown:0, fReturnConnected:1,
        fIssueInquiry:0, cTimeoutMultiplier:0, hRadio:0,
    };
    let mut info: BLUETOOTH_DEVICE_INFO = zeroed(); info.dwSize=size_of::<BLUETOOTH_DEVICE_INFO>() as u32;
    let find = BluetoothFindFirstDevice(&search, &mut info);
    if find == 0 { return format!("{{\"source\":\"BluetoothFindFirstDevice\",\"code\":{},\"inquiry\":false}}", GetLastError()); }
    let mut rows = Vec::new();
    let end = loop {
        let length = info.szName.iter().position(|&v| v==0).unwrap_or(info.szName.len());
        rows.push(format!("{{\"name\":{},\"connected\":{},\"paired\":{}}}", quoted(&String::from_utf16_lossy(&info.szName[..length])), info.fConnected!=0, info.fRemembered!=0 || info.fAuthenticated!=0));
        info=zeroed(); info.dwSize=size_of::<BLUETOOTH_DEVICE_INFO>() as u32;
        if BluetoothFindNextDevice(find, &mut info)==0 { break GetLastError(); }
    };
    BluetoothFindDeviceClose(find);
    format!("{{\"source\":\"BluetoothFindNextDevice\",\"code\":{end},\"inquiry\":false,\"devices\":[{}]}}",rows.join(","))
}
pub fn observe_devices(path: &Path) -> Result<(), String> {
    let raw_wifi = unsafe { raw_wifi() };
    let raw_bluetooth = unsafe { raw_bluetooth() };
    let h = create_mode(false, None, true)?;
    let _window = Window(h);
    let mut observations = Vec::new();
    for (id, page) in [(12, Page::Wifi), (13, Page::Bluetooth)] {
        action(h, id); action(h, KICK);
        let deadline = Instant::now()+Duration::from_secs(8);
        while app(|a| a.model.radio.loading(page)) == Some(true) && Instant::now()<deadline {
            poll(h); std::thread::sleep(Duration::from_millis(20));
        }
        let view = app(|a| a.model.view()).unwrap();
        observations.push(format!("{{\"page\":{},\"summary\":{},\"body\":{},\"problem\":{},\"rows\":{}}}",
            quoted(&format!("{page:?}")), quoted(&view.summary), quoted(&body(h)),
            quoted(&format!("{:?}", app(|a| a.model.radio.problem(page)).flatten())),
            app(|a| a.model.radio.row_count(page)).unwrap()));
    }
    // 实际 Explorer 只读，不请求焦点或菜单。
    let tray = match harbor_tray_bridge::read_items() {
        Ok(items) => format!("{{\"source\":\"UIA read_items\",\"items\":[{}]}}",items.iter().map(|item|
            format!("{{\"name\":{},\"has_identity\":{}}}",quoted(&item.name),item.identity.is_some())).collect::<Vec<_>>().join(",")),
        Err(e) => format!("{{\"source\":\"UIA read_items\",\"error\":{}}}", quoted(&e.to_string())),
    };
    check(unsafe{IsWindowVisible(h)}==0, "真实观察意外显示窗口")?;
    std::fs::write(path, format!("{{\"kind\":\"真实Windows只读观察\",\"raw_wifi\":{raw_wifi},\"raw_classic_bluetooth\":{raw_bluetooth},\"consumer\":[{}],\"tray\":{tray},\"hardware_conditions\":\"F04–F06需要对应物理设备与原现场；本次按实际结果记录\"}}",observations.join(","))).map_err(|e|e.to_string())
}
