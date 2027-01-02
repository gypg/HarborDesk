use super::{portable::Checksums, Check, ReleaseInfo, UpdaterRuntime, Version, GITHUB_REPO};

struct Published {
    version: &'static str,
    size: u64,
    archive: &'static str,
    executable: &'static str,
}

const ROLLBACK_LIMIT: usize = 10;
pub(super) const MANUAL_ONLY: &[&str] = &["1.0.0", "1.0.1", "1.0.2"];
const RELEASES: &[Published] = &[
    Published {
        version: "1.3.3",
        size: 10_450_011,
        archive: "64c0c4d47dd9e75ebc373e04e23f2aeffa9dcc2162f9e46c0b72b5a0da62a44d",
        executable: "7d96235a36d29430f13b1c721c4c524e251a97daf27bdecc4420142648ced2ab",
    },
    Published {
        version: "1.3.2",
        size: 10_447_479,
        archive: "250622db63fcc3190dcf6a4c02ee1a7e9179ede636fc7c3d38806d7b7e42a2c7",
        executable: "028a852e9b94385bc48b9134cc8a60787338348849ca1903758486e0a50034fb",
    },
    Published {
        version: "1.3.1",
        size: 10_446_800,
        archive: "41f897ad8318ff971e475282baa78066ff4b034506bb31bbcd76443bbd60bca2",
        executable: "6a9fa4dc738c31c9429244be6216f55ceb8d021e2d15ebc8f16d7bbe69bf0bc5",
    },
    Published {
        version: "1.3.0",
        size: 10_310_693,
        archive: "89a3ff8885f2d56c5128c66dd08471d9b8fd514809b7ef22eaca452cf43c7a90",
        executable: "29dd60051ba8a171bc075c801d8bce01ea20830510b9c92c17535f272ab20d96",
    },
    Published {
        version: "1.2.0",
        size: 10_333_318,
        archive: "ffe01fed47415e0e30572090dbf2d0f31d4c5562f496888d07d6dc380de12caa",
        executable: "decc4e41e90556262caf36f987ca0fb46162633d0b52c9af21bdb2724ff647a4",
    },
    Published {
        version: "1.1.3",
        size: 10_220_410,
        archive: "6c0c8cc6a57c4d041c6baac29ed767fc96aaeab1782311051a87a47e5523e365",
        executable: "4f4d629b852d8760aaa984eb190078a9be3685fe1e24a20b462bda8025323974",
    },
    Published {
        version: "1.1.2",
        size: 10_215_916,
        archive: "c046ee1fdc82563cce43c1bc989b3f0ac00fd429658164f5d427db4e668857bd",
        executable: "975dfc1368c3eeaeaa2e58ca70dc12c1fe66389872bb5d526a7a86cb54efaed8",
    },
    Published {
        version: "1.1.1",
        size: 10_091_983,
        archive: "8b688130486b70583b3d85f3592023bc4df7b14b3911c46a64f209ec65f8817e",
        executable: "374fab69dc542ef44a0ee550fe2c01820a9eeea1c5ba6d1e430cbda90dafdd6e",
    },
    Published {
        version: "1.1.0",
        size: 9_974_996,
        archive: "2aad18fcecebfa2601e271baa430a489af41ca66fc5d51c70527f7d5383d5b48",
        executable: "b0f35fd23502d0dddb061802b2ccf3a2ceee16db569796b6f94505c4706b3173",
    },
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
    Published {
        version: "1.0.5",
        size: 9_830_194,
        archive: "cc1194ca306025d89aa8aac735aa1ab3500d5d934a7dc60e33019d354b85686a",
        executable: "918ecfbf9795e4857b2597fcd453bfd657839bd5865fdc5aa854c72c66d98582",
    },
    Published {
        version: "1.0.4",
        size: 9_822_137,
        archive: "859dcb1e503a3293e01c54f9cf9fc7a03d53be3a2aaceb9294c1abe09771abb7",
        executable: "dac416b201fa5b50d6ad1423e69faffc57a8c5fc43908842ddbf9e0f050cff40",
    },
    Published {
        version: "1.0.3",
        size: 9_822_890,
        archive: "dc4f640f6bdf87a07e4da4a5301b26041dc5a2546b7ff2d5b4d86c7253e1fdd0",
        executable: "26b7f6b08239fd610a5050858926944d5f81861e96b51a0af54f0a2dba5368ca",
    },
    Published {
        version: "1.0.2",
        size: 9_802_666,
        archive: "ecfe229ba4fb3de0afb37475dacc5736424c5a3b048969937b36fe083d660db4",
        executable: "80143ef5a85d8d55c63dcc5c2b3d4803736f8e544cd2c3ce973409fc7ca932f6",
    },
    Published {
        version: "1.0.1",
        size: 9_769_552,
        archive: "746d3a8a98bd0a9f7bb5d162d49596febb60dc80c1d30be19656370d18aa1ce1",
        executable: "975d54a871a70469b8b80c35c97b87d403184c093efdac118cff09599de7f996",
    },
    Published {
        version: "1.0.0",
        size: 9_749_625,
        archive: "af56b685f71bf73d1415028e31c0ccc8dfe4818dc3e9868ba9576f1184a8b753",
        executable: "b1df3f8dd7111911d037dcc4b3aa5629317604e30aa146dfa9b5ab70a1a5a44c",
    },
];

