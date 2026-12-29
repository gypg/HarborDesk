use super::{parse_sha256sums_for_file, ReleaseInfo, GITHUB_REPO, MAX_PACKAGE_BYTES};
use serde_json::Value;

impl ReleaseInfo {
    pub(super) fn match_official_manifest(&self, assets: &[Value], current: &str) -> Option<Checksums> {
        let tag = &self.tag_name;
        let archive = &self.asset_name;
        let base = format!("https://github.com/{GITHUB_REPO}/releases/download/{tag}");
        if tag != &format!("v{}", self.version)
            || archive != &format!("HarborDock-{}-windows-x64-public.zip", self.version)
            || self.asset_url != format!("{base}/{archive}")
            || self.sha256_url.as_ref() != Some(&self.manifest_url())
        {
            return None;
        }
        let uploaded = |name: &str| {
            let mut matching = assets.iter().filter(|asset| asset["name"] == name);
            let asset = matching.next()?;
            let size = asset["size"].as_u64()?;
            let digest = asset["digest"].as_str()?.strip_prefix("sha256:")?;
            if matching.next().is_some()
                || asset["state"] != "uploaded"
                || asset["browser_download_url"] != format!("{base}/{name}")
                || !(1..=MAX_PACKAGE_BYTES).contains(&size)
                || digest.len() != 64
                || !digest.bytes().all(|byte| byte.is_ascii_hexdigit())
            {
                return None;
            }
            Some((size, digest.to_ascii_lowercase()))
        };
        let (size, package) = uploaded(archive)?;
        let (target_size, executable) = uploaded("HarborDock.exe")?;
        let (length, digest) = uploaded("SHA256SUMS.txt")?;
        let sums = format!("{executable}  HarborDock.exe\n{package}  {archive}\n");
        if size != self.asset_size
            || length != sums.len() as u64
            || super::sha256_bytes(sums.as_bytes()) != digest
        {
            return None;
        }
        let mut checksums = Checksums::parse(&sums, archive)?;
        let name = format!("HarborDock-{current}-to-{}-windows-x64.hdelta", self.version);
        if let Some((length, digest)) = uploaded(&name) {
            if (64 * 1024..size).contains(&length)
                && (512 * 1024..=super::delta::LIMIT).contains(&target_size)
                && length <= super::delta::LIMIT
                && super::Version::parse(current).is_ok()
                && super::compare_versions(&self.version, current).is_gt()
            {
                checksums.delta = Some(super::delta::Asset {
                    name, size: length, digest, target_size,
                });
            }
        }
        Some(checksums)
    }

