//! Minimal WinRT/COM bridge for `Windows.Devices.Geolocation.Geolocator`.
//!
//! `windows-sys` 0.52 exposes COM and windowing but not WinRT activation, so
//! this module resolves the five RuntimeObject exports we need dynamically and
//! declares the exact vtable prefixes for the four interfaces involved. The
//! declarations mirror the Windows SDK metadata; each slot index is documented
//! next to its use so a future SDK change is a local edit, not a rewrite.
//!
//! Ownership rules used throughout:
//! - Every `*mut c_void` returned through an out-parameter is one owned
//!   reference; it is released exactly once by [`ComPtr`]'s `Drop`.
//! - `QI` results are independent interface pointers and are released
//!   separately from the object they were queried from.
//! - The blocking waits never hold a reference across a thread boundary.

use std::ffi::c_void;
use std::time::Instant;

use windows_sys::Win32::Foundation::{HMODULE, HWND};
use windows_sys::Win32::System::Com::{
    CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetForegroundWindow, GetWindowThreadProcessId, IsWindow, IsWindowVisible, GA_ROOT,
};

use crate::entry::{validate_entry, EntryProbe};
use crate::error::Error;
use crate::fix::GeoFix;
use crate::flight::{self, Claim};
use crate::position::{decide, StatusDecision};
use crate::session::{Backend, Poll, Session, Step};
use crate::POSITION_BUDGET;

type HR = i32;
/// `RPC_E_CHANGED_MODE`: the thread already joined a different apartment.
/// 0x80010106, not 0x80010172 (which is an unrelated RPC error).
const RPC_E_CHANGED_MODE: HR = 0x8001_0106u32 as i32;
const E_ILLEGAL_METHOD_CALL: HR = 0x8000_000Eu32 as i32;

const RO_INIT_SINGLETHREADED: i32 = 0;

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

/// WinRT `TimeSpan`: a signed 64-bit count of 100 ns ticks. Declared as a
/// record so the ABI stays correct on 32-bit targets too.
#[repr(C)]
#[derive(Clone, Copy)]
struct TimeSpan {
    duration: i64,
}

// ---------------------------------------------------------------------------
// GUIDs (Windows SDK metadata: Windows.Devices.Geolocation).
// ---------------------------------------------------------------------------

