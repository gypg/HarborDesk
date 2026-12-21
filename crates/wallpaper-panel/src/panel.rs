use harbor_wallpaper_core::{
    builtin_dynamic_catalog, load_catalog_with_cache, validate_local_video_file,
    validate_local_windows_path, ApplyOutcome, AutoPauseReason, BackendError, CatalogEntry,
    CatalogFailure, CatalogSource, CompareSet, DesktopState, DisplayRect, DynamicHostBackend,
    DynamicScene, DynamicSession, DynamicTarget, EffectiveRuntimePolicy, Error, ExternalHostKind,
    FavoriteItem, HistoryItem, LibraryStore, MonitorDynamicState, MonitorWallpaper,
    RecoveryOutcome, Store, WallpaperBackend, WallpaperKind, WallpaperPreferences, WatchdogReport,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

/// User-visible, privacy-safe state of the multi-monitor wallpaper workflow.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PanelStatus {
    Ready,
    ImageSelected,
    PreviewActive,
    Restored,
    Unchanged,
    RecoveryAvailable,
    ExternalChange,
    UnconfirmedOwnership,
    ProtectedJournal,
    TopologyChanged,
    InvalidImage,
    OperationFailed,
    OriginalNotRecoverable,
    RecoveryFailed,
    DynamicSelected,
    DynamicActive,
    DynamicPaused,
    DynamicYieldedExternal,
    DynamicRecoveryAvailable,
    CatalogUpdated,
    CatalogCachedFallback,
    CatalogFailed(CatalogFailure),
}

impl PanelStatus {
    /// Text suitable for the native status label. It contains no wallpaper
    /// paths, monitor IDs, or raw backend errors.
    pub fn message(self) -> &'static str {
        match self {
            Self::Ready => "选择本机图片、视频或内置动态场景；只有点击应用按钮才会更改桌面。",
            Self::ImageSelected => "图片已选。可点击“应用预览”（全部显示器）或“应用所选屏幕”。",
            Self::PreviewActive => "预览已应用。关闭窗口会尝试恢复原壁纸。",
            Self::Restored => "原壁纸已恢复。",
            Self::Unchanged => "所选图片已是当前壁纸，桌面没有更改。",
            Self::RecoveryAvailable => "发现未完成的恢复记录。点击“尝试恢复”可继续安全恢复。",
            Self::ExternalChange => "检测到壁纸已被手动更改；未覆盖该更改，恢复记录仍保留。",
            Self::UnconfirmedOwnership => "预览归属尚未确认；未覆盖当前壁纸，恢复记录仍保留。",
            Self::ProtectedJournal => "恢复记录损坏或版本较新；记录和当前壁纸均保持不变。",
            Self::TopologyChanged => "显示器配置已变化；操作已停止，未继续覆盖壁纸。",
            Self::InvalidImage => "请选择存在的本机 BMP、JPG 或 PNG 图片。",
            Self::OperationFailed => "Windows 未完成预览操作。请检查恢复状态后再试。",
            Self::OriginalNotRecoverable => "无法确认原桌面可完整恢复，未写入壁纸。请先使用单张本地图片并保留原文件。",
            Self::RecoveryFailed => "恢复尚未完成；恢复记录保留，可再次尝试。",
            Self::DynamicSelected => "已选择动态或视频壁纸；点击“应用所选屏幕”或“应用预览”生效。",
            Self::DynamicActive => "动态壁纸运行中；支持逐屏控制、全屏自动暂停、外部让位与 Explorer 重启恢复。",
            Self::DynamicPaused => "当前屏幕动态壁纸已暂停（手动暂停不会被自动恢复覆盖）。",
            Self::DynamicYieldedExternal => "检测到外部壁纸软件接管桌面层，动态壁纸已主动让位并释放资源。",
            Self::DynamicRecoveryAvailable => "发现上次未结束的动态壁纸会话；点击“恢复动态会话”可按屏重建。",
            Self::CatalogUpdated => "壁纸目录已刷新并写入本地安全缓存。",
            Self::CatalogCachedFallback => "在线目录不可达，已自动回退本地缓存与内置动态目录。",
            Self::CatalogFailed(err) => err.message(),
        }
    }
}

/// Active tab in the wallpaper list control.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CatalogTab {
    Catalog,
    Favorites,
    History,
}

/// Monitor assignment target (privacy-safe index into enumerated displays).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MonitorTarget {
    AllMonitors,
    Single(usize),
}

/// Currently selected media ready to be applied.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SelectedMedia {
    StaticImage(PathBuf),
    DynamicScene(DynamicScene),
    LocalVideo(PathBuf),
    RemoteCatalog(CatalogEntry),
}

impl SelectedMedia {
    pub fn display_label(&self) -> String {
        match self {
            Self::StaticImage(path) => path
                .file_name()
                .map(|n| format!("静态图片 · {}", n.to_string_lossy()))
                .unwrap_or_else(|| "静态图片".into()),
            Self::DynamicScene(scene) => scene.title().to_owned(),
            Self::LocalVideo(path) => path
                .file_name()
                .map(|n| format!("本地视频 · {}", n.to_string_lossy()))
                .unwrap_or_else(|| "本地视频".into()),
            Self::RemoteCatalog(entry) => format!("{} · {}", entry.kind.label(), entry.name),
        }
    }
}

/// Display row for the UI list box (never exposes raw local paths or monitor device IDs).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ListEntryView {
    pub id: String,
    pub label: String,
    pub kind: WallpaperKind,
    pub is_favorite: bool,
}

struct BackendAdapter(Box<dyn WallpaperBackend>);

impl WallpaperBackend for BackendAdapter {
    fn snapshot(&mut self) -> Result<DesktopState, BackendError> {
        self.0.snapshot()
    }

    fn compare_exchange_monitor(
        &mut self,
        monitor_id: &str,
        expected: &Option<String>,
        desired: &Option<String>,
    ) -> Result<CompareSet, BackendError> {
        self.0
            .compare_exchange_monitor(monitor_id, expected, desired)
    }

    fn compare_exchange_placement(
        &mut self,
        expected: u32,
        desired: u32,
    ) -> Result<CompareSet, BackendError> {
        self.0.compare_exchange_placement(expected, desired)
    }
}

struct DynamicHostAdapter(Box<dyn DynamicHostBackend>);

impl DynamicHostBackend for DynamicHostAdapter {
    fn start_display(
        &mut self,
        monitor_id: &str,
        bounds: DisplayRect,
        target: &DynamicTarget,
    ) -> Result<(), CatalogFailure> {
        self.0.start_display(monitor_id, bounds, target)
    }

    fn pause_display(&mut self, monitor_id: &str) -> Result<(), CatalogFailure> {
        self.0.pause_display(monitor_id)
    }

    fn resume_display(&mut self, monitor_id: &str) -> Result<(), CatalogFailure> {
        self.0.resume_display(monitor_id)
    }

    fn stop_display(&mut self, monitor_id: &str) {
        self.0.stop_display(monitor_id)
    }

