//! Native Windows WASAPI master volume, audio output device switching,
//! and DDC/CI display brightness control for the Quick Control Center.

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MasterAudio {
    pub available: bool,
    pub volume: u8,
    pub muted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioOutputDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppAudioSession {
    pub pid: u32,
    pub name: String,
    pub process_name: String,
    pub volume: u8,
    pub muted: bool,
    pub active: bool,
}

pub(crate) fn friendly_audio_app_name(stem: &str) -> String {
    match stem.to_ascii_lowercase().as_str() {
        "cloudmusic" => "网易云音乐".into(),
        "qqmusic" => "QQ音乐".into(),
        "kugou" | "kgmusic" => "酷狗音乐".into(),
        "kwmusic" | "kwbox" => "酷我音乐".into(),
        "sodamusic" | "soda" => "汽水音乐".into(),
        "bodian" | "bodianmusic" => "波点音乐".into(),
        "lx-music-desktop" | "lxmusic" => "洛雪音乐".into(),
        "spotify" => "Spotify".into(),
        "applemusic" => "Apple Music".into(),
        "yesplaymusic" => "YesPlayMusic".into(),
        "foobar2000" => "foobar2000".into(),
        "musicbee" => "MusicBee".into(),
        "aimp" => "AIMP".into(),
        "msedge" => "Microsoft Edge".into(),
        "chrome" => "Google Chrome".into(),
        "firefox" => "Firefox".into(),
        "wechat" | "weixin" => "微信".into(),
        "qq" => "QQ".into(),
        "discord" => "Discord".into(),
        "bilibili" => "哔哩哔哩".into(),
        "potplayer" | "potplayermini64" => "PotPlayer".into(),
        "vlc" => "VLC".into(),
        "harbordock" => "HarborDock".into(),
        other if !other.is_empty() => {
            let mut chars = other.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => "应用".into(),
            }
        }
        _ => "系统声音".into(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrightnessState {
    pub available: bool,
    pub percent: u8,
    pub label: String,
}

impl Default for BrightnessState {
    fn default() -> Self {
        Self {
            available: false,
            percent: 75,
            label: "显示器不支持硬件调光".to_string(),
        }
    }
}

impl Default for MasterAudio {
    fn default() -> Self {
        Self {
            available: false,
            volume: 50,
            muted: false,
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::{AudioOutputDevice, BrightnessState, MasterAudio};
    use std::{
        ffi::c_void,
        sync::{Condvar, Mutex, OnceLock},
    };
    use windows::core::{BSTR, GUID, HRESULT, PCWSTR};
    use windows::Win32::{
        Foundation::{HANDLE, POINT, PROPERTYKEY},
        Graphics::Gdi::{MonitorFromPoint, HMONITOR, MONITOR_DEFAULTTOPRIMARY},
        Media::Audio::{
            eConsole, eMultimedia, eRender, Endpoints::IAudioEndpointVolume, IMMDevice,
            IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
        },
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoInitializeSecurity, CoSetProxyBlanket,
            CoTaskMemFree, CoUninitialize, CLSCTX_ALL, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_AUTHN_LEVEL_DEFAULT, RPC_C_IMP_LEVEL_IMPERSONATE, STGM_READ,
        },
        System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE},
        System::Variant::{VARIANT, VT_I2, VT_I4, VT_UI1, VT_UI2, VT_UI4},
        System::Wmi::{
            IWbemClassObject, IWbemLocator, IWbemServices, WbemLocator,
            WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_INFINITE,
        },
    };

    const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
        pid: 14,
    };
    const CLSID_POLICY_CONFIG_CLIENT: GUID =
        GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
    const IID_IPOLICY_CONFIG: GUID =
        GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);

    #[repr(C)]
    struct PhysicalMonitor {
        h_physical_monitor: HANDLE,
        sz_physical_monitor_description: [u16; 128],
    }

    #[link(name = "dxva2")]
    extern "system" {
        fn GetNumberOfPhysicalMonitorsFromHMONITOR(
            h_monitor: HMONITOR,
            pdw_number_of_physical_monitors: *mut u32,
        ) -> i32;
        fn GetPhysicalMonitorsFromHMONITOR(
            h_monitor: HMONITOR,
            dw_physical_monitor_array_size: u32,
            p_physical_monitor_array: *mut PhysicalMonitor,
        ) -> i32;
        fn DestroyPhysicalMonitors(
            dw_physical_monitor_array_size: u32,
            p_physical_monitor_array: *const PhysicalMonitor,
        ) -> i32;
        fn GetMonitorBrightness(
            h_monitor: HANDLE,
            pdw_minimum_brightness: *mut u32,
            pdw_current_brightness: *mut u32,
            pdw_maximum_brightness: *mut u32,
        ) -> i32;
        fn SetMonitorBrightness(h_monitor: HANDLE, dw_new_brightness: u32) -> i32;
    }

    struct ComGuard(bool);
    impl ComGuard {
        unsafe fn init() -> Self {
            let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            Self(hr.is_ok())
        }
    }
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe {
                    CoUninitialize();
                }
            }
        }
    }

    unsafe fn with_endpoint<T>(
        f: impl FnOnce(&IAudioEndpointVolume) -> Result<T, String>,
    ) -> Result<T, String> {
        let _guard = ComGuard::init();
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| format!("音频枚举器不可用：{e}"))?;
        let device = enumerator
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .map_err(|e| format!("未找到默认输出音频设备：{e}"))?;
        let endpoint: IAudioEndpointVolume = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| format!("无法访问系统音量接口：{e}"))?;
        f(&endpoint)
    }

    pub fn read() -> MasterAudio {
        unsafe {
            with_endpoint(|ep| {
                let scalar = ep
                    .GetMasterVolumeLevelScalar()
                    .map_err(|e| e.to_string())?;
                let muted = ep.GetMute().map_err(|e| e.to_string())?.as_bool();
                Ok(MasterAudio {
                    available: true,
                    volume: (scalar.clamp(0.0, 1.0) * 100.0).round() as u8,
                    muted,
                })
            })
            .unwrap_or_default()
        }
    }

    pub fn read_scalar() -> (f32, bool, bool) {
        unsafe {
            with_endpoint(|ep| {
                let scalar = ep
                    .GetMasterVolumeLevelScalar()
                    .map_err(|e| e.to_string())?
                    .clamp(0.0, 1.0);
                let muted = ep.GetMute().map_err(|e| e.to_string())?.as_bool();
                Ok((scalar, muted, true))
            })
            .unwrap_or((0.5, false, false))
        }
    }

    pub fn set_scalar(scalar: f32) -> Result<(f32, bool), String> {
        let clamped = scalar.clamp(0.0, 1.0);
        unsafe {
            with_endpoint(|ep| {
                ep.SetMasterVolumeLevelScalar(clamped, std::ptr::null())
                    .map_err(|e| format!("调整系统音量失败：{e}"))?;
                if clamped > 0.001 {
                    let _ = ep.SetMute(false, std::ptr::null());
                }
                let actual = ep.GetMasterVolumeLevelScalar().unwrap_or(clamped).clamp(0.0, 1.0);
                let muted = ep.GetMute().map(|b| b.as_bool()).unwrap_or(false);
                Ok((actual, muted))
            })
        }
    }

    struct AsyncVolumeState {
        pending_scalar: Option<f32>,
        reset_endpoint: bool,
    }

    fn async_volume_queue() -> &'static (Mutex<AsyncVolumeState>, Condvar) {
        static QUEUE: OnceLock<(Mutex<AsyncVolumeState>, Condvar)> = OnceLock::new();
        QUEUE.get_or_init(|| {
            let pair = (
                Mutex::new(AsyncVolumeState {
                    pending_scalar: None,
                    reset_endpoint: false,
                }),
                Condvar::new(),
            );
            let _ = std::thread::Builder::new()
                .name("harbor-audio-writer".into())
                .spawn(|| unsafe {
                    let _com = ComGuard::init();
                    let mut cached_ep: Option<IAudioEndpointVolume> = None;
                    let q = async_volume_queue();
                    loop {
                        let (target, need_reset) = {
                            let mut guard = match q.0.lock() {
                                Ok(g) => g,
                                Err(_) => break,
                            };
                            while guard.pending_scalar.is_none() && !guard.reset_endpoint {
                                guard = match q.1.wait(guard) {
                                    Ok(g) => g,
                                    Err(_) => return,
                                };
                            }
                            let reset = guard.reset_endpoint;
                            guard.reset_endpoint = false;
                            let target = guard.pending_scalar.take();
                            (target, reset)
                        };
                        if need_reset {
                            cached_ep = None;
                        }
                        let Some(val) = target else {
                            continue;
                        };
                        let mut wrote = false;
                        if let Some(ep) = cached_ep.as_ref() {
                            if ep.SetMasterVolumeLevelScalar(val, std::ptr::null()).is_ok() {
                                if val > 0.001 {
                                    let _ = ep.SetMute(false, std::ptr::null());
                                }
                                wrote = true;
                            } else {
                                cached_ep = None;
                            }
                        }
                        if !wrote {
                            if let Ok(enumerator) = CoCreateInstance::<_, IMMDeviceEnumerator>(
                                &MMDeviceEnumerator,
                                None,
                                CLSCTX_ALL,
                            ) {
                                if let Ok(dev) = enumerator.GetDefaultAudioEndpoint(eRender, eConsole) {
                                    if let Ok(ep) = dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
                                        let _ = ep.SetMasterVolumeLevelScalar(val, std::ptr::null());
                                        if val > 0.001 {
                                            let _ = ep.SetMute(false, std::ptr::null());
                                        }
                                        cached_ep = Some(ep);
                                    }
                                }
                            }
                        }
                    }
                });
            pair
        })
    }

    pub fn set_scalar_async(scalar: f32) {
        let clamped = scalar.clamp(0.0, 1.0);
        let (lock, cv) = async_volume_queue();
        if let Ok(mut guard) = lock.lock() {
            guard.pending_scalar = Some(clamped);
            cv.notify_one();
        }
    }

    pub fn invalidate_async_endpoint() {
        let (lock, cv) = async_volume_queue();
        if let Ok(mut guard) = lock.lock() {
            guard.reset_endpoint = true;
            cv.notify_one();
        }
    }

    pub fn set_volume(percent: u8) -> Result<MasterAudio, String> {
        let clamped = percent.min(100);
        unsafe {
            with_endpoint(|ep| {
                ep.SetMasterVolumeLevelScalar(clamped as f32 / 100.0, std::ptr::null())
                    .map_err(|e| format!("调整系统音量失败：{e}"))?;
                if clamped > 0 {
                    let _ = ep.SetMute(false, std::ptr::null());
                }
                let scalar = ep
                    .GetMasterVolumeLevelScalar()
                    .unwrap_or(clamped as f32 / 100.0);
                let muted = ep.GetMute().map(|b| b.as_bool()).unwrap_or(false);
                Ok(MasterAudio {
                    available: true,
                    volume: (scalar.clamp(0.0, 1.0) * 100.0).round() as u8,
                    muted,
                })
            })
        }
    }

    pub fn toggle_mute() -> Result<MasterAudio, String> {
        unsafe {
            with_endpoint(|ep| {
                let current = ep.GetMute().map_err(|e| e.to_string())?.as_bool();
                let next = !current;
                ep.SetMute(next, std::ptr::null())
                    .map_err(|e| format!("切换静音失败：{e}"))?;
                let scalar = ep.GetMasterVolumeLevelScalar().unwrap_or(0.5);
                Ok(MasterAudio {
                    available: true,
                    volume: (scalar.clamp(0.0, 1.0) * 100.0).round() as u8,
                    muted: next,
                })
            })
        }
    }
    unsafe fn device_id(device: &IMMDevice) -> Option<String> {
        let raw = device.GetId().ok()?;
        let text = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0.cast()));
        text
    }

    pub fn list_outputs() -> Vec<AudioOutputDevice> {
        unsafe {
            let _guard = ComGuard::init();
            let Ok(enumerator): Result<IMMDeviceEnumerator, _> =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
            else {
                return Vec::new();
            };
            let default_id = enumerator
                .GetDefaultAudioEndpoint(eRender, eMultimedia)
                .ok()
                .and_then(|d| device_id(&d))
                .unwrap_or_default();
            let Ok(collection) = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else {
                return Vec::new();
            };
            let count = collection.GetCount().unwrap_or(0).min(24);
            let mut out = Vec::with_capacity(count as usize);
            for idx in 0..count {
                let Ok(device) = collection.Item(idx) else {
                    continue;
                };
                let Some(id) = device_id(&device) else {
                    continue;
                };
                let name = device
                    .OpenPropertyStore(STGM_READ)
                    .ok()
                    .and_then(|store| store.GetValue(&PKEY_DEVICE_FRIENDLY_NAME).ok())
                    .map(|val| val.to_string())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| format!("音频设备 {}", idx + 1));
                let is_default = !default_id.is_empty() && id == default_id;
                out.push(AudioOutputDevice {
                    id,
                    name,
                    is_default,
                });
            }
            out.sort_by(|a, b| b.is_default.cmp(&a.is_default).then_with(|| a.name.cmp(&b.name)));
            out
        }
    }

    pub fn set_default_output(target_id: &str) -> Result<Vec<AudioOutputDevice>, String> {
        let clean = target_id.trim();
        if clean.is_empty() {
            return Err("未指定有效的音频输出设备".into());
        }
        unsafe {
            let _guard = ComGuard::init();
            let mut raw_ptr: *mut c_void = std::ptr::null_mut();
            #[link(name = "ole32")]
            extern "system" {
                #[link_name = "CoCreateInstance"]
                fn ole_co_create_instance(
                    rclsid: *const GUID,
                    p_unk_outer: *mut c_void,
                    dw_cls_context: u32,
                    riid: *const GUID,
                    ppv: *mut *mut c_void,
                ) -> HRESULT;
            }
            let hr = ole_co_create_instance(
                &CLSID_POLICY_CONFIG_CLIENT,
                std::ptr::null_mut(),
                CLSCTX_ALL.0,
                &IID_IPOLICY_CONFIG,
                &mut raw_ptr,
            );
            if hr.is_err() || raw_ptr.is_null() {
                return Err("当前系统版本不支持直接切换默认音频设备，请在系统声音设置中切换".into());
            }
            let wide_id: Vec<u16> = clean.encode_utf16().chain(std::iter::once(0)).collect();
            let vtbl = *(raw_ptr as *const *const *const c_void);
            let set_default_fn: unsafe extern "system" fn(*mut c_void, PCWSTR, u32) -> HRESULT =
                std::mem::transmute(*vtbl.add(13));
            let release_fn: unsafe extern "system" fn(*mut c_void) -> u32 =
                std::mem::transmute(*vtbl.add(2));
            let mut any_ok = false;
            for role in [0u32, 1u32, 2u32] {
                if set_default_fn(raw_ptr, PCWSTR(wide_id.as_ptr()), role).is_ok() {
                    any_ok = true;
                }
            }
            let _ = release_fn(raw_ptr);
            if !any_ok {
                return Err("切换默认音频输出设备失败".into());
            }
        }
        Ok(list_outputs())
    }

    unsafe fn with_primary_physical_monitor<T>(
        f: impl FnOnce(HANDLE, &str) -> Result<T, String>,
    ) -> Result<T, String> {
        let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        if mon.0.is_null() {
            return Err("未检测到主显示器".into());
        }
        let mut count = 0u32;
        if GetNumberOfPhysicalMonitorsFromHMONITOR(mon, &mut count) == 0 || count == 0 {
            return Err("无法枚举物理显示器".into());
        }
        let cap = count.min(4) as usize;
        let mut monitors: Vec<PhysicalMonitor> = (0..cap)
            .map(|_| PhysicalMonitor {
                h_physical_monitor: HANDLE(std::ptr::null_mut()),
                sz_physical_monitor_description: [0u16; 128],
            })
            .collect();
        if GetPhysicalMonitorsFromHMONITOR(mon, cap as u32, monitors.as_mut_ptr()) == 0 {
            return Err("无法打开显示器硬件控制句柄".into());
        }
        let desc_len = monitors[0]
            .sz_physical_monitor_description
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(128);
        let label = String::from_utf16_lossy(&monitors[0].sz_physical_monitor_description[..desc_len])
            .trim()
            .to_string();
        let label = if label.is_empty() {
            "主显示器".to_string()
        } else {
            label
        };
        let res = f(monitors[0].h_physical_monitor, &label);
        let _ = DestroyPhysicalMonitors(cap as u32, monitors.as_ptr());
        res
    }

    unsafe fn connect_wmi_root() -> Result<IWbemServices, String> {
        let _ = CoInitializeSecurity(
            None,
            -1,
            None,
            None,
            RPC_C_AUTHN_LEVEL_DEFAULT,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
            None,
        );
        let locator: IWbemLocator =
            CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("WMI 定位器不可用：{e}"))?;
        let ns = BSTR::from("ROOT\\WMI");
        let services = locator
            .ConnectServer(&ns, &BSTR::new(), &BSTR::new(), &BSTR::new(), 0, &BSTR::new(), None)
            .map_err(|e| format!("无法连接 ROOT\\WMI：{e}"))?;
        let _ = CoSetProxyBlanket(
            &services,
            RPC_C_AUTHN_WINNT,
            RPC_C_AUTHZ_NONE,
            None,
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        );
        Ok(services)
    }

    fn read_wmi_brightness() -> Result<BrightnessState, String> {
        unsafe {
            let _guard = ComGuard::init();
            let services = connect_wmi_root()?;
            let wql = BSTR::from("WQL");
            let query = BSTR::from("SELECT CurrentBrightness FROM WmiMonitorBrightness WHERE Active=TRUE");
            let enumerator = services
                .ExecQuery(
                    &wql,
                    &query,
                    WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                    None,
                )
                .map_err(|e| format!("查询笔记本亮度失败：{e}"))?;
            let mut objects: [Option<IWbemClassObject>; 1] = [None];
            let mut returned = 0u32;
            let _ = enumerator.Next(WBEM_INFINITE, &mut objects, &mut returned);
            if returned == 0 {
                return Err("未检测到支持 WMI 调光的内置屏幕".into());
            }
            let Some(obj) = objects[0].take() else {
                return Err("未读取到内置屏幕亮度对象".into());
            };
            let prop: Vec<u16> = "CurrentBrightness".encode_utf16().chain(std::iter::once(0)).collect();
            let mut val = VARIANT::default();
            obj.Get(PCWSTR(prop.as_ptr()), 0, &mut val, None, None)
                .map_err(|e| format!("读取内置屏幕亮度属性失败：{e}"))?;
            let vt = val.Anonymous.Anonymous.vt;
            let pct_u32 = if vt == VT_UI1 {
                val.Anonymous.Anonymous.Anonymous.bVal as u32
            } else if vt == VT_UI2 {
                val.Anonymous.Anonymous.Anonymous.uiVal as u32
            } else if vt == VT_I2 {
                val.Anonymous.Anonymous.Anonymous.iVal.max(0) as u32
            } else if vt == VT_UI4 {
                val.Anonymous.Anonymous.Anonymous.ulVal
            } else if vt == VT_I4 {
                val.Anonymous.Anonymous.Anonymous.lVal.max(0) as u32
            } else {
                u32::try_from(&val)
                    .or_else(|_| i32::try_from(&val).map(|v| v.max(0) as u32))
                    .map_err(|_| "内置屏幕亮度值格式无法解析".to_string())?
            };
            Ok(BrightnessState {
                available: true,
                percent: pct_u32.min(100) as u8,
                label: "笔记本内置屏幕 (WMI)".to_string(),
            })
        }
    }

    fn set_wmi_brightness(percent: u8) -> Result<BrightnessState, String> {
        let clamped = percent.min(100);
        unsafe {
            let _guard = ComGuard::init();
            let services = connect_wmi_root()?;
            let wql = BSTR::from("WQL");
            let query = BSTR::from("SELECT * FROM WmiMonitorBrightnessMethods WHERE Active=TRUE");
            let enumerator = services
                .ExecQuery(
                    &wql,
                    &query,
                    WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                    None,
                )
                .map_err(|e| format!("查询笔记本亮度控制接口失败：{e}"))?;
            let mut objects: [Option<IWbemClassObject>; 1] = [None];
            let mut returned = 0u32;
            let _ = enumerator.Next(WBEM_INFINITE, &mut objects, &mut returned);
            if returned == 0 {
                return Err("当前设备不支持 WMI 内置屏亮度调节".into());
            }
            let Some(instance) = objects[0].take() else {
                return Err("未获取到 WMI 亮度实例".into());
            };
            let relpath_key: Vec<u16> = "__RELPATH".encode_utf16().chain(std::iter::once(0)).collect();
            let mut relpath_val = VARIANT::default();
            instance
                .Get(PCWSTR(relpath_key.as_ptr()), 0, &mut relpath_val, None, None)
                .map_err(|e| format!("读取 WMI 实例路径失败：{e}"))?;
            let relpath_str = BSTR::try_from(&relpath_val)
                .map_err(|_| "无法解析 WMI 实例路径".to_string())?;

            let class_name = BSTR::from("WmiMonitorBrightnessMethods");
            let mut class_obj: Option<IWbemClassObject> = None;
            services
                .GetObject(&class_name, Default::default(), None, Some(&mut class_obj), None)
                .map_err(|e| format!("获取 WmiMonitorBrightnessMethods 定义失败：{e}"))?;
            let class_obj = class_obj.ok_or("WMI 亮度方法类为空")?;
            let method_name: Vec<u16> = "WmiSetBrightness".encode_utf16().chain(std::iter::once(0)).collect();
            let mut in_params_def: Option<IWbemClassObject> = None;
            class_obj
                .GetMethod(PCWSTR(method_name.as_ptr()), 0, &mut in_params_def, std::ptr::null_mut())
                .map_err(|e| format!("获取 WmiSetBrightness 参数模板失败：{e}"))?;
            let in_params = in_params_def
                .ok_or("WmiSetBrightness 参数模板为空")?
                .SpawnInstance(0)
                .map_err(|e| format!("创建 WMI 参数实例失败：{e}"))?;

            let timeout_key: Vec<u16> =
                "Timeout".encode_utf16().chain(std::iter::once(0)).collect();
            let brightness_key: Vec<u16> =
                "Brightness".encode_utf16().chain(std::iter::once(0)).collect();
            // WMI COM Put() maps CIM uint32 to VT_I4 (i32) and rejects VT_UI4 (u32).
            let timeout_var = VARIANT::from(1i32);
            in_params
                .Put(PCWSTR(timeout_key.as_ptr()), 0, &timeout_var, 0)
                .map_err(|e| format!("设置 Timeout 参数失败：{e}"))?;
            let brightness_u8 = VARIANT::from(clamped);
            if in_params
                .Put(PCWSTR(brightness_key.as_ptr()), 0, &brightness_u8, 0)
                .is_err()
            {
                let brightness_i32 = VARIANT::from(clamped as i32);
                in_params
                    .Put(PCWSTR(brightness_key.as_ptr()), 0, &brightness_i32, 0)
                    .map_err(|e| format!("设置 Brightness 参数失败：{e}"))?;
            }

            let method_bstr = BSTR::from("WmiSetBrightness");
            services
                .ExecMethod(&relpath_str, &method_bstr, Default::default(), None, &in_params, None, None)
                .map_err(|e| format!("写入笔记本内置屏亮度失败：{e}"))?;
            Ok(BrightnessState {
                available: true,
                percent: clamped,
                label: "笔记本内置屏幕 (WMI)".to_string(),
            })
        }
    }

    pub fn read_brightness() -> BrightnessState {
        let ddc = unsafe {
            with_primary_physical_monitor(|handle, label| {
                let (mut min, mut cur, mut max) = (0u32, 0u32, 0u32);
                if GetMonitorBrightness(handle, &mut min, &mut cur, &mut max) == 0 || max <= min {
                    return Err("DDC/CI 未启用".into());
                }
                let pct = ((cur.saturating_sub(min) as f64 / (max - min) as f64) * 100.0)
                    .round()
                    .clamp(0.0, 100.0) as u8;
                Ok(BrightnessState {
                    available: true,
                    percent: pct,
                    label: label.to_string(),
                })
            })
        };
        if let Ok(state) = ddc {
            return state;
        }
        read_wmi_brightness().unwrap_or_default()
    }

    pub fn set_brightness(percent: u8) -> Result<BrightnessState, String> {
        let clamped = percent.min(100);
        let ddc = unsafe {
            with_primary_physical_monitor(|handle, label| {
                let (mut min, mut cur, mut max) = (0u32, 0u32, 0u32);
                if GetMonitorBrightness(handle, &mut min, &mut cur, &mut max) == 0 || max <= min {
                    return Err("当前显示器不支持 DDC/CI 硬件亮度调节".into());
                }
                let target = min
                    + (((max - min) as f64) * (clamped as f64 / 100.0)).round() as u32;
                if SetMonitorBrightness(handle, target.clamp(min, max)) == 0 {
                    return Err("写入显示器亮度失败".into());
                }
                Ok(BrightnessState {
                    available: true,
                    percent: clamped,
                    label: label.to_string(),
                })
            })
        };
        if ddc.is_ok() {
            return ddc;
        }
        set_wmi_brightness(clamped).map_err(|wmi_err| {
            let ddc_err = ddc.err().unwrap_or_default();
            format!("{ddc_err}；{wmi_err}")
        })
    }
}

