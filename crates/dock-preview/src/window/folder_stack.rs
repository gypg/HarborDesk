use super::modern_menu::{self, Entry, Icon};
use super::*;
use harbor_app_preferences::Language;
use harbor_dock_pins::{checked_folder, checked_item};
use std::{
    collections::HashSet,
    fs,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::PathBuf,
};
use windows_sys::Win32::{
    Storage::FileSystem::{
        FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM,
    },
    UI::Shell::{
        SHFileOperationW, ShellExecuteW, FOF_ALLOWUNDO, FOF_NOERRORUI, FOF_NORECURSEREPARSE,
        FOF_NO_CONNECTED_ELEMENTS, FOF_RENAMEONCOLLISION, FO_COPY, SHFILEOPSTRUCTW,
    },
};

const PAGE_SIZE: usize = 8;
const MAX_SCAN: usize = 1024;
const OPEN: u32 = 1;
const UP: u32 = 2;
const PREVIOUS: u32 = 3;
const NEXT: u32 = 4;
const FIRST_ITEM: u32 = 10;

pub(super) fn path(slot: usize) -> Option<PathBuf> {
    with(|ui| ui.layout.folder(ui.scene.key(slot)?).map(Path::to_owned)).flatten()
}

pub(super) fn language() -> Language {
    with(|ui| ui.prefs.language).unwrap_or(Language::SimplifiedChinese)
}

fn label(path: &Path) -> String {
    let name = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy();
    let width = |ch: char| if ch.is_ascii() { 1 } else { 2 };
    if name.chars().map(width).sum::<usize>() <= 28 {
        return name.into_owned();
    }
    let mut remaining = 15usize;
    let start: String = name
        .chars()
        .take_while(|&ch| {
            if remaining < width(ch) {
                return false;
            }
            remaining -= width(ch);
            true
        })
        .collect();
    let tail = name.chars().count().saturating_sub(5);
    format!("{start}…{}", name.chars().skip(tail).collect::<String>())
}

struct Child {
    path: PathBuf,
    directory: bool,
}

struct Listing {
    dir: PathBuf,
    items: Vec<Child>,
    limited: bool,
    page: usize,
}

impl Listing {
    fn read(dir: &Path, page: usize) -> Result<Self, String> {
        let dir = checked_folder(dir)?;
        let mut items = Vec::new();
        let mut limited = false;
        for (index, entry) in fs::read_dir(&dir)
            .map_err(|error| error.to_string())?
            .enumerate()
        {
            if index == MAX_SCAN {
                limited = true;
                break;
            }
            let entry = entry.map_err(|error| error.to_string())?;
            let Ok(info) = entry.metadata() else { continue };
            if info.file_attributes()
                & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM | FILE_ATTRIBUTE_REPARSE_POINT)
                == 0
                && (info.is_file() || info.is_dir())
            {
                items.push(Child {
                    path: entry.path(),
                    directory: info.is_dir(),
                });
            }
        }
        items.sort_by_cached_key(|item| {
            (
                !item.directory,
                item.path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_lowercase(),
            )
        });
        let page = page.min(items.len().saturating_sub(1) / PAGE_SIZE);
        Ok(Self {
            dir,
            items,
            limited,
            page,
        })
    }

    fn visible(&self) -> &[Child] {
        let start = self.page * PAGE_SIZE;
        &self.items[start..(start + PAGE_SIZE).min(self.items.len())]
    }

    fn entries(&self, nested: bool, lang: Language) -> Vec<Entry> {
        let pages = self.items.len().div_ceil(PAGE_SIZE).max(1);
        let mut entries = vec![Entry::Header(format!(
            "{} · {}/{pages}",
            label(&self.dir),
            self.page + 1
        ))];
        if nested {
            entries.push(Entry::action(
                UP,
                tr(lang, "返回上一级", "返回上一層", "Up one level"),
                Icon::Layers,
            ));
        }
        for (index, item) in self.visible().iter().enumerate() {
            entries.push(Entry::action(
                FIRST_ITEM + index as u32,
                label(&item.path),
                if item.directory {
                    Icon::Folder
                } else {
                    Icon::Open
                },
            ));
        }
        if self.items.is_empty() {
            entries.push(Entry::Header(
                tr(
                    lang,
                    "没有可显示的项目",
                    "沒有可顯示的項目",
                    "No visible items",
                )
                .into(),
            ));
        }
        entries.push(Entry::Separator);
        if self.page > 0 {
            entries.push(Entry::action(
                PREVIOUS,
                tr(lang, "上一页", "上一頁", "Previous page"),
                Icon::Layers,
            ));
        }
        if self.page + 1 < pages {
            entries.push(Entry::action(
                NEXT,
                tr(lang, "下一页", "下一頁", "Next page"),
                Icon::Layers,
            ));
        }
        let open = if self.limited {
            tr(
                lang,
                "在资源管理器查看全部",
                "在檔案總管檢視全部",
                "See all in Explorer",
            )
        } else {
            tr(lang, "打开当前文件夹", "開啟目前資料夾", "Open this folder")
        };
        entries.push(Entry::action(OPEN, open, Icon::Folder));
        entries
    }
}