pub(super) fn options(current: &str) -> Vec<&'static str> {
    let Ok(current) = Version::parse(current) else { return Vec::new() };
    RELEASES.iter().map(|item| item.version)
        .filter(|version| Version::parse(version).is_ok_and(|target| target < current))
        .take(ROLLBACK_LIMIT)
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
        if MANUAL_ONLY.contains(&version) {
            return Err("此版本无法确认启动，请从发布页下载完整 ZIP 手动回退".into());
        }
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
        if MANUAL_ONLY.contains(&selected.version.as_str()) {
            return None;
        }
        (release(&self.current_version, &selected.version)? == *selected).then_some(selected)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updater::StagedPackage;

    #[test]
    fn rollback_lists_the_ten_most_recent_older_pinned_releases() {
        let versions = options("1.1.0");
        assert_eq!(versions, ["1.0.9", "1.0.8", "1.0.7", "1.0.6", "1.0.5",
                              "1.0.4", "1.0.3", "1.0.2", "1.0.1", "1.0.0"]);
        for version in versions {
            let target = release("1.1.0", version).unwrap();
            assert!(target.has_download() && target.delta_asset().is_none());
            let sums = target.official_checksums.unwrap();
            for digest in [sums.package, sums.executable.unwrap()] {
                assert_eq!(digest.len(), 64);
                assert!(digest.bytes().all(|byte| byte.is_ascii_hexdigit()));
            }
        }
        let next = options("1.1.1");
        assert_eq!(options("1.1.1-preview.1"), next);
        assert_eq!(next.len(), 10);
        assert_eq!((next[0], next[9]), ("1.1.0", "1.0.1"));
        assert!(release("1.1.1", "1.0.0").is_none());
        let stable = options("1.1.2");
        assert_eq!(stable.len(), ROLLBACK_LIMIT);
        assert_eq!((stable[0], stable[9]), ("1.1.1", "1.0.2"));
        assert!(release("1.1.2", "1.1.1").unwrap().has_download());
        let stable = options("1.1.3");
        assert_eq!(stable.len(), ROLLBACK_LIMIT);
        assert_eq!((stable[0], stable[9]), ("1.1.2", "1.0.3"));
        assert!(release("1.1.3", "1.1.2").unwrap().has_download());
        let stable = options("1.2.0");
        assert_eq!(stable.len(), ROLLBACK_LIMIT);
        assert_eq!((stable[0], stable[9]), ("1.1.3", "1.0.4"));
        assert!(release("1.2.0", "1.1.3").unwrap().has_download());
        let stable = options("1.3.0");
        assert_eq!(stable.len(), ROLLBACK_LIMIT);
        assert_eq!((stable[0], stable[9]), ("1.2.0", "1.0.5"));
        assert!(release("1.3.0", "1.2.0").unwrap().has_download());
        let stable = options("1.3.1");
        assert_eq!(stable.len(), ROLLBACK_LIMIT);
        assert_eq!((stable[0], stable[9]), ("1.3.0", "1.0.6"));
        assert!(release("1.3.1", "1.3.0").unwrap().has_download());
        let stable = options("1.3.2");
        assert_eq!(stable.len(), ROLLBACK_LIMIT);
        assert_eq!((stable[0], stable[9]), ("1.3.1", "1.0.7"));
        assert!(release("1.3.2", "1.3.1").unwrap().has_download());
        let stable = options("1.3.3");
        assert_eq!(stable.len(), ROLLBACK_LIMIT);
        assert_eq!((stable[0], stable[9]), ("1.3.2", "1.0.8"));
        assert!(release("1.3.3", "1.3.2").unwrap().has_download());
        let stable = options("1.3.4");
        assert_eq!(stable.len(), ROLLBACK_LIMIT);
        assert_eq!((stable[0], stable[9]), ("1.3.3", "1.0.9"));
        assert!(release("1.3.4", "1.3.3").unwrap().has_download());
        assert!(options("1.0.0").is_empty());
    }

    #[test]
    fn rollback_only_accepts_exact_older_stable_versions_on_explicit_request() {
        let mut state = UpdaterRuntime { current_version: "1.0.9".into(), ..Default::default() };
        assert_eq!(options("1.0.1"), ["1.0.0"]);
        assert!(options("unknown").is_empty());
        for invalid in ["", "1.0.9", "1.0.10", "1.0.7-preview.1", "v1.0.7", "../1.0.7", "0.9.9"] {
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
    fn rollback_requires_startup_confirmation_even_for_stale_selections() {
        let mut state = UpdaterRuntime { current_version: "1.1.1".into(), ..Default::default() };
        state.select_rollback("1.0.3").unwrap();
        for version in ["1.0.1", "1.0.2"] {
            assert!(options("1.1.1").contains(&version));
            assert!(state.select_rollback(version).is_err());
            assert_eq!(state.selected_release().unwrap().version, "1.0.3");
            let stale = UpdaterRuntime {
                current_version: "1.1.1".into(),
                rollback: true,
                status: "ready".into(),
                latest: release("1.1.1", version),
                ..Default::default()
            };
            assert!(stale.latest.is_some());
            assert!(stale.selected_release().is_none());
            assert!(stale.confirm_install(version, "app", "app").is_err());
        }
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
