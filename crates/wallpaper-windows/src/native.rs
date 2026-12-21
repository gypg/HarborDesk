use super::{
    classify_hresult, DesktopWallpaperFacade, ErrorKind, FacadeError, SetterResult,
    SystemBackgroundMode, WallpaperServiceState,
};
use harbor_wallpaper_core::DisplayRect;
use std::ffi::c_void;
use std::marker::PhantomData;
use std::ptr::{self, NonNull};
use std::rc::Rc;

const CLSID_DESKTOP_WALLPAPER: Guid = Guid::new(
    0xC2CF_3110,
    0x460E,
    0x4FC1,
    [0xB9, 0xD0, 0x8A, 0x1C, 0x0C, 0x9C, 0xC4, 0xBD],
);
const IID_IDESKTOP_WALLPAPER: Guid = Guid::new(
    0xB92B_56A9,
    0x8B55,
    0x4E14,
    [0x9A, 0x89, 0x01, 0x99, 0xBB, 0xB6, 0xF9, 0x3B],
);
// Keep COM activation local: in-process and LocalServer32 are allowed; remote activation is not.
const CLSCTX_INPROC_SERVER: u32 = 0x1;
const CLSCTX_LOCAL_SERVER: u32 = 0x4;
const CLSCTX_LOCAL: u32 = CLSCTX_INPROC_SERVER | CLSCTX_LOCAL_SERVER;
const COINIT_APARTMENTTHREADED: u32 = 0x2;
const MAX_COM_STRING_UNITS: usize = 32_768;
const BACKGROUND_MODE_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Wallpapers";
const BACKGROUND_MODE_VALUE: &str = "BackgroundType";
#[cfg(test)]
mod activation_tests {
    use super::{CLSCTX_LOCAL, CLSCTX_LOCAL_SERVER};