fn browse(
    root: &Path,
    mut choose: impl FnMut(Vec<Entry>) -> u32,
) -> Result<Option<PathBuf>, String> {
    let mut parents = Vec::new();
    let mut listing = Listing::read(root, 0)?;
    loop {
        match choose(listing.entries(!parents.is_empty(), language())) {
            OPEN => return checked_folder(&listing.dir).map(Some),
            UP => {
                let Some(page) = parents.pop() else {
                    return Ok(None);
                };
                listing = Listing::read(listing.dir.parent().ok_or("目录已改变")?, page)?;
            }
            PREVIOUS => listing.page = listing.page.saturating_sub(1),
            NEXT if (listing.page + 1) * PAGE_SIZE < listing.items.len() => listing.page += 1,
            command if command >= FIRST_ITEM => {
                let Some(child) = listing.visible().get((command - FIRST_ITEM) as usize) else {
                    return Ok(None);
                };
                if !child.directory {
                    return checked_item(&child.path, false).map(Some);
                }
                parents.push(listing.page);
                listing = Listing::read(&child.path, 0)?;
            }
            _ => return Ok(None),
        }
    }
}

unsafe fn report(owner: HWND, error: &str) {
    if with(|ui| ui.action_log.is_none()) == Some(true) {
        MessageBoxW(
            owner,
            wide(error).as_ptr(),
            wide("HarborDock").as_ptr(),
            MB_OK | MB_ICONWARNING,
        );
    }
}

pub(super) unsafe fn activate(owner: HWND, slot: usize, root: &Path, explorer: bool) {
    if modern_menu::is_open() || with(|ui| ui.action_log.is_some()) != Some(false) {
        return;
    }
    let Some(bounds) = input::item_screen_rect(owner, slot) else {
        return;
    };
    let anchor = POINT {
        x: (bounds.left + bounds.right) / 2,
        y: if edge_host::current_edge() == Edge::Top {
            bounds.bottom
        } else {
            bounds.top
        },
    };
    let target = if explorer {
        checked_folder(root).map(Some)
    } else {
        browse(root, |entries| {
            let command =
                modern_menu::show_with_pages(owner, anchor, entries, Some([PREVIOUS, NEXT]));
            if path(slot).as_deref() == Some(root) {
                command
            } else {
                0
            }
        })
    };
    match target {
        Err(error) => report(owner, &error),
        Ok(Some(file)) => {
            let name: Vec<_> = file.as_os_str().encode_wide().chain(Some(0)).collect();
            let result = ShellExecuteW(
                owner,
                wide("open").as_ptr(),
                name.as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            );
            if result <= 32 {
                report(owner, &format!("{} (Shell {result})", file.display()));
            }
        }
        Ok(None) => {}
    }
}

