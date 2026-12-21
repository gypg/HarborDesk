use crate::library::{
    CatalogFailure, DynamicScene, EffectiveRuntimePolicy, MonitorDynamicAssignment, WallpaperKind,
};
use std::collections::{BTreeMap, BTreeSet};

/// Screen-space rectangle in physical pixels.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DisplayRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl DisplayRect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub const fn width(self) -> i32 {
        self.right.saturating_sub(self.left)
    }

    pub const fn height(self) -> i32 {
        self.bottom.saturating_sub(self.top)
    }
}

/// Top-to-bottom visible Z-order window descriptor (mirrors Lume's coverage model).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CoverageWindow {
    pub bounds: DisplayRect,
    pub desktop: bool,
    pub shell_overlay: bool,
}

/// Pure, testable Z-order full-screen occlusion check.
///
/// Mirrors Lume's `WallpaperDisplayCovered`:
/// - When Explorer desktop itself owns foreground, returns `false`.
/// - Skips transparent/shell overlays (taskbar thumbnails, Start, search).
/// - Uses a 2px edge tolerance for borderless maximized/fullscreen windows.
/// - Stops scanning as soon as the desktop window covering this display is reached.
pub fn is_display_covered(
    display: DisplayRect,
    windows_top_to_bottom: &[CoverageWindow],
    desktop_foreground: bool,
) -> bool {
    if desktop_foreground {
        return false;
    }
    for window in windows_top_to_bottom {
        if window.shell_overlay {
            continue;
        }
        let b = window.bounds;
        if b.left > display.left.saturating_add(2)
            || b.top > display.top.saturating_add(2)
            || b.right < display.right.saturating_sub(2)
            || b.bottom < display.bottom.saturating_sub(2)
        {
            continue;
        }
        return !window.desktop;
    }
    false
}

/// Target media running on one monitor's dynamic layer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DynamicTarget {
    Scene(DynamicScene),
    Video { path: String, display_name: String },
}

impl DynamicTarget {
    pub fn kind(&self) -> WallpaperKind {
        match self {
            Self::Scene(_) => WallpaperKind::DynamicScene,
            Self::Video { .. } => WallpaperKind::Video,
        }
    }

    pub fn source(&self) -> &str {
        match self {
            Self::Scene(scene) => scene.id(),
            Self::Video { path, .. } => path.as_str(),
        }
    }

    pub fn display_name(&self) -> &str {
        match self {
            Self::Scene(scene) => scene.title(),
            Self::Video { display_name, .. } => display_name.as_str(),
        }
    }

