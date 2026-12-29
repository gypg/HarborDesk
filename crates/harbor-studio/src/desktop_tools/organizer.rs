use crate::widget_store::{self, organizer_path_key};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

fn visible_entry(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    !name.starts_with('.') && !name.starts_with("~$") && name != "desktop.ini"
        && ![".tmp", ".crdownload", ".part", ".partial", ".download", ".opdownload"]
            .iter().any(|suffix| name.ends_with(suffix))
}

fn desktop_roots() -> impl Iterator<Item = PathBuf> {
    ["USERPROFILE", "PUBLIC"].into_iter().filter_map(std::env::var_os)
        .map(|root| PathBuf::from(root).join("Desktop"))
}

fn scan_paths(strict: bool) -> Result<BTreeMap<String, PathBuf>, String> {
    let mut paths = BTreeMap::new();
    let unavailable = "桌面列表暂时无法完整读取，已保留原有收纳记录";
    for root in desktop_roots() {
        let entries = match fs::read_dir(root) {
            Ok(entries) => entries,
            Err(error) if !strict || error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err(unavailable.into()),
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(_) if !strict => continue,
                Err(_) => return Err(unavailable.into()),
            };
            let path = entry.path();
            if visible_entry(&path) {
                paths.insert(organizer_path_key(&path.to_string_lossy()), path);
            }
        }
    }
    Ok(paths)
}

pub(super) fn desktop_paths() -> BTreeMap<String, PathBuf> {
    scan_paths(false).unwrap_or_default()
}

type FileStamp = (bool, u64, Option<SystemTime>);

fn file_stamp(metadata: &fs::Metadata) -> FileStamp {
    (metadata.is_dir(), metadata.len(), metadata.modified().ok())
}

#[derive(Default)]
pub(crate) struct BoxSnapshot {
    pub(crate) id: String,
    pub(crate) revision: u64,
    files: Vec<(String, FileStamp)>,
}

impl BoxSnapshot {
    pub(crate) fn refresh(
        &mut self,
        active: &widget_store::OrganizerBox,
        force: bool,
    ) -> Option<Vec<super::DesktopItem>> {
        let entries: Vec<_> = active.paths.iter()
            .filter_map(|path| super::with_metadata(PathBuf::from(path)))
            .collect();
        let files: Vec<_> = entries.iter()
            .map(|(path, meta)| (path.display().to_string(), file_stamp(meta)))
            .collect();
        if !force && self.id == active.id && self.files == files
            && files.iter().all(|(_, stamp)| stamp.2.is_some())
        {
            return None;
        }
        self.id.clone_from(&active.id);
        self.files = files;
        self.revision += 1;
        Some(entries.iter().filter_map(|(path, meta)| super::desktop_item_with_icon(path, meta)).collect())
    }
}

#[cfg(windows)]
#[derive(Default)]
pub(crate) struct DesktopSnapshot {
    pub(crate) generation: u64,
    files: BTreeMap<String, FileStamp>,
}

#[cfg(windows)]
impl DesktopSnapshot {
    pub(crate) fn contains(&self, path: &str) -> bool {
        self.files.contains_key(path)
    }

    pub(crate) fn scan(&mut self, known: Option<u64>) -> Result<Option<Vec<super::DesktopItem>>, String> {
        let entries: Vec<_> = scan_paths(true)?.into_values().filter_map(super::with_metadata).collect();
        let files: BTreeMap<_, _> = entries.iter()
            .map(|(path, meta)| (path.display().to_string(), file_stamp(meta)))
            .collect();
        if known == Some(self.generation) && self.generation != 0 && self.files == files
            && files.values().all(|(_, _, modified)| modified.is_some())
        {
            return Ok(None);
        }
        self.files = files;
        self.generation += 1;
        Ok(Some(super::classified_items(entries.into_iter(), false)))
    }

    pub(crate) fn games(&self, generation: u64) -> Option<Vec<&str>> {
        if generation == 0 || self.generation != generation {
            return None;
        }
        Some(self.files.iter().filter_map(|(name, stamp)| {
            if stamp.0 { return None; }
            let path = Path::new(name);
            let extension = path.extension()?.to_str()?.to_ascii_lowercase();
            game_shortcut(path, &extension).then_some(name.as_str())
        }).collect())
    }
}

