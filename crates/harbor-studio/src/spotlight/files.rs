use harbor_dock_pins::{checked_folder, checked_item};
use serde_json::{json, Value};
use std::{
    fs,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender, TryRecvError},
        Arc,
    },
    time::{Duration, Instant},
};
use windows::{
    core::HSTRING,
    Storage::{
        Search::{FolderDepth, IndexerOption, QueryOptions},
        StorageFolder,
    },
    Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_ATTRIBUTE_SYSTEM,
};

const MAX_FILES: usize = 8;
const EXCLUDED: u32 = FILE_ATTRIBUTE_HIDDEN
    | FILE_ATTRIBUTE_SYSTEM
    | FILE_ATTRIBUTE_OFFLINE
    | FILE_ATTRIBUTE_REPARSE_POINT;

fn matches(path: &Path, words: &[String]) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let name = name.to_lowercase();
    !words.is_empty() && words.iter().all(|term| name.contains(term))
}

fn available(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.file_attributes() & EXCLUDED == 0)
        && checked_item(path, false).is_ok()
}

fn can_open(path: &Path) -> bool {
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    const OPENABLE: &str =
        "txt md pdf docx xlsx pptx csv rtf odt ods odp jpg jpeg png gif webp bmp heic avif \
                            mp3 flac wav m4a aac ogg mp4 mov mkv avi webm zip 7z rar";
    OPENABLE
        .split_ascii_whitespace()
        .any(|allowed| ext == allowed)
}

fn add_hit(found: &mut Vec<PathBuf>, path: PathBuf, words: &[String]) {
    if found.len() < MAX_FILES
        && matches(&path, words)
        && path.to_str().is_some()
        && !found
            .iter()
            .any(|item| item.as_os_str().eq_ignore_ascii_case(path.as_os_str()))
        && available(&path)
    {
        found.push(path);
    }
}

fn index_filter(words: &[String]) -> String {
    words
        .iter()
        .filter(|word| {
            word.chars()
                .all(|ch| ch.is_alphanumeric() || matches!(ch, '.' | '-' | '_'))
        })
        .map(|word| format!("System.FileName:~=\"{word}\""))
        .collect::<Vec<_>>()
        .join(" AND ")
}

fn indexed(
    root: &Path,
    filter: &str,
    cancelled: &impl Fn() -> bool,
) -> windows::core::Result<Vec<PathBuf>> {
    let options = QueryOptions::new()?;
    options.SetFolderDepth(FolderDepth::Deep)?;
    options.SetIndexerOption(IndexerOption::OnlyUseIndexer)?;
    options.SetApplicationSearchFilter(&HSTRING::from(filter))?;
    let folder = StorageFolder::GetFolderFromPathAsync(&HSTRING::from(root.as_os_str()))?.get()?;
    if cancelled() {
        return Ok(Vec::new());
    }
    let request = folder
        .CreateFileQueryWithOptions(&options)?
        .GetFilesAsync(0, 32)?;
    while request.Status()?.0 == 0 {
        if cancelled() {
            let _ = request.Cancel();
            return Ok(Vec::new());
        }
        std::thread::sleep(Duration::from_millis(12));
    }
    Ok(request
        .GetResults()?
        .into_iter()
        .filter_map(|file| {
            file.Path()
                .ok()
                .map(|path| PathBuf::from(path.to_os_string()))
        })
        .collect())
}

fn find(
    query: &str,
    roots: &[PathBuf],
    home: Option<&Path>,
    cancelled: impl Fn() -> bool,
    preview: impl FnOnce(&[PathBuf]),
) -> Vec<PathBuf> {
    let words: Vec<_> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut found = Vec::new();
    for root in roots.iter().take(16) {
        if cancelled() {
            return found;
        }
        if root.parent().is_none() || checked_folder(root).is_err() {
            continue;
        }
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for item in entries.take(384).flatten() {
            if cancelled() {
                return found;
            }
            add_hit(&mut found, item.path(), &words);
            if found.len() == MAX_FILES {
                return found;
            }
        }
    }
    let filter = index_filter(&words);
    if let Some(home) = home.filter(|home| {
        !filter.is_empty() && home.parent().is_some() && checked_folder(home).is_ok()
    }) {
        if !found.is_empty() {
            preview(&found);
        }
        if cancelled() {
            return found;
        }
        if let Ok(paths) = indexed(home, &filter, &cancelled) {
            for path in paths {
                if cancelled() {
                    break;
                }
                if path.strip_prefix(home).is_ok_and(|relative| {
                    !relative
                        .components()
                        .any(|part| part.as_os_str().eq_ignore_ascii_case("AppData"))
                }) {
                    add_hit(&mut found, path, &words);
                }
            }
        }
    }
    found
}