    #[test]
    fn activation_supports_local_servers_without_remote_activation() {
        assert_eq!(CLSCTX_LOCAL, 0x1 | CLSCTX_LOCAL_SERVER);
        assert_ne!(CLSCTX_LOCAL & CLSCTX_LOCAL_SERVER, 0);
        assert_eq!(CLSCTX_LOCAL & 0x10, 0); // CLSCTX_REMOTE_SERVER
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

impl Guid {
    const fn new(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> Self {
        Self {
            data1,
            data2,
            data3,
            data4,
        }
    }
}

#[repr(C)]
struct IDesktopWallpaper {
    vtable: *const IDesktopWallpaperVTable,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct NativeRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct IDesktopWallpaperVTable {
    query_interface:
        unsafe extern "system" fn(*mut IDesktopWallpaper, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut IDesktopWallpaper) -> u32,
    release: unsafe extern "system" fn(*mut IDesktopWallpaper) -> u32,
    set_wallpaper: unsafe extern "system" fn(*mut IDesktopWallpaper, *const u16, *const u16) -> i32,
    get_wallpaper:
        unsafe extern "system" fn(*mut IDesktopWallpaper, *const u16, *mut *mut u16) -> i32,
    get_monitor_device_path_at:
        unsafe extern "system" fn(*mut IDesktopWallpaper, u32, *mut *mut u16) -> i32,
    get_monitor_device_path_count:
        unsafe extern "system" fn(*mut IDesktopWallpaper, *mut u32) -> i32,
    get_monitor_rect:
        unsafe extern "system" fn(*mut IDesktopWallpaper, *const u16, *mut NativeRect) -> i32,
    set_background_color: *const c_void,
    get_background_color: *const c_void,
    set_position: unsafe extern "system" fn(*mut IDesktopWallpaper, i32) -> i32,
    get_position: unsafe extern "system" fn(*mut IDesktopWallpaper, *mut i32) -> i32,
    // Preserve the documented IDesktopWallpaper vtable slots between
    // GetPosition and GetStatus; only GetStatus is invoked here.
    set_slideshow: *const c_void,
    get_slideshow: *const c_void,
    set_slideshow_options: *const c_void,
    get_slideshow_options: *const c_void,
    advance_slideshow: *const c_void,
    get_status: unsafe extern "system" fn(*mut IDesktopWallpaper, *mut u32) -> i32,
    enable: *const c_void,
}

/// Native COM facade held on the thread whose apartment was initialized.
pub struct ComDesktopWallpaper {
    interface: NonNull<IDesktopWallpaper>,
    owns_apartment: bool,
    _not_send_or_sync: PhantomData<Rc<()>>,
}

impl ComDesktopWallpaper {
    pub(super) fn connect() -> Result<Self, FacadeError> {
        #[link(name = "ole32")]
        unsafe extern "system" {
            fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> i32;
            fn CoCreateInstance(
                class_id: *const Guid,
                outer: *mut c_void,
                context: u32,
                interface_id: *const Guid,
                result: *mut *mut c_void,
            ) -> i32;
            fn CoUninitialize();
        }

        let initialize = unsafe { CoInitializeEx(ptr::null_mut(), COINIT_APARTMENTTHREADED) };
        if initialize < 0 {
            return Err(error_from_hresult(initialize));
        }

        let mut raw = ptr::null_mut();
        let result = unsafe {
            CoCreateInstance(
                &CLSID_DESKTOP_WALLPAPER,
                ptr::null_mut(),
                CLSCTX_LOCAL,
                &IID_IDESKTOP_WALLPAPER,
                &mut raw,
            )
        };
        if result < 0 {
            unsafe { CoUninitialize() };
            return Err(error_from_hresult(result));
        }
        let interface = NonNull::new(raw.cast::<IDesktopWallpaper>()).ok_or_else(|| {
            unsafe { CoUninitialize() };
            FacadeError::new(ErrorKind::MalformedResponse)
        })?;
        Ok(Self {
            interface,
            owns_apartment: true,
            _not_send_or_sync: PhantomData,
        })
    }

    fn vtable(&self) -> &IDesktopWallpaperVTable {
        unsafe { &*self.interface.as_ref().vtable }
    }

    fn get_wide_string(
        &self,
        call: impl FnOnce(*mut *mut u16) -> i32,
        nullable: bool,
    ) -> Result<Option<String>, FacadeError> {
        let mut value = ptr::null_mut();
        let result = call(&mut value);
        if result < 0 {
            if !value.is_null() {
                co_task_mem_free(value.cast());
            }
            return Err(error_from_hresult(result));
        }
        if value.is_null() {
            return if nullable {
                Ok(None)
            } else {
                Err(FacadeError::new(ErrorKind::MalformedResponse))
            };
        }

        let decoded = unsafe { decode_wide(value) };
        co_task_mem_free(value.cast());
        decoded.map(Some)
    }
}

impl DesktopWallpaperFacade for ComDesktopWallpaper {
    fn wallpaper_service_state(&mut self) -> Result<WallpaperServiceState, FacadeError> {
        let mut state = 0u32;
        let result = unsafe { (self.vtable().get_status)(self.interface.as_ptr(), &mut state) };
        if result != 0 {
            return Err(FacadeError::with_hresult(
                ErrorKind::WallpaperModeUnavailable,
                result,
            ));
        }
        Ok(match state {
            0 => WallpaperServiceState::Normal,
            1 => WallpaperServiceState::Slideshow,
            2 => WallpaperServiceState::Disabled,
            value => WallpaperServiceState::Unsupported(value),
        })
    }

    fn system_background_mode(&mut self) -> Result<SystemBackgroundMode, FacadeError> {
        read_system_background_mode()
    }

    fn monitor_count(&mut self) -> Result<u32, FacadeError> {
        let mut count = 0;
        let result = unsafe {
            (self.vtable().get_monitor_device_path_count)(self.interface.as_ptr(), &mut count)
        };
        check_hresult(result)?;
        Ok(count)
    }

    fn monitor_id(&mut self, index: u32) -> Result<String, FacadeError> {
        let value = self.get_wide_string(
            |output| unsafe {
                (self.vtable().get_monitor_device_path_at)(self.interface.as_ptr(), index, output)
            },
            false,
        )?;
        value.ok_or_else(|| FacadeError::new(ErrorKind::MalformedResponse))
    }

    fn monitor_wallpaper(&mut self, monitor_id: &str) -> Result<Option<String>, FacadeError> {
        let monitor_id = to_wide(monitor_id);
        self.get_wide_string(
            |output| unsafe {
                (self.vtable().get_wallpaper)(self.interface.as_ptr(), monitor_id.as_ptr(), output)
            },
            true,
        )
        .map(|path| path.filter(|path| !path.is_empty()))
    }

    fn monitor_rect(&mut self, monitor_id: &str) -> Result<DisplayRect, FacadeError> {
        let monitor_id = to_wide(monitor_id);
        let mut rect = NativeRect::default();
        let result = unsafe {
            (self.vtable().get_monitor_rect)(
                self.interface.as_ptr(),
                monitor_id.as_ptr(),
                &mut rect,
            )
        };
        check_hresult(result)?;
        Ok(DisplayRect::new(
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
        ))
    }

    fn placement(&mut self) -> Result<u32, FacadeError> {
        let mut placement = 0i32;
        let result =
            unsafe { (self.vtable().get_position)(self.interface.as_ptr(), &mut placement) };
        check_hresult(result)?;
        Ok(placement as u32)
    }

    fn set_monitor_wallpaper(
        &mut self,
        monitor_id: &str,
        path: Option<&str>,
    ) -> Result<SetterResult, FacadeError> {
        let monitor_id = to_wide(monitor_id);
        let Some(path) = path else {
            return Err(FacadeError::new(ErrorKind::UnsupportedOperation));
        };
        let path = to_wide(path);
        let result = unsafe {
            (self.vtable().set_wallpaper)(
                self.interface.as_ptr(),
                monitor_id.as_ptr(),
                path.as_ptr(),
            )
        };
        // SetWallpaper documents S_OK as success; an unexpected S_FALSE does
        // not establish that a path was applied, so leave the WAL recoverable.
        setter_result(result, false)
    }

    fn set_placement(&mut self, placement: u32) -> Result<SetterResult, FacadeError> {
        let position =
            i32::try_from(placement).map_err(|_| FacadeError::new(ErrorKind::InvalidArgument))?;
        let result = unsafe { (self.vtable().set_position)(self.interface.as_ptr(), position) };
        // SetPosition explicitly documents S_FALSE as "already set".
        setter_result(result, true)
    }
}

fn read_system_background_mode() -> Result<SystemBackgroundMode, FacadeError> {
    type Hkey = *mut c_void;
    const KEY_QUERY_VALUE: u32 = 0x0001;
    const REG_DWORD: u32 = 4;
    const ERROR_SUCCESS: i32 = 0;
    const ERROR_FILE_NOT_FOUND: i32 = 2;
    const ERROR_PATH_NOT_FOUND: i32 = 3;

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegOpenKeyExW(
            key: Hkey,
            subkey: *const u16,
            options: u32,
            desired_access: u32,
            result: *mut Hkey,
        ) -> i32;
        fn RegQueryValueExW(
            key: Hkey,
            value_name: *const u16,
            reserved: *mut u32,
            value_type: *mut u32,
            data: *mut u8,
            data_size: *mut u32,
        ) -> i32;
        fn RegCloseKey(key: Hkey) -> i32;
    }

    let key_path = to_wide(BACKGROUND_MODE_KEY);
    let value_name = to_wide(BACKGROUND_MODE_VALUE);
    let current_user = 0x8000_0001u32 as i32 as isize as Hkey;
    let mut key = ptr::null_mut();
    let opened = unsafe {
        RegOpenKeyExW(
            current_user,
            key_path.as_ptr(),
            0,
            KEY_QUERY_VALUE,
            &mut key,
        )
    };
    if opened == ERROR_FILE_NOT_FOUND || opened == ERROR_PATH_NOT_FOUND {
        return Ok(SystemBackgroundMode::Unavailable);
    }
    if opened != ERROR_SUCCESS {
        return Err(FacadeError::with_hresult(
            ErrorKind::WallpaperModeUnavailable,
            opened,
        ));
    }

    let mut value_type = 0u32;
    let mut value = 0u32;
    let mut value_size = std::mem::size_of::<u32>() as u32;
    let queried = unsafe {
        RegQueryValueExW(
            key,
            value_name.as_ptr(),
            ptr::null_mut(),
            &mut value_type,
            (&mut value as *mut u32).cast(),
            &mut value_size,
        )
    };
    unsafe { RegCloseKey(key) };

    if queried == ERROR_FILE_NOT_FOUND {
        return Ok(SystemBackgroundMode::Unavailable);
    }
    if queried != ERROR_SUCCESS {
        return Err(FacadeError::with_hresult(
            ErrorKind::WallpaperModeUnavailable,
            queried,
        ));
    }
    if value_type != REG_DWORD || value_size != std::mem::size_of::<u32>() as u32 {
        return Ok(SystemBackgroundMode::Unsupported(u32::MAX));
    }
    Ok(match value {
        0 => SystemBackgroundMode::Picture,
        1 => SystemBackgroundMode::SolidColor,
        2 => SystemBackgroundMode::Slideshow,
        3 => SystemBackgroundMode::Spotlight,
        other => SystemBackgroundMode::Unsupported(other),
    })
}

impl Drop for ComDesktopWallpaper {
    fn drop(&mut self) {
        unsafe {
            let _ = (self.vtable().release)(self.interface.as_ptr());
            if self.owns_apartment {
                #[link(name = "ole32")]
                unsafe extern "system" {
                    fn CoUninitialize();
                }
                CoUninitialize();
            }
        }
    }
}

fn to_wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn decode_wide(value: *const u16) -> Result<String, FacadeError> {
    let mut length = 0usize;
    while length < MAX_COM_STRING_UNITS {
        if *value.add(length) == 0 {
            let units = std::slice::from_raw_parts(value, length);
            return String::from_utf16(units)
                .map_err(|_| FacadeError::new(ErrorKind::MalformedResponse));
        }
        length += 1;
    }
    Err(FacadeError::new(ErrorKind::MalformedResponse))
}

fn check_hresult(result: i32) -> Result<(), FacadeError> {
    if result < 0 {
        Err(error_from_hresult(result))
    } else {
        Ok(())
    }
}

fn error_from_hresult(result: i32) -> FacadeError {
    FacadeError::with_hresult(classify_hresult(result), result)
}

fn setter_result(
    result: i32,
    s_false_means_already_desired: bool,
) -> Result<SetterResult, FacadeError> {
    if result < 0 {
        return Err(error_from_hresult(result));
    }
    if result == 1 && s_false_means_already_desired {
        Ok(SetterResult::AlreadyDesired)
    } else if result == 1 {
        Err(error_from_hresult(result))
    } else {
        Ok(SetterResult::Applied)
    }
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoTaskMemFree(memory: *mut c_void);
}

fn co_task_mem_free(memory: *mut c_void) {
    unsafe { CoTaskMemFree(memory) }
}