const IID_GEOLOCATOR: Guid = Guid::new(
    0xa9c3bf62,
    0x4524,
    0x4989,
    [0x8a, 0xa9, 0xde, 0x01, 0x9d, 0x2e, 0x55, 0x1f],
);
const IID_GEOLOCATOR_STATICS: Guid = Guid::new(
    0x9a8e7571,
    0x2df5,
    0x4591,
    [0x9f, 0x87, 0xeb, 0x5f, 0xd8, 0x94, 0xe9, 0xb7],
);
/// IActivationFactory: what `RoGetActivationFactory` always implements, and
/// the only way to reach an instance interface such as `IGeolocator`.
const IID_ACTIVATION_FACTORY: Guid = Guid::new(
    0x00000035,
    0x0000,
    0x0000,
    [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
);
/// IAsyncInfo is the well-known WinRT async base interface.
const IID_ASYNC_INFO: Guid = Guid::new(
    0x00000036,
    0x0000,
    0x0000,
    [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
);

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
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
    fn as_win(self) -> windows_sys::core::GUID {
        windows_sys::core::GUID {
            data1: self.data1,
            data2: self.data2,
            data3: self.data3,
            data4: self.data4,
        }
    }
}

// ---------------------------------------------------------------------------
// RuntimeObject entry points (combase.dll). Declared locally to avoid pulling
// the full `windows` crate and its GNU import-library tooling.
// ---------------------------------------------------------------------------

// Resolved through LoadLibraryW/GetProcAddress instead of import libraries:
// the project's GNU toolchain ships no combase import lib, and adding one is
// outside this crate's scope. The functions are stable OS exports since
// Windows 8.
struct RuntimeApi {
    ro_initialize: unsafe extern "system" fn(i32) -> HR,
    ro_uninitialize: unsafe extern "system" fn(),
    ro_get_activation_factory: unsafe extern "system" fn(
        *mut c_void,
        *const windows_sys::core::GUID,
        *mut *mut c_void,
    ) -> HR,
    windows_create_string: unsafe extern "system" fn(*const u16, u32, *mut *mut c_void) -> HR,
    windows_delete_string: unsafe extern "system" fn(*mut c_void) -> HR,
}

impl RuntimeApi {
    fn load() -> Result<Self, Error> {
        unsafe {
            let module: HMODULE = LoadLibraryW(wide("combase.dll").as_ptr());
            if module == 0 {
                return Err(Error::Unsupported);
            }
            macro_rules! resolve {
                ($name:literal, $ty:ty) => {{
                    let proc = GetProcAddress(module, concat!($name, "\0").as_ptr());
                    if proc.is_none() {
                        return Err(Error::Unsupported);
                    }
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(proc.unwrap())
                }};
            }
            Ok(Self {
                ro_initialize: resolve!("RoInitialize", unsafe extern "system" fn(i32) -> HR),
                ro_uninitialize: resolve!("RoUninitialize", unsafe extern "system" fn()),
                ro_get_activation_factory: resolve!(
                    "RoGetActivationFactory",
                    unsafe extern "system" fn(
                        *mut c_void,
                        *const windows_sys::core::GUID,
                        *mut *mut c_void,
                    ) -> HR
                ),
                windows_create_string: resolve!(
                    "WindowsCreateString",
                    unsafe extern "system" fn(*const u16, u32, *mut *mut c_void) -> HR
                ),
                windows_delete_string: resolve!(
                    "WindowsDeleteString",
                    unsafe extern "system" fn(*mut c_void) -> HR
                ),
            })
        }
    }
}

/// Process-wide handle to the WinRT entry points.
static RUNTIME: std::sync::OnceLock<Result<RuntimeApi, Error>> = std::sync::OnceLock::new();

fn runtime() -> Result<&'static RuntimeApi, Error> {
    match RUNTIME.get_or_init(RuntimeApi::load) {
        Ok(api) => Ok(api),
        Err(e) => Err(e.clone()),
    }
}

// ---------------------------------------------------------------------------
// Interface vtable prefixes.
//
// WinRT vtables begin with IUnknown (3 slots) then IInspectable (3 slots).
// Each interface lists only the methods it adds; slot indices below are
// relative to the whole vtable, base included.
// ---------------------------------------------------------------------------

type QueryInterfaceFn =
    unsafe extern "system" fn(*mut c_void, *const windows_sys::core::GUID, *mut *mut c_void) -> HR;
type AddRefFn = unsafe extern "system" fn(*mut c_void) -> u32;
type ReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;

#[repr(C)]
struct InspectableVtbl {
    query_interface: QueryInterfaceFn,
    add_ref: AddRefFn,
    release: ReleaseFn,
    get_iids: unsafe extern "system" fn(*mut c_void, *mut u32, *mut *mut Guid) -> HR,
    get_runtime_class_name: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HR,
    get_trust_level: unsafe extern "system" fn(*mut c_void, *mut i32) -> HR,
}

/// IAsyncInfo: Id, get_Status, get_ErrorCode, Cancel, Close → slots 6..=10.
#[repr(C)]
struct AsyncInfoVtbl {
    base: InspectableVtbl,
    get_id: unsafe extern "system" fn(*mut c_void, *mut u32) -> HR,
    get_status: unsafe extern "system" fn(*mut c_void, *mut i32) -> HR,
    get_error_code: unsafe extern "system" fn(*mut c_void, *mut HR) -> HR,
    cancel: unsafe extern "system" fn(*mut c_void) -> HR,
    close: unsafe extern "system" fn(*mut c_void) -> HR,
}

/// IAsyncOperation<T>: SetCompleted, get_Completed, GetResults → slots 6..=8.
#[repr(C)]
struct AsyncOperationVtbl {
    base: InspectableVtbl,
    set_completed: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HR,
    get_completed: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HR,
    get_results: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HR,
}

