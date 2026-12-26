use crate::apps::AppCatalog;
pub(crate) mod files;
use harbor_dock_pins::{checked_folder, store};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
};

struct Folder {
    path: PathBuf,
    labels: Option<[&'static str; 3]>,
}

impl Folder {
    fn json(&self, index: usize) -> Value {
        let name = self
            .path
            .file_name()
            .unwrap_or(self.path.as_os_str())
            .to_string_lossy();
        json!({
            "id": index, "name": name, "labels": self.labels, "path": self.path,
            "searchKeys": crate::apps::build_search_keys(&name, "", ""),
        })
    }
}

fn roots() -> Vec<Folder> {
    use windows::Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{
            FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music,
            FOLDERID_Pictures, FOLDERID_Videos, KF_FLAG_DONT_VERIFY, SHGetKnownFolderPath,
        },
    };
    let mut roots = Vec::new();
    for (id, labels) in [
        (FOLDERID_Desktop, ["桌面", "桌面", "Desktop"]),
        (FOLDERID_Downloads, ["下载", "下載", "Downloads"]),
        (FOLDERID_Documents, ["文档", "文件", "Documents"]),
        (FOLDERID_Pictures, ["图片", "圖片", "Pictures"]),
        (FOLDERID_Music, ["音乐", "音樂", "Music"]),
        (FOLDERID_Videos, ["视频", "影片", "Videos"]),
    ] {
        if let Ok(raw) = unsafe { SHGetKnownFolderPath(&id, KF_FLAG_DONT_VERIFY, None) } {
            let text = unsafe { raw.to_string() };
            unsafe { CoTaskMemFree(Some(raw.0.cast())) };
            if let Ok(path) = text {
                roots.push(Folder {
                    path: path.into(),
                    labels: Some(labels),
                });
            }
        }
    }
    if let Ok(layout) = store::directory().and_then(|directory| store::load(&directory)) {
        for path in layout.order().iter().filter_map(|key| layout.folder(*key)) {
            roots.push(Folder {
                path: path.to_owned(),
                labels: None,
            });
        }
    }
    roots
}

fn visible_directory(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM,
    };
    fs::symlink_metadata(path).is_ok_and(|metadata| {
        metadata.is_dir()
            && metadata.file_attributes()
                & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM | FILE_ATTRIBUTE_REPARSE_POINT)
                == 0
    })
}

fn collect_folders(roots: Vec<Folder>) -> Vec<Folder> {
    let mut seen = HashSet::new();
    let mut folders: Vec<_> = roots
        .into_iter()
        .filter(|root| {
            checked_folder(&root.path).is_ok()
                && seen.insert(root.path.to_string_lossy().to_lowercase())
        })
        .collect();
    let mut children = Vec::new();
    for root in &folders {
        let Ok(entries) = fs::read_dir(&root.path) else {
            continue;
        };
        for path in entries
            .take(512)
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| visible_directory(path))
            .take(96)
        {
            if path.to_str().is_some() && seen.insert(path.to_string_lossy().to_lowercase()) {
                children.push(Folder { path, labels: None });
            }
        }
    }
    folders.extend(children);
    folders
}

struct Index {
    apps: AppCatalog,
    folders: Vec<Folder>,
    payload: Value,
}

#[derive(Default)]
pub(crate) struct Catalog {
    pending: Option<Receiver<Index>>,
    folders: Vec<Folder>,
}

impl Catalog {
    pub fn poll(&mut self, apps: &mut AppCatalog) -> Result<Value, String> {
        if self.pending.is_none() {
            let (sender, receiver) = mpsc::channel();
            std::thread::Builder::new()
                .name("harbor-spotlight-index".into())
                .spawn(move || {
                    let mut apps = AppCatalog::new();
                    apps.ensure_loaded();
                    apps.sync_recent_ranks();
                    let folders = collect_folders(roots());
                    let items: Vec<_> = folders
                        .iter()
                        .enumerate()
                        .map(|(index, folder)| folder.json(index))
                        .collect();
                    let payload = json!({ "apps": apps.to_json(), "folders": items });
                    let _ = sender.send(Index {
                        apps,
                        folders,
                        payload,
                    });
                })
                .map_err(|error| error.to_string())?;
            self.pending = Some(receiver);
        }
        match self.pending.as_ref().unwrap().try_recv() {
            Ok(index) => {
                self.pending = None;
                self.folders = index.folders;
                *apps = index.apps;
                Ok(index.payload)
            }
            Err(TryRecvError::Empty) => Ok(json!({ "loading": true })),
            Err(TryRecvError::Disconnected) => {
                self.pending = None;
                Err("无法读取本机应用和文件夹".into())
            }
        }
    }

    pub fn folder(&self, id: Option<u64>) -> Result<PathBuf, String> {
        let folder = id
            .and_then(|value| usize::try_from(value).ok())
            .and_then(|index| self.folders.get(index))
            .ok_or("未找到该文件夹")?;
        checked_folder(&folder.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_search_is_scoped_deduplicated_and_validates_selections_again() {
        let base =
            std::env::temp_dir().join(format!("HarborSearch-{}", harbor_update_installer::nonce()));
        let child = base.join("项目文档");
        let deeper = child.join("nested");
        fs::create_dir_all(&deeper).unwrap();
        fs::write(base.join("ignore.txt"), "").unwrap();
        let root = || Folder {
            path: base.clone(),
            labels: None,
        };
        let search = Catalog {
            pending: None,
            folders: collect_folders(vec![root(), root()]),
        };
        assert_eq!(search.folders.len(), 2);
        assert_eq!(search.folder(Some(1)).unwrap(), child);
        assert!(search.folder(None).is_err());
        assert!(search.folder(Some(u64::MAX)).is_err());
        fs::remove_dir(deeper).unwrap();
        fs::remove_dir(child).unwrap();
        assert!(search.folder(Some(1)).is_err());
        fs::remove_file(base.join("ignore.txt")).unwrap();
        fs::remove_dir(base).unwrap();
    }
}