pub(crate) fn organizer_selection(paths: Vec<String>) -> Result<Vec<String>, String> {
    widget_store::check_organizer_count(paths.len())?;
    let mut allowed: HashSet<_> = desktop_paths().into_values()
        .map(|path| path.to_string_lossy().into_owned()).collect();
    for entry in widget_store::load().organizer_boxes {
        allowed.extend(entry.paths);
    }
    if paths.iter().any(|path| !allowed.contains(path)) {
        return Err("项目已变更，请刷新桌面列表后重新选择".into());
    }
    Ok(paths)
}

fn game_uri(value: &str) -> bool {
    let uri = value.trim().trim_matches('"').to_ascii_lowercase();
    ["steam://rungameid/", "steam://run/", "com.epicgames.launcher://apps/",
     "uplay://launch/", "origin://launchgame/", "battlenet://"]
        .iter().any(|prefix| uri.strip_prefix(prefix).is_some_and(|tail| !tail.is_empty()))
}

fn internet_game(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else { return false };
    if !meta.is_file() || meta.len() > 16 * 1024 {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_REPARSE_POINT};
        if meta.file_attributes() & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return false;
        }
    }
    let Ok(file) = fs::File::open(path) else { return false };
    let mut bytes = Vec::new();
    if file.take(16 * 1024).read_to_end(&mut bytes).is_err() {
        return false;
    }
    let text = if let Some(data) = bytes.strip_prefix(&[0xff, 0xfe]) {
        let units: Vec<_> = data.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    };
    text.trim_start_matches('\u{feff}').lines().any(|line| {
        line.split_once('=').is_some_and(|(key, value)| key.trim().eq_ignore_ascii_case("url") && game_uri(value))
    })
}

fn game_target(path: &Path, arguments: &str) -> bool {
    let target = path.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
    let name = target.rsplit('/').next().unwrap_or_default();
    target.contains("/steamapps/common/")
        || matches!(name, "steam.exe" | "epicgameslauncher.exe" | "wegame.exe" | "battle.net.exe"
            | "ubisoftconnect.exe" | "riotclientservices.exe" | "leagueclient.exe" | "galaxyclient.exe")
        || arguments.split_whitespace().any(game_uri)
}

pub(super) fn game_shortcut(path: &Path, extension: &str) -> bool {
    match extension {
        "url" => internet_game(path),
        "exe" => game_target(path, ""),
        "lnk" => harbor_dock_pins::Program::resolve(path)
            .is_ok_and(|link| game_target(link.executable(), link.arguments())),
        _ => false,
    }
}

pub(crate) fn collect_desktop_games() -> Result<String, String> {
    let incoming = super::build_auto_organizer_boxes().into_iter()
        .find(|entry| entry.category == "games").ok_or("没有识别到桌面游戏或启动器")?;
    let mut message = String::new();
    widget_store::update(|data| {
        let (title, added) = widget_store::collect_games(&mut data.organizer_boxes, incoming);
        message = if added == 0 {
            format!("已识别的游戏都在「{title}」中")
        } else {
            format!("已将 {added} 个游戏或启动器加入「{title}」")
        };
    })?;
    Ok(message)
}

pub(crate) fn set_auto_new(enabled: bool) -> Result<(), String> {
    let baseline = if enabled { Some(scan_paths(true)?.into_keys().collect()) } else { None };
    widget_store::update(|data| {
        if enabled != data.organizer_auto_new.is_some() {
            data.organizer_auto_new = baseline;
        }
    }).map(|_| ())
}

#[derive(Default)]
pub(crate) struct DesktopWatch {
    pending: BTreeMap<String, (u64, Option<SystemTime>)>,
    last_scan: Option<(Instant, Vec<Option<SystemTime>>)>,
}

impl DesktopWatch {
    pub(crate) fn needs_scan(&mut self) -> bool {
        let stamps: Vec<_> = desktop_roots().map(|root| root.metadata().and_then(|meta| meta.modified()).ok()).collect();
        if self.pending.is_empty() && self.last_scan.as_ref().is_some_and(|(when, last)| {
            *last == stamps && when.elapsed() < Duration::from_secs(60)
        }) {
            return false;
        }
        self.last_scan = Some((Instant::now(), stamps));
        true
    }

