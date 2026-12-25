use super::{
    http_get_buffer, AtomicBool, AtomicOrdering, BTreeMap, ChannelProbeEntry, ChannelProbePlanItem,
    DownloadCandidate, ReleaseInfo,
};
use std::{
    cmp::Reverse,
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};

const SAMPLE_BYTES: usize = 64 * 1024;
const PARALLEL_LIMIT: usize = 6;
const TIMEOUT: Duration = Duration::from_secs(6);

pub(super) fn rank(entry: Option<&ChannelProbeEntry>) -> (Reverse<u64>, u64) {
    let measured = entry.filter(|item| item.ok && item.speed_bps.is_some());
    (
        Reverse(measured.and_then(|item| item.speed_bps).unwrap_or(0)),
        measured
            .and_then(|item| item.latency_ms)
            .unwrap_or(u64::MAX),
    )
}

fn failed(error: String) -> ChannelProbeEntry {
    ChannelProbeEntry {
        status: "failed".into(),
        error,
        ..Default::default()
    }
}

fn sample(
    item: &ChannelProbePlanItem,
    size: u64,
    zip: bool,
    stop: &AtomicBool,
) -> Result<ChannelProbeEntry, String> {
    let started = Instant::now();
    let (bytes, first_byte) = http_get_buffer(
        &item.url,
        SAMPLE_BYTES,
        &item.transport,
        TIMEOUT.as_millis() as i32,
        Some((size, stop)),
    )?;
    let elapsed = started.elapsed().as_micros().max(1);
    let signature: &[u8] = if zip { b"PK\x03\x04" } else { b"MZ" };
    if !bytes.starts_with(signature) {
        return Err("测速分段不是预期的安装包格式".into());
    }
    Ok(ChannelProbeEntry {
        ok: true,
        status: "ready".into(),
        latency_ms: Some(first_byte),
        speed_bps: Some((bytes.len() as u128 * 1_000_000 / elapsed) as u64),
        ..Default::default()
    })
}