struct Worker {
    queue: Sender<(u64, String)>,
    results: Receiver<(u64, Vec<PathBuf>, bool)>,
    current: Arc<AtomicU64>,
}

impl Worker {
    fn start() -> Result<Self, String> {
        let (queue, requests) = mpsc::channel::<(u64, String)>();
        let (send, results) = mpsc::channel();
        let current = Arc::new(AtomicU64::new(0));
        let active = current.clone();
        std::thread::Builder::new()
            .name("harbor-filename-search".into())
            .spawn(move || {
                let ready = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
                let home = std::env::var_os("USERPROFILE")
                    .map(PathBuf::from)
                    .filter(|_| ready);
                let roots: Vec<_> = super::roots()
                    .into_iter()
                    .map(|folder| folder.path)
                    .collect();
                while let Ok(first) = requests.recv() {
                    let (serial, query) = requests.try_iter().last().unwrap_or(first);
                    let deadline = Instant::now() + Duration::from_secs(12);
                    let current = || active.load(Ordering::Acquire) == serial;
                    let files = find(
                        &query,
                        &roots,
                        home.as_deref(),
                        || !current() || Instant::now() >= deadline,
                        |first| {
                            let _ = send.send((serial, first.to_vec(), true));
                        },
                    );
                    if current() && send.send((serial, files, false)).is_err() {
                        break;
                    }
                }
                if ready {
                    unsafe {
                        RoUninitialize();
                    }
                }
            })
            .map_err(|error| error.to_string())?;
        Ok(Self {
            queue,
            results,
            current,
        })
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.current.store(0, Ordering::Release);
    }
}

#[derive(Default)]
pub(crate) struct Search {
    worker: Option<Worker>,
    serial: u64,
    query: String,
    paths: Option<Vec<PathBuf>>,
    pending: bool,
}

impl Search {
    pub fn poll(&mut self, serial: u64, query: &str) -> Result<Value, String> {
        let query = query.trim();
        if serial == 0
            || serial < self.serial
            || query.is_empty()
            || query.chars().count() > 200
            || (serial == self.serial && query != self.query)
        {
            return Err("搜索请求已失效".into());
        }
        if self.worker.is_none() {
            self.worker = Some(Worker::start()?);
            self.serial = 0;
        }
        let worker = self.worker.as_ref().unwrap();
        if serial != self.serial {
            self.paths = None;
            self.pending = true;
            self.query = query.to_owned();
            self.serial = serial;
            worker.current.store(serial, Ordering::Release);
            worker
                .queue
                .send((serial, self.query.clone()))
                .map_err(|_| "文件搜索已结束")?;
        }
        while self.pending {
            match worker.results.try_recv() {
                Ok((ticket, paths, more)) if ticket == serial => {
                    self.paths = Some(paths);
                    self.pending = more;
                    break;
                }
                Ok(_) => continue,
                Err(TryRecvError::Empty) => return Ok(json!({"loading":true})),
                Err(TryRecvError::Disconnected) => {
                    self.worker = None;
                    return Err("文件搜索暂不可用".into());
                }
            }
        }
        let files: Vec<_> = self.paths.iter().flatten().enumerate().map(|(id, path)| {
            json!({"id": id, "path": path, "name": path.file_name().unwrap_or_default().to_string_lossy(), "revealOnly": !can_open(path)})
        }).collect();
        Ok(json!({"files":files,"loading":self.pending}))
    }

    pub fn resolve(&self, serial: u64, id: Option<u64>) -> Result<&Path, String> {
        let path = id
            .and_then(|index| usize::try_from(index).ok())
            .filter(|_| serial != 0 && self.serial == serial)
            .and_then(|index| self.paths.as_ref()?.get(index))
            .ok_or("搜索结果已变更，请重新选择")?;
        if !available(path) {
            return Err("文件已移走或不可用，请重新搜索".into());
        }
        Ok(path)
    }

