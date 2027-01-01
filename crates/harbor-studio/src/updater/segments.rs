use super::{
    http_get_buffer, throughput, transfer_asset, AtomicBool, AtomicOrdering, ByteRange,
    DownloadCandidate, DownloadMode, Transfer, MAX_PACKAGE_BYTES,
};
use std::{
    collections::BTreeMap,
    fs::{File, OpenOptions},
    io::{ErrorKind, Write},
    path::Path,
    sync::{mpsc, Arc},
    time::Instant,
};

const MIB: u64 = 1024 * 1024;
const LANES: u64 = 4;
const BATCH_LIMIT: u64 = LANES * 3 * MIB;

struct Writer<'transfer> {
    file: File,
    committed: u64,
    total: u64,
    cancel: &'transfer AtomicBool,
    progress: &'transfer mut dyn FnMut(u64, u64, u64),
}

enum Batch {
    Finished,
    RetryStream(String),
    Switch(throughput::Switch),
}

impl Writer<'_> {
    fn batch(
        &mut self,
        candidate: &DownloadCandidate,
        mode: &mut DownloadMode<'_>,
    ) -> Result<Batch, String> {
        let base = self.committed;
        let remaining = self.total - base;
        let bytes = remaining.div_ceil(remaining.div_ceil(BATCH_LIMIT));
        let width = (bytes / MIB).clamp(1, LANES);
        let length = bytes.div_ceil(width);
        let cancel = self.cancel;
        let total = self.total;
        let abort = AtomicBool::new(false);
        let stopped = || cancel.load(AtomicOrdering::Acquire) || abort.load(AtomicOrdering::Relaxed);
        std::thread::scope(|scope| {
            let (sender, receiver) = mpsc::channel();
            for index in 0..width {
                let sender = sender.clone();
                let start = base + index * length;
                let count = length.min(base + bytes - start);
                let stopped = &stopped;
                scope.spawn(move || {
                    let receive = |offset, chunk: &[u8]| {
                        let _ = sender.send(Ok((offset, chunk.to_vec())));
                    };
                    let range = ByteRange { start, total, stopped, receive: Some(&receive) };
                    let started = Instant::now();
                    if let Err(error) = http_get_buffer(
                        &candidate.url, count as usize, &candidate.transport, 8_000, Some(range),
                    ) {
                        let elapsed = started.elapsed().as_millis();
                        let _ = sender.send(Err(format!(
                            "起点 {start}，请求 {count} 字节，耗时 {elapsed} ms，{}",
                            error.diagnostic(),
                        )));
                    }
                });
            }
            drop(sender);
            let mut pending = BTreeMap::new();
            let mut received = base;
            let outcome = loop {
                let message = receiver.recv();
                if cancel.load(AtomicOrdering::Acquire) {
                    break Err("__CANCELLED__".into());
                }
                let (offset, chunk) = match message {
                    Ok(Ok(data)) => data,
                    Ok(Err(reason)) => break Ok(Batch::RetryStream(reason)),
                    Err(_) if self.committed == base + bytes => break Ok(Batch::Finished),
                    Err(_) => break Ok(Batch::RetryStream("分段未完整接收".into())),
                };
                received += chunk.len() as u64;
                pending.insert(offset, chunk);
                while let Some(contiguous) = pending.remove(&self.committed) {
                    if let Err(error) = self.file.write_all(&contiguous) {
                        abort.store(true, AtomicOrdering::Release);
                        return Err(format!("写入更新包失败：{error}"));
                    }
                    self.committed += contiguous.len() as u64;
                }
                (self.progress)(received, total, 0);
                if let DownloadMode::Compare(watch) = mode {
                    if let Some(change) = watch.observe(received, total)
                        .and_then(|change| change.from_contiguous(self.committed))
                    {
                        break Ok(Batch::Switch(change));
                    }
                }
            };
            abort.store(true, AtomicOrdering::Release);
            outcome
        })
    }
}