    pub fn from_assignment(item: &MonitorDynamicAssignment) -> Result<Self, CatalogFailure> {
        match item.kind {
            WallpaperKind::DynamicScene => DynamicScene::from_id(&item.source)
                .map(Self::Scene)
                .ok_or(CatalogFailure::InvalidManifest),
            WallpaperKind::Video => Ok(Self::Video {
                path: item.source.clone(),
                display_name: item.display_name.clone(),
            }),
            WallpaperKind::StaticImage => Err(CatalogFailure::UnsupportedMedia),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutoPauseReason {
    FullscreenCovered,
    GameMode,
    BalancedForeground,
    SessionLocked,
    PowerSuspended,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MonitorDynamicState {
    Stopped,
    Playing,
    PausedManual,
    PausedAuto(AutoPauseReason),
    YieldedExternal,
    Failed(CatalogFailure),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MonitorDynamicSlot {
    pub monitor_id: String,
    pub bounds: DisplayRect,
    pub target: DynamicTarget,
    pub state: MonitorDynamicState,
    pub kicked_count: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExternalHostKind {
    WallpaperEngine,
    OtherDesktopHost,
}

/// Replaceable OS/windowing boundary for per-monitor dynamic wallpaper hosts.
pub trait DynamicHostBackend {
    fn start_display(
        &mut self,
        monitor_id: &str,
        bounds: DisplayRect,
        target: &DynamicTarget,
    ) -> Result<(), CatalogFailure>;
    fn pause_display(&mut self, monitor_id: &str) -> Result<(), CatalogFailure>;
    fn resume_display(&mut self, monitor_id: &str) -> Result<(), CatalogFailure>;
    fn stop_display(&mut self, monitor_id: &str);
    fn reattach_display(
        &mut self,
        monitor_id: &str,
        bounds: DisplayRect,
    ) -> Result<(), CatalogFailure>;
    fn is_attached(&self, monitor_id: &str) -> bool;
    fn detect_external_conflict(&self) -> Option<ExternalHostKind>;
}

const MAX_EXTERNAL_KICKS_BEFORE_YIELD: u8 = 3;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WatchdogReport {
    pub yielded_to_external: bool,
    pub reattached_monitors: Vec<String>,
    pub rebuilt_monitors: Vec<String>,
    pub failed_monitors: Vec<(String, CatalogFailure)>,
}

/// Coordinates per-monitor dynamic/video wallpapers, auto-pause policies,
/// external host yielding, and Explorer restart recovery.
pub struct DynamicSession<H: DynamicHostBackend> {
    host: H,
    slots: BTreeMap<String, MonitorDynamicSlot>,
    explorer_recoveries: u32,
}

impl<H: DynamicHostBackend> DynamicSession<H> {
    pub fn new(host: H) -> Self {
        Self {
            host,
            slots: BTreeMap::new(),
            explorer_recoveries: 0,
        }
    }

    pub fn host(&self) -> &H {
        &self.host
    }

    pub fn host_mut(&mut self) -> &mut H {
        &mut self.host
    }

    pub fn explorer_recoveries(&self) -> u32 {
        self.explorer_recoveries
    }

    pub fn active_count(&self) -> usize {
        self.slots
            .values()
            .filter(|s| {
                matches!(
                    s.state,
                    MonitorDynamicState::Playing
                        | MonitorDynamicState::PausedManual
                        | MonitorDynamicState::PausedAuto(_)
                )
            })
            .count()
    }

    pub fn slot(&self, monitor_id: &str) -> Option<&MonitorDynamicSlot> {
        self.slots.get(monitor_id)
    }

    pub fn slots(&self) -> impl Iterator<Item = &MonitorDynamicSlot> {
        self.slots.values()
    }

    /// Snapshot current active per-monitor assignments for crash recovery persistence.
    pub fn persisted_assignments(&self) -> Vec<MonitorDynamicAssignment> {
        self.slots
            .values()
            .filter(|slot| {
                matches!(
                    slot.state,
                    MonitorDynamicState::Playing
                        | MonitorDynamicState::PausedManual
                        | MonitorDynamicState::PausedAuto(_)
                )
            })
            .map(|slot| MonitorDynamicAssignment {
                monitor_id: slot.monitor_id.clone(),
                kind: slot.target.kind(),
                source: slot.target.source().to_owned(),
                display_name: slot.target.display_name().to_owned(),
                manually_paused: matches!(slot.state, MonitorDynamicState::PausedManual),
            })
            .collect()
    }

    /// Start or replace a dynamic wallpaper on one monitor without affecting other monitors.
    pub fn start_monitor(
        &mut self,
        monitor_id: impl Into<String>,
        bounds: DisplayRect,
        target: DynamicTarget,
    ) -> Result<MonitorDynamicState, CatalogFailure> {
        let monitor_id = monitor_id.into();
        if self.host.detect_external_conflict().is_some() {
            self.yield_all_to_external();
            return Err(CatalogFailure::ExternalHostConflict);
        }
        if self.slots.contains_key(&monitor_id) {
            self.host.stop_display(&monitor_id);
        }
        match self.host.start_display(&monitor_id, bounds, &target) {
            Ok(()) => {
                self.slots.insert(
                    monitor_id.clone(),
                    MonitorDynamicSlot {
                        monitor_id,
                        bounds,
                        target,
                        state: MonitorDynamicState::Playing,
                        kicked_count: 0,
                    },
                );
                Ok(MonitorDynamicState::Playing)
            }
            Err(err) => {
                self.slots.insert(
                    monitor_id.clone(),
                    MonitorDynamicSlot {
                        monitor_id,
                        bounds,
                        target,
                        state: MonitorDynamicState::Failed(err),
                        kicked_count: 0,
                    },
                );
                Err(err)
            }
        }
    }

    /// Stop one monitor's dynamic layer while keeping other monitors intact.
    pub fn stop_monitor(&mut self, monitor_id: &str) -> bool {
        if self.slots.remove(monitor_id).is_some() {
            self.host.stop_display(monitor_id);
            true
        } else {
            false
        }
    }

    /// Stop all monitors cleanly (e.g. window shutdown or explicit clear).
    pub fn stop_all(&mut self) {
        let ids: Vec<String> = self.slots.keys().cloned().collect();
        for id in ids {
            self.host.stop_display(&id);
        }
        self.slots.clear();
    }

    /// Explicitly pause one monitor by user action; auto-resume will never override manual pause.
    pub fn pause_manual(&mut self, monitor_id: &str) -> Result<MonitorDynamicState, CatalogFailure> {
        let Some(slot) = self.slots.get_mut(monitor_id) else {
            return Ok(MonitorDynamicState::Stopped);
        };
        if matches!(
            slot.state,
            MonitorDynamicState::Playing | MonitorDynamicState::PausedAuto(_)
        ) {
            self.host.pause_display(monitor_id)?;
            slot.state = MonitorDynamicState::PausedManual;
        }
        Ok(slot.state)
    }

    /// Explicitly resume one monitor by user action.
    pub fn resume_manual(&mut self, monitor_id: &str) -> Result<MonitorDynamicState, CatalogFailure> {
        let Some(slot) = self.slots.get_mut(monitor_id) else {
            return Ok(MonitorDynamicState::Stopped);
        };
        if matches!(
            slot.state,
            MonitorDynamicState::PausedManual | MonitorDynamicState::PausedAuto(_)
        ) {
            self.host.resume_display(monitor_id)?;
            slot.state = MonitorDynamicState::Playing;
        }
        Ok(slot.state)
    }

    /// Reconcile per-monitor playback against fullscreen occlusion, D15 game/balanced mode,
    /// external foreground apps, and session lock/power suspend.
    pub fn reconcile_visibility(
        &mut self,
        covered_monitors: &BTreeSet<String>,
        policy: EffectiveRuntimePolicy,
        external_app_foreground: bool,
        session_locked: bool,
        power_suspended: bool,
    ) {
        let ids: Vec<String> = self.slots.keys().cloned().collect();
        for id in ids {
            let reason = if power_suspended {
                Some(AutoPauseReason::PowerSuspended)
            } else if session_locked {
                Some(AutoPauseReason::SessionLocked)
            } else if policy.pause_dynamic_wallpapers {
                Some(AutoPauseReason::GameMode)
            } else if covered_monitors.contains(&id) {
                Some(AutoPauseReason::FullscreenCovered)
            } else if policy.balanced_mode && external_app_foreground {
                Some(AutoPauseReason::BalancedForeground)
            } else {
                None
            };

            let Some(slot) = self.slots.get_mut(&id) else {
                continue;
            };
            match (slot.state, reason) {
                (MonitorDynamicState::Playing, Some(auto_reason)) => {
                    if self.host.pause_display(&id).is_ok() {
                        slot.state = MonitorDynamicState::PausedAuto(auto_reason);
                    }
                }
                (MonitorDynamicState::PausedAuto(_), Some(auto_reason)) => {
                    slot.state = MonitorDynamicState::PausedAuto(auto_reason);
                }
                (MonitorDynamicState::PausedAuto(_), None) => {
                    if self.host.resume_display(&id).is_ok() {
                        slot.state = MonitorDynamicState::Playing;
                    }
                }
                // Manual pause, external yield, failure, or already matching state are untouched.
                _ => {}
            }
        }
    }

    /// Periodic watchdog tick:
    /// 1. Yield immediately if another desktop wallpaper engine took over WorkerW.
    /// 2. Reattach any detached display host; yield after 3 consecutive external kicks.
    pub fn tick_watchdog(&mut self) -> WatchdogReport {
        let mut report = WatchdogReport::default();
        if self.active_count() == 0 {
            return report;
        }
        if self.host.detect_external_conflict().is_some() {
            self.yield_all_to_external();
            report.yielded_to_external = true;
            return report;
        }
        let ids: Vec<String> = self.slots.keys().cloned().collect();
        for id in ids {
            let Some((state, bounds, target, kicked)) = self.slots.get(&id).map(|s| {
                (s.state, s.bounds, s.target.clone(), s.kicked_count)
            }) else {
                continue;
            };
            if !matches!(
                state,
                MonitorDynamicState::Playing
                    | MonitorDynamicState::PausedManual
                    | MonitorDynamicState::PausedAuto(_)
            ) {
                continue;
            }
            if self.host.is_attached(&id) {
                if let Some(slot) = self.slots.get_mut(&id) {
                    slot.kicked_count = slot.kicked_count.saturating_sub(1);
                }
                continue;
            }
            let next_kicked = kicked.saturating_add(1);
            if next_kicked >= MAX_EXTERNAL_KICKS_BEFORE_YIELD {
                self.yield_all_to_external();
                report.yielded_to_external = true;
                return report;
            }
            if let Some(slot) = self.slots.get_mut(&id) {
                slot.kicked_count = next_kicked;
            }
            match self.host.reattach_display(&id, bounds) {
                Ok(()) => report.reattached_monitors.push(id),
                Err(_) => {
                    // Fallback: rebuild host window and restore paused state if needed.
                    self.host.stop_display(&id);
                    match self.host.start_display(&id, bounds, &target) {
                        Ok(()) => {
                            if !matches!(state, MonitorDynamicState::Playing) {
                                let _ = self.host.pause_display(&id);
                            }
                            report.rebuilt_monitors.push(id);
                        }
                        Err(err) => {
                            if let Some(slot) = self.slots.get_mut(&id) {
                                slot.state = MonitorDynamicState::Failed(err);
                            }
                            report.failed_monitors.push((id, err));
                        }
                    }
                }
            }
        }
        report
    }

    /// Handle Explorer restart (`TaskbarCreated`): reattach or rebuild every active monitor
    /// without counting Explorer restart as an external conflict kick.
    pub fn on_explorer_restarted(
        &mut self,
        latest_bounds: &BTreeMap<String, DisplayRect>,
    ) -> WatchdogReport {
        let mut report = WatchdogReport::default();
        self.explorer_recoveries = self.explorer_recoveries.saturating_add(1);
        if self.host.detect_external_conflict().is_some() {
            self.yield_all_to_external();
            report.yielded_to_external = true;
            return report;
        }
        let ids: Vec<String> = self.slots.keys().cloned().collect();
        for id in ids {
            let Some((state, prev_bounds, target)) = self
                .slots
                .get(&id)
                .map(|s| (s.state, s.bounds, s.target.clone()))
            else {
                continue;
            };
            if !matches!(
                state,
                MonitorDynamicState::Playing
                    | MonitorDynamicState::PausedManual
                    | MonitorDynamicState::PausedAuto(_)
            ) {
                continue;
            }
            let bounds = latest_bounds.get(&id).copied().unwrap_or(prev_bounds);
            if let Some(slot) = self.slots.get_mut(&id) {
                slot.bounds = bounds;
                slot.kicked_count = 0;
            }
            match self.host.reattach_display(&id, bounds) {
                Ok(()) => report.reattached_monitors.push(id),
                Err(_) => {
                    self.host.stop_display(&id);
                    match self.host.start_display(&id, bounds, &target) {
                        Ok(()) => {
                            if !matches!(state, MonitorDynamicState::Playing) {
                                let _ = self.host.pause_display(&id);
                            }
                            report.rebuilt_monitors.push(id);
                        }
                        Err(err) => {
                            if let Some(slot) = self.slots.get_mut(&id) {
                                slot.state = MonitorDynamicState::Failed(err);
                            }
                            report.failed_monitors.push((id, err));
                        }
                    }
                }
            }
        }
        report
    }

    /// Explicitly recover persisted dynamic assignments after a crash/restart.
    pub fn recover_assignments(
        &mut self,
        assignments: &[MonitorDynamicAssignment],
        monitor_bounds: &BTreeMap<String, DisplayRect>,
    ) -> Result<usize, CatalogFailure> {
        let mut recovered = 0usize;
        for item in assignments {
            let Some(&bounds) = monitor_bounds.get(&item.monitor_id) else {
                continue;
            };
            let target = DynamicTarget::from_assignment(item)?;
            self.start_monitor(item.monitor_id.clone(), bounds, target)?;
            if item.manually_paused {
                let _ = self.pause_manual(&item.monitor_id);
            }
            recovered += 1;
        }
        Ok(recovered)
    }

    fn yield_all_to_external(&mut self) {
        let ids: Vec<String> = self.slots.keys().cloned().collect();
        for id in ids {
            self.host.stop_display(&id);
            if let Some(slot) = self.slots.get_mut(&id) {
                slot.state = MonitorDynamicState::YieldedExternal;
                slot.kicked_count = 0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakeHost {
        running: BTreeMap<String, (DisplayRect, DynamicTarget, bool, bool)>, // (bounds, target, paused, attached)
        external: Option<ExternalHostKind>,
        fail_reattach: bool,
        reattach_calls: usize,
    }

    impl DynamicHostBackend for FakeHost {
        fn start_display(
            &mut self,
            monitor_id: &str,
            bounds: DisplayRect,
            target: &DynamicTarget,
        ) -> Result<(), CatalogFailure> {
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
            self.reattach_calls += 1;
            if self.fail_reattach {
                return Err(CatalogFailure::StorageUnavailable);
            }
            if let Some(v) = self.running.get_mut(monitor_id) {
                v.0 = bounds;
                v.3 = true;
            }
            Ok(())
        }
        fn is_attached(&self, monitor_id: &str) -> bool {
            self.running.get(monitor_id).is_some_and(|v| v.3)
        }
        fn detect_external_conflict(&self) -> Option<ExternalHostKind> {
            self.external
        }
    }

    #[test]
    fn fullscreen_coverage_respects_shell_overlay_and_desktop_z_order() {
        let screen = DisplayRect::new(0, 0, 1920, 1080);
        // Shell overlay above desktop does not cover
        let windows = vec![
            CoverageWindow {
                bounds: screen,
                desktop: false,
                shell_overlay: true,
            },
            CoverageWindow {
                bounds: screen,
                desktop: true,
                shell_overlay: false,
            },
            CoverageWindow {
                bounds: screen,
                desktop: false,
                shell_overlay: false,
            },
        ];
        assert!(!is_display_covered(screen, &windows, false));

        // Fullscreen app above desktop covers the screen
        let covered_windows = vec![
            CoverageWindow {
                bounds: DisplayRect::new(1, 1, 1919, 1079),
                desktop: false,
                shell_overlay: false,
            },
            CoverageWindow {
                bounds: screen,
                desktop: true,
                shell_overlay: false,
            },
        ];
        assert!(is_display_covered(screen, &covered_windows, false));
        // But desktop foreground overrides (Show Desktop)
        assert!(!is_display_covered(screen, &covered_windows, true));
    }

    #[test]
    fn per_monitor_auto_pause_preserves_manual_pause_and_handles_explorer_restart() {
        let mut session = DynamicSession::new(FakeHost::default());
        let left = DisplayRect::new(0, 0, 1920, 1080);
        let right = DisplayRect::new(1920, 0, 3840, 1080);

        session
            .start_monitor("MON-1", left, DynamicTarget::Scene(DynamicScene::Aurora))
            .unwrap();
        session
            .start_monitor("MON-2", right, DynamicTarget::Scene(DynamicScene::Starfield))
            .unwrap();
        session.pause_manual("MON-2").unwrap();

        let policy = EffectiveRuntimePolicy {
            balanced_mode: false,
            game_mode_active: false,
            pause_dynamic_wallpapers: false,
            watchdog_interval_ms: 500,
        };
        let mut covered = BTreeSet::new();
        covered.insert("MON-1".into());
        session.reconcile_visibility(&covered, policy, false, false, false);
        assert_eq!(
            session.slot("MON-1").unwrap().state,
            MonitorDynamicState::PausedAuto(AutoPauseReason::FullscreenCovered)
        );
        assert_eq!(
            session.slot("MON-2").unwrap().state,
            MonitorDynamicState::PausedManual
        );

        // Uncovering MON-1 resumes MON-1 only; MON-2 stays manually paused
        covered.clear();
        session.reconcile_visibility(&covered, policy, false, false, false);
        assert_eq!(
            session.slot("MON-1").unwrap().state,
            MonitorDynamicState::Playing
        );
        assert_eq!(
            session.slot("MON-2").unwrap().state,
            MonitorDynamicState::PausedManual
        );

        // Explorer restart reattaches/rebuilds and preserves manual pause on MON-2
        session.host_mut().fail_reattach = true;
        let mut latest = BTreeMap::new();
        latest.insert("MON-1".into(), left);
        latest.insert("MON-2".into(), right);
        let rep = session.on_explorer_restarted(&latest);
        assert_eq!(rep.rebuilt_monitors.len(), 2);
        assert_eq!(session.explorer_recoveries(), 1);
        assert_eq!(
            session.slot("MON-1").unwrap().state,
            MonitorDynamicState::Playing
        );
        assert_eq!(
            session.slot("MON-2").unwrap().state,
            MonitorDynamicState::PausedManual
        );
        assert!(!session.host().running["MON-1"].2);
        assert!(session.host().running["MON-2"].2);
    }

    #[test]
    fn watchdog_yields_to_external_wallpaper_host_or_repeated_kicks() {
        let mut session = DynamicSession::new(FakeHost::default());
        let left = DisplayRect::new(0, 0, 1920, 1080);
        session
            .start_monitor("MON-1", left, DynamicTarget::Scene(DynamicScene::OceanWaves))
            .unwrap();

        // Simulate 3 external kicks detaching the window
        for step in 1..=3 {
            session.host_mut().running.get_mut("MON-1").unwrap().3 = false;
            let rep = session.tick_watchdog();
            if step < 3 {
                assert!(!rep.yielded_to_external);
                assert_eq!(rep.reattached_monitors, vec!["MON-1".to_string()]);
            } else {
                assert!(rep.yielded_to_external);
                assert_eq!(
                    session.slot("MON-1").unwrap().state,
                    MonitorDynamicState::YieldedExternal
                );
                assert!(session.host().running.is_empty());
            }
        }

        // Direct external Wallpaper Engine detection blocks start immediately
        session.host_mut().external = Some(ExternalHostKind::WallpaperEngine);
        assert_eq!(
            session.start_monitor("MON-1", left, DynamicTarget::Scene(DynamicScene::Aurora)),
            Err(CatalogFailure::ExternalHostConflict)
        );
    }
}