    fn reattach_display(
        &mut self,
        monitor_id: &str,
        bounds: DisplayRect,
    ) -> Result<(), CatalogFailure> {
        self.0.reattach_display(monitor_id, bounds)
    }

    fn is_attached(&self, monitor_id: &str) -> bool {
        self.0.is_attached(monitor_id)
    }

    fn detect_external_conflict(&self) -> Option<ExternalHostKind> {
        self.0.detect_external_conflict()
    }
}

/// Default no-op dynamic host used by legacy `Panel::open_in` callers and static-only unit tests.
#[derive(Default)]
struct NullDynamicHost {
    active: BTreeSet<String>,
}

impl DynamicHostBackend for NullDynamicHost {
    fn start_display(
        &mut self,
        monitor_id: &str,
        _bounds: DisplayRect,
        target: &DynamicTarget,
    ) -> Result<(), CatalogFailure> {
        if let DynamicTarget::Video { path, .. } = target {
            validate_local_video_file(Path::new(path))?;
            return Err(CatalogFailure::RuntimeMissing);
        }
        self.active.insert(monitor_id.into());
        Ok(())
    }

    fn pause_display(&mut self, _monitor_id: &str) -> Result<(), CatalogFailure> {
        Ok(())
    }

    fn resume_display(&mut self, _monitor_id: &str) -> Result<(), CatalogFailure> {
        Ok(())
    }

    fn stop_display(&mut self, monitor_id: &str) {
        self.active.remove(monitor_id);
    }

    fn reattach_display(
        &mut self,
        monitor_id: &str,
        _bounds: DisplayRect,
    ) -> Result<(), CatalogFailure> {
        if self.active.contains(monitor_id) {
            Ok(())
        } else {
            Err(CatalogFailure::StorageUnavailable)
        }
    }

    fn is_attached(&self, monitor_id: &str) -> bool {
        self.active.contains(monitor_id)
    }

    fn detect_external_conflict(&self) -> Option<ExternalHostKind> {
        None
    }
}

/// Testable model behind the native multi-monitor wallpaper window.
pub struct Panel {
    store: Store,
    backend: BackendAdapter,
    dynamic: DynamicSession<DynamicHostAdapter>,
    library: Option<LibraryStore>,
    preferences: WallpaperPreferences,
    wallpaper_dir: PathBuf,
    monitors: Vec<(String, DisplayRect)>,
    target_monitor: MonitorTarget,
    selected_image: Option<PathBuf>,
    selected_media: Option<SelectedMedia>,
    catalog: Vec<CatalogEntry>,
    catalog_source: CatalogSource,
    active_tab: CatalogTab,
    status: PanelStatus,
    has_pending_record: bool,
    has_pending_dynamic_recovery: bool,
    active_session_transaction: bool,
    close_after_warning: bool,
    last_policy: EffectiveRuntimePolicy,
    explorer_recoveries: u32,
}

impl Panel {
    /// Open a panel against an isolated profile directory and caller-provided
    /// wallpaper backend. Preserves the original read-only contract: never
    /// creates directories or calls wallpaper setters.
    pub fn open_in(
        directory: impl AsRef<Path>,
        backend: impl WallpaperBackend + 'static,
    ) -> Result<Self, String> {
        let dir = directory.as_ref().to_path_buf();
        Self::open_full(
            &dir,
            None,
            backend,
            NullDynamicHost::default(),
            Vec::new(),
        )
    }

    /// Full D12 constructor with D15 preferences directory, dynamic host, and
    /// read-only monitor inventory. Still strictly read-only on open.
    pub fn open_full(
        profile_dir: impl AsRef<Path>,
        local_app_data: Option<&Path>,
        backend: impl WallpaperBackend + 'static,
        dynamic_host: impl DynamicHostBackend + 'static,
        monitors: Vec<(String, DisplayRect)>,
    ) -> Result<Self, String> {
        let profile_dir = profile_dir.as_ref();
        let store = Store::open_in(profile_dir)
            .map_err(|_| "壁纸预览配置目录必须是绝对路径；未访问桌面壁纸。".to_owned())?;
        let preferences = local_app_data
            .map(WallpaperPreferences::load_readonly)
            .unwrap_or_default();
        let wallpaper_dir = match local_app_data {
            Some(local) => {
                let active_wallpapers = harbor_app_preferences::resolve_wallpaper_root(local);
                if preferences.wallpaper_directory.is_some() {
                    preferences.resolve_wallpaper_dir(profile_dir)
                } else {
                    active_wallpapers
                }
            }
            None => preferences.resolve_wallpaper_dir(profile_dir),
        };
        let library = LibraryStore::open_in(&wallpaper_dir).ok();
        let has_pending_dynamic_recovery = library
            .as_ref()
            .is_some_and(|lib| !lib.active_dynamic().is_empty() && !lib.is_protected());
        let last_policy = preferences.runtime_policy(&[]);

        let mut panel = Self {
            store,
            backend: BackendAdapter(Box::new(backend)),
            dynamic: DynamicSession::new(DynamicHostAdapter(Box::new(dynamic_host))),
            library,
            preferences,
            wallpaper_dir,
            monitors,
            target_monitor: MonitorTarget::AllMonitors,
            selected_image: None,
            selected_media: None,
            catalog: builtin_dynamic_catalog(),
            catalog_source: CatalogSource::BuiltinOnly,
            active_tab: CatalogTab::Catalog,
            status: PanelStatus::Ready,
            has_pending_record: false,
            has_pending_dynamic_recovery,
            active_session_transaction: false,
            close_after_warning: false,
            last_policy,
            explorer_recoveries: 0,
        };
        panel.inspect_pending_record();
        if panel.status == PanelStatus::Ready && panel.has_pending_dynamic_recovery {
            panel.status = PanelStatus::DynamicRecoveryAvailable;
        }
        Ok(panel)
    }

    pub fn status(&self) -> PanelStatus {
        self.status
    }