pub fn read_master_audio() -> MasterAudio {
    #[cfg(windows)]
    {
        imp::read()
    }
    #[cfg(not(windows))]
    {
        MasterAudio::default()
    }
}

pub fn read_master_volume_scalar() -> (f32, bool, bool) {
    #[cfg(windows)]
    {
        imp::read_scalar()
    }
    #[cfg(not(windows))]
    {
        (0.5, false, false)
    }
}

pub fn set_master_volume_scalar(scalar: f32) -> Result<(f32, bool), String> {
    #[cfg(windows)]
    {
        imp::set_scalar(scalar)
    }
    #[cfg(not(windows))]
    {
        let _ = scalar;
        Err("仅 Windows 支持系统音量调节".into())
    }
}

pub fn set_master_volume(percent: u8) -> Result<MasterAudio, String> {
    #[cfg(windows)]
    {
        imp::set_volume(percent)
    }
    #[cfg(not(windows))]
    {
        let _ = percent;
        Err("仅 Windows 支持系统音量调节".into())
    }
}

pub fn toggle_master_mute() -> Result<MasterAudio, String> {
    #[cfg(windows)]
    {
        imp::toggle_mute()
    }
    #[cfg(not(windows))]
    {
        Err("仅 Windows 支持系统静音切换".into())
    }
}

