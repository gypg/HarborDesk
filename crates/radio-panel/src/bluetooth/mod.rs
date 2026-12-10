//! Classic Bluetooth: cached paired / connected devices across local radios, without inquiry.
use crate::model::{classify_bluetooth_error, BtDevice, Problem};
fn paired_search() -> windows_sys::Win32::Devices::Bluetooth::BLUETOOTH_DEVICE_SEARCH_PARAMS {
    use windows_sys::Win32::Devices::Bluetooth::BLUETOOTH_DEVICE_SEARCH_PARAMS;
    BLUETOOTH_DEVICE_SEARCH_PARAMS {
        dwSize: std::mem::size_of::<BLUETOOTH_DEVICE_SEARCH_PARAMS>() as u32,
        fReturnAuthenticated: 1,
        fReturnRemembered: 1,
        fReturnUnknown: 0,
        fReturnConnected: 1,
        fIssueInquiry: 0,
        cTimeoutMultiplier: 0,
        // A null hRadio is the documented all-local-radios scope. This is a
        // cached connected/remembered device read, not discovery of strangers.
        hRadio: 0,
    }
}

pub(super) fn read_paired_bluetooth() -> Result<Vec<BtDevice>, Problem> {
    unsafe {
        use windows_sys::Win32::Devices::Bluetooth::*;
        let find_params = BLUETOOTH_FIND_RADIO_PARAMS {
            dwSize: std::mem::size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32,
        };
        let mut radio: windows_sys::Win32::Foundation::HANDLE = 0;
        let find = BluetoothFindFirstRadio(&find_params, &mut radio);
        if find == 0 {
            let code = windows_sys::Win32::Foundation::GetLastError();
            return Err(classify_bluetooth_error(code));
        }
        // The probe distinguishes "no radio" from "radio with no devices".
        // Do not restrict the actual query to the first radio that happened to enumerate.
        BluetoothFindRadioClose(find);
        if radio != 0 {
            windows_sys::Win32::Foundation::CloseHandle(radio);
        }
        let mut devices = Vec::new();
        let mut info: BLUETOOTH_DEVICE_INFO = std::mem::zeroed();
        info.dwSize = std::mem::size_of::<BLUETOOTH_DEVICE_INFO>() as u32;
        let search = paired_search();
        let device_find = BluetoothFindFirstDevice(&search, &mut info);
        if device_find != 0 {
            loop {
                let mut name_units = info.szName.to_vec();
                let len = name_units
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(name_units.len());
                name_units.truncate(len);
                devices.push(BtDevice {
                    name: String::from_utf16_lossy(&name_units),
                    connected: info.fConnected != 0,
                    paired: info.fRemembered != 0 || info.fAuthenticated != 0,
                });
                info = std::mem::zeroed();
                info.dwSize = std::mem::size_of::<BLUETOOTH_DEVICE_INFO>() as u32;
                if BluetoothFindNextDevice(device_find, &mut info) == 0 {
                    let code = windows_sys::Win32::Foundation::GetLastError();
                    if code == 259 {
                        break;
                    }
                    // A mid-enumeration error must not return the partial
                    // list as if it were complete.
                    BluetoothFindDeviceClose(device_find);
                    return Err(classify_bluetooth_error(code));
                }
            }
            BluetoothFindDeviceClose(device_find);
        } else {
            let code = windows_sys::Win32::Foundation::GetLastError();
            // ERROR_NO_MORE_ITEMS means the radio has no remembered devices:
            // a genuine empty list, not a failure.
            if code != 259 {
                return Err(classify_bluetooth_error(code));
            }
        }
        Ok(devices)
    }
}

#[cfg(test)]
mod radio_contract {
    use super::*;
    #[test]
    fn speaker_on_second_radio_is_in_scope_without_discovery() {
        let query = paired_search();
        let paired_on = [123, 456]; // Synthetic radio handles; neither is passed to the OS.
        let found: Vec<_> = paired_on
            .into_iter()
            .filter(|&r| query.hRadio == 0 || query.hRadio == r)
            .collect();
        assert_eq!(found, [123, 456]);
        assert_eq!(
            (
                query.fReturnAuthenticated,
                query.fReturnRemembered,
                query.fReturnConnected
            ),
            (1, 1, 1)
        );
        assert_eq!((query.fReturnUnknown, query.fIssueInquiry), (0, 0));
    }
}