pub(super) fn transfer(
    candidate: &DownloadCandidate,
    dest: &Path,
    expected_size: u64,
    cancel: &Arc<AtomicBool>,
    mut mode: DownloadMode<'_>,
    selection: Option<throughput::Selection>,
    mut progress: impl FnMut(u64, u64, u64),
) -> Result<Transfer, String> {
    if cancel.load(AtomicOrdering::Acquire) {
        return Err("__CANCELLED__".into());
    }
    let mut seeded = false;
    if let Some(sample) = selection.filter(|sample| {
        (expected_size == 0 || sample.total == expected_size)
            && sample.total <= MAX_PACKAGE_BYTES
            && sample.total >= sample.prefix.len() as u64
    }) {
        let file = match OpenOptions::new().write(true).create_new(true).open(dest) {
            Ok(file) => Some(file),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => None,
            Err(error) => return Err(format!("创建更新分片失败：{error}")),
        };
        if let Some(mut file) = file {
            file.write_all(&sample.prefix)
                .map_err(|error| format!("写入更新首段失败：{error}"))?;
            seeded = true;
            let mut writer = Writer {
                file,
                committed: sample.prefix.len() as u64,
                total: sample.total,
                cancel,
                progress: &mut progress,
            };
            let parallel = candidate.mirror_prefix.is_none()
                && sample.body_bps < MIB
                && sample.total - writer.committed >= 2 * MIB;
            harbor_app_preferences::runtime_log::info("updater", format!(
                "复用测速首段 {} 字节，正文 {} B/s，分段并发 {parallel}",
                writer.committed, sample.body_bps,
            ));
            while parallel && writer.committed < writer.total {
                let start = writer.committed;
                match writer.batch(candidate, &mut mode)? {
                    Batch::Finished => {}
                    Batch::Switch(change) => return Ok(Transfer::Switch(change)),
                    Batch::RetryStream(reason) => {
                        if writer.committed == writer.total {
                            writer.file.set_len(start).map_err(|error| error.to_string())?;
                            writer.committed = start;
                        }
                        harbor_app_preferences::runtime_log::info("updater", format!(
                            "分段响应中断，从连续的 {} 字节起改用单流：{reason}", writer.committed,
                        ));
                        break;
                    }
                }
            }
            if writer.committed == writer.total {
                return Ok(Transfer::Complete(0));
            }
        }
    }
    let mut remaining = if matches!(mode, DownloadMode::Last) { 2 } else { 0 };
    let mut size = expected_size;
    loop {
        let mut prefix = None;
        let result = transfer_asset(
            &candidate.url, dest, size, &candidate.transport, cancel, mode,
            |done, total, retained| {
                prefix = (done > retained && done < total).then_some((done, total));
                if !seeded || done != retained {
                    progress(done, total, if seeded { 0 } else { retained });
                }
            },
        );
        match result {
            Ok(Transfer::Complete(_)) if seeded => return Ok(Transfer::Complete(0)),
            Err(error) if remaining > 0 && error != "__CANCELLED__" => {
                let Some((saved, total)) = prefix else { return Err(error) };
                if std::fs::metadata(dest).map(|file| file.len()).ok() != Some(saved) {
                    return Err(error);
                }
                let message = format!("下载中断，保留 {saved} 字节，正在第 {} 次续传", 3 - remaining);
                harbor_app_preferences::runtime_log::info("updater", &message);
                if let Some(mut runtime) = super::active_download(cancel) {
                    runtime.speed_bps = 0;
                    runtime.attempt_summary = message;
                }
                for _ in 0..(3 - remaining) * 4 {
                    if cancel.load(AtomicOrdering::Acquire) {
                        return Err("__CANCELLED__".into());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                remaining -= 1;
                mode = DownloadMode::ResumeOnly(saved);
                seeded = false;
                size = total;
            }
            other => return other,
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::updater::{tests::test_release, UpdateTransport};
    use std::{fs, io::Read, net::TcpListener, sync::Mutex, time::Duration};

    #[test]
    fn last_route_reconnects_twice_only_if_each_stream_advances() {
        for (pieces, success) in [
            (vec![65536, 32768, 65536], true),
            (vec![65536, 0], false),
            (vec![32768, 32768, 32768], false),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let candidate = DownloadCandidate {
                id: "local".into(),
                label: "local".into(),
                url: format!("http://{}/app", listener.local_addr().unwrap()),
                transport: UpdateTransport::DirectNoProxy,
                mirror_prefix: None,
            };
            let file = std::env::temp_dir().join(format!("{}.part", harbor_update_installer::nonce()));
            let data: Vec<u8> = (0..163840).map(|index| (index % 251) as u8).collect();
            let total = data.len();
            let stop = AtomicBool::new(false);
            let cancel = Arc::new(AtomicBool::new(false));
            let mut requests = Vec::new();
            let result = std::thread::scope(|scope| {
                scope.spawn(|| {
                    let mut offset = 0;
                    while !stop.load(AtomicOrdering::Acquire) {
                        let Ok((mut stream, _)) = listener.accept() else {
                            std::thread::sleep(Duration::from_millis(1));
                            continue;
                        };
                        stream.set_nonblocking(false).unwrap();
                        stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                        let mut buffer = [0; 4096];
                        let count = stream.read(&mut buffer).unwrap();
                        let text = String::from_utf8_lossy(&buffer[..count]).to_ascii_lowercase();
                        let range = text.lines().find_map(|line| line.strip_prefix("range: bytes="));
                        requests.push(range.map(str::to_owned));
                        let Some(length) = pieces.get(requests.len() - 1) else {
                            let _ = stream.write_all(b"HTTP/1.1 503 Stop\r\nContent-Length: 0\r\n\r\n");
                            break;
                        };
                        let status = if offset == 0 { "200 OK".to_owned() } else {
                            format!("206 Partial Content\r\nContent-Range: bytes {offset}-{}/{total}", total - 1)
                        };
                        write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", total - offset).unwrap();
                        stream.write_all(&data[offset..offset + length]).unwrap();
                        offset += length;
                    }
                });
                let result = transfer(&candidate, &file, total as u64, &cancel, DownloadMode::Last, None, |_, _, _| {});
                stop.store(true, AtomicOrdering::Release);
                result
            });
            let received = fs::read(&file).unwrap();
            fs::remove_file(file).unwrap();
            assert_eq!(received, data[..pieces.iter().sum::<usize>()]);
            assert_eq!(requests.len(), pieces.len());
            assert_eq!(requests[0], None);
            for index in 1..requests.len() {
                assert_eq!(requests[index], Some(format!("{}-", pieces[..index].iter().sum::<usize>())));
            }
            assert_eq!(result.is_ok(), success);
            if success {
                assert!(matches!(result, Ok(Transfer::Complete(98304))));
            }
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Case {
        Normal,
        Interrupted,
        WrongRange,
        Throttled,
        Ignored,
        Existing,
        Mirror,
        Cancel,
    }

    fn exercise(case: Case) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let candidate = DownloadCandidate {
            id: "local".into(),
            label: "local".into(),
            url: format!("http://{}/app", listener.local_addr().unwrap()),
            transport: UpdateTransport::DirectNoProxy,
            mirror_prefix: (case == Case::Mirror).then(|| "https://mirror.example/".into()),
        };
        let dest = std::env::temp_dir().join(format!("hd-ranges-{}.part", harbor_update_installer::nonce()));
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = AtomicBool::new(false);
        let total = 4 * 1024 * 1024 + 65_547;
        let mut data: Vec<_> = (0..total).map(|offset| (offset % 251) as u8).collect();
        data[..2].copy_from_slice(b"MZ");
        let prefix = 65_536;
        let retained = 81_920;
        if case == Case::Existing {
            fs::write(&dest, &data[..retained]).unwrap();
        }
        let requests = Mutex::new(Vec::new());
        let mut release = test_release("1.0.0-preview.14");
        release.asset_size = total as u64;
        let mut reports = Vec::new();
        let result = std::thread::scope(|scope| {
            scope.spawn(|| {
                while !stop.load(AtomicOrdering::Acquire) {
                    let Ok((mut stream, _)) = listener.accept() else {
                        std::thread::sleep(Duration::from_millis(1));
                        continue;
                    };
                    stream.set_nonblocking(false).unwrap();
                    stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                    let observed = &requests;
                    let bytes = &data;
                    scope.spawn(move || {
                        let mut header = [0; 4096];
                        let count = stream.read(&mut header).unwrap_or_default();
                        if count == 0 {
                            return;
                        }
                        let text = String::from_utf8_lossy(&header[..count]).to_ascii_lowercase();
                        let range = text.lines().find_map(|line| line.strip_prefix("range: bytes=")).unwrap();
                        let (left, right) = range.split_once('-').unwrap();
                        let start: usize = left.parse().unwrap();
                        let end = right.parse::<usize>().unwrap_or(total - 1);
                        observed.lock().unwrap().push((start, end, right.is_empty()));
                        if start == prefix && case == Case::Normal {
                            std::thread::sleep(Duration::from_millis(85));
                        }
                        let fault = start == prefix && !right.is_empty();
                        if fault && matches!(case, Case::Throttled | Case::Ignored) {
                            let status = if case == Case::Throttled { 429 } else { 200 };
                            let _ = write!(stream, "HTTP/1.1 {status} Test\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                            return;
                        }
                        let actual = if fault && case == Case::WrongRange { start + 1 } else { start };
                        let body = &bytes[start..=end];
                        let _ = write!(stream, "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {actual}-{end}/{total}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                        let _ = if start == 0 {
                            stream.write_all(&body[..8192]).unwrap();
                            std::thread::sleep(Duration::from_millis(100));
                            stream.write_all(&body[8192..])
                        } else if fault && case == Case::Interrupted {
                            stream.write_all(&body[..8192])
                        } else {
                            stream.write_all(body)
                        };
                    });
                }
            });
            let selection = throughput::select(&mut [candidate.clone()], &release, &cancel);
            let result = transfer(
                &candidate, &dest, total as u64, &cancel, DownloadMode::Normal, selection,
                |done, size, offset| {
                    reports.push((done, size, offset));
                    if case == Case::Cancel {
                        cancel.store(true, AtomicOrdering::Release);
                    }
                },
            );
            stop.store(true, AtomicOrdering::Release);
            result
        });
        let saved = fs::read(&dest).unwrap();
        fs::remove_file(dest).unwrap();
        let mut ranges = requests.into_inner().unwrap();
        ranges.sort_unstable();
        assert_eq!(ranges[0], (0, prefix - 1, false));
        if case == Case::Cancel {
            assert!(matches!(result, Err(ref message) if message == "__CANCELLED__"));
            assert!((prefix..total).contains(&saved.len()));
            assert_eq!(saved, &data[..saved.len()]);
            return;
        }
        let offset = if case == Case::Existing { retained } else { 0 };
        assert!(matches!(result, Ok(Transfer::Complete(start)) if start == offset as u64));
        assert_eq!(reports.last(), Some(&(total as u64, total as u64, offset as u64)));
        assert!(saved == data, "{case:?}: incorrect assembled content");
        if case == Case::Normal {
            assert_eq!(ranges.len(), 5);
            assert!(ranges.windows(2).all(|pair| pair[0].1 + 1 == pair[1].0));
            assert!(reports.windows(2).all(|pair| pair[0].0 < pair[1].0));
        } else {
            let expected = match case {
                Case::Interrupted => prefix + 8192,
                Case::WrongRange | Case::Mirror | Case::Throttled | Case::Ignored => prefix,
                Case::Existing => retained,
                _ => unreachable!(),
            };
            assert!(ranges.contains(&(expected, total - 1, true)), "{case:?}: {ranges:?}");
        }
    }

    #[test]
    fn reuse_the_sample_and_write_out_of_order_segments_in_order() {
        exercise(Case::Normal);
        exercise(Case::Mirror);
    }

    #[test]
    fn partial_or_invalid_ranges_fall_back_to_the_contiguous_prefix() {
        exercise(Case::Interrupted);
        exercise(Case::WrongRange);
        exercise(Case::Throttled);
        exercise(Case::Ignored);
    }

    #[test]
    fn previous_partial_wins_over_a_new_probe_and_cancel_keeps_only_contiguous_bytes() {
        exercise(Case::Existing);
        exercise(Case::Cancel);
    }
}