pub(super) fn measure(
    plan: &[ChannelProbePlanItem],
    asset: Option<&ReleaseInfo>,
    download_cancel: Option<&AtomicBool>,
) -> BTreeMap<String, ChannelProbeEntry> {
    let size = asset.map_or(0, |release| release.asset_size);
    let zip =
        asset.is_some_and(|release| release.asset_name.to_ascii_lowercase().ends_with(".zip"));
    let cancelled = || download_cancel.is_some_and(|flag| flag.load(AtomicOrdering::Relaxed));
    let mut results = BTreeMap::new();
    for batch in plan.chunks(PARALLEL_LIMIT) {
        if cancelled() {
            break;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let (sender, receiver) = mpsc::channel();
        let mut deadline = Instant::now() + TIMEOUT;
        for item in batch.iter().cloned() {
            let sender = sender.clone();
            let stop = stop.clone();
            let _ = std::thread::Builder::new()
                .name("harbor-update-sample".into())
                .spawn(move || {
                    let result = sample(&item, size, zip, &stop).unwrap_or_else(failed);
                    let _ = sender.send((item.key, result));
                });
        }
        drop(sender);
        while !cancelled() && Instant::now() < deadline {
            let wait = deadline.saturating_duration_since(Instant::now());
            match receiver.recv_timeout(wait.min(Duration::from_millis(100))) {
                Ok((key, entry)) => {
                    if entry.ok && download_cancel.is_some() {
                        deadline = deadline.min(Instant::now() + Duration::from_millis(350));
                    }
                    results.insert(key, entry);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        stop.store(true, AtomicOrdering::Relaxed);
        for item in batch {
            results
                .entry(item.key.clone())
                .or_insert_with(|| failed("测速超时".into()));
        }
    }
    results
}

fn automatic_plan(candidates: &[DownloadCandidate]) -> Vec<ChannelProbePlanItem> {
    let official = |item: &&DownloadCandidate| item.mirror_prefix.is_none();
    candidates
        .iter()
        .filter(official)
        .chain(candidates.iter().filter(|item| !official(item)))
        .take(PARALLEL_LIMIT)
        .map(|item| ChannelProbePlanItem {
            key: item.id.clone(),
            url: item.url.clone(),
            transport: item.transport.clone(),
        })
        .collect()
}

pub(super) fn select(
    candidates: &mut [DownloadCandidate],
    asset: &ReleaseInfo,
    cancel: &AtomicBool,
) -> Option<u64> {
    if asset.asset_size != 0 && asset.asset_size < SAMPLE_BYTES as u64 {
        return None;
    }
    let plan = automatic_plan(candidates);
    let results = measure(&plan, Some(asset), Some(cancel));
    candidates.sort_by_key(|item| rank(results.get(&item.id)));
    results.get(&candidates.first()?.id)?.speed_bps
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updater::{
        build_channel_probe_plan, build_download_candidates, ShellState, UpdateMirrorEntry,
    };

    #[test]
    fn throughput_precedes_latency_and_invalid_entries_keep_their_order() {
        let slow = ChannelProbeEntry {
            ok: true,
            speed_bps: Some(15_000),
            latency_ms: Some(12),
            ..Default::default()
        };
        let fast = ChannelProbeEntry {
            speed_bps: Some(750_000),
            latency_ms: Some(83),
            ..slow.clone()
        };
        let latency_only = ChannelProbeEntry {
            speed_bps: None,
            ..slow.clone()
        };
        assert!(rank(Some(&fast)) < rank(Some(&slow)));
        assert!(rank(Some(&slow)) < rank(Some(&latency_only)));
        assert_eq!(rank(Some(&latency_only)), rank(None));
        assert_eq!(rank(Some(&failed("truncated".into()))), rank(None));
    }

    #[test]
    fn sampling_is_bounded_keeps_system_and_direct_separate_and_respects_opt_outs() {
        let mut state = ShellState {
            update_mirror_limit: 15,
            update_mirrors: (0..15)
                .map(|index| UpdateMirrorEntry {
                    url: format!("https://mirror{index}.example/"),
                    enabled: index != 0,
                    builtin: false,
                })
                .collect(),
            ..ShellState::default()
        };
        let url = "https://github.com/gypg/HarborDesk/releases/latest/download/HarborDock.exe";
        let items = build_download_candidates(url, &state, "mirror:https://mirror12.example/");
        let plan = automatic_plan(&items);
        assert_eq!(plan.len(), PARALLEL_LIMIT);
        assert!(plan.iter().any(|item| item.key == "direct"));
        assert!(plan.iter().any(|item| item.key == "system"));
        assert!(plan
            .iter()
            .any(|item| item.key == "mirror:https://mirror12.example/"));
        assert!(plan
            .iter()
            .all(|item| !item.url.contains("mirror0.example")));
        assert!(measure(&plan, None, Some(&AtomicBool::new(true))).is_empty());
        state.update_mirrors_enabled = false;
        let manual = build_channel_probe_plan(&state, url);
        assert_eq!(manual.len(), 2);
        assert_ne!(manual[0].transport, manual[1].transport);
        assert_ne!(manual[0].key, manual[1].key);
    }

    #[test]
    fn automatic_sampling_uses_the_update_proxy_but_not_a_disabled_global_proxy() {
        let url = "https://github.com/gypg/HarborDesk/releases/latest/download/HarborDock.exe";
        let mut state = ShellState {
            custom_proxy_url: "127.0.0.1:1080".into(),
            update_proxy_url: "127.0.0.1:7897".into(),
            ..ShellState::default()
        };
        let proxy = |state: &ShellState| {
            let automatic = automatic_plan(&build_download_candidates(url, state, ""))
                .into_iter()
                .find(|item| item.key.starts_with("proxy:"));
            let manual = build_channel_probe_plan(state, url)
                .into_iter()
                .find(|item| item.key == "__proxy__");
            assert_eq!(
                manual.map(|item| item.transport),
                automatic.as_ref().map(|item| item.transport.clone())
            );
            automatic.map(|item| item.key)
        };
        assert_eq!(proxy(&state).as_deref(), Some("proxy:127.0.0.1:7897"));
        state.update_proxy_url.clear();
        assert_eq!(proxy(&state), None);
        state.network_mode = "custom-proxy".into();
        assert_eq!(proxy(&state).as_deref(), Some("proxy:127.0.0.1:1080"));
        state.update_channel_mode = "direct".into();
        assert_eq!(proxy(&state), None);
    }

    #[cfg(windows)]
    #[test]
    fn automatic_selection_uses_the_faster_complete_asset_range() {
        use crate::updater::{parse_github_releases_atom, UpdateTransport};
        use std::{
            io::{Read, Write},
            net::TcpListener,
        };

        let source = |name: &str, delay: u64, truncated: bool| {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let address = listener.local_addr().unwrap();
            std::thread::spawn(move || {
                let (mut client, _) = listener.accept().unwrap();
                let mut request = [0; 4096];
                let count = client.read(&mut request).unwrap();
                let headers = String::from_utf8_lossy(&request[..count]).to_lowercase();
                if !headers.contains("range: bytes=0-65535\r\n") {
                    return;
                }
                let header = "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-65535/131072\r\nContent-Length: 65536\r\nConnection: close\r\n\r\nMZ";
                client.write_all(header.as_bytes()).unwrap();
                std::thread::sleep(Duration::from_millis(delay));
                if !truncated {
                    let _ = client.write_all(&vec![0; SAMPLE_BYTES - 2]);
                }
            });
            DownloadCandidate {
                id: name.into(),
                label: name.into(),
                url: format!("http://{address}/file"),
                transport: UpdateTransport::DirectNoProxy,
                mirror_prefix: None,
            }
        };
        let mut candidates = [
            source("slow", 180, false),
            source("cut", 0, true),
            source("fast", 10, false),
        ];
        let mut asset = parse_github_releases_atom(
            "<feed><entry><title>v0.7.2</title><link href=\"https://github.com/gypg/HarborDesk/releases/tag/v0.7.2\"/></entry></feed>",
        ).unwrap().unwrap();
        asset.asset_size = 131072;
        asset.asset_name = "HarborDock.exe".into();
        let speed = select(&mut candidates, &asset, &AtomicBool::new(false));
        assert!(speed.is_some_and(|value| value > 0));
        assert_eq!(candidates.map(|item| item.id), ["fast", "slow", "cut"]);
    }
}
