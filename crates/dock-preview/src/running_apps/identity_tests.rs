use super::*;
use crate::window::preview_qa::{isolated_desktop, test_windows};
use windows::{
    core::HSTRING,
    Win32::{
        System::{
            Com::{
                CoInitializeEx, CoUninitialize, StructuredStorage::PROPVARIANT,
                COINIT_APARTMENTTHREADED,
            },
            Variant::VT_LPWSTR,
        },
        UI::Shell::{
            PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow},
            SHStrDupW,
        },
    },
};

unsafe fn identify(handle: HWND, label: Option<&str>) {
    let store: IPropertyStore = SHGetPropertyStoreForWindow(WinHwnd(handle as _)).unwrap();
    let mut value = PROPVARIANT::default();
    if let Some(text) = label {
        let inner = &mut *value.Anonymous.Anonymous;
        inner.vt = VT_LPWSTR;
        inner.Anonymous.pwszVal = SHStrDupW(&HSTRING::from(text)).unwrap();
    }
    store.SetValue(&identity::APP_ID, &value).unwrap();
}

#[test]
fn matching_window_app_ids_link_different_programs_without_guessing_from_names() {
    isolated_desktop(|| unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
        let handles = test_windows(6);
        let product = "HarborTest.Player";
        for index in [0, 1, 3, 4] {
            identify(handles[index], Some(product));
        }
        identify(handles[2], Some("HarborTest.Editor"));
        let main = r"c:\app\main.exe".to_owned();
        let player = r"c:\app\mainplayer.exe".to_owned();
        let sibling = r"c:\app\maintray.exe".to_owned();
        let scan = |pins: HashSet<String>, order: &[String]| {
            let items = handles
                .iter()
                .enumerate()
                .map(|(index, &hwnd)| AppWindow {
                    target: WindowTarget {
                        hwnd,
                        pid: index as u32 + 1,
                    },
                    program: String::new(),
                    title: "Same title".into(),
                    minimized: index == 1,
                })
                .collect();
            let (mut paths, mut groups) = group_windows(items, &pins, |pid| {
                Some(PathBuf::from(match pid {
                    1 => &main,
                    2 => &player,
                    3 => &sibling,
                    4 => r"c:\app\msedge.exe",
                    5 => r"c:\app\applicationframehost.exe",
                    _ => r"c:\app\other.exe",
                }))
            });
            identity::link(&mut paths, &mut groups, order);
            (paths, groups)
        };
        let (paths, groups) = scan(HashSet::from([main.clone()]), std::slice::from_ref(&player));
        assert_eq!(
            groups[&main].len(),
            2,
            "the pinned app should also expose its separate player"
        );
        assert_eq!(groups[&main][0].target.hwnd, handles[0]);
        assert!(groups[&main][1].minimized);
        assert!(!paths.contains_key(&player));
        assert!(groups.contains_key(&player));
        assert_eq!(groups[EDGE_GROUP].len(), 1);
        assert_eq!(groups[&sibling].len(), 1);
        assert_eq!(paths.len(), 3);
        let (paths, groups) = scan(HashSet::new(), &[]);
        assert_eq!(paths.len(), 4);
        assert_eq!(groups[&main].len(), 2);
        let (paths, groups) = scan(HashSet::new(), std::slice::from_ref(&player));
        assert!(paths.contains_key(&player));
        assert_eq!(groups[&player][0].target.hwnd, handles[1]);
        assert_eq!(groups[&player].len(), 2);
        let (_, groups) = scan(HashSet::from([player.clone(), main.clone()]), &[]);
        assert_eq!(groups[&main].len(), 1);
        assert_eq!(groups[&player].len(), 1);
        identify(handles[1], None);
        let (_, groups) = scan(HashSet::new(), &[]);
        assert_eq!(groups[&main].len(), 1);
        for handle in handles {
            identify(handle, None);
            DestroyWindow(handle);
        }
        CoUninitialize();
    });
}
