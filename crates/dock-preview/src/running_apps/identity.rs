use super::{AppWindow, HashMap, PathBuf, WinHwnd, WindowGroups};
use windows::{
    core::{BSTR, GUID},
    Win32::{
        Foundation::PROPERTYKEY,
        System::{
            Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
            Variant::{VT_BSTR, VT_LPWSTR},
        },
        UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow},
    },
};

pub(super) const APP_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c_2855_9f79_4b39_a8d0_e1d4_2de1_d5f3),
    pid: 5,
};

fn explicit_id(window: &AppWindow) -> Option<String> {
    let value = unsafe {
        let store: IPropertyStore =
            SHGetPropertyStoreForWindow(WinHwnd(window.target.hwnd as _)).ok()?;
        store.GetValue(&APP_ID).ok()?
    };
    if !matches!(value.vt(), VT_LPWSTR | VT_BSTR) {
        return None;
    }
    let text = BSTR::try_from(&value).ok()?;
    if text.is_empty() || text.len() > 128 {
        return None;
    }
    let id = String::from_utf16(&text).ok()?;
    (!id.trim().is_empty()).then_some(id)
}

pub(super) fn link(
    paths: &mut HashMap<String, PathBuf>,
    groups: &mut WindowGroups,
    order: &[String],
) {
    if groups.len() < 2 || paths.is_empty() {
        return;
    }
    let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    let mut related = HashMap::<String, Vec<String>>::new();
    for (key, windows) in groups.iter() {
        let Some((first, others)) = windows.split_first() else {
            continue;
        };
        if matches!(
            first.program.as_str(),
            "msedge.exe" | "applicationframehost.exe"
        ) {
            continue;
        }
        let Some(id) = explicit_id(first) else {
            continue;
        };
        if others
            .iter()
            .all(|item| explicit_id(item).as_ref() == Some(&id))
        {
            related.entry(id).or_default().push(key.clone());
        }
    }
    if initialized {
        unsafe { CoUninitialize() };
    }
    for keys in related.values_mut().filter(|keys| keys.len() > 1) {
        keys.sort_by_key(|key| {
            (
                paths.contains_key(key),
                order
                    .iter()
                    .position(|item| item == key)
                    .unwrap_or(usize::MAX),
                key.clone(),
            )
        });
        if !paths.contains_key(&keys[1]) {
            continue;
        }
        let primary = &keys[0];
        for other in &keys[1..] {
            paths.remove(other);
            let extra = groups[other].clone();
            groups.get_mut(primary).unwrap().extend(extra);
        }
    }
}
