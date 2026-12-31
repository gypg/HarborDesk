use super::{portable::Checksums, Check, ReleaseInfo, UpdaterRuntime, Version, GITHUB_REPO};

struct Published {
    version: &'static str,
    size: u64,
    archive: &'static str,
    executable: &'static str,
}

const RELEASES: &[Published] = &[
    Published {
        version: "1.0.9",
        size: 9_938_689,
        archive: "f5bddc2ce4a04c9dc5dd5486c1cee31ff7287f93bb7a9417ef5ebfe5f72401dc",
        executable: "d05b392553de90af69e503fac7df286f06730523a4a6dd9ac79c57e38330dde3",
    },
    Published {
        version: "1.0.8",
        size: 9_905_258,
        archive: "eaa5c788b1ea2289d27adc2a3b6e6dddcce9d3e6e32cb2387cabf710d7b95a9f",
        executable: "34c00124acdd6ad1465f7a4997c196bb89ef5614ee4a7567c92c99041b3f69d7",
    },
    Published {
        version: "1.0.7",
        size: 9_887_196,
        archive: "4feeb67a4c367baf7749510fbf603e3d7c45cf623ef1975e89981f8a19c74f21",
        executable: "5bf0887e90aba3845a5f2b895e8a74827b10e213e1ed58937d94272495c35f2f",
    },
    Published {
        version: "1.0.6",
        size: 9_823_134,
        archive: "5cf992fdfb7710b03463db9b8348a3322d71b42b49c035748993b3dad723f61e",
        executable: "01f4c5dc34af539f3b8b35c3de5ef9be2afe33e98cb56f624304d2f16c0b76c0",
    },
];

pub(super) fn options(current: &str) -> Vec<&'static str> {
    let Ok(current) = Version::parse(current) else { return Vec::new() };
    RELEASES.iter().map(|item| item.version)
        .filter(|version| Version::parse(version).is_ok_and(|target| target < current))
        .collect()
}

fn release(current: &str, version: &str) -> Option<ReleaseInfo> {
    let published = RELEASES.iter().find(|item| item.version == version)?;
    if !options(current).contains(&version) {
        return None;
    }
    let root = format!("https://github.com/{GITHUB_REPO}/releases");
    let asset_name = format!("HarborDock-{version}-windows-x64-public.zip");
    let base = format!("{root}/download/v{version}");
    Some(ReleaseInfo {
        version: version.into(),
        tag_name: format!("v{version}"),
        name: format!("HarborDock v{version}"),
        notes: String::new(),
        published_at: String::new(),
        html_url: format!("{root}/tag/v{version}"),
        prerelease: false,
        asset_url: format!("{base}/{asset_name}"),
        asset_name,
        asset_size: published.size,
        sha256_url: Some(format!("{base}/SHA256SUMS.txt")),
        official_checksums: Some(Checksums {
            package: published.archive.into(),
            executable: Some(published.executable.into()),
            delta: None,
        }),
    })
}

impl UpdaterRuntime {
    pub(super) fn select_rollback(&mut self, version: &str) -> Result<(), String> {
        if !self.can_check(Check::Manual) || self.probe.running {
            return Err("正在检查、下载或安装，请等当前任务结束再回退".into());
        }
        let target = release(&self.current_version, version).ok_or("请选择列表中较早的正式版本")?;
        if self.rollback && self.latest.as_ref() == Some(&target) {
            return Ok(());
        }
        self.record_release(None);
        self.latest = Some(target);
        self.rollback = true;
        self.source_manual = true;
        self.status = "available".into();
        self.active_channel.clear();
        self.attempt_summary.clear();
        self.checked_at.clear();
        self.speed_bps = 0;
        Ok(())
    }

    pub(super) fn selected_release(&self) -> Option<&ReleaseInfo> {
        if !self.rollback {
            return self.newer_release();
        }
        let selected = self.latest.as_ref()?;
        (release(&self.current_version, &selected.version)? == *selected).then_some(selected)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updater::StagedPackage;

    #[test]
    fn rollback_only_accepts_exact_older_stable_versions_on_explicit_request() {
        let mut state = UpdaterRuntime { current_version: "1.0.9".into(), ..Default::default() };
        assert_eq!(options("1.0.7"), vec!["1.0.6"]);
        assert!(options("unknown").is_empty());
        for invalid in ["", "1.0.9", "1.0.10", "1.0.7-preview.1", "v1.0.7", "../1.0.7", "1.0.5"] {
            assert!(state.select_rollback(invalid).is_err());
        }
        for status in ["checking", "downloading", "verifying", "installing"] {
            state.status = status.into();
            assert!(state.select_rollback("1.0.7").is_err());
        }
        state.status = "idle".into();
        state.select_rollback("1.0.7").unwrap();
        assert!(state.newer_release().is_none() && !state.update_available);
        assert!(!state.can_check(Check::Startup) && !state.can_check(Check::Retry));
        let selected = state.selected_release().unwrap().clone();
        assert!(selected.has_download() && selected.delta_asset().is_none());
        state.latest.as_mut().unwrap().asset_url.push_str("?changed");
        assert!(state.selected_release().is_none());
        state.record_release(Some(selected));
        assert!(!state.rollback && state.selected_release().is_none());
    }

    #[test]
    fn rollback_rechecks_both_pinned_hashes_and_rejects_stale_installation() {
        let mut state = UpdaterRuntime { current_version: "1.0.9".into(), ..Default::default() };
        state.select_rollback("1.0.7").unwrap();
        let sums = state.selected_release().unwrap().official_checksums.clone().unwrap();
        state.staged = Some(StagedPackage {
            executable: std::env::current_exe().unwrap(),
            archive: None,
            managed: false,
            package_sha256: sums.package.clone(),
            executable_sha256: sums.executable.unwrap(),
        });
        state.status = "ready".into();
        assert!(state.confirm_install("1.0.7", "app", "app").is_ok());
        assert!(state.confirm_install("1.0.6", "app", "app").is_err());
        state.staged.as_mut().unwrap().package_sha256.clear();
        assert!(state.ready_package().is_none());
        let staged = state.staged.as_mut().unwrap();
        staged.package_sha256 = sums.package;
        staged.executable_sha256.clear();
        assert!(state.ready_package().is_none());
        state.select_rollback("1.0.6").unwrap();
        assert!(state.staged.is_none());
    }
}