    pub(super) fn prefer_smaller_portable(&mut self, assets: &[Value]) {
        if self.asset_name != "HarborDock.exe"
            || !(512 * 1024..=MAX_PACKAGE_BYTES).contains(&self.asset_size)
            || self.tag_name != format!("v{}", self.version)
        {
            return;
        }
        let base = format!(
            "https://github.com/{GITHUB_REPO}/releases/download/{}",
            self.tag_name
        );
        let sums = format!("{base}/SHA256SUMS.txt");
        if self.asset_url != format!("{base}/HarborDock.exe")
            || self.sha256_url.as_ref() != Some(&sums)
        {
            return;
        }
        let uploaded_size = |name: &str| {
            let url = format!("{base}/{name}");
            assets.iter().find_map(|asset| {
                if asset["name"] == name
                    && asset["state"] == "uploaded"
                    && asset["browser_download_url"] == url
                {
                    asset["size"].as_u64()
                } else {
                    None
                }
            })
        };
        let portable = format!("HarborDock-{}-windows-x64-public.zip", self.version);
        let Some(size) = uploaded_size(&portable) else {
            return;
        };
        if (64 * 1024..self.asset_size).contains(&size)
            && uploaded_size(&self.asset_name) == Some(self.asset_size)
            && uploaded_size("SHA256SUMS.txt").is_some_and(|bytes| bytes > 0)
        {
            self.asset_url = format!("{base}/{portable}");
            self.asset_name = portable;
            self.asset_size = size;
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Checksums {
    pub package: String,
    pub(super) executable: Option<String>,
    pub(super) delta: Option<super::delta::Asset>,
}

impl Checksums {
    pub fn parse(raw: &str, name: &str) -> Option<Self> {
        Some(Self {
            package: parse_sha256sums_for_file(raw, name)?,
            executable: parse_sha256sums_for_file(raw, "HarborDock.exe"),
            delta: None,
        })
    }

    pub fn verify_executable(&self, actual: &str) -> Result<(), String> {
        if self
            .executable
            .as_ref()
            .is_some_and(|expected| !expected.eq_ignore_ascii_case(actual))
        {
            return Err(
                "更新程序与发布清单中的 HarborDock.exe 校验值不一致，请重新检查更新".into(),
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;

    #[test]
    fn patch_requires_official_exact_base_and_target_and_saves_bytes() {
        let archive = "HarborDock-1.0.4-windows-x64-public.zip";
        let patch = "HarborDock-1.0.3-to-1.0.4-windows-x64.hdelta";
        let base = format!("https://github.com/{GITHUB_REPO}/releases/download/v1.0.4");
        let entry = |name: &str, size: usize, digest: &str| json!({
            "name": name, "size": size, "state": "uploaded", "digest": format!("sha256:{digest}"),
            "browser_download_url": format!("{base}/{name}")
        });
        let sums = format!("{}  HarborDock.exe\n{}  {archive}\n", "ab".repeat(32), "cd".repeat(32));
        let feed = json!({"tag_name":"v1.0.4", "assets":[
            entry("HarborDock.exe", 25_000_000, &"ab".repeat(32)),
            entry(archive, 9_000_000, &"cd".repeat(32)),
            entry("SHA256SUMS.txt", sums.len(), &sha256_bytes(sums.as_bytes())),
            entry(patch, 2_000_000, &"ef".repeat(32))
        ]});
        let mut release = parse_release_feed(&feed.to_string(), false, false).unwrap().unwrap();
        assert_eq!(release.asset_name, archive);
        assert!(release.official_checksums.is_none());
        let mut assets = feed["assets"].as_array().unwrap().clone();
        let check = |entries: &[Value], current| release.match_official_manifest(entries, current).unwrap().delta;
        assert_eq!(check(&assets, "1.0.3").unwrap().name, patch);
        assert!(check(&assets, "1.0.2").is_none());
        for (key, value) in [
            ("size", json!(9_000_000)), ("size", json!(0)), ("state", json!("new")),
            ("digest", Value::Null), ("browser_download_url", json!("https://example.invalid/patch")),
        ] {
            let mut changed = assets.clone();
            changed[3][key] = value;
            assert!(check(&changed, "1.0.3").is_none());
        }
        assets.push(assets[3].clone());
        assert!(check(&assets, "1.0.3").is_none());
        assets.pop();
        release.official_checksums = release.match_official_manifest(&assets, "1.0.3");
        let saved: ReleaseInfo = serde_json::from_value(json!(release)).unwrap();
        assert!(saved.official_checksums.is_none());
    }

    #[test]
    fn reuse_requires_the_exact_official_zip_exe_and_manifest_digests() {
        let tag = "v1.0.0-preview.13";
        let archive = "HarborDock-1.0.0-preview.13-windows-x64-public.zip";
        let executable = "ab".repeat(32);
        let package = "cd".repeat(32);
        let sums = format!("{executable}  HarborDock.exe\n{package}  {archive}\n");
        let entry = |name: &str, size: usize, digest: &str| json!({
            "name": name, "size": size, "state": "uploaded", "digest": format!("sha256:{digest}"),
            "browser_download_url": format!("https://github.com/{GITHUB_REPO}/releases/download/{tag}/{name}")
        });
        let feed = json!({"tag_name": tag, "assets": [
            entry(archive, 9_999_999, &package),
            entry("HarborDock.exe", 25_000_000, &executable),
            entry("SHA256SUMS.txt", sums.len(), &sha256_bytes(sums.as_bytes()))
        ]});
        let read = |raw: &Value, official| {
            parse_release_feed(&raw.to_string(), true, official).unwrap().unwrap()
        };
        let release = read(&feed, true);
        let checked = release.official_checksums.as_ref().unwrap();
        assert_eq!(checked.package, package);
        checked.verify_executable(&executable).unwrap();
        assert!(checked.verify_executable(&package).is_err());
        assert!(read(&feed, false).official_checksums.is_none());
        let round_trip: ReleaseInfo = serde_json::from_value(json!(release)).unwrap();
        assert!(round_trip.official_checksums.is_none());
        for (index, field, value) in [
            (0, "digest", Value::Null),
            (1, "digest", json!(format!("sha256:{package}"))),
            (2, "digest", json!("sha256:invalid")),
            (2, "size", json!(123)),
            (0, "state", json!("pending")),
            (1, "browser_download_url", json!("https://example.invalid/HarborDock.exe")),
        ] {
            let mut changed = feed.clone();
            changed["assets"][index][field] = value;
            assert!(read(&changed, true).official_checksums.is_none());
        }
        let mut duplicate = feed.clone();
        duplicate["assets"].as_array_mut().unwrap().push(feed["assets"][0].clone());
        assert!(read(&duplicate, true).official_checksums.is_none());
    }

    #[test]
    fn bundle_and_program_have_separate_checksums_when_both_are_published() {
        let bundle = "a1".repeat(32);
        let program = "b2".repeat(32);
        let legacy = format!("{bundle}  HarborDock.zip\n");
        let raw = format!("{legacy}{program}  HarborDock.exe\n");
        let checksums = portable::Checksums::parse(&raw, "HarborDock.zip").unwrap();
        assert_eq!(checksums.package, bundle);
        assert!(checksums.verify_executable(&bundle).is_err());
        checksums.verify_executable(&program).unwrap();
        let archive_only = portable::Checksums::parse(&legacy, "HarborDock.zip").unwrap();
        archive_only.verify_executable(&program).unwrap();
        assert!(portable::Checksums::parse(&legacy, "HarborDock.exe").is_none());
    }

    #[test]
    fn smaller_windows_bundle_only_wins_with_exact_tag_size_and_official_assets() {
        let tag = "v0.8.0-preview.1";
        let base = format!("https://github.com/{GITHUB_REPO}/releases/download/{tag}");
        let portable = "HarborDock-0.8.0-preview.1-windows-x64-public.zip";
        let asset = |name: &str, size: u64| json!({"name": name, "state":"uploaded", "size":size, "browser_download_url":format!("{base}/{name}")});
        let mut sample = json!({"tag_name":tag, "assets":[
            asset("HarborDock.exe", 25_622_528),
            asset("SHA256SUMS.txt", 197),
            asset(portable, 9_455_562),
            asset("HarborDock-0.8.0-preview.1-source-public.zip", 1_000_000)
        ]});
        let pick = |data: &Value| {
            parse_github_releases_json(&data.to_string(), "0.7.3")
                .unwrap()
                .unwrap()
        };
        let release = pick(&sample);
        assert_eq!(release.asset_name, portable);
        assert_eq!(release.asset_size, 9_455_562);
        assert_eq!(release.asset_url, format!("{base}/{portable}"));
        sample["assets"].as_array_mut().unwrap().swap(0, 2);
        assert_eq!(pick(&sample), release);
        for (index, field, value) in [
            (0, "size", json!(0)),
            (0, "size", json!(25_622_528)),
            (0, "size", json!(26_000_000)),
            (0, "state", json!("starter")),
            (
                0,
                "browser_download_url",
                json!("https://example.invalid/other"),
            ),
            (1, "name", json!("other.txt")),
            (2, "size", Value::Null),
        ] {
            let mut altered = sample.clone();
            altered["assets"][index][field] = value;
            assert_eq!(pick(&altered).asset_name, "HarborDock.exe");
        }
        sample["assets"][0] = asset("HarborDock-0.7.3-windows-x64-public.zip", 8_000_000);
        assert_eq!(pick(&sample).asset_name, "HarborDock.exe");
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "Set HARBORDOCK_UPDATE_FIXTURE to a folder with releases.json, SHA256SUMS.txt and the published Windows ZIP"]
    fn public_update_fixture_extracts_the_same_windows_build() {
        let root = PathBuf::from(std::env::var_os("HARBORDOCK_UPDATE_FIXTURE").unwrap());
        let feed = fs::read_to_string(root.join("releases.json")).unwrap();
        let release = parse_github_releases_json(&feed, "0.7.3").unwrap().unwrap();
        let stable = parse_github_releases_json_with_options(&feed, "0.7.3", false)
            .unwrap()
            .unwrap();
        assert!(!stable.prerelease);
        println!(
            "preview: {} / {} bytes, stable: {}",
            release.asset_name, release.asset_size, stable.version
        );
        assert_eq!(
            release.asset_name,
            format!("HarborDock-{}-windows-x64-public.zip", release.version)
        );
        let source = root.join(&release.asset_name);
        assert_eq!(fs::metadata(&source).unwrap().len(), release.asset_size);
        let sums = fs::read_to_string(root.join("SHA256SUMS.txt")).unwrap();
        let mut partial = release.clone();
        partial.asset_name.clear();
        partial.asset_url.clear();
        partial.sha256_url = None;
        let state = ShellState { update_channel_mode: "direct".into(), ..Default::default() };
        let sources = build_download_candidates(&partial.manifest_url(), &state, "");
        let checksums = resolve_download(&mut partial, &sources, &AtomicBool::new(false), |_, url| {
            assert_eq!(Some(url), release.sha256_url.as_deref());
            Some(sums.clone())
        }).unwrap();
        assert_eq!(partial.asset_url, release.asset_url);
        assert_eq!(partial.asset_name, release.asset_name);
        println!("Recovered package from notes-only release: {}", partial.asset_name);
        let digest = &checksums.package;
        let staging = std::env::temp_dir().join(format!(
            "Harbor-压缩包-{}",
            harbor_update_installer::nonce()
        ));
        fs::create_dir(&staging).unwrap();
        let archive = staging.join(&release.asset_name);
        let bytes = fs::read(source).unwrap();
        let (start, rest) = bytes.split_at(32768);
        fs::write(&archive, start).unwrap();
        let headers = format!(
            "206 Partial Content\r\nContent-Range: bytes 32768-{}/{}\r\nContent-Length: {}",
            bytes.len() - 1,
            bytes.len(),
            rest.len()
        );
        let mut progress = (0, 0, 0);
        let resumed = http_download_asset_with_transport(
            &super::super::tests::serve_once(&headers, rest),
            &archive,
            release.asset_size,
            &UpdateTransport::DirectNoProxy,
            &Arc::new(AtomicBool::new(false)),
            |done, total, offset| progress = (done, total, offset),
        )
        .unwrap();
        assert_eq!(resumed, 32768);
        assert_eq!(progress, (release.asset_size, release.asset_size, resumed));
        assert_eq!(sha256_file(&archive).unwrap(), *digest);
        let extracted = extract_or_validate_exe(&archive, &staging, digest).unwrap();
        let actual = install::verify_payload(&extracted, &release.version).unwrap();
        checksums.verify_executable(&actual).unwrap();
        assert_eq!(Some(actual.as_str()), checksums.executable.as_deref());
        println!("ZIP {digest} / EXE {actual}");
        fs::remove_file(extracted).unwrap();
        fs::remove_file(archive).unwrap();
        fs::remove_dir(staging).unwrap();
    }
}
