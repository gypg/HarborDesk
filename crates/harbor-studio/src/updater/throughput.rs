use super::{
    http_get_buffer, AtomicBool, AtomicOrdering, BTreeMap, ByteRange, ChannelProbeEntry,
    ChannelProbePlanItem, DownloadCandidate, ReleaseInfo,
};
use std::{
    cmp::Reverse,
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};

const SAMPLE_BYTES: usize = 64 * 1024;
const PARALLEL_LIMIT: usize = 6;
const TIMEOUT: Duration = Duration::from_secs(6);
const SLOW_WINDOW: Duration = Duration::from_secs(6);
const CONFIRM_BYTES: usize = 256 * 1024;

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

pub(super) struct Selection {
    pub(super) speed_bps: u64,
    pub(super) body_bps: u64,
    pub(super) total: u64,
    pub(super) prefix: Vec<u8>,
}

impl Selection {
    fn estimated_ms(&self) -> u64 {
        let prefix = self.prefix.len() as u64;
        let remaining = self.total.saturating_sub(prefix);
        prefix * 1000 / self.speed_bps.max(1)
            + remaining * 1000 / self.body_bps.clamp(1, 4 * 1024 * 1024)
    }
}

fn signature(asset: Option<&ReleaseInfo>) -> &'static [u8] {
    match asset {
        Some(release) if release.delta_asset().is_some() => super::delta::MAGIC,
        Some(release) if release.asset_name.to_ascii_lowercase().ends_with(".zip") => b"PK\x03\x04",
        _ => b"MZ",
    }
}

fn sample(
    item: &ChannelProbePlanItem,
    size: u64,
    signature: &[u8],
    length: usize,
    stop: &AtomicBool,
) -> Result<(ChannelProbeEntry, Selection), String> {
    let started = Instant::now();
    let response = http_get_buffer(
        &item.url,
        length,
        &item.transport,
        TIMEOUT.as_millis() as i32,
        Some(ByteRange {
            start: 0,
            total: size,
            stopped: &|| stop.load(AtomicOrdering::Relaxed),
            receive: None,
        }),
    )?;
    let elapsed = started.elapsed().as_micros().max(1);
    if !response.body.starts_with(signature) {
        return Err("测速分段不是预期的安装包格式".into());
    }
    let rate = |micros: u128| (response.body.len() as u128 * 1_000_000 / micros.max(1)) as u64;
    let speed_bps = rate(elapsed);
    let body_bps = rate(elapsed.saturating_sub(u128::from(response.first_byte_ms) * 1000));
    let entry = ChannelProbeEntry {
        ok: true,
        status: "ready".into(),
        latency_ms: Some(response.first_byte_ms),
        speed_bps: Some(speed_bps),
        ..Default::default()
    };
    Ok((entry, Selection {
        speed_bps,
        body_bps,
        total: response.total,
        prefix: response.body,
    }))
}

pub(super) fn measure(
    plan: &[ChannelProbePlanItem],
    asset: Option<&ReleaseInfo>,
    download_cancel: Option<&AtomicBool>,
) -> BTreeMap<String, ChannelProbeEntry> {
    race(plan, asset, download_cancel).0
}