fn copy_sources(root: &Path, files: &[PathBuf]) -> Result<Vec<u16>, String> {
    let root = checked_folder(root)?;
    let mut sources = Vec::new();
    let mut names = HashSet::new();
    for file in files {
        let source = checked_item(file, file.is_dir())?;
        let name = source.file_name().ok_or("请勿复制整个磁盘。")?;
        if root
            .ancestors()
            .any(|dir| dir.as_os_str().eq_ignore_ascii_case(source.as_os_str()))
        {
            return Err("不能把文件夹复制到自身或其子目录。".into());
        }
        let target = root.join(name);
        if target.as_os_str().encode_wide().count() >= 260
            || source.as_os_str().encode_wide().count() >= 260
        {
            return Err("路径过长，请打开文件夹后在资源管理器中复制。".into());
        }
        if !names.insert(name.to_string_lossy().to_lowercase())
            || target.try_exists().map_err(|error| error.to_string())?
        {
            return Err(format!(
                "目标中存在同名项，已取消复制：{}",
                target.display()
            ));
        }
        sources.extend(source.as_os_str().encode_wide().chain(Some(0)));
    }
    if sources.is_empty() {
        return Err("未选择项目。".into());
    }
    sources.push(0);
    Ok(sources)
}

unsafe fn copy_confirmed(
    owner: HWND,
    root: &Path,
    files: &[PathBuf],
    confirm: impl FnOnce() -> bool,
) -> Result<bool, String> {
    let sources = copy_sources(root, files)?;
    if !confirm() {
        return Ok(false);
    }
    if sources != copy_sources(root, files)? {
        return Err("来源已改变，请重新拖入。".into());
    }
    let destination: Vec<_> = root.as_os_str().encode_wide().chain([0, 0]).collect();
    let mut operation = SHFILEOPSTRUCTW {
        hwnd: owner,
        wFunc: FO_COPY,
        pFrom: sources.as_ptr(),
        pTo: destination.as_ptr(),
        fFlags: (FOF_RENAMEONCOLLISION
            | FOF_NORECURSEREPARSE
            | FOF_NO_CONNECTED_ELEMENTS
            | FOF_NOERRORUI
            | if owner != 0 { FOF_ALLOWUNDO } else { 0 }) as u16,
        ..zeroed()
    };
    let code = SHFileOperationW(&mut operation);
    if operation.fAnyOperationsAborted != 0 {
        return Ok(false);
    }
    if code != 0 {
        return Err(format!("复制未完成（Shell {code}）。"));
    }
    Ok(true)
}

