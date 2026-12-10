//! Synthetic Windows link writer shared by three test binaries. Never resolves or starts the target.
use std::ffi::{c_void, OsStr};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::core::GUID;
use windows_sys::Win32::System::Com::StructuredStorage::{PropVariantClear, PROPVARIANT};
use windows_sys::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemAlloc, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows_sys::Win32::System::Variant::VT_LPWSTR;
use windows_sys::Win32::UI::Shell::PropertiesSystem::{
    SHGetPropertyStoreFromParsingName, GPS_READWRITE, PROPERTYKEY,
};

const CLSID_SHELL_LINK: GUID = GUID::from_u128(0x0002_1401_0000_0000_c000_0000_0000_0046);
const IID_ISHELL_LINK_W: GUID = GUID::from_u128(0x0002_14f9_0000_0000_c000_0000_0000_0046);
const IID_IPERSIST_FILE: GUID = GUID::from_u128(0x0000_010b_0000_0000_c000_0000_0000_0046);
const IID_IPROPERTY_STORE: GUID = GUID::from_u128(0x886d_8eeb_8cf2_4446_8d02_cdba_1dbd_cf99);

const PKEY_APP_USER_MODEL_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c_2855_9f79_4b39_a8d0_e1d4_2de1_d5f3),
    pid: 5,
};

#[repr(C)]
struct IUnknownVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

#[repr(C)]
struct ShellLinkVtbl {
    unknown: IUnknownVtbl,
    get_path: unsafe extern "system" fn(*mut c_void, *mut u16, i32, *mut c_void, u32) -> i32,
    get_id_list: *const c_void,
    set_id_list: *const c_void,
    get_description: *const c_void,
    set_description: *const c_void,
    get_working_directory: *const c_void,
    set_working_directory: *const c_void,
    get_arguments: *const c_void,
    set_arguments: unsafe extern "system" fn(*mut c_void, *const u16) -> i32,
    get_hotkey: *const c_void,
    set_hotkey: *const c_void,
    get_show_cmd: *const c_void,
    set_show_cmd: *const c_void,
    get_icon_location: *const c_void,
    set_icon_location: *const c_void,
    set_relative_path: *const c_void,
    resolve: *const c_void,
    set_path: unsafe extern "system" fn(*mut c_void, *const u16) -> i32,
}

#[repr(C)]
struct PersistFileVtbl {
    unknown: IUnknownVtbl,
    get_class_id: *const c_void,
    is_dirty: *const c_void,
    load: unsafe extern "system" fn(*mut c_void, *const u16, u32) -> i32,
    save: unsafe extern "system" fn(*mut c_void, *const u16, i32) -> i32,
    save_completed: *const c_void,
    get_cur_file: *const c_void,
}

#[repr(C)]
struct PropertyStoreVtbl {
    unknown: IUnknownVtbl,
    get_count: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
    get_at: unsafe extern "system" fn(*mut c_void, u32, *mut PROPERTYKEY) -> i32,
    get_value: unsafe extern "system" fn(*mut c_void, *const PROPERTYKEY, *mut PROPVARIANT) -> i32,
    set_value:
        unsafe extern "system" fn(*mut c_void, *const PROPERTYKEY, *const PROPVARIANT) -> i32,
    commit: unsafe extern "system" fn(*mut c_void) -> i32,
}

struct ComGuard {
    uninit: bool,
}

impl ComGuard {
    fn init() -> Result<Self, i32> {
        let hr = unsafe {
            CoInitializeEx(
                null(),
                (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
            )
        };
        if hr >= 0 {
            Ok(Self { uninit: true })
        } else {
            Err(hr)
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.uninit {
            unsafe { CoUninitialize() };
        }
    }
}

struct ComPtr(*mut c_void);

impl ComPtr {
    fn ptr(&self) -> *mut c_void {
        self.0
    }
}

impl Drop for ComPtr {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let vtbl = *(self.0 as *const *const IUnknownVtbl);
                ((*vtbl).release)(self.0);
            }
        }
    }
}

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