    fn changes(
        &mut self,
        baseline: &BTreeSet<String>,
        current: BTreeMap<String, PathBuf>,
    ) -> (BTreeSet<String>, Vec<super::DesktopItem>) {
        let mut next = BTreeSet::new();
        let mut pending = BTreeMap::new();
        let mut additions = Vec::new();
        for (key, path) in current {
            if baseline.contains(&key) {
                next.insert(key);
                continue;
            }
            let Ok(meta) = path.metadata() else { continue };
            let stamp = (meta.len(), meta.modified().ok());
            if self.pending.get(&key) == Some(&stamp) {
                if let Some(item) = super::read_desktop_item(&path, &meta, true) {
                    additions.push(item);
                    next.insert(key);
                    continue;
                }
            }
            pending.insert(key, stamp);
        }
        self.pending = pending;
        (next, additions)
    }

    #[cfg(windows)]
    pub(crate) fn poll(&mut self, baseline: &BTreeSet<String>) -> Result<bool, String> {
        let (next, additions) = self.changes(baseline, scan_paths(true)?);
        if &next == baseline {
            return Ok(false);
        }
        let incoming = super::organizer_boxes_for(additions);
        let mut changed = false;
        widget_store::update(|data| {
            if data.organizer_auto_new.as_ref() == Some(baseline) {
                widget_store::merge_auto_organizer_boxes(&mut data.organizer_boxes, incoming);
                data.organizer_auto_new = Some(next);
                changed = true;
            }
        })?;
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(windows)]
    fn deferred_games_only_classifies_current_files() {
        let snapshot = DesktopSnapshot {
            generation: 3,
            files: BTreeMap::from([
                ("F:/Steam/Steam.exe".into(), (false, 512, None)),
                ("F:/Other/Steam.exe".into(), (true, 0, None)),
                ("F:/Other/Notes.exe".into(), (false, 42, None)),
            ]),
        };
        assert!(snapshot.games(2).is_none());
        assert_eq!(snapshot.games(3).unwrap(), ["F:/Steam/Steam.exe"]);
    }

    #[test]
    fn organizer_game_detection_checks_protocol_and_local_target() {
        assert!(game_uri("Steam://rungameid/251570"));
        assert!(game_uri("com.epicgames.launcher://apps/ABC?action=launch"));
        assert!(!game_uri("https://example.com/?steam://run/3"));
        assert!(game_target(Path::new("F:/Steam/steamapps/common/Race/app.exe"), ""));
        assert!(game_target(Path::new("F:/Epic/EpicGamesLauncher.exe"), ""));
        assert!(game_target(Path::new("C:/launcher.exe"), "\"uplay://launch/1\""));
        assert!(!game_target(Path::new("C:/工具/Steam++.exe"), ""));
        assert!(!game_shortcut(Path::new("C:/游戏攻略.txt"), "txt"));
        for name in [".hidden", "desktop.ini", "~$报告.docx", "a.TMP", "b.crdownload", "c.part", "d.partial"] {
            assert!(!visible_entry(Path::new(name)));
        }
    }

    #[test]
    fn organizer_watch_waits_for_stable_files_and_does_not_refile_old_entries() {
        let path = std::env::temp_dir().join(format!("organizer-{}.url", harbor_update_installer::nonce()));
        let key = organizer_path_key(&path.to_string_lossy());
        let current = || BTreeMap::from([(key.clone(), path.clone())]);
        let mut watcher = DesktopWatch::default();
        let empty = BTreeSet::new();
        fs::write(&path, "[InternetShortcut]").unwrap();
        assert!(watcher.changes(&empty, current()).1.is_empty());
        let content: Vec<_> = "\u{feff}[InternetShortcut]\r\nURL=steam://run/1"
            .encode_utf16().flat_map(u16::to_le_bytes).collect();
        fs::write(&path, &content).unwrap();
        assert!(watcher.changes(&empty, current()).1.is_empty());
        let (known, items) = watcher.changes(&empty, current());
        assert_eq!(items.len(), 1);
        assert_eq!(super::super::organizer_boxes_for(items)[0].id, "box-games");
        assert!(watcher.changes(&known, current()).1.is_empty());
        assert!(DesktopWatch::default().changes(&known, current()).1.is_empty());
        assert_eq!(fs::read(&path).unwrap(), content);
        fs::remove_file(path).unwrap();
        assert!(watcher.changes(&known, BTreeMap::new()).0.is_empty());
    }
}