pub(super) unsafe fn drop_onto(
    owner: HWND,
    slot: usize,
    root: &Path,
    files: &[PathBuf],
) -> Result<String, String> {
    if files.len() == 1 && root.as_os_str().eq_ignore_ascii_case(files[0].as_os_str()) {
        return Ok("文件夹已固定".into());
    }
    let prompt = tr(
        language(),
        "保留原件，复制到以下文件夹？",
        "保留原件，複製到以下資料夾？",
        "Keep originals and copy to this folder?",
    );
    let message = format!("{prompt}  × {}\n\n{}", files.len(), root.display());
    let copied = copy_confirmed(owner, root, files, || {
        with(|ui| ui.action_log.is_none()) == Some(true)
            && MessageBoxW(
                owner,
                wide(&message).as_ptr(),
                wide("HarborDock").as_ptr(),
                MB_OKCANCEL | MB_ICONQUESTION | MB_DEFBUTTON2,
            ) == IDOK
            && path(slot).as_deref() == Some(root)
    })
    .inspect_err(|error| report(owner, error))?;
    if !copied {
        return Ok("已取消复制".into());
    }
    if path(slot).as_deref() == Some(root) && with(|ui| ui.scene.trigger_bounce(slot)) == Some(true)
    {
        animate(owner);
    }
    Ok(format!("已复制 {} 项到 {}", files.len(), root.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("HarborDock-Stack-{}-{name}", std::process::id()));
        fs::create_dir(&root).unwrap();
        checked_folder(&root).unwrap()
    }

    #[test]
    fn browse_child_go_back_page_and_cancel() {
        let root = fixture("browse");
        let child = root.join("子目录");
        fs::create_dir(&child).unwrap();
        for index in 0..=PAGE_SIZE {
            fs::write(root.join(format!("{index:02}.txt")), "sample").unwrap();
        }
        let mut commands = [FIRST_ITEM, UP, NEXT, PREVIOUS, NEXT, FIRST_ITEM + 1].into_iter();
        let selected = browse(&root, |entries| {
            let command = commands.next().unwrap();
            assert!(entries
                .iter()
                .any(|entry| matches!(entry, Entry::Action { id, .. } if *id == command)));
            command
        })
        .unwrap();
        assert_eq!(selected, Some(root.join("08.txt")));
        assert_eq!(browse(&root, |_| 0).unwrap(), None);
        assert_eq!(browse(&root, |_| UP).unwrap(), None);
        let mut commands = [FIRST_ITEM, OPEN].into_iter();
        assert_eq!(
            browse(&root, |_| commands.next().unwrap()).unwrap(),
            Some(child.clone())
        );
        assert!(browse(&root, |_| {
            fs::remove_dir(&child).unwrap();
            FIRST_ITEM
        })
        .is_err());
        for index in 0..=PAGE_SIZE {
            fs::remove_file(root.join(format!("{index:02}.txt"))).unwrap();
        }
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn copy_file_and_directory_only_after_confirmation_without_overwrite() {
        preview_qa::isolated_desktop(|| unsafe {
            let root = fixture("drop");
            let stack = root.join("目的地");
            let sub = root.join("一组");
            let file = root.join("original.txt");
            fs::create_dir(&stack).unwrap();
            fs::create_dir(&sub).unwrap();
            fs::write(&file, "original").unwrap();
            fs::write(sub.join("inner.txt"), "inner").unwrap();
            let sources = [file.clone(), sub.clone()];
            assert!(copy_sources(&stack, std::slice::from_ref(&root)).is_err());
            assert!(!copy_confirmed(0, &stack, &sources, || false).unwrap());
            assert_eq!(fs::read_dir(&stack).unwrap().count(), 0);
            let destination = stack.join("original.txt");
            assert!(copy_confirmed(0, &stack, &sources, || {
                fs::write(&destination, "reserved").unwrap();
                true
            })
            .is_err());
            assert_eq!(fs::read_to_string(&destination).unwrap(), "reserved");
            assert!(!stack.join("一组").exists());
            fs::remove_file(&destination).unwrap();
            assert!(copy_confirmed(0, &stack, &sources, || true).unwrap());
            assert!(copy_confirmed(0, &stack, &sources, || panic!()).is_err());
            for dir in [&stack, &root] {
                assert_eq!(
                    fs::read_to_string(dir.join("original.txt")).unwrap(),
                    "original"
                );
                assert_eq!(
                    fs::read_to_string(dir.join("一组/inner.txt")).unwrap(),
                    "inner"
                );
                fs::remove_file(dir.join("original.txt")).unwrap();
                fs::remove_file(dir.join("一组/inner.txt")).unwrap();
                fs::remove_dir(dir.join("一组")).unwrap();
                fs::remove_dir(dir).unwrap();
            }
        });
    }

    #[test]
    fn native_page_menu_handles_page_down_and_escape() {
        preview_qa::isolated_desktop(|| unsafe {
            let owner = preview_qa::test_windows(1)[0];
            for (key, expected) in [(VK_NEXT, NEXT), (VK_ESCAPE, 0)] {
                assert_ne!(PostMessageW(owner, WM_KEYDOWN, key as usize, 0), 0);
                let result = modern_menu::show_with_pages(
                    owner,
                    POINT { x: 30, y: 40 },
                    vec![Entry::action(NEXT, "Next page", Icon::Layers)],
                    Some([PREVIOUS, NEXT]),
                );
                assert_eq!(result, expected);
                assert!(!modern_menu::is_open());
            }
            DestroyWindow(owner);
        });
    }
}