    pub fn open(&self, payload: &Value) -> Result<(), String> {
        let path = self.resolve(
            payload["serial"].as_u64().unwrap_or_default(),
            payload["id"].as_u64(),
        )?;
        if payload["reveal"] == true || !can_open(path) {
            crate::desktop_tools::reveal_in_explorer(&path.to_string_lossy())
        } else {
            crate::bridge::open_shell_target(&path.to_string_lossy())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_queries_revalidate_and_fall_back_without_a_system_index() {
        let root =
            std::env::temp_dir().join(format!("HarborFiles-{}", harbor_update_installer::nonce()));
        fs::create_dir(&root).unwrap();
        let file = root.join("海港 笔记.TXT");
        let other = root.join("海港笔记.cmd");
        let nested = root.join("资料");
        let deep = nested.join("海港笔记.txt");
        fs::create_dir(&nested).unwrap();
        for path in [&file, &other, &deep] {
            fs::write(path, []).unwrap();
        }
        let roots = [root.clone(), root.clone()];
        let paths = find("笔记 海港 txt", &roots, None, || false, |_| unreachable!());
        assert_eq!(paths, vec![file.clone()]);
        assert!(can_open(&file) && !can_open(&other));
        assert!(find("海港", &roots, None, || true, |_| unreachable!()).is_empty());
        let cancelled = std::cell::Cell::new(false);
        assert_eq!(
            find(
                "txt",
                &roots,
                Some(&root),
                || cancelled.get(),
                |first| {
                    assert_eq!(first, paths);
                    cancelled.set(true);
                }
            ),
            paths
        );
        assert!(cancelled.get());
        let selection = Search {
            paths: Some(paths),
            serial: 9,
            ..Default::default()
        };
        assert_eq!(selection.resolve(9, Some(0)).unwrap(), file);
        assert!(selection.resolve(8, Some(0)).is_err());
        assert!(selection.resolve(9, Some(u64::MAX)).is_err());
        fs::remove_file(&file).unwrap();
        assert!(selection.resolve(9, Some(0)).is_err());
        fs::remove_file(other).unwrap();
        fs::remove_file(deep).unwrap();
        fs::remove_dir(nested).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn file_requests_cannot_reuse_an_old_selection_or_supply_query_operators() {
        let mut state = Search {
            serial: 3,
            query: "新文件".into(),
            ..Default::default()
        };
        for (serial, query) in [(0, "test"), (2, "旧文件"), (3, "新文件2"), (4, " ")] {
            assert!(state.poll(serial, query).is_err());
        }
        assert_eq!(
            index_filter(&[
                "海港".into(),
                "*.exe".into(),
                "\"OR".into(),
                "成本.xlsx".into()
            ]),
            "System.FileName:~=\"海港\" AND System.FileName:~=\"成本.xlsx\""
        );
        let mut found = Vec::new();
        for item in 0..20 {
            let name = format!("start-{item}.txt");
            assert!(matches(Path::new(&name), &["start-".into()]));
            found.push(PathBuf::from(name));
            if found.len() == MAX_FILES {
                break;
            }
        }
        add_hit(
            &mut found,
            PathBuf::from("start-next.txt"),
            &["start".into()],
        );
        assert_eq!(found.len(), MAX_FILES);
    }

    #[test]
    #[ignore = "Windows Search provider on a local desktop"]
    fn query_windows_index_and_supersede_pending_file_queries() {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.unwrap();
        let home = PathBuf::from(std::env::var_os("USERPROFILE").unwrap());
        let probe = format!("HarborDock{}", harbor_update_installer::nonce());
        let start = Instant::now();
        let deadline = start + Duration::from_secs(25);
        let hits = indexed(&home, &index_filter(std::slice::from_ref(&probe)), &|| {
            Instant::now() >= deadline
        })
        .unwrap();
        assert!(Instant::now() < deadline && hits.is_empty());
        println!("index probe {:?}", start.elapsed());
        unsafe { RoUninitialize() };
        let mut state = Search::default();
        let deadline = Instant::now() + Duration::from_secs(14);
        for serial in 1..=12 {
            state.poll(serial, &format!("{probe}{serial}")).unwrap();
        }
        while state.poll(13, &probe).unwrap()["loading"] == true {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(30));
        }
        assert_eq!(state.serial, 13);
        assert!(state.paths.unwrap().is_empty());
    }
}