    pub fn status_message(&self) -> &'static str {
        self.status.message()
    }

    pub fn wallpaper_directory(&self) -> &Path {
        &self.wallpaper_dir
    }

    pub fn preferences(&self) -> &WallpaperPreferences {
        &self.preferences
    }

    pub fn reload_preferences(&mut self, local_app_data: &Path) {
        let next = WallpaperPreferences::load_readonly(local_app_data);
        let next_dir = if next.wallpaper_directory.is_some() {
            next.resolve_wallpaper_dir(&self.wallpaper_dir)
        } else {
            harbor_app_preferences::resolve_wallpaper_root(local_app_data)
        };
        if next_dir != self.wallpaper_dir {
            self.wallpaper_dir = next_dir;
            self.library = LibraryStore::open_in(&self.wallpaper_dir).ok();
        }
        self.last_policy = next.runtime_policy(&[]);
        self.preferences = next;
    }

    pub fn last_policy(&self) -> EffectiveRuntimePolicy {
        self.last_policy
    }

    pub fn explorer_recoveries(&self) -> u32 {
        self.explorer_recoveries
    }

    pub fn active_tab(&self) -> CatalogTab {
        self.active_tab
    }

    pub fn set_active_tab(&mut self, tab: CatalogTab) {
        self.active_tab = tab;
    }

    pub fn monitor_labels(&self) -> Vec<String> {
        let mut labels = Vec::with_capacity(self.monitors.len() + 1);
        labels.push("全部显示器".into());
        for (idx, (_, bounds)) in self.monitors.iter().enumerate() {
            labels.push(format!(
                "显示器 {} ({}×{})",
                idx + 1,
                bounds.width(),
                bounds.height()
            ));
        }
        labels
    }

    pub fn target_monitor(&self) -> MonitorTarget {
        self.target_monitor
    }

    pub fn set_target_monitor(&mut self, target: MonitorTarget) {
        self.target_monitor = match target {
            MonitorTarget::AllMonitors => MonitorTarget::AllMonitors,
            MonitorTarget::Single(idx) if idx < self.monitors.len() => MonitorTarget::Single(idx),
            MonitorTarget::Single(_) => MonitorTarget::AllMonitors,
        };
    }

    pub fn selected_image_name(&self) -> Option<String> {
        if let Some(media) = &self.selected_media {
            match media {
                SelectedMedia::StaticImage(path) => path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned()),
                _ => Some(media.display_label()),
            }
        } else {
            self.selected_image
                .as_ref()
                .and_then(|path| path.file_name())
                .map(|name| name.to_string_lossy().into_owned())
        }
    }

    pub fn can_choose_image(&self) -> bool {
        !self.has_pending_record
            && !matches!(self.status, PanelStatus::ProtectedJournal)
            && !self.active_session_transaction
    }

    pub fn can_apply_preview(&self) -> bool {
        self.can_choose_image()
            && self.selected_image.is_some()
            && matches!(self.status, PanelStatus::ImageSelected)
    }

    pub fn can_apply_selected_target(&self) -> bool {
        if self.selected_media.is_none() {
            return false;
        }
        match &self.selected_media {
            Some(SelectedMedia::StaticImage(_)) => self.can_choose_image(),
            Some(SelectedMedia::DynamicScene(_) | SelectedMedia::LocalVideo(_)) => true,
            Some(SelectedMedia::RemoteCatalog(entry)) => {
                entry.kind == WallpaperKind::DynamicScene
            }
            None => false,
        }
    }

    pub fn can_restore(&self) -> bool {
        !matches!(self.status, PanelStatus::ProtectedJournal)
            && (self.has_pending_record || self.active_session_transaction)
    }

    pub fn can_pause_or_resume_dynamic(&self) -> bool {
        self.dynamic.active_count() > 0
    }

    pub fn is_selected_dynamic_paused(&self) -> bool {
        let ids = self.resolved_target_monitor_ids();
        ids.iter().any(|id| {
            self.dynamic.slot(id).is_some_and(|s| {
                matches!(
                    s.state,
                    MonitorDynamicState::PausedManual | MonitorDynamicState::PausedAuto(_)
                )
            })
        })
    }

    pub fn can_recover_dynamic(&self) -> bool {
        self.has_pending_dynamic_recovery
    }

    pub fn active_dynamic_count(&self) -> usize {
        self.dynamic.active_count()
    }

    pub fn dynamic_state(&self, monitor_id: &str) -> Option<MonitorDynamicState> {
        self.dynamic.slot(monitor_id).map(|s| s.state)
    }

    /// Privacy-safe summary of D15 policy & runtime state for the policy badge control.
    pub fn policy_summary(&self) -> String {
        let mode = if self.last_policy.game_mode_active {
            "游戏模式(自动暂停动态)"
        } else if self.last_policy.balanced_mode {
            "均衡模式(前台/全屏自动暂停)"
        } else {
            "标准模式(全屏自动暂停)"
        };
        let dir_tag = if self.preferences.wallpaper_directory.is_some() {
            "自定义壁纸目录"
        } else if self.preferences.data_directory.is_some() {
            "自定义数据目录"
        } else {
            "默认目录"
        };
        format!(
            "D15策略：{mode} · 目录：{dir_tag} · 活跃动态屏：{} · Explorer恢复：{}",
            self.dynamic.active_count(),
            self.explorer_recoveries
        )
    }

    /// List items for the currently active tab (`Catalog` / `Favorites` / `History`).
    pub fn visible_list_entries(&self) -> Vec<ListEntryView> {
        let is_fav = |id: &str| {
            self.library
                .as_ref()
                .is_some_and(|lib| lib.is_favorite(id))
        };
        match self.active_tab {
            CatalogTab::Catalog => self
                .catalog
                .iter()
                .map(|e| {
                    let fav = is_fav(&e.id);
                    let star = if fav { "[★] " } else { "" };
                    ListEntryView {
                        id: e.id.clone(),
                        label: format!("{star}{} · {} [{}]", e.name, e.kind.label(), e.category),
                        kind: e.kind,
                        is_favorite: fav,
                    }
                })
                .collect(),
            CatalogTab::Favorites => self
                .library
                .as_ref()
                .map(|lib| {
                    lib.favorites()
                        .iter()
                        .map(|f| ListEntryView {
                            id: f.id.clone(),
                            label: format!("[★] {} · {} [{}]", f.name, f.kind.label(), f.category),
                            kind: f.kind,
                            is_favorite: true,
                        })
                        .collect()
                })
                .unwrap_or_default(),
            CatalogTab::History => self
                .library
                .as_ref()
                .map(|lib| {
                    lib.history()
                        .iter()
                        .map(|h| {
                            let fav = is_fav(&h.id);
                            let scope = if h.monitor_id.is_some() {
                                "单屏"
                            } else {
                                "全屏"
                            };
                            ListEntryView {
                                id: h.id.clone(),
                                label: format!("{} · {} ({scope})", h.name, h.kind.label()),
                                kind: h.kind,
                                is_favorite: fav,
                            }
                        })
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    /// Select an entry from the current tab (catalog, favorites, or history) without writing desktop.
    pub fn select_list_entry(&mut self, index: usize) -> PanelStatus {
        match self.active_tab {
            CatalogTab::Catalog => {
                let Some(entry) = self.catalog.get(index).cloned() else {
                    return self.status;
                };
                if entry.kind == WallpaperKind::DynamicScene {
                    if let Some(scene) = DynamicScene::from_id(&entry.source) {
                        return self.select_dynamic_scene(scene);
                    }
                }
                self.selected_image = None;
                self.selected_media = Some(SelectedMedia::RemoteCatalog(entry));
                self.status = PanelStatus::DynamicSelected;
                self.status
            }
            CatalogTab::Favorites => {
                let Some(item) = self
                    .library
                    .as_ref()
                    .and_then(|lib| lib.favorites().get(index).cloned())
                else {
                    return self.status;
                };
                self.select_persisted_source(item.kind, &item.source)
            }
            CatalogTab::History => {
                let Some(item) = self
                    .library
                    .as_ref()
                    .and_then(|lib| lib.history().get(index).cloned())
                else {
                    return self.status;
                };
                if let Some(mid) = &item.monitor_id {
                    if let Some(pos) = self.monitors.iter().position(|(id, _)| id == mid) {
                        self.target_monitor = MonitorTarget::Single(pos);
                    }
                } else {
                    self.target_monitor = MonitorTarget::AllMonitors;
                }
                self.select_persisted_source(item.kind, &item.source)
            }
        }
    }

    fn select_persisted_source(&mut self, kind: WallpaperKind, source: &str) -> PanelStatus {
        match kind {
            WallpaperKind::DynamicScene => {
                if let Some(scene) = DynamicScene::from_id(source) {
                    self.select_dynamic_scene(scene)
                } else {
                    self.status = PanelStatus::CatalogFailed(CatalogFailure::InvalidManifest);
                    self.status
                }
            }
            WallpaperKind::StaticImage => self.select_image(Path::new(source)),
            WallpaperKind::Video => self.select_video(Path::new(source)),
        }
    }

    /// Toggle favorite for an item in the active tab and persist atomically.
    pub fn toggle_favorite_at(&mut self, index: usize) -> Result<bool, CatalogFailure> {
        let fav_item = match self.active_tab {
            CatalogTab::Catalog => {
                let entry = self
                    .catalog
                    .get(index)
                    .ok_or(CatalogFailure::InvalidManifest)?;
                FavoriteItem {
                    id: entry.id.clone(),
                    name: entry.name.clone(),
                    category: entry.category.clone(),
                    kind: entry.kind,
                    source: entry.source.clone(),
                }
            }
            CatalogTab::Favorites => {
                let item = self
                    .library
                    .as_ref()
                    .and_then(|lib| lib.favorites().get(index).cloned())
                    .ok_or(CatalogFailure::InvalidManifest)?;
                item
            }
            CatalogTab::History => {
                let item = self
                    .library
                    .as_ref()
                    .and_then(|lib| lib.history().get(index).cloned())
                    .ok_or(CatalogFailure::InvalidManifest)?;
                FavoriteItem {
                    id: item.id,
                    name: item.name,
                    category: "历史收藏".into(),
                    kind: item.kind,
                    source: item.source,
                }
            }
        };
        let Some(lib) = self.library.as_mut() else {
            return Err(CatalogFailure::StorageUnavailable);
        };
        let added = lib.toggle_favorite(fav_item)?;
        Ok(added)
    }

    /// Refresh catalog using an injectable transport (falls back to cache & built-in scenes).
    pub fn refresh_catalog<F>(&mut self, fetcher: F) -> PanelStatus
    where
        F: FnOnce() -> Result<Vec<u8>, CatalogFailure>,
    {
        match load_catalog_with_cache(&self.wallpaper_dir, fetcher) {
            Ok(loaded) => {
                self.catalog = loaded.entries;
                self.catalog_source = loaded.source;
                self.status = match (loaded.source, loaded.warning) {
                    (CatalogSource::RemoteFresh, _) => PanelStatus::CatalogUpdated,
                    (CatalogSource::CachedFallback, _) => PanelStatus::CatalogCachedFallback,
                    (CatalogSource::BuiltinOnly, Some(err)) => PanelStatus::CatalogFailed(err),
                    (CatalogSource::BuiltinOnly, None) => PanelStatus::CatalogUpdated,
                };
            }
            Err(err) => {
                self.status = PanelStatus::CatalogFailed(err);
            }
        }
        self.status
    }

    /// Validate and select one local image. Read-only: never touches desktop wallpaper.
    pub fn select_image(&mut self, path: impl AsRef<Path>) -> PanelStatus {
        if !self.can_choose_image() {
            return self.status;
        }
        let path = path.as_ref();
        if !valid_local_image(path) {
            self.status = PanelStatus::InvalidImage;
            return self.status;
        }
        self.selected_image = Some(path.to_path_buf());
        self.selected_media = Some(SelectedMedia::StaticImage(path.to_path_buf()));
        self.status = PanelStatus::ImageSelected;
        self.close_after_warning = false;
        self.status
    }

    /// Select one built-in procedural dynamic scene. Read-only until explicitly applied.
    pub fn select_dynamic_scene(&mut self, scene: DynamicScene) -> PanelStatus {
        self.selected_image = None;
        self.selected_media = Some(SelectedMedia::DynamicScene(scene));
        self.status = PanelStatus::DynamicSelected;
        self.close_after_warning = false;
        self.status
    }

    /// Validate and select one local video wallpaper. Read-only until explicitly applied.
    pub fn select_video(&mut self, path: impl AsRef<Path>) -> PanelStatus {
        let path = path.as_ref();
        match validate_local_video_file(path) {
            Ok(()) => {
                self.selected_image = None;
                self.selected_media = Some(SelectedMedia::LocalVideo(path.to_path_buf()));
                self.status = PanelStatus::DynamicSelected;
            }
            Err(err) => {
                self.status = PanelStatus::CatalogFailed(err);
            }
        }
        self.status
    }

    /// Apply the chosen static image to all monitors (original API contract preserved).
    pub fn apply_preview(&mut self) -> PanelStatus {
        self.apply_static_with_target(MonitorTarget::AllMonitors)
    }

    /// Apply the currently selected static, dynamic, or video media to `target_monitor`.
    pub fn apply_selected_for_target(&mut self) -> PanelStatus {
        match self.selected_media.clone() {
            Some(SelectedMedia::StaticImage(_)) => {
                self.apply_static_with_target(self.target_monitor)
            }
            Some(SelectedMedia::DynamicScene(scene)) => {
                self.apply_dynamic_target(DynamicTarget::Scene(scene))
            }
            Some(SelectedMedia::LocalVideo(path)) => {
                let display_name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "本地视频".into());
                let target = DynamicTarget::Video {
                    path: path.to_string_lossy().into_owned(),
                    display_name,
                };
                self.apply_dynamic_target(target)
            }
            Some(SelectedMedia::RemoteCatalog(entry)) => {
                if entry.kind == WallpaperKind::DynamicScene {
                    if let Some(scene) = DynamicScene::from_id(&entry.source) {
                        return self.apply_dynamic_target(DynamicTarget::Scene(scene));
                    }
                }
                self.status = PanelStatus::CatalogFailed(CatalogFailure::Offline);
                self.status
            }
            None => self.status,
        }
    }

    fn apply_static_with_target(&mut self, target: MonitorTarget) -> PanelStatus {
        if !self.can_apply_preview() {
            return self.status;
        }
        let Some(path) = self.selected_image.clone() else {
            self.status = PanelStatus::InvalidImage;
            return self.status;
        };
        if !valid_local_image(&path) {
            self.status = PanelStatus::InvalidImage;
            return self.status;
        }
        let Some(path_text) = path.to_str() else {
            self.status = PanelStatus::InvalidImage;
            return self.status;
        };

        let original = match self.backend.snapshot() {
            Ok(state) => state,
            Err(_) => {
                self.status = PanelStatus::OriginalNotRecoverable;
                return self.status;
            }
        };

        let single_id = match target {
            MonitorTarget::AllMonitors => None,
            MonitorTarget::Single(idx) => self
                .monitors
                .get(idx)
                .map(|(id, _)| id.clone())
                .or_else(|| original.monitors.get(idx).map(|m| m.monitor_id.clone())),
        };

        // Stop any running dynamic surface on the target monitors so static preview is visible.
        if let Some(ref mid) = single_id {
            self.dynamic.stop_monitor(mid);
        } else {
            self.dynamic.stop_all();
        }
        self.persist_dynamic_plan_if_writable();

        let candidate = DesktopState {
            placement: original.placement,
            monitors: original
                .monitors
                .iter()
                .map(|monitor| {
                    let apply_here = single_id
                        .as_deref()
                        .map_or(true, |wanted| wanted == monitor.monitor_id);
                    if apply_here {
                        MonitorWallpaper::new(&monitor.monitor_id, Some(path_text.into()))
                    } else {
                        monitor.clone()
                    }
                })
                .collect(),
        };

        match self.store.apply(&mut self.backend, candidate) {
            Ok(ApplyOutcome::Unchanged) => {
                self.has_pending_record = false;
                self.active_session_transaction = false;
                self.status = PanelStatus::Unchanged;
            }
            Ok(ApplyOutcome::Applied(_)) => {
                self.has_pending_record = true;
                self.active_session_transaction = true;
                self.status = PanelStatus::PreviewActive;
                // Record history only when a library root is explicitly configured outside legacy read-only tests.
                if let Some(lib) = self.library.as_mut() {
                    if !self.monitors.is_empty() && !lib.is_protected() {
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "本地图片".into());
                        let _ = lib.record_history(HistoryItem {
                            id: format!("static:{path_text}"),
                            name,
                            kind: WallpaperKind::StaticImage,
                            monitor_id: single_id,
                            source: path_text.into(),
                            applied_epoch_ms: 0,
                        });
                    }
                }
            }
            Err(error) => self.handle_error(error, false),
        }
        self.close_after_warning = false;
        self.status
    }

    fn apply_dynamic_target(&mut self, target: DynamicTarget) -> PanelStatus {
        let targets = self.resolved_targets_with_bounds();
        if targets.is_empty() {
            self.status = PanelStatus::TopologyChanged;
            return self.status;
        }
        for (monitor_id, bounds) in &targets {
            if let Err(err) = self
                .dynamic
                .start_monitor(monitor_id.clone(), *bounds, target.clone())
            {
                self.status = if err == CatalogFailure::ExternalHostConflict {
                    PanelStatus::DynamicYieldedExternal
                } else {
                    PanelStatus::CatalogFailed(err)
                };
                return self.status;
            }
        }
        self.has_pending_dynamic_recovery = false;
        self.status = PanelStatus::DynamicActive;
        self.persist_dynamic_plan_if_writable();
        if let Some(lib) = self.library.as_mut() {
            if !lib.is_protected() {
                let single_id = match self.target_monitor {
                    MonitorTarget::Single(idx) => self.monitors.get(idx).map(|(id, _)| id.clone()),
                    MonitorTarget::AllMonitors => None,
                };
                let _ = lib.record_history(HistoryItem {
                    id: format!("dyn:{}", target.source()),
                    name: target.display_name().to_owned(),
                    kind: target.kind(),
                    monitor_id: single_id,
                    source: target.source().to_owned(),
                    applied_epoch_ms: 0,
                });
            }
        }
        self.status
    }

    /// Toggle manual pause/resume on the selected monitor(s).
    pub fn toggle_dynamic_pause(&mut self) -> PanelStatus {
        let ids = self.resolved_target_monitor_ids();
        if ids.is_empty() || self.dynamic.active_count() == 0 {
            return self.status;
        }
        let should_resume = self.is_selected_dynamic_paused();
        for id in ids {
            if should_resume {
                let _ = self.dynamic.resume_manual(&id);
            } else {
                let _ = self.dynamic.pause_manual(&id);
            }
        }
        self.persist_dynamic_plan_if_writable();
        self.status = if should_resume {
            PanelStatus::DynamicActive
        } else {
            PanelStatus::DynamicPaused
        };
        self.status
    }

    /// Explicitly recover dynamic wallpaper assignments persisted before a crash/restart.
    pub fn recover_pending_dynamic(&mut self) -> PanelStatus {
        let Some(assignments) = self
            .library
            .as_ref()
            .map(|lib| lib.active_dynamic().to_vec())
            .filter(|a| !a.is_empty())
        else {
            self.has_pending_dynamic_recovery = false;
            return self.status;
        };
        let bounds: BTreeMap<String, DisplayRect> = self.monitors.iter().cloned().collect();
        match self.dynamic.recover_assignments(&assignments, &bounds) {
            Ok(0) => {
                self.status = PanelStatus::TopologyChanged;
            }
            Ok(_) => {
                self.has_pending_dynamic_recovery = false;
                self.status = PanelStatus::DynamicActive;
            }
            Err(err) => {
                self.status = if err == CatalogFailure::ExternalHostConflict {
                    PanelStatus::DynamicYieldedExternal
                } else {
                    PanelStatus::CatalogFailed(err)
                };
            }
        }
        self.status
    }

    /// Reconcile dynamic playback against fullscreen occlusion, D15 game/balanced mode,
    /// external host conflicts, and WorkerW attachment.
    pub fn reconcile_runtime(
        &mut self,
        covered_monitors: &BTreeSet<String>,
        running_executables: &[&str],
        external_app_foreground: bool,
        session_locked: bool,
        power_suspended: bool,
    ) -> WatchdogReport {
        self.last_policy = self.preferences.runtime_policy(running_executables);
        self.dynamic.reconcile_visibility(
            covered_monitors,
            self.last_policy,
            external_app_foreground,
            session_locked,
            power_suspended,
        );
        let report = self.dynamic.tick_watchdog();
        if report.yielded_to_external {
            self.status = PanelStatus::DynamicYieldedExternal;
            self.persist_dynamic_plan_if_writable();
        }
        report
    }

    /// Handle Explorer restart (`TaskbarCreated`): reattach or rebuild dynamic hosts.
    pub fn on_explorer_restarted(
        &mut self,
        latest_monitors: Option<Vec<(String, DisplayRect)>>,
    ) -> WatchdogReport {
        if let Some(updated) = latest_monitors {
            self.monitors = updated;
        }
        let bounds: BTreeMap<String, DisplayRect> = self.monitors.iter().cloned().collect();
        let report = self.dynamic.on_explorer_restarted(&bounds);
        self.explorer_recoveries = self.dynamic.explorer_recoveries();
        if report.yielded_to_external {
            self.status = PanelStatus::DynamicYieldedExternal;
        }
        report
    }

    /// Explicitly continue restoration from a pending profile WAL.
    pub fn restore(&mut self) -> PanelStatus {
        if !self.can_restore() {
            return self.status;
        }
        self.active_session_transaction = true;
        self.close_after_warning = false;
        match self.store.restore(&mut self.backend) {
            Ok(RecoveryOutcome::NothingPending | RecoveryOutcome::Restored { .. }) => {
                self.has_pending_record = false;
                self.active_session_transaction = false;
                self.status = PanelStatus::Restored;
            }
            Err(error) => self.handle_error(error, true),
        }
        self.status
    }

    /// Closing cleanly tears down any active dynamic hosts (clearing active dynamic recovery
    /// marker on intentional close) and makes one restoration attempt for static preview WAL.
    pub fn request_close(&mut self) -> bool {
        if self.dynamic.active_count() > 0 {
            self.dynamic.stop_all();
            if let Some(lib) = self.library.as_mut() {
                if !lib.is_protected() {
                    let _ = lib.clear_active_dynamic();
                }
            }
        }
        if !self.active_session_transaction {
            return true;
        }
        if self.close_after_warning {
            return true;
        }
        let status = self.restore();
        if matches!(
            status,
            PanelStatus::ExternalChange
                | PanelStatus::UnconfirmedOwnership
                | PanelStatus::ProtectedJournal
                | PanelStatus::TopologyChanged
                | PanelStatus::RecoveryFailed
        ) {
            self.close_after_warning = true;
            false
        } else {
            !self.has_pending_record
        }
    }

    pub fn monitor_ids_and_bounds(&self) -> &[(String, DisplayRect)] {
        &self.monitors
    }

    fn resolved_target_monitor_ids(&self) -> Vec<String> {
        match self.target_monitor {
            MonitorTarget::AllMonitors => self.monitors.iter().map(|(id, _)| id.clone()).collect(),
            MonitorTarget::Single(idx) => self
                .monitors
                .get(idx)
                .map(|(id, _)| vec![id.clone()])
                .unwrap_or_default(),
        }
    }

    fn resolved_targets_with_bounds(&self) -> Vec<(String, DisplayRect)> {
        match self.target_monitor {
            MonitorTarget::AllMonitors => self.monitors.clone(),
            MonitorTarget::Single(idx) => self
                .monitors
                .get(idx)
                .cloned()
                .map(|entry| vec![entry])
                .unwrap_or_default(),
        }
    }

    fn persist_dynamic_plan_if_writable(&mut self) {
        if let Some(lib) = self.library.as_mut() {
            if !lib.is_protected() {
                let plan = self.dynamic.persisted_assignments();
                if plan.is_empty() {
                    let _ = lib.clear_active_dynamic();
                } else {
                    let _ = lib.set_active_dynamic(plan);
                }
            }
        }
    }

    fn inspect_pending_record(&mut self) {
        match self.store.pending() {
            Ok(Some(_)) => {
                self.has_pending_record = true;
                self.status = PanelStatus::RecoveryAvailable;
            }
            Ok(None) => {}
            Err(Error::CorruptJournal | Error::UnsupportedVersion(_)) => {
                self.has_pending_record = true;
                self.status = PanelStatus::ProtectedJournal;
            }
            Err(_) => {
                self.has_pending_record = true;
                self.status = PanelStatus::RecoveryFailed;
            }
        }
    }

    fn handle_error(&mut self, error: Error, recovery_was_explicit: bool) {
        let pending = self.store.pending();
        self.has_pending_record = matches!(pending, Ok(Some(_)) | Err(_));
        if !self.has_pending_record {
            self.active_session_transaction = false;
        } else if recovery_was_explicit || matches!(error, Error::RecoveryPending(_)) {
            self.active_session_transaction = true;
        }
        self.status = match error {
            Error::CorruptJournal | Error::UnsupportedVersion(_) => PanelStatus::ProtectedJournal,
            Error::Conflict(message) | Error::RecoveryPending(message)
                if message.contains("ambiguous_unconfirmed_apply") =>
            {
                PanelStatus::UnconfirmedOwnership
            }
            Error::Conflict(_) => PanelStatus::ExternalChange,
            Error::MonitorTopologyChanged => PanelStatus::TopologyChanged,
            Error::RecoveryPending(_) => PanelStatus::RecoveryFailed,
            Error::Backend(_) | Error::Busy | Error::TransactionPending => {
                if self.has_pending_record {
                    PanelStatus::RecoveryAvailable
                } else {
                    PanelStatus::OperationFailed
                }
            }
            _ if self.has_pending_record => PanelStatus::RecoveryAvailable,
            _ => PanelStatus::OperationFailed,
        };
    }

    /// Expose auto-pause reason for tests/diagnostics without exposing device IDs.
    pub fn any_auto_paused_reason(&self) -> Option<AutoPauseReason> {
        self.dynamic.slots().find_map(|s| match s.state {
            MonitorDynamicState::PausedAuto(reason) => Some(reason),
            _ => None,
        })
    }
}

fn is_local_image_path(path: &Path) -> bool {
    #[cfg(windows)]
    {
        crate::win32::is_local_image_volume(path)
    }
    #[cfg(not(windows))]
    {
        path.is_absolute()
    }
}

fn valid_local_image(path: &Path) -> bool {
    let Some(path_text) = path.to_str() else {
        return false;
    };
    if !path.is_absolute()
        || validate_local_windows_path(path_text).is_err()
        || !is_local_image_path(path)
        || !matches!(
            path.extension()
                .and_then(|extension| extension.to_str())
                .map(str::to_ascii_lowercase)
                .as_deref(),
            Some("bmp" | "jpg" | "jpeg" | "png")
        )
        || !matches!(fs::metadata(path), Ok(metadata) if metadata.is_file())
    {
        return false;
    }
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut signature = [0u8; 8];
    let Ok(count) = file.read(&mut signature) else {
        return false;
    };
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("bmp") => count >= 2 && &signature[..2] == b"BM",
        Some("jpg" | "jpeg") => count >= 3 && signature[..3] == [0xff, 0xd8, 0xff],
        Some("png") => count >= 8 && signature == [137, 80, 78, 71, 13, 10, 26, 10],
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::self_check::{TestBackend, TestDirectory};

    #[derive(Default)]
    struct MockDynamicHost {
        running: BTreeMap<String, (DisplayRect, DynamicTarget, bool, bool)>,
        external: Option<ExternalHostKind>,
    }

    impl DynamicHostBackend for MockDynamicHost {
        fn start_display(
            &mut self,
            monitor_id: &str,
            bounds: DisplayRect,
            target: &DynamicTarget,
        ) -> Result<(), CatalogFailure> {
            if let DynamicTarget::Video { path, .. } = target {
                validate_local_video_file(Path::new(path))?;
                return Err(CatalogFailure::RuntimeMissing);
            }
            self.running
                .insert(monitor_id.into(), (bounds, target.clone(), false, true));
            Ok(())
        }
        fn pause_display(&mut self, monitor_id: &str) -> Result<(), CatalogFailure> {
            if let Some(v) = self.running.get_mut(monitor_id) {
                v.2 = true;
            }
            Ok(())
        }
        fn resume_display(&mut self, monitor_id: &str) -> Result<(), CatalogFailure> {
            if let Some(v) = self.running.get_mut(monitor_id) {
                v.2 = false;
            }
            Ok(())
        }
        fn stop_display(&mut self, monitor_id: &str) {
            self.running.remove(monitor_id);
        }
        fn reattach_display(
            &mut self,
            monitor_id: &str,
            bounds: DisplayRect,
        ) -> Result<(), CatalogFailure> {
            if let Some(v) = self.running.get_mut(monitor_id) {
                v.0 = bounds;
                v.3 = true;
                Ok(())
            } else {
                Err(CatalogFailure::StorageUnavailable)
            }
        }
        fn is_attached(&self, monitor_id: &str) -> bool {
            self.running.get(monitor_id).is_some_and(|v| v.3)
        }
        fn detect_external_conflict(&self) -> Option<ExternalHostKind> {
            self.external
        }
    }

    fn two_monitors() -> Vec<(String, DisplayRect)> {
        vec![
            (
                "PANEL-TEST-DISPLAY-1".into(),
                DisplayRect::new(0, 0, 1920, 1080),
            ),
            (
                "PANEL-TEST-DISPLAY-2".into(),
                DisplayRect::new(1920, 0, 3840, 1080),
            ),
        ]
    }

    #[test]
    fn selecting_and_opening_do_not_write_until_apply_is_requested() {
        let root = TestDirectory::new("selection");
        let image = root.image("selected.png");
        let backend = TestBackend::new();
        let observer = backend.clone();
        let profile = root.path().join("profile");
        let mut panel = Panel::open_in(&profile, backend).unwrap();

        assert!(!profile.exists());
        assert_eq!(panel.select_image(&image), PanelStatus::ImageSelected);
        assert_eq!(observer.setter_calls(), 0);
        assert!(!profile.exists());
        assert_eq!(
            panel.apply_preview(),
            PanelStatus::PreviewActive,
            "only the explicit apply action should invoke the fake setter"
        );
        assert_eq!(observer.setter_calls(), 2);
    }

    #[test]
    fn close_restores_original_wallpapers_and_keeps_original_placement() {
        let root = TestDirectory::new("close-restore");
        let image = root.image("preview.jpg");
        let backend = TestBackend::new();
        let observer = backend.clone();
        let original = observer.state();
        let mut panel = Panel::open_in(root.path().join("profile"), backend).unwrap();

        panel.select_image(image);
        assert_eq!(panel.apply_preview(), PanelStatus::PreviewActive);
        assert_eq!(observer.state().placement, original.placement);
        assert!(panel.request_close(), "successful restoration allows close");
        assert_eq!(panel.status(), PanelStatus::Restored);
        assert_eq!(observer.state(), original);
        assert!(panel.request_close());
        assert!(!root
            .path()
            .join("profile")
            .join("wallpaper-wal-v1.json")
            .exists());
    }

    #[test]
    fn reopened_panel_offers_explicit_recovery_without_restoring_on_open() {
        let root = TestDirectory::new("restart-recovery");
        let image = root.image("preview.png");
        let backend = TestBackend::new();
        let observer = backend.clone();
        let original = observer.state();
        let profile = root.path().join("profile");

        {
            let mut first = Panel::open_in(&profile, backend).unwrap();
            first.select_image(&image);
            assert_eq!(first.apply_preview(), PanelStatus::PreviewActive);
        }
        assert_ne!(observer.state(), original);
        let writes_at_reopen = observer.setter_calls();
        let mut reopened = Panel::open_in(&profile, observer.clone()).unwrap();
        assert_eq!(reopened.status(), PanelStatus::RecoveryAvailable);
        assert!(reopened.can_restore());
        assert_eq!(observer.setter_calls(), writes_at_reopen);
        assert_ne!(observer.state(), original);

        assert_eq!(reopened.restore(), PanelStatus::Restored);
        assert_eq!(observer.state(), original);
        assert!(!profile.join("wallpaper-wal-v1.json").exists());
    }

    #[test]
    fn manual_change_is_reported_and_never_overwritten_on_close_or_recovery() {
        let root = TestDirectory::new("external-change");
        let image = root.image("preview.png");
        let backend = TestBackend::new();
        let observer = backend.clone();
        let monitor = "PANEL-TEST-DISPLAY-1";
        let mut panel = Panel::open_in(root.path().join("profile"), backend).unwrap();
        panel.select_image(image);
        assert_eq!(panel.apply_preview(), PanelStatus::PreviewActive);
        observer.external_set(monitor, r"C:\user-manual.png");
        let writes_before = observer.set_calls_for(monitor);

        assert!(!panel.request_close());
        assert_eq!(panel.status(), PanelStatus::ExternalChange);
        assert_eq!(observer.set_calls_for(monitor), writes_before);
        assert_eq!(
            observer.state().monitors[0].path.as_deref(),
            Some(r"C:\user-manual.png")
        );
        assert_eq!(
            observer.state().monitors[1].path.as_deref(),
            Some(r"D:\isolated-test\original-two.png")
        );
        assert!(panel.request_close());
    }

    #[test]
    fn interrupted_uncertain_write_is_visible_and_never_claimed_on_reopen() {
        let root = TestDirectory::new("uncertain-write");
        let image = root.image("preview.png");
        let backend = TestBackend::new().fail_after_first_write();
        let observer = backend.clone();
        let profile = root.path().join("profile");

        {
            let mut panel = Panel::open_in(&profile, backend).unwrap();
            panel.select_image(&image);
            assert_eq!(panel.apply_preview(), PanelStatus::UnconfirmedOwnership);
        }
        let writes = observer.setter_calls();
        let mut reopened = Panel::open_in(&profile, observer.clone()).unwrap();
        assert_eq!(reopened.status(), PanelStatus::RecoveryAvailable);
        assert_eq!(reopened.restore(), PanelStatus::UnconfirmedOwnership);
        assert_eq!(observer.setter_calls(), writes);
    }

    #[test]
    fn corrupt_or_future_journal_is_read_only_and_blocks_apply() {
        let root = TestDirectory::new("corrupt-journal");
        let image = root.image("preview.png");
        let profile = root.path().join("profile");
        fs::create_dir_all(&profile).unwrap();
        let wal = profile.join("wallpaper-wal-v1.json");
        let raw = br#"{"version":999,"future":true}"#;
        fs::write(&wal, raw).unwrap();

        let backend = TestBackend::new();
        let observer = backend.clone();
        let mut panel = Panel::open_in(&profile, backend).unwrap();
        assert_eq!(panel.status(), PanelStatus::ProtectedJournal);
        assert!(!panel.can_choose_image());
        assert!(!panel.can_apply_preview());
        assert!(!panel.can_restore());
        assert_eq!(panel.select_image(&image), PanelStatus::ProtectedJournal);
        assert_eq!(observer.setter_calls(), 0);
        assert_eq!(fs::read(&wal).unwrap(), raw);
    }

    #[test]
    fn unsupported_image_and_missing_image_are_rejected_before_backend_access() {
        let root = TestDirectory::new("invalid-image");
        let txt = root.path().join("notes.txt");
        fs::write(&txt, b"hello").unwrap();
        let fake_png = root.path().join("fake.png");
        fs::write(&fake_png, b"not a png").unwrap();
        let backend = TestBackend::new();
        let observer = backend.clone();
        let mut panel = Panel::open_in(root.path().join("profile"), backend).unwrap();

        assert_eq!(panel.select_image(&txt), PanelStatus::InvalidImage);
        assert_eq!(panel.select_image(&fake_png), PanelStatus::InvalidImage);
        assert_eq!(
            panel.select_image(root.path().join("missing.png")),
            PanelStatus::InvalidImage
        );
        assert_eq!(observer.setter_calls(), 0);
    }

    #[test]
    fn d12_per_monitor_static_and_dynamic_with_d15_policy_favorites_history_and_recovery() {
        let root = TestDirectory::new("d12-full");
        let local_app = root.path().join("local");
        let prefs_dir = local_app.join("HarborDesk").join("Preferences");
        fs::create_dir_all(&prefs_dir).unwrap();
        let custom_wall_dir = root.path().join("custom-wallpapers");
        let escaped_dir = custom_wall_dir.to_string_lossy().replace('\\', "\\\\");
        let prefs_json = format!(
            r#"{{
  "version": 2,
  "preferences": {{
    "language": "zh-CN",
    "uiTheme": "dark",
    "interfaceScale": 100,
    "autostart": false,
    "balancedMode": true,
    "gameMode": false,
    "autoGameMode": true,
    "gamePrograms": ["C:\\Games\\Arena.exe"],
    "dataDirectory": "",
    "wallpaperDirectory": "{escaped_dir}",
    "updateReminders": true
  }}
}}"#
        );
        fs::write(prefs_dir.join("application.json"), prefs_json.as_bytes()).unwrap();

        let image = root.image("single-screen.png");
        let profile = root.path().join("profile");
        let backend = TestBackend::new();
        let observer = backend.clone();
        let original = observer.state();

        // 1. Single-monitor static preview writes only monitor 2, keeping monitor 1 untouched.
        let mut panel = Panel::open_full(
            &profile,
            Some(&local_app),
            backend,
            MockDynamicHost::default(),
            two_monitors(),
        )
        .unwrap();
        assert_eq!(panel.wallpaper_directory(), custom_wall_dir.as_path());
        panel.set_target_monitor(MonitorTarget::Single(1));
        assert_eq!(panel.select_image(&image), PanelStatus::ImageSelected);
        assert_eq!(panel.apply_selected_for_target(), PanelStatus::PreviewActive);
        assert_eq!(observer.set_calls_for("PANEL-TEST-DISPLAY-1"), 0);
        assert_eq!(observer.set_calls_for("PANEL-TEST-DISPLAY-2"), 1);
        assert_eq!(panel.restore(), PanelStatus::Restored);
        assert_eq!(observer.state(), original);

        // 2. Per-monitor dynamic scenes + favorites + history + D15 game mode auto-pause
        panel.set_target_monitor(MonitorTarget::Single(0));
        assert_eq!(
            panel.select_dynamic_scene(DynamicScene::Aurora),
            PanelStatus::DynamicSelected
        );
        assert_eq!(panel.apply_selected_for_target(), PanelStatus::DynamicActive);
        assert_eq!(
            panel.dynamic_state("PANEL-TEST-DISPLAY-1"),
            Some(MonitorDynamicState::Playing)
        );
        assert_eq!(panel.dynamic_state("PANEL-TEST-DISPLAY-2"), None);

        // Toggle favorite for first catalog item (Aurora)
        assert!(panel.toggle_favorite_at(0).unwrap());

        // Trigger D15 auto game mode -> auto pauses dynamic wallpaper
        let empty_covered = BTreeSet::new();
        panel.reconcile_runtime(&empty_covered, &[r"c:\games\arena.exe"], false, false, false);
        assert_eq!(panel.any_auto_paused_reason(), Some(AutoPauseReason::GameMode));

        // Game exits -> auto resumes
        panel.reconcile_runtime(&empty_covered, &[], false, false, false);
        assert_eq!(
            panel.dynamic_state("PANEL-TEST-DISPLAY-1"),
            Some(MonitorDynamicState::Playing)
        );

        // Explorer restart recovers dynamic display
        let rep = panel.on_explorer_restarted(None);
        assert_eq!(rep.reattached_monitors, vec!["PANEL-TEST-DISPLAY-1".to_string()]);
        assert_eq!(panel.explorer_recoveries(), 1);

        // Simulate crash (drop without request_close) -> reopen sees DynamicRecoveryAvailable,
        // favorites and history intact!
        drop(panel);
        let mut reopened = Panel::open_full(
            &profile,
            Some(&local_app),
            observer.clone(),
            MockDynamicHost::default(),
            two_monitors(),
        )
        .unwrap();
        assert_eq!(reopened.status(), PanelStatus::DynamicRecoveryAvailable);
        assert!(reopened.can_recover_dynamic());
        assert_eq!(reopened.active_dynamic_count(), 0); // Read-only on open!
        reopened.set_active_tab(CatalogTab::Favorites);
        assert_eq!(reopened.visible_list_entries().len(), 1);
        reopened.set_active_tab(CatalogTab::History);
        assert!(reopened.visible_list_entries().len() >= 2);

        // Explicit recovery restarts MON-1 dynamic scene
        assert_eq!(reopened.recover_pending_dynamic(), PanelStatus::DynamicActive);
        assert_eq!(reopened.active_dynamic_count(), 1);

        // Clean close releases dynamic host and clears active dynamic recovery marker
        assert!(reopened.request_close());
        assert_eq!(reopened.active_dynamic_count(), 0);
    }

    #[test]
    fn d12_video_validation_and_runtime_missing_classification() {
        let root = TestDirectory::new("d12-video");
        let fake_mp4 = root.path().join("clip.mp4");
        fs::write(&fake_mp4, b"\x00\x00\x00\x18ftypmp42\x00\x00\x00\x00").unwrap();
        let bad_mp4 = root.path().join("broken.mp4");
        fs::write(&bad_mp4, b"not-a-valid-video-header").unwrap();

        let mut panel = Panel::open_full(
            root.path().join("profile"),
            None,
            TestBackend::new(),
            MockDynamicHost::default(),
            two_monitors(),
        )
        .unwrap();
        assert_eq!(
            panel.select_video(&bad_mp4),
            PanelStatus::CatalogFailed(CatalogFailure::UnsupportedMedia)
        );
        assert_eq!(panel.select_video(&fake_mp4), PanelStatus::DynamicSelected);
        assert_eq!(
            panel.apply_selected_for_target(),
            PanelStatus::CatalogFailed(CatalogFailure::RuntimeMissing)
        );
    }
}
