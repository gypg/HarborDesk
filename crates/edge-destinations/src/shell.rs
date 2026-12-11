use crate::{Destination, DocumentListFacade, ListKind};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::Common::IObjectArray;
use windows::Win32::UI::Shell::{
    ApplicationDocumentLists, IApplicationDocumentLists, IShellItem, ADLT_FREQUENT, ADLT_RECENT,
    SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_NORMALDISPLAY,
};

const REQUESTED_DOCUMENTS: u32 = 100;

pub(crate) struct SystemDocumentListFacade;

impl DocumentListFacade for SystemDocumentListFacade {
    fn read_documents(&self, app_id: &str, kind: ListKind) -> Result<Vec<Destination>, String> {
        read_documents(app_id, kind).map_err(|error| format!("Windows Shell query failed: {error}"))
    }
}

fn read_documents(app_id: &str, kind: ListKind) -> Result<Vec<Destination>, String> {
    let _apartment = ComApartment::initialize()?;
    let app_id_wide: Vec<u16> = app_id.encode_utf16().chain(std::iter::once(0)).collect();

    // IApplicationDocumentLists is instantiated only to read the requested
    // app's Jump List. SetAppID selects the list identity on this COM object.
    let lists: IApplicationDocumentLists =
        unsafe { CoCreateInstance(&ApplicationDocumentLists, None, CLSCTX_INPROC_SERVER) }
            .map_err(|error| format!("CoCreateInstance: {error}"))?;
    unsafe { lists.SetAppID(PCWSTR(app_id_wide.as_ptr())) }
        .map_err(|error| format!("SetAppID: {error}"))?;

    let list_type = match kind {
        ListKind::Recent => ADLT_RECENT,
        ListKind::Frequent => ADLT_FREQUENT,
    };
    let objects: IObjectArray = unsafe { lists.GetList(list_type, REQUESTED_DOCUMENTS) }
        .map_err(|error| format!("GetList({kind:?}): {error}"))?;
    let count =
        unsafe { objects.GetCount() }.map_err(|error| format!("GetCount({kind:?}): {error}"))?;
    let count = count.min(REQUESTED_DOCUMENTS);

    let mut documents = Vec::with_capacity(count as usize);
    for index in 0..count {
        let item: IShellItem = unsafe { objects.GetAt(index) }
            .map_err(|error| format!("GetAt({kind:?}, {index}): {error}"))?;
        let name = shell_display_name(&item, SIGDN_NORMALDISPLAY)
            .map_err(|error| format!("display name ({kind:?}, {index}): {error}"))?;
        let target = shell_display_name(&item, SIGDN_DESKTOPABSOLUTEPARSING)
            .map_err(|error| format!("parsing target ({kind:?}, {index}): {error}"))?;
        documents.push(Destination { name, target });
    }
    Ok(documents)
}

fn shell_display_name(
    item: &IShellItem,
    kind: windows::Win32::UI::Shell::SIGDN,
) -> Result<String, String> {
    let value = unsafe { item.GetDisplayName(kind) }.map_err(|error| error.to_string())?;
    if value.is_null() {
        return Err("Shell returned a null string".into());
    }
    let owned = CoTaskString(value);
    unsafe { PCWSTR(owned.0.as_ptr()).to_string() }
        .map_err(|error| format!("invalid UTF-16: {error}"))
}

struct CoTaskString(PWSTR);

impl Drop for CoTaskString {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0.as_ptr().cast())) };
    }
}

struct ComApartment;

impl ComApartment {
    fn initialize() -> Result<Self, String> {
        let result = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        result
            .ok()
            .map_err(|error| format!("CoInitializeEx: {error}"))?;
        Ok(Self)
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}
