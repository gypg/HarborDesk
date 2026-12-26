use super::tools;
use std::path::Path;
use windows::{
    core::HSTRING,
    Win32::{
        Foundation::HWND,
        System::{
            Com::IDataObject,
            Ole::{OleInitialize, OleUninitialize, DROPEFFECT_COPY},
        },
        UI::Shell::{BHID_DataObject, IShellItem, SHCreateItemFromParsingName, SHDoDragDrop},
    },
};
use windows_sys::Win32::UI::{
    Shell::{DragFinish, HDROP},
    WindowsAndMessaging::{GetSystemMetrics, SM_CXDRAG, SM_CYDRAG},
};

pub fn files() -> Vec<String> {
    tools::load_persisted_tools().1
}

pub fn clear(expected: &[String]) -> bool {
    files() == expected && tools::store_stash(&[])
}

pub fn display_name(path: &str, files: &[String]) -> String {
    let name = tools::file_display_name(path);
    if files
        .iter()
        .any(|other| other != path && name.eq_ignore_ascii_case(&tools::file_display_name(other)))
    {
        if let Some(folder) = Path::new(path).parent().and_then(Path::file_name) {
            return format!("{name} · {}", folder.to_string_lossy());
        }
    }
    name
}

pub fn open(path: &str) {
    if files().iter().any(|entry| entry == path) {
        unsafe {
            tools::open_stashed_file(path);
        }
    }
}

pub(super) fn merge(current: &mut Vec<String>, incoming: &[String]) -> usize {
    let mut added = 0;
    for path in incoming {
        if !current.iter().any(|entry| entry.eq_ignore_ascii_case(path)) {
            current.insert(0, path.clone());
            added += 1;
        }
    }
    current.truncate(tools::STASH_FILES_LIMIT);
    added
}

pub unsafe fn receive(drop: HDROP) -> bool {
    let incoming = unsafe { tools::read_drop_paths(drop) };
    unsafe {
        DragFinish(drop);
    }
    let mut current = files();
    !incoming.is_empty() && (merge(&mut current, &incoming) == 0 || tools::store_stash(&current))
}

pub struct Press {
    pub path: String,
    start: (i32, i32),
    threshold: (u32, u32),
}

impl Press {
    pub fn new(path: String, left: i32, top: i32) -> Self {
        let threshold = |axis| unsafe { GetSystemMetrics(axis) }.max(1) as u32;
        Self {
            path,
            start: (left, top),
            threshold: (threshold(SM_CXDRAG), threshold(SM_CYDRAG)),
        }
    }

    pub fn moved(&self, left: i32, top: i32) -> bool {
        self.start.0.abs_diff(left) >= self.threshold.0
            || self.start.1.abs_diff(top) >= self.threshold.1
    }
}

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { OleUninitialize() };
    }
}

fn with_file<T>(path: &str, use_data: impl FnOnce(&IDataObject) -> T) -> Option<T> {
    if path.contains('\0') || !Path::new(path).is_absolute() || !Path::new(path).exists() {
        return None;
    }
    unsafe {
        OleInitialize(None).ok()?;
        let _apartment = Apartment;
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        let data: IDataObject = item.BindToHandler(None, &BHID_DataObject).ok()?;
        Some(use_data(&data))
    }
}

pub fn drag_copy(owner: isize, press: Press) -> bool {
    with_file(&press.path, |data| unsafe {
        SHDoDragDrop(Some(HWND(owner as _)), data, None, DROPEFFECT_COPY)
            .is_ok_and(|effect| effect == DROPEFFECT_COPY)
    })
    .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::{
        Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL},
        Ole::ReleaseStgMedium,
    };

    #[test]
    fn gesture_threshold_and_duplicate_drops_preserve_the_bound_file() {
        let mut current = vec![String::from(r"C:\notes.txt")];
        let press = Press::new(current[0].clone(), 9, 15);
        assert!(!press.moved(9, 15));
        assert!(press.moved(9 - press.threshold.0 as i32, 15));
        assert_eq!(
            merge(
                &mut current,
                &[r"C:\NOTES.txt".into(), r"C:\new.txt".into()]
            ),
            1
        );
        assert_eq!(press.path, current[1]);
    }

    #[test]
    fn native_copy_data_round_trips_unicode_and_never_consumes_the_source() {
        let root = std::env::temp_dir().join(format!("HarborFileDrop-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("海港 资料.txt");
        let name = path.to_str().unwrap();
        std::fs::write(&path, "sample").unwrap();
        let format = FORMATETC {
            cfFormat: 15,
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
            ..Default::default()
        };
        let copied = with_file(name, |data| unsafe {
            let mut medium = data.GetData(&format).unwrap();
            let files = tools::read_drop_paths(medium.u.hGlobal.0 as isize);
            ReleaseStgMedium(&mut medium);
            files
        });
        assert_eq!(copied.unwrap(), vec![name]);
        assert_eq!(with_file(name, |_| false), Some(false));
        assert_eq!(std::fs::read(&path).unwrap(), b"sample");
        std::fs::remove_file(&path).unwrap();
        assert!(with_file(name, |_| unreachable!()).is_none());
        std::fs::remove_dir(root).unwrap();
    }
}