/// Same slot layout, but the result is a WinRT enum (4-byte value written into
/// the caller's slot rather than an interface pointer).
#[repr(C)]
struct AsyncOperationResultsVtbl {
    base: InspectableVtbl,
    set_completed: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HR,
    get_completed: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HR,
    get_results_i32: unsafe extern "system" fn(*mut c_void, *mut i32) -> HR,
}

/// IActivationFactory: ActivateInstance → slot 6.
#[repr(C)]
struct ActivationFactoryVtbl {
    base: InspectableVtbl,
    activate_instance: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HR,
}

/// IGeolocatorStatics: RequestAccessAsync → slot 6.
#[repr(C)]
struct GeolocatorStaticsVtbl {
    base: InspectableVtbl,
    request_access_async: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HR,
}

/// IGeolocator. Slots after the 6-slot base:
/// 6 DesiredAccuracy, 7 SetDesiredAccuracy, 8 MovementThreshold,
/// 9 SetMovementThreshold, 10 ReportInterval, 11 SetReportInterval,
/// 12 LocationStatus, 13 GetGeopositionAsync,
/// 14 GetGeopositionAsyncWithAgeAndTimeout, 15 PositionChanged, ...
#[repr(C)]
struct GeolocatorVtbl {
    base: InspectableVtbl,
    desired_accuracy: unsafe extern "system" fn(*mut c_void, *mut i32) -> HR,
    set_desired_accuracy: unsafe extern "system" fn(*mut c_void, i32) -> HR,
    movement_threshold: unsafe extern "system" fn(*mut c_void, *mut f64) -> HR,
    set_movement_threshold: unsafe extern "system" fn(*mut c_void, f64) -> HR,
    report_interval: unsafe extern "system" fn(*mut c_void, *mut u32) -> HR,
    set_report_interval: unsafe extern "system" fn(*mut c_void, u32) -> HR,
    location_status: unsafe extern "system" fn(*mut c_void, *mut i32) -> HR,
    get_geoposition_async: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HR,
    get_geoposition_with_budget:
        unsafe extern "system" fn(*mut c_void, TimeSpan, TimeSpan, *mut *mut c_void) -> HR,
    position_changed: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> HR,
    remove_position_changed: unsafe extern "system" fn(*mut c_void, i64) -> HR,
    status_changed: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> HR,
    remove_status_changed: unsafe extern "system" fn(*mut c_void, i64) -> HR,
}

/// IGeoposition: Coordinate → slot 6.
#[repr(C)]
struct GeopositionVtbl {
    base: InspectableVtbl,
    coordinate: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HR,
}

/// IGeocoordinate: Latitude(6), Longitude(7), Altitude(8), Accuracy(9), ...
///
/// `Altitude` is a nullable `IReference<Double>`, not an `f64`: its out slot is
/// an interface pointer (`*mut *mut c_void`). We never read it, but the slot
/// has to stay pointer-sized or `Accuracy` would land on the wrong offset.
/// `Accuracy` is the first scalar after it.
#[repr(C)]
struct GeocoordinateVtbl {
    base: InspectableVtbl,
    latitude: unsafe extern "system" fn(*mut c_void, *mut f64) -> HR,
    longitude: unsafe extern "system" fn(*mut c_void, *mut f64) -> HR,
    altitude: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HR,
    accuracy: unsafe extern "system" fn(*mut c_void, *mut f64) -> HR,
}

// ---------------------------------------------------------------------------
// COM reference wrapper.
// ---------------------------------------------------------------------------

/// Owns exactly one COM reference and releases it on drop.
struct ComPtr(*mut c_void);

impl ComPtr {
    fn from_owned(ptr: *mut c_void) -> Option<Self> {
        if ptr.is_null() {
            None
        } else {
            Some(Self(ptr))
        }
    }
    fn as_raw(&self) -> *mut c_void {
        self.0
    }
    /// Reads the object's vtable pointer; the returned reference borrows the
    /// vtable, which lives as long as the COM server, not the object.
    fn vtable<T>(&self) -> &T {
        debug_assert!(!self.0.is_null());
        unsafe { &*(*(self.0 as *const *const T)) }
    }
}