fn create_shortcut(link: &Path, target: &Path, args: &str) {
    let mut raw: *mut c_void = null_mut();
    let hr = unsafe {
        CoCreateInstance(
            &CLSID_SHELL_LINK,
            null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_ISHELL_LINK_W,
            &mut raw,
        )
    };
    assert!(
        hr >= 0 && !raw.is_null(),
        "CoCreateInstance(ShellLink) failed: 0x{:08X}",
        hr as u32
    );
    let link_object = ComPtr(raw);
    let vtbl = unsafe { *(link_object.ptr() as *const *const ShellLinkVtbl) };

    let target_wide = wide(target.as_os_str());
    let hr = unsafe { ((*vtbl).set_path)(link_object.ptr(), target_wide.as_ptr()) };
    assert!(hr >= 0, "IShellLinkW::SetPath failed: 0x{:08X}", hr as u32);

    let arguments = wide(OsStr::new(args));
    assert!(unsafe { ((*vtbl).set_arguments)(link_object.ptr(), arguments.as_ptr()) } >= 0);
    let mut persist_raw: *mut c_void = null_mut();
    let hr = unsafe {
        ((*vtbl).unknown.query_interface)(link_object.ptr(), &IID_IPERSIST_FILE, &mut persist_raw)
    };
    assert!(
        hr >= 0 && !persist_raw.is_null(),
        "QueryInterface(IPersistFile) failed: 0x{:08X}",
        hr as u32
    );
    let persist = ComPtr(persist_raw);
    let persist_vtbl = unsafe { *(persist.ptr() as *const *const PersistFileVtbl) };
    let link_wide = wide(link.as_os_str());
    let hr = unsafe { ((*persist_vtbl).save)(persist.ptr(), link_wide.as_ptr(), 1) };
    assert!(hr >= 0, "IPersistFile::Save failed: 0x{:08X}", hr as u32);
}

fn set_aumid(link: &Path, value: &str) {
    let link_wide = wide(link.as_os_str());
    let mut raw: *mut c_void = null_mut();
    let hr = unsafe {
        SHGetPropertyStoreFromParsingName(
            link_wide.as_ptr(),
            null_mut(),
            GPS_READWRITE,
            &IID_IPROPERTY_STORE,
            &mut raw,
        )
    };
    assert!(
        hr >= 0 && !raw.is_null(),
        "SHGetPropertyStoreFromParsingName(GPS_READWRITE) failed: 0x{:08X}",
        hr as u32
    );
    let store = ComPtr(raw);
    let vtbl = unsafe { *(store.ptr() as *const *const PropertyStoreVtbl) };

    let units: Vec<u16> = value.encode_utf16().chain([0]).collect();
    let bytes = units.len() * std::mem::size_of::<u16>();
    let buffer = unsafe { CoTaskMemAlloc(bytes) } as *mut u16;
    assert!(!buffer.is_null(), "CoTaskMemAlloc failed");
    unsafe {
        std::ptr::copy_nonoverlapping(units.as_ptr(), buffer, units.len());
    }

    let mut prop: PROPVARIANT = unsafe { std::mem::zeroed() };
    prop.Anonymous.Anonymous.vt = VT_LPWSTR;
    prop.Anonymous.Anonymous.Anonymous.pwszVal = buffer;

    let hr = unsafe { ((*vtbl).set_value)(store.ptr(), &PKEY_APP_USER_MODEL_ID, &prop) };
    assert!(
        hr >= 0,
        "IPropertyStore::SetValue(AppUserModel.ID) failed: 0x{:08X}",
        hr as u32
    );
    let hr = unsafe { ((*vtbl).commit)(store.ptr()) };
    assert!(
        hr >= 0,
        "IPropertyStore::Commit failed: 0x{:08X}",
        hr as u32
    );

    unsafe {
        PropVariantClear(&mut prop);
    }
}

pub fn write(link: &Path, target: &Path, args: &str, id: Option<&str>) {
    std::thread::scope(|s| {
        s.spawn(|| {
            let _com = ComGuard::init().expect("initialize fixture STA");
            create_shortcut(link, target, args);
            if let Some(id) = id {
                set_aumid(link, id);
            }
        })
        .join()
        .unwrap()
    });
}