fn race(
    plan: &[ChannelProbePlanItem],
    asset: Option<&ReleaseInfo>,
    download_cancel: Option<&AtomicBool>,
) -> (BTreeMap<String, ChannelProbeEntry>, BTreeMap<String, Selection>) {
    let size = asset.map_or(0, |release| release.asset_size);
    let signature = signature(asset);
    let cancelled = || download_cancel.is_some_and(|flag| flag.load(AtomicOrdering::Relaxed));
    let mut results = BTreeMap::new();
    let mut samples = BTreeMap::new();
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
                    let result = sample(&item, size, signature, SAMPLE_BYTES, &stop);
                    let _ = sender.send((item.key, result));
                });
        }
        drop(sender);
        while !cancelled() && Instant::now() < deadline {
            let wait = deadline.saturating_duration_since(Instant::now());
            match receiver.recv_timeout(wait.min(Duration::from_millis(100))) {
                Ok((key, Ok((entry, selection)))) => {
                    if download_cancel.is_some() {
                        let grace = if selection.body_bps < 1024 * 1024 { 500 } else { 100 };
                        deadline = deadline.min(Instant::now() + Duration::from_millis(grace));
                        samples.insert(key.clone(), selection);
                    }
                    results.insert(key, entry);
                }
                Ok((key, Err(error))) => {
                    results.insert(key, failed(error));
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
    (results, samples)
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
) -> Option<Selection> {
    if asset.asset_size != 0 && asset.asset_size < SAMPLE_BYTES as u64 {
        return None;
    }
    let plan = automatic_plan(candidates);
    let (results, mut samples) = race(&plan, Some(asset), Some(cancel));
    candidates.sort_by_key(|item| {
        let estimate = samples.get(&item.id).map_or(u64::MAX, Selection::estimated_ms);
        (estimate, rank(results.get(&item.id)))
    });
    samples.remove(&candidates.first()?.id)
}

pub(super) struct Switch {
    index: usize,
    current: u64,
    faster: u64,
    pub(super) total: u64,
    pub(super) offset: u64,
}

impl Switch {
    pub(super) fn from_contiguous(mut self, committed: u64) -> Option<Self> {
        if self.offset.saturating_sub(committed) > CONFIRM_BYTES as u64 {
            return None;
        }
        self.offset = committed;
        Some(self)
    }

    pub(super) fn schedule(
        self,
        pending: &mut Vec<DownloadCandidate>,
        fallback: DownloadCandidate,
    ) -> String {
        let next = pending.remove(self.index);
        pending.insert(0, fallback);
        pending.insert(0, next);
        format!(
            "持续低速 {} KiB/s，切换至实测 {} KiB/s 的通道续传",
            self.current / 1024,
            self.faster / 1024
        )
    }
}

struct Confirmation {
    started: Instant,
    offset: u64,
    stop: Arc<AtomicBool>,
    speeds: mpsc::Receiver<(usize, u64)>,
}

impl Drop for Confirmation {
    fn drop(&mut self) {
        self.stop.store(true, AtomicOrdering::Release);
    }
}

pub(super) struct Watch<'a> {
    alternatives: &'a [DownloadCandidate],
    signature: &'static [u8],
    window: Option<(Instant, u64)>,
    confirmation: Option<Confirmation>,
    checks_left: u8,
}

fn worth_checking(current: u64, remaining: u64) -> bool {
    current < 256 * 1024 && remaining >= 1024 * 1024 && remaining >= current * 12
}

impl<'a> Watch<'a> {
    pub(super) fn new(alternatives: &'a [DownloadCandidate], asset: &ReleaseInfo) -> Self {
        Self {
            alternatives,
            signature: signature(Some(asset)),
            window: None,
            confirmation: None,
            checks_left: 2,
        }
    }

    fn confirm(&self, total: u64, offset: u64) -> Confirmation {
        let (sender, speeds) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let signature = self.signature;
        let started = Instant::now();
        for (index, candidate) in self.alternatives.iter().take(3).enumerate() {
            let sender = sender.clone();
            let stop = stop.clone();
            let item = ChannelProbePlanItem {
                key: candidate.id.clone(),
                url: candidate.url.clone(),
                transport: candidate.transport.clone(),
            };
            let _ = std::thread::Builder::new()
                .name("harbor-update-confirm".into())
                .spawn(move || {
                    if let Ok((_, selection)) = sample(&item, total, signature, CONFIRM_BYTES, &stop) {
                        let _ = sender.send((index, selection.speed_bps));
                    }
                });
        }
        Confirmation {
            started,
            offset,
            stop,
            speeds,
        }
    }

    pub(super) fn observe(&mut self, done: u64, total: u64) -> Option<Switch> {
        let remaining = total.saturating_sub(done);
        if remaining < 1024 * 1024 || self.alternatives.is_empty() {
            self.confirmation = None;
            return None;
        }
        let now = Instant::now();
        let (since, offset) = *self.window.get_or_insert((now, done));
        let elapsed = now.duration_since(since);
        if elapsed < SLOW_WINDOW {
            return None;
        }
        let mut current = (done.saturating_sub(offset) as f64 / elapsed.as_secs_f64()) as u64;
        let Some(check) = &self.confirmation else {
            if self.checks_left > 0 && worth_checking(current, remaining) {
                self.checks_left -= 1;
                self.confirmation = Some(self.confirm(total, done));
            } else {
                self.window = Some((now, done));
            }
            return None;
        };
        let probing = now.duration_since(check.started);
        if probing >= Duration::from_secs(1) {
            current = current
                .max((done.saturating_sub(check.offset) as f64 / probing.as_secs_f64()) as u64);
        }
        let best = check.speeds.try_iter().max_by_key(|entry| entry.1);
        if probing >= TIMEOUT {
            self.window = Some((now, done));
            self.confirmation = None;
        }
        let (index, faster) = best?;
        (worth_checking(current, remaining) && faster >= (current * 2).max(64 * 1024)).then_some(
            Switch {
                index,
                current,
                faster,
                total,
                offset: done,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updater::{
        build_channel_probe_plan, build_download_candidates, ShellState, UpdateMirrorEntry,
    };

    #[test]
    fn large_packages_favor_sustained_body_speed_over_a_short_handshake() {
        let sample = |total, speed_bps, body_bps| Selection {
            total,
            speed_bps,
            body_bps,
            prefix: vec![0; SAMPLE_BYTES],
        };
        for total in [SAMPLE_BYTES as u64, 10_056_398] {
            let early = sample(total, 220_000, 400_000);
            let sustained = sample(total, 90_000, 2_500_000);
            assert_eq!(early.estimated_ms() < sustained.estimated_ms(), total == SAMPLE_BYTES as u64);
        }
    }

    #[test]
    fn route_change_does_not_throw_away_large_out_of_order_ranges() {
        let change = || Switch {
            index: 0,
            current: 47_000,
            faster: 157_000,
            total: 10_056_398,
            offset: 8_699_086,
        };
        assert!(change().from_contiguous(3_703_656).is_none());
        assert_eq!(change().from_contiguous(8_699_000).unwrap().offset, 8_699_000);
    }

    #[test]
    fn fast_short_and_nearly_complete_downloads_keep_their_route() {
        assert!(!worth_checking(256 * 1024, 20 * 1024 * 1024));
        assert!(!worth_checking(12 * 1024, 1024 * 1024 - 1));
        assert!(!worth_checking(128 * 1024, 1024 * 1024));
        assert!(worth_checking(128 * 1024, 2 * 1024 * 1024));
        assert!(worth_checking(28 * 1024, 1024 * 1024));
    }

    #[test]
    fn only_a_clear_gain_while_still_slow_warrants_a_handoff() {
        let routes =
            build_download_candidates("https://github.com/example", &ShellState::default(), "");
        let stop = Arc::new(AtomicBool::new(false));
        let (sender, speeds) = mpsc::channel();
        let now = Instant::now();
        let mut watch = Watch {
            alternatives: &routes,
            signature: b"PK\x03\x04",
            checks_left: 1,
            window: Some((now - Duration::from_secs(10), 0)),
            confirmation: Some(Confirmation {
                started: now - Duration::from_secs(2),
                offset: 800_000,
                stop: stop.clone(),
                speeds,
            }),
        };
        sender.send((0, 150_000)).unwrap();
        assert!(watch.observe(1_000_000, 10_000_000).is_none());
        sender.send((0, 280_000)).unwrap();
        sender.send((1, 400_000)).unwrap();
        assert_eq!(watch.observe(1_000_000, 10_000_000).unwrap().index, 1);
        sender.send((1, 2_000_000)).unwrap();
        assert!(watch.observe(1_500_000, 10_000_000).is_none());
        drop(watch);
        assert!(stop.load(AtomicOrdering::Acquire));
    }

    #[test]
    fn a_stalled_read_still_uses_a_completed_backup_measurement() {
        let routes =
            build_download_candidates("https://github.com/example", &ShellState::default(), "");
        let now = Instant::now();
        let (sender, speeds) = mpsc::channel();
        let mut watch = Watch {
            alternatives: &routes,
            signature: b"PK\x03\x04",
            checks_left: 1,
            window: Some((now - SLOW_WINDOW - TIMEOUT, 0)),
            confirmation: Some(Confirmation {
                started: now - TIMEOUT,
                offset: 300_000,
                stop: Arc::new(AtomicBool::new(false)),
                speeds,
            }),
        };
        sender.send((0, 500_000)).unwrap();
        assert_eq!(watch.observe(350_000, 8_000_000).unwrap().offset, 350_000);
        assert!(watch.confirmation.is_none());
    }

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
        let selected = select(&mut candidates, &asset, &AtomicBool::new(false)).unwrap();
        assert!(selected.speed_bps > 0);
        assert_eq!(selected.prefix.len(), SAMPLE_BYTES);
        assert_eq!(selected.total, 131072);
        assert_eq!(candidates.map(|item| item.id), ["fast", "slow", "cut"]);
    }
}