impl Drop for ComPtr {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let vt = *(self.0 as *const *const InspectableVtbl);
                ((*vt).release)(self.0);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// HSTRING helpers.
// ---------------------------------------------------------------------------

struct HString(*mut c_void);

impl HString {
    fn create(value: &str) -> Result<Self, Error> {
        let api = runtime()?;
        let utf16: Vec<u16> = value.encode_utf16().collect();
        let mut raw: *mut c_void = std::ptr::null_mut();
        let hr =
            unsafe { (api.windows_create_string)(utf16.as_ptr(), utf16.len() as u32, &mut raw) };
        if hr < 0 {
            return Err(Error::from_hresult("WindowsCreateString", hr));
        }
        Ok(Self(raw))
    }
    fn as_raw(&self) -> *mut c_void {
        self.0
    }
}

impl Drop for HString {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                if let Ok(api) = runtime() {
                    (api.windows_delete_string)(self.0);
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Activation and async handling.
// ---------------------------------------------------------------------------

fn activation_factory(class_name: &str, iid: Guid) -> Result<ComPtr, Error> {
    let api = runtime()?;
    let hstr = HString::create(class_name)?;
    let win_guid = iid.as_win();
    let mut raw: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { (api.ro_get_activation_factory)(hstr.as_raw(), &win_guid, &mut raw) };
    if hr < 0 {
        return Err(match hr as u32 {
            0x8004_0111 | 0x8004_0154 => Error::Unsupported,
            _ => Error::from_hresult("RoGetActivationFactory(Geolocator)", hr),
        });
    }
    ComPtr::from_owned(raw).ok_or_else(|| Error::Platform("activation factory was null".into()))
}

/// An `IAsyncOperation<T>` plus its `IAsyncInfo` view. Both references are
/// kept because the operation's own slots are needed for `GetResults`.
struct AsyncWaiter {
    op: ComPtr,
    info: ComPtr,
}

enum AsyncState {
    Pending,
    Done,
    Failed(Error),
}

impl AsyncWaiter {
    fn attach(op: ComPtr, what: &str) -> Result<Self, Error> {
        let win_iid = IID_ASYNC_INFO.as_win();
        let mut info: *mut c_void = std::ptr::null_mut();
        let qhr = unsafe {
            let base = op.vtable::<InspectableVtbl>();
            (base.query_interface)(op.as_raw(), &win_iid, &mut info)
        };
        if qhr < 0 {
            return Err(Error::from_hresult(
                &format!("{what}: QueryInterface(IAsyncInfo)"),
                qhr,
            ));
        }
        let info = ComPtr::from_owned(info)
            .ok_or_else(|| Error::Platform(format!("{what}: IAsyncInfo was null")))?;
        Ok(Self { op, info })
    }

    /// Reads status once. Never sleeps, never pumps messages, never cancels.
    fn state(&self, what: &str) -> AsyncState {
        let vt = self.info.vtable::<AsyncInfoVtbl>();
        let mut status = -1i32;
        let hr = unsafe { (vt.get_status)(self.info.as_raw(), &mut status) };
        if hr < 0 {
            return AsyncState::Failed(Error::from_hresult(&format!("{what}: get_Status"), hr));
        }
        match status {
            crate::position::ASYNC_COMPLETED => AsyncState::Done,
            crate::position::ASYNC_STARTED => AsyncState::Pending,
            crate::position::ASYNC_CANCELED => AsyncState::Failed(Error::Cancelled),
            crate::position::ASYNC_ERROR => {
                let mut code = 0i32;
                let code_hr = unsafe { (vt.get_error_code)(self.info.as_raw(), &mut code) };
                if code_hr < 0 {
                    return AsyncState::Failed(Error::from_hresult(
                        &format!("{what}: get_ErrorCode"),
                        code_hr,
                    ));
                }
                AsyncState::Failed(Error::from_hresult(what, code))
            }
            other => AsyncState::Failed(Error::Platform(format!("unknown AsyncStatus {other}"))),
        }
    }