pub fn list_audio_output_devices() -> Vec<AudioOutputDevice> {
    #[cfg(windows)]
    {
        imp::list_outputs()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

pub fn set_default_audio_output(device_id: &str) -> Result<Vec<AudioOutputDevice>, String> {
    #[cfg(windows)]
    {
        let res = imp::set_default_output(device_id);
        if res.is_ok() {
            imp::invalidate_async_endpoint();
        }
        res
    }
    #[cfg(not(windows))]
    {
        let _ = device_id;
        Err("仅 Windows 支持音频输出设备切换".into())
    }
}

/// Non-blocking coalesced master volume write for zero-lag slider dragging and mouse wheel tuning.
pub fn set_master_volume_scalar_async(scalar: f32) {
    #[cfg(windows)]
    {
        imp::set_scalar_async(scalar);
    }
    #[cfg(not(windows))]
    {
        let _ = scalar;
    }
}

pub fn read_display_brightness() -> BrightnessState {
    #[cfg(windows)]
    {
        imp::read_brightness()
    }
    #[cfg(not(windows))]
    {
        BrightnessState::default()
    }
}

pub fn set_display_brightness(percent: u8) -> Result<BrightnessState, String> {
    #[cfg(windows)]
    {
        imp::set_brightness(percent)
    }
    #[cfg(not(windows))]
    {
        let _ = percent;
        Err("仅 Windows 支持显示器硬件亮度调节".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn master_audio_read_is_bounded_and_safe() {
        let info = read_master_audio();
        assert!(info.volume <= 100);
        let outputs = list_audio_output_devices();
        assert!(outputs.len() <= 24);
        assert!(set_default_audio_output("   ").is_err());
        let br = read_display_brightness();
        assert!(br.percent <= 100);
        assert_eq!(friendly_audio_app_name("cloudmusic"), "网易云音乐");
        assert_eq!(friendly_audio_app_name("QQMusic"), "QQ音乐");
        let sessions = list_app_audio_sessions();
        assert!(sessions.len() <= 10);
    }
}
#[cfg(windows)]
mod session_mixer {
    use super::*;
    use std::collections::HashMap;
    use windows::core::Interface;
    use windows::Win32::Media::Audio::{
        eMultimedia, eRender, AudioSessionStateActive, IAudioSessionControl2,
        IAudioSessionManager2, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
    };
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    fn process_stem(pid: u32) -> Option<String> {
        if pid == 0 {
            return None;
        }
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle == 0 {
                return None;
            }
            let mut buf = vec![0u16; 512];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
            CloseHandle(handle);
            if ok == 0 || len == 0 {
                return None;
            }
            let full = String::from_utf16_lossy(&buf[..len as usize]);
            let fname = full.rsplit(['\\', '/']).next().unwrap_or("");
            let stem = fname
                .strip_suffix(".exe")
                .or_else(|| fname.strip_suffix(".EXE"))
                .unwrap_or(fname)
                .trim();
            if stem.is_empty() {
                None
            } else {
                Some(stem.to_string())
            }
        }
    }

    pub fn list_sessions() -> Vec<AppAudioSession> {
        unsafe {
            let com_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            struct Guard(bool);
            impl Drop for Guard {
                fn drop(&mut self) {
                    if self.0 {
                        unsafe { CoUninitialize() };
                    }
                }
            }
            let _g = Guard(com_ok);

            let Ok(enumerator) =
                CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
            else {
                return Vec::new();
            };
            let Ok(device) = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) else {
                return Vec::new();
            };
            let Ok(mgr) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
                return Vec::new();
            };
            let Ok(list) = mgr.GetSessionEnumerator() else {
                return Vec::new();
            };
            let count = list.GetCount().unwrap_or(0);
            let mut by_proc: HashMap<String, AppAudioSession> = HashMap::new();
            for idx in 0..count {
                let Ok(ctrl) = list.GetSession(idx) else {
                    continue;
                };
                let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                    continue;
                };
                let pid = ctrl2.GetProcessId().unwrap_or(0);
                let Some(stem) = process_stem(pid) else {
                    continue;
                };
                let key = stem.to_ascii_lowercase();
                if key.ends_with("_proxy") || key == "audiodg" {
                    continue;
                }
                let Ok(simple) = ctrl.cast::<ISimpleAudioVolume>() else {
                    continue;
                };
                let vol = (simple.GetMasterVolume().unwrap_or(1.0).clamp(0.0, 1.0) * 100.0).round()
                    as u8;
                let muted = simple.GetMute().map(|b| b.as_bool()).unwrap_or(false);
                let active = ctrl.GetState().map(|s| s == AudioSessionStateActive).unwrap_or(false);
                by_proc
                    .entry(key)
                    .and_modify(|e| {
                        if active && !e.active {
                            e.pid = pid;
                            e.volume = vol;
                            e.muted = muted;
                            e.active = true;
                        }
                    })
                    .or_insert_with(|| AppAudioSession {
                        pid,
                        name: friendly_audio_app_name(&stem),
                        process_name: stem,
                        volume: vol,
                        muted,
                        active,
                    });
            }
            let mut out: Vec<AppAudioSession> = by_proc.into_values().collect();
            out.sort_by(|a, b| b.active.cmp(&a.active).then_with(|| a.name.cmp(&b.name)));
            out.truncate(10);
            out
        }
    }

    pub fn mutate_session(
        target_pid: u32,
        target_proc: Option<&str>,
        volume: Option<u8>,
        muted: Option<bool>,
    ) -> Result<Vec<AppAudioSession>, String> {
        let proc_low = target_proc
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        unsafe {
            let com_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            struct Guard(bool);
            impl Drop for Guard {
                fn drop(&mut self) {
                    if self.0 {
                        unsafe { CoUninitialize() };
                    }
                }
            }
            let _g = Guard(com_ok);

            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                    .map_err(|e| format!("初始化音频枚举器失败：{e}"))?;
            let device = enumerator
                .GetDefaultAudioEndpoint(eRender, eMultimedia)
                .map_err(|e| format!("未找到默认音频输出设备：{e}"))?;
            let mgr: IAudioSessionManager2 = device
                .Activate(CLSCTX_ALL, None)
                .map_err(|e| format!("打开音频会话管理器失败：{e}"))?;
            let list = mgr
                .GetSessionEnumerator()
                .map_err(|e| format!("枚举应用音频会话失败：{e}"))?;
            let count = list.GetCount().unwrap_or(0);
            let mut touched = false;
            for idx in 0..count {
                let Ok(ctrl) = list.GetSession(idx) else {
                    continue;
                };
                let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                    continue;
                };
                let pid = ctrl2.GetProcessId().unwrap_or(0);
                let matched = pid == target_pid
                    || proc_low.as_deref().is_some_and(|want| {
                        process_stem(pid)
                            .map(|s| s.to_ascii_lowercase() == want)
                            .unwrap_or(false)
                    });
                if !matched {
                    continue;
                }
                if let Ok(simple) = ctrl.cast::<ISimpleAudioVolume>() {
                    if let Some(v) = volume {
                        let scalar = (v.min(100) as f32) / 100.0;
                        if simple.SetMasterVolume(scalar, std::ptr::null()).is_ok() {
                            if v > 0 {
                                let _ = simple.SetMute(false, std::ptr::null());
                            }
                            touched = true;
                        }
                    }
                    if let Some(m) = muted {
                        if simple.SetMute(m, std::ptr::null()).is_ok() {
                            touched = true;
                        }
                    }
                }
            }
            if !touched {
                return Err("未找到对应的应用音频会话".into());
            }
        }
        Ok(list_sessions())
    }
}

pub fn list_app_audio_sessions() -> Vec<AppAudioSession> {
    #[cfg(windows)]
    {
        session_mixer::list_sessions()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

pub fn set_app_audio_volume(
    pid: u32,
    process_name: Option<&str>,
    percent: u8,
) -> Result<Vec<AppAudioSession>, String> {
    #[cfg(windows)]
    {
        session_mixer::mutate_session(pid, process_name, Some(percent.min(100)), None)
    }
    #[cfg(not(windows))]
    {
        let _ = (pid, process_name, percent);
        Err("仅 Windows 支持应用独立音量调节".into())
    }
}

pub fn set_app_audio_mute(
    pid: u32,
    process_name: Option<&str>,
    muted: bool,
) -> Result<Vec<AppAudioSession>, String> {
    #[cfg(windows)]
    {
        session_mixer::mutate_session(pid, process_name, None, Some(muted))
    }
    #[cfg(not(windows))]
    {
        let _ = (pid, process_name, muted);
        Err("仅 Windows 支持应用独立静音".into())
    }
}