    fn cancel(&self) {
        let vt = self.info.vtable::<AsyncInfoVtbl>();
        unsafe {
            let _ = (vt.cancel)(self.info.as_raw());
            let _ = (vt.close)(self.info.as_raw());
        }
    }

    fn access_status(&self) -> Result<i32, Error> {
        let mut status = -1i32;
        unsafe {
            let vt = self.op.vtable::<AsyncOperationResultsVtbl>();
            let hr = (vt.get_results_i32)(self.op.as_raw(), &mut status);
            if hr < 0 {
                return Err(Error::from_hresult("RequestAccessAsync: GetResults", hr));
            }
        }
        Ok(status)
    }

    fn geoposition(&self) -> Result<ComPtr, Error> {
        let mut position: *mut c_void = std::ptr::null_mut();
        unsafe {
            let vt = self.op.vtable::<AsyncOperationVtbl>();
            let hr = (vt.get_results)(self.op.as_raw(), &mut position);
            if hr < 0 {
                return Err(Error::from_hresult("GetGeopositionAsync: GetResults", hr));
            }
        }
        ComPtr::from_owned(position).ok_or(Error::NoPosition)
    }
}

fn read_coordinate(position: &ComPtr) -> Result<GeoFix, Error> {
    let mut coord_raw: *mut c_void = std::ptr::null_mut();
    unsafe {
        let vt = position.vtable::<GeopositionVtbl>();
        let hr = (vt.coordinate)(position.as_raw(), &mut coord_raw);
        if hr < 0 {
            return Err(Error::from_hresult("Geoposition.Coordinate", hr));
        }
    }
    let coord = ComPtr::from_owned(coord_raw).ok_or(Error::NoPosition)?;
    let vt = coord.vtable::<GeocoordinateVtbl>();
    let mut latitude = 0.0f64;
    let mut longitude = 0.0f64;
    unsafe {
        let lat_hr = (vt.latitude)(coord.as_raw(), &mut latitude);
        if lat_hr < 0 {
            return Err(Error::from_hresult("Geocoordinate.Latitude", lat_hr));
        }
        let lon_hr = (vt.longitude)(coord.as_raw(), &mut longitude);
        if lon_hr < 0 {
            return Err(Error::from_hresult("Geocoordinate.Longitude", lon_hr));
        }
    }
    // Accuracy is advisory: a provider that cannot report it still has a
    // usable latitude/longitude. `GeoFix::new` turns a failed/NaN/negative
    // reading into 0.0 instead of discarding the fix.
    let mut accuracy = 0.0f64;
    let _ = unsafe { (vt.accuracy)(coord.as_raw(), &mut accuracy) };
    GeoFix::new(latitude, longitude, accuracy)
}

// ---------------------------------------------------------------------------
// Win32 probe used by the entry check.
// ---------------------------------------------------------------------------

struct Win32Probe;

impl EntryProbe for Win32Probe {
    fn is_window(&self, window: usize) -> bool {
        unsafe { IsWindow(window as HWND) != 0 }
    }
    fn is_visible(&self, window: usize) -> bool {
        unsafe { IsWindowVisible(window as HWND) != 0 }
    }
    fn window_thread(&self, window: usize) -> u32 {
        unsafe { GetWindowThreadProcessId(window as HWND, std::ptr::null_mut()) }
    }
    fn window_process(&self, window: usize) -> u32 {
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(window as HWND, &mut pid);
        }
        pid
    }
    fn current_thread(&self) -> u32 {
        unsafe { GetCurrentThreadId() }
    }
    fn current_process(&self) -> u32 {
        unsafe { windows_sys::Win32::System::Threading::GetCurrentProcessId() }
    }
    fn root(&self, window: usize) -> usize {
        unsafe { GetAncestor(window as HWND, GA_ROOT) as usize }
    }
    fn foreground_root(&self) -> usize {
        unsafe {
            let fg = GetForegroundWindow();
            if fg == 0 {
                0
            } else {
                GetAncestor(fg, GA_ROOT) as usize
            }
        }
    }
}

// ---------------------------------------------------------------------------
// UI-thread backend.
// ---------------------------------------------------------------------------

struct ComGuard(bool);
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

struct RoGuard(&'static RuntimeApi);
impl Drop for RoGuard {
    fn drop(&mut self) {
        unsafe { (self.0.ro_uninitialize)() };
    }
}

struct WinrtBackend {
    statics: ComPtr,
    access: Option<AsyncWaiter>,
    position: Option<AsyncWaiter>,
    locator: Option<ComPtr>,
    claim: Option<Claim>,
    // Field order is drop order. `RoUninitialize` must run before
    // `CoUninitialize`, so the WinRT guard is declared first.
    // Present only when this call actually initialized the WinRT apartment;
    // a pre-existing apartment must not be torn down by us.
    _ro: Option<RoGuard>,
    _com: ComGuard,
}

impl WinrtBackend {
    fn new() -> Result<Self, Error> {
        let api = runtime()?;
        // The window thread usually has no apartment yet. `RPC_E_CHANGED_MODE`
        // means it already joined another apartment (typically MTA). We do not
        // create a second apartment elsewhere to work around that: the call
        // stays on this thread and, if the platform refuses to show consent
        // from a non-STA UI thread, the returned HRESULT becomes a typed error
        // and the caller keeps its manual place.
        let init = unsafe {
            CoInitializeEx(
                std::ptr::null(),
                (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
            )
        };
        if init < 0 && init != RPC_E_CHANGED_MODE {
            return Err(Error::from_hresult("CoInitializeEx", init));
        }
        let com = ComGuard(init >= 0);

        let ro = unsafe { (api.ro_initialize)(RO_INIT_SINGLETHREADED) };
        if ro < 0 && ro != RPC_E_CHANGED_MODE {
            return Err(Error::from_hresult("RoInitialize", ro));
        }
        // Every successful RoInitialize (S_OK or S_FALSE) must be balanced by
        // one RoUninitialize. RPC_E_CHANGED_MODE is the only case where this
        // call did not join the apartment and must not tear it down.
        let ro_guard = if ro >= 0 { Some(RoGuard(api)) } else { None };

        let statics = activation_factory(
            "Windows.Devices.Geolocation.Geolocator",
            IID_GEOLOCATOR_STATICS,
        )?;
        Ok(Self {
            statics,
            access: None,
            position: None,
            locator: None,
            claim: None,
            _com: com,
            _ro: ro_guard,
        })
    }

    fn take_claim(&mut self, claim: Claim) {
        self.claim = Some(claim);
    }
}

impl Backend for WinrtBackend {
    fn request_access(&mut self) -> Result<(), Error> {
        let mut raw: *mut c_void = std::ptr::null_mut();
        let hr = unsafe {
            let vt = self.statics.vtable::<GeolocatorStaticsVtbl>();
            (vt.request_access_async)(self.statics.as_raw(), &mut raw)
        };
        if hr < 0 {
            return Err(Error::from_hresult("RequestAccessAsync", hr));
        }
        let op = ComPtr::from_owned(raw)
            .ok_or_else(|| Error::Platform("RequestAccessAsync returned null".into()))?;
        self.access = Some(AsyncWaiter::attach(op, "RequestAccessAsync")?);
        Ok(())
    }

    fn begin_position(&mut self) -> Result<(), Error> {
        // The async consent object is finished with; release it before
        // creating the geolocator so the dialog's resources cannot keep a
        // reference alive for the rest of the session.
        self.access = None;
        // Instance interfaces are not implemented by the activation factory;
        // the documented path is ActivateInstance then QueryInterface.
        let class_factory = activation_factory(
            "Windows.Devices.Geolocation.Geolocator",
            IID_ACTIVATION_FACTORY,
        )?;
        let instance = {
            let vt = class_factory.vtable::<ActivationFactoryVtbl>();
            let mut instance: *mut c_void = std::ptr::null_mut();
            let hr = unsafe { (vt.activate_instance)(class_factory.as_raw(), &mut instance) };
            if hr < 0 {
                return Err(Error::from_hresult("Geolocator.ActivateInstance", hr));
            }
            ComPtr::from_owned(instance)
                .ok_or_else(|| Error::Platform("Geolocator instance was null".into()))?
        };
        let mut locator_raw: *mut c_void = std::ptr::null_mut();
        let win_iid = IID_GEOLOCATOR.as_win();
        let qhr = unsafe {
            let base = instance.vtable::<InspectableVtbl>();
            (base.query_interface)(instance.as_raw(), &win_iid, &mut locator_raw)
        };
        if qhr < 0 {
            return Err(Error::from_hresult("QueryInterface(IGeolocator)", qhr));
        }
        let locator = ComPtr::from_owned(locator_raw)
            .ok_or_else(|| Error::Platform("IGeolocator was null".into()))?;
        let vt = locator.vtable::<GeolocatorVtbl>();
        let mut status = -1i32;
        unsafe {
            let hr = (vt.location_status)(locator.as_raw(), &mut status);
            if hr < 0 {
                return Err(Error::from_hresult("Geolocator.LocationStatus", hr));
            }
        }
        match decide(status) {
            StatusDecision::Proceed => {}
            StatusDecision::Fail(err) => return Err(err),
        }

        // Buffered age 0 gives a fresh fix; the platform timeout is the sensor
        // budget, the session deadline is what bounds our polling.
        let mut raw: *mut c_void = std::ptr::null_mut();
        let age = TimeSpan { duration: 0 };
        let timeout = TimeSpan {
            duration: (POSITION_BUDGET.as_secs() as i64) * 10_000_000i64,
        };
        let hr =
            unsafe { (vt.get_geoposition_with_budget)(locator.as_raw(), age, timeout, &mut raw) };
        if hr == E_ILLEGAL_METHOD_CALL {
            return Err(Error::Platform(
                "Geolocator not ready (E_ILLEGAL_METHOD_CALL)".into(),
            ));
        }
        if hr < 0 {
            return Err(Error::from_hresult("GetGeopositionAsync", hr));
        }
        let op = ComPtr::from_owned(raw)
            .ok_or_else(|| Error::Platform("GetGeopositionAsync returned null".into()))?;
        self.position = Some(AsyncWaiter::attach(op, "GetGeopositionAsync")?);
        self.locator = Some(locator);
        Ok(())
    }

    fn poll(&mut self) -> Result<Step, Error> {
        if self.position.is_none() {
            let access = self
                .access
                .as_ref()
                .ok_or_else(|| Error::Platform("consent was never requested".into()))?;
            return match access.state("RequestAccessAsync") {
                AsyncState::Pending => Ok(Step::Pending),
                AsyncState::Failed(error) => Err(error),
                AsyncState::Done => match access.access_status()? {
                    1 => Ok(Step::ConsentGranted),
                    2 => Ok(Step::ConsentDenied),
                    0 => Ok(Step::AccessUnspecified),
                    other => Err(Error::from_access_status(other)),
                },
            };
        }
        let waiter = self.position.as_ref().expect("checked above");
        match waiter.state("GetGeopositionAsync") {
            AsyncState::Pending => Ok(Step::Pending),
            AsyncState::Failed(error) => Err(error),
            AsyncState::Done => {
                let position = waiter.geoposition()?;
                read_coordinate(&position).map(Step::PositionReady)
            }
        }
    }

    fn cancel(&mut self) {
        if let Some(position) = &self.position {
            position.cancel();
        } else if let Some(access) = &self.access {
            access.cancel();
        }
        self.access = None;
        self.position = None;
        self.locator = None;
    }
}

/// An in-flight authorization/read that belongs to the calling UI thread.
/// Dropping it cancels the platform operation and releases the process-wide
/// single-flight slot.
pub struct Pending {
    session: Session<WinrtBackend>,
    /// The window this attempt was started for. Used by the panel to refuse
    /// reinstating a handle whose window has gone away.
    window: isize,
}

impl Pending {
    /// Non-blocking status check. Call from the window's timer.
    pub fn poll(&mut self) -> Poll {
        self.session.poll(Instant::now())
    }

    /// Cooperative cancel for window close / navigation away.
    pub fn cancel(&mut self) {
        self.session.cancel();
    }

    /// Owner window passed to [`start`]. The value is opaque; callers compare
    /// it with the handle they poll from.
    pub fn window(&self) -> isize {
        self.window
    }
}

/// Starts the first consent request on the calling thread.
///
/// Fails with [`Error::UiThreadRequired`] unless `window` is this process's
/// visible foreground top-level window and the caller owns its thread. That
/// check is what separates this entry point from the old background-STA call:
/// no WinRT object is created before it passes.
pub fn start(window: isize) -> Result<Pending, Error> {
    validate_entry(window as usize, &Win32Probe)?;

    static PROVIDER: flight::SingleFlight = flight::SingleFlight::new();
    let claim = PROVIDER.claim()?;
    let mut backend = WinrtBackend::new()?;
    backend.take_claim(claim);
    // `Session::begin` drives `request_access`; if it fails, the backend (and
    // with it the single-flight claim) is dropped before the error returns.
    let session = Session::begin(backend, Instant::now())?;
    Ok(Pending { session, window })
}

// ---------------------------------------------------------------------------
// Compile-time sanity: keep raw-pointer slots used (prevents accidental dead
// code removal of vtable shape documentation).
// ---------------------------------------------------------------------------

const _: () = {
    assert!(std::mem::size_of::<GeolocatorVtbl>() > std::mem::size_of::<InspectableVtbl>());
    assert!(std::mem::size_of::<AsyncOperationVtbl>() > std::mem::size_of::<InspectableVtbl>());
};

#[cfg(test)]
mod tests {
    use super::*;

    /// Locks the vtable order to the SDK metadata. `Altitude` is nullable, so
    /// its slot is one interface pointer, not an `f64`; `Accuracy` follows it.
    /// Getting this wrong shifts every later slot, so the offsets are checked
    /// directly without ever calling a slot.
    #[test]
    fn geocoordinate_slots_follow_sdk_metadata_order() {
        // Dummy slots give the struct a real, initialized value; no platform
        // call is made and no pointer is dereferenced.
        unsafe extern "system" fn qi(
            _: *mut c_void,
            _: *const windows_sys::core::GUID,
            _: *mut *mut c_void,
        ) -> HR {
            0
        }
        unsafe extern "system" fn add_ref(_: *mut c_void) -> u32 {
            1
        }
        unsafe extern "system" fn release(_: *mut c_void) -> u32 {
            0
        }
        unsafe extern "system" fn get_iids(_: *mut c_void, _: *mut u32, _: *mut *mut Guid) -> HR {
            0
        }
        unsafe extern "system" fn get_name(_: *mut c_void, _: *mut *mut c_void) -> HR {
            0
        }
        unsafe extern "system" fn get_trust(_: *mut c_void, _: *mut i32) -> HR {
            0
        }
        unsafe extern "system" fn get_f64(_: *mut c_void, _: *mut f64) -> HR {
            0
        }
        unsafe extern "system" fn get_ptr(_: *mut c_void, _: *mut *mut c_void) -> HR {
            0
        }

        let vt = GeocoordinateVtbl {
            base: InspectableVtbl {
                query_interface: qi,
                add_ref,
                release,
                get_iids,
                get_runtime_class_name: get_name,
                get_trust_level: get_trust,
            },
            latitude: get_f64,
            longitude: get_f64,
            altitude: get_ptr,
            accuracy: get_f64,
        };

        let base = std::mem::size_of::<InspectableVtbl>();
        let ptr = std::mem::size_of::<usize>();
        let at = |field: *const ()| field as usize - (&vt as *const _ as usize);
        assert_eq!(at(std::ptr::addr_of!(vt.latitude).cast()), base);
        assert_eq!(at(std::ptr::addr_of!(vt.longitude).cast()), base + ptr);
        assert_eq!(at(std::ptr::addr_of!(vt.altitude).cast()), base + 2 * ptr);
        assert_eq!(at(std::ptr::addr_of!(vt.accuracy).cast()), base + 3 * ptr);
        // One pointer per IGeocoordinate slot after the six base pointers.
        assert_eq!(std::mem::size_of::<GeocoordinateVtbl>(), base + 4 * ptr);
    }
}
