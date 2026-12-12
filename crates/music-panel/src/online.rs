//! UI-thread state only. No TLS RefCell borrow crosses a USER32 call,
//! DefWindowProc, worker completion or resource destruction.
use super::*;
use harbor_online_music::{Cached, Cancel, Client, Config, Quality, Search, Track};
use std::sync::mpsc::{self, Receiver};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;

pub(super) const TIMER: usize = 47;
const QUERY: u32 = 5890;
const SEARCH: u32 = 5891;
const RESULTS: u32 = 5892;
const QUALITY: u32 = 5893;
const ENQUEUE: u32 = 5894;
const PLAY: u32 = 5895;
const CANCEL: u32 = 5896;
const STATUS: u32 = 5897;
const NEXT: u32 = 5898;
const PREV: u32 = 5899;
enum Answer {
    Search(Search, String),
    Prepared(Cached, bool),
    Error(String),
}
struct Job {
    cancel: Cancel,
    rx: Receiver<Answer>,
    discarded: bool,
}
struct State {
    client: Client,
    cache: PathBuf,
    tracks: Vec<Track>,
    total: u64,
    offset: u32,
    query: String,
    job: Option<Job>,
    status: String,
    generation: u64,
}
#[derive(Default)]
struct Evidence {
    path: Option<PathBuf>,
    events: Vec<String>,
    last: serde_json::Value,
}
thread_local! {
    static STATE: RefCell<Option<State>>=const {RefCell::new(None)};
    static EVIDENCE: RefCell<Evidence>=RefCell::new(Evidence::default());
}
pub(super) fn configure(
    config: &Path,
    profile: &Path,
    report: Option<&Path>,
) -> Result<(), String> {
    let config = Config::load(config).map_err(|e| e.to_string())?;
    let client = Client::new(config).map_err(|e| e.to_string())?;
    STATE.with(|s| {
        *s.borrow_mut() = Some(State {
            client,
            cache: profile.join("online-cache"),
            tracks: vec![],
            total: 0,
            offset: 0,
            query: String::new(),
            job: None,
            status: "网易云网关已配置。搜索后选择结果并加入播放队列。".into(),
            generation: 0,
        })
    });
    EVIDENCE.with(|s| {
        *s.borrow_mut() = Evidence {
            path: report.map(Path::to_owned),
            ..Default::default()
        }
    });
    Ok(())
}
pub(super) fn enabled() -> bool {
    STATE.with(|s| s.borrow().is_some())
}
pub(super) fn create(hwnd: HWND) -> Result<(), String> {
    if !enabled() {
        return Ok(());
    }
    create_control(
        hwnd,
        "EDIT",
        "",
        QUERY,
        WS_TABSTOP_STYLE | 0x00800000 | 0x80,
    )?; // border, auto-hscroll
    add_button(hwnd, "网易云搜索", SEARCH)?;
    create_control(
        hwnd,
        "COMBOBOX",
        "",
        QUALITY,
        WS_TABSTOP_STYLE | 3 | WS_VSCROLL_STYLE,
    )?;
    for quality in Quality::ALL {
        let text = wide(quality.wire());
        unsafe {
            SendMessageW(child(hwnd, QUALITY), 0x0143, 0, text.as_ptr() as isize);
        }
    }
    unsafe {
        SendMessageW(child(hwnd, QUALITY), 0x014e, 0, 0);
    }
    create_control(
        hwnd,
        "LISTBOX",
        "",
        RESULTS,
        LBS_NOTIFY_STYLE | LBS_NOINTEGRALHEIGHT_STYLE | WS_VSCROLL_STYLE | WS_TABSTOP_STYLE,
    )?;
    for (id, text) in [
        (ENQUEUE, "加入队列"),
        (PLAY, "加入并播放"),
        (CANCEL, "取消请求"),
        (NEXT, "下一页"),
        (PREV, "上一页"),
    ] {
        add_button(hwnd, text, id)?;
    }
    create_control(hwnd, "STATIC", "", STATUS, 0)?;
    let font = with_widget(|w| w.font.handle()).unwrap_or(0);
    for id in QUERY..=PREV {
        unsafe {
            SendMessageW(child(hwnd, id), WM_SETFONT, font as usize, 1);
        }
    }
    render(hwnd);
    Ok(())
}
pub(super) fn layout(hwnd: HWND, width: i32, height: i32) {
    if !enabled() {
        return;
    }
    let inner = width - 40;
    move_child(hwnd, QUERY, 20, 44, (inner - 290).max(140), 28);
    move_child(hwnd, SEARCH, width - 290, 44, 125, 28);
    move_child(hwnd, QUALITY, width - 155, 44, 135, 300);
    move_child(hwnd, RESULTS, 20, 82, inner, 116);
    for (i, id) in [ENQUEUE, PLAY, CANCEL, PREV, NEXT].into_iter().enumerate() {
        move_child(
            hwnd,
            id,
            20 + i as i32 * (inner / 5),
            207,
            inner / 5 - 8,
            30,
        );
    }
    move_child(hwnd, STATUS, 20, 244, inner, 38);
    move_child(hwnd, ids::QUEUE, 20, 288, inner, (height - 408).max(30));
}
fn text(hwnd: HWND, id: u32) -> String {
    let mut buffer = [0u16; 1024];
    let n = unsafe { GetWindowTextW(child(hwnd, id), buffer.as_mut_ptr(), buffer.len() as i32) };
    String::from_utf16_lossy(&buffer[..n.max(0) as usize])
}
fn render(hwnd: HWND) {
    let data = STATE.with(|s| {
        s.borrow().as_ref().map(|s| {
            (
                s.status.clone(),
                s.job.is_some(),
                s.offset,
                s.total,
                s.tracks
                    .iter()
                    .map(|t| format!("{} — {} [{}]", t.title, t.artists, t.id))
                    .collect::<Vec<_>>(),
            )
        })
    });
    if let Some((status, busy, offset, total, rows)) = data {
        set_text(hwnd, STATUS, &status);
        for id in [SEARCH, ENQUEUE, PLAY, PREV, NEXT] {
            unsafe {
                EnableWindow(child(hwnd, id), i32::from(!busy));
            }
        }
        unsafe {
            EnableWindow(child(hwnd, PREV), i32::from(!busy && offset > 0));
            EnableWindow(
                child(hwnd, NEXT),
                i32::from(!busy && offset < 10000 && (offset as u64 + rows.len() as u64) < total),
            );
        }
        // Preserve the highlighted row while state/status changes.
        let old = unsafe { SendMessageW(child(hwnd, RESULTS), LB_GETCURSEL_MSG, 0, 0) };
        unsafe {
            SendMessageW(child(hwnd, RESULTS), LB_RESETCONTENT_MSG, 0, 0);
        }
        for row in rows {
            let row = wide(&row);
            unsafe {
                SendMessageW(
                    child(hwnd, RESULTS),
                    LB_ADDSTRING_MSG,
                    0,
                    row.as_ptr() as isize,
                );
            }
        }
        unsafe {
            SendMessageW(child(hwnd, RESULTS), LB_SETCURSEL_MSG, old as usize, 0);
        }
    }
}
pub(super) fn command(hwnd: HWND, id: u32) -> bool {
    if !(QUERY..=PREV).contains(&id) || !enabled() {
        return false;
    }
    if id == CANCEL {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            let s = s.as_mut()?;
            s.generation += 1;
            s.status = "online-Cancelled：请求已取消，队列保持当前状态。".into();
            if let Some(job) = s.job.as_mut() {
                job.cancel.cancel();
                job.discarded = true;
            }
            Some(())
        });
        // Retain the cancelled receiver until its bounded I/O returns, so
        // repeated search/cancel cannot create unbounded network workers.
        render(hwnd);
        record(hwnd, "cancelled");
        return true;
    }
    if matches!(id, SEARCH | PREV | NEXT) {
        let entered = text(hwnd, QUERY);
        let info = STATE.with(|s| {
            let mut s = s.borrow_mut();
            let s = s.as_mut()?;
            if s.job.is_some() {
                return None;
            }
            let offset = match id {
                PREV => s.offset.saturating_sub(20),
                NEXT => (s.offset + 20).min(10000),
                _ => 0,
            };
            let query = if id == SEARCH {
                entered
            } else {
                s.query.clone()
            };
            s.status = "正在搜索网易云网关…".into();
            Some((s.client.clone(), offset, query))
        });
        if let Some((client, offset, query)) = info {
            spawn(hwnd, move |cancel| {
                match client.search(&query, offset, 20, cancel) {
                    Ok(s) => Answer::Search(s, query),
                    Err(e) => Answer::Error(e.to_string()),
                }
            });
        }
    } else if matches!(id, ENQUEUE | PLAY) {
        let selected = unsafe { SendMessageW(child(hwnd, RESULTS), LB_GETCURSEL_MSG, 0, 0) };
        let quality = unsafe { SendMessageW(child(hwnd, QUALITY), 0x0147, 0, 0) };
        let info = STATE.with(|s| {
            let mut s = s.borrow_mut();
            let s = s.as_mut()?;
            if s.job.is_some() {
                return None;
            }
            let track = s.tracks.get(usize::try_from(selected).ok()?)?.clone();
            let quality = *Quality::ALL.get(usize::try_from(quality).ok()?)?;
            s.status = format!("正在解析并下载 {}（{}）…", track.title, quality.wire());
            Some((s.client.clone(), s.cache.clone(), track, quality))
        });
        if let Some((client, cache, track, quality)) = info {
            spawn(hwnd, move |cancel| {
                match client.prepare(&track, quality, &cache, cancel) {
                    Ok(c) => Answer::Prepared(c, id == PLAY),
                    Err(e) => Answer::Error(e.to_string()),
                }
            });
        }
    }
    render(hwnd);
    record(hwnd, "online-command");
    true
}
fn spawn(hwnd: HWND, f: impl FnOnce(&Cancel) -> Answer + Send + 'static) {
    let cancel = Cancel::default();
    let worker = cancel.clone();
    let (tx, rx) = mpsc::channel();
    match std::thread::Builder::new()
        .name("HarborMedia47Network".into())
        .spawn(move || {
            let answer = f(&worker);
            let _ = tx.send(answer);
        }) {
        Ok(_) => {
            STATE.with(|s| {
                if let Some(s) = s.borrow_mut().as_mut() {
                    s.generation += 1;
                    s.job = Some(Job {
                        cancel,
                        rx,
                        discarded: false,
                    });
                }
            });
            unsafe {
                SetTimer(hwnd, TIMER, 80, None);
            }
        }
        Err(e) => {
            STATE.with(|s| {
                if let Some(s) = s.borrow_mut().as_mut() {
                    s.status = format!("online-worker: {e}");
                }
            });
        }
    }
}
pub(super) fn poll(hwnd: HWND) {
    let completion = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let s = s.as_mut()?;
        let job = s.job.as_ref()?;
        let answer = match job.rx.try_recv() {
            Ok(a) => a,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(_) => Answer::Error("online-worker-disconnected".into()),
        };
        let discard = job.discarded;
        s.job.take();
        Some(if discard { None } else { Some(answer) })
    });
    if let Some(completion) = completion {
        unsafe {
            KillTimer(hwnd, TIMER);
        }
        let Some(answer) = completion else {
            render(hwnd);
            record(hwnd, "cancelled-complete");
            return;
        };
        match answer {
            Answer::Search(found, query) => STATE.with(|s| {
                if let Some(s) = s.borrow_mut().as_mut() {
                    s.status = format!(
                        "找到 {} 首；当前 {}–{}。",
                        found.total,
                        found.offset + u32::from(!found.tracks.is_empty()),
                        found.offset + found.tracks.len() as u32
                    );
                    s.tracks = found.tracks;
                    s.total = found.total;
                    s.offset = found.offset;
                    s.query = query;
                }
            }),
            Answer::Error(error) => STATE.with(|s| {
                if let Some(s) = s.borrow_mut().as_mut() {
                    s.status = error;
                }
            }),
            Answer::Prepared(cached, play) => {
                let result = with_widget(|w| -> Result<(), String> {
                    w.queue.add_files([&cached.media_path])?;
                    let index = w
                        .queue
                        .tracks()
                        .iter()
                        .position(|t| t.path() == cached.media_path)
                        .ok_or("online-cache-not-in-queue")?;
                    if play {
                        w.queue.select_index(index)?;
                        w.queue.play_selected()?;
                    }
                    Ok(())
                })
                .unwrap_or_else(|| Err("music-window-closed".into()));
                STATE.with(|s| {
                    if let Some(s) = s.borrow_mut().as_mut() {
                        s.status = match result {
                            Ok(()) => format!(
                                "下载完成，已{}；请求 {}，实际 {}。{}",
                                if play {
                                    "加入并播放"
                                } else {
                                    "加入队列"
                                },
                                cached.requested.wire(),
                                cached.actual.wire(),
                                cached.lyric_warning.as_deref().unwrap_or("")
                            ),
                            Err(e) => e,
                        };
                    }
                });
                update_controls(hwnd);
            }
        }
        render(hwnd);
        record(hwnd, "online-complete");
    }
}
pub(super) fn close(hwnd: HWND) {
    record(hwnd, "WM_DESTROY");
    unsafe {
        KillTimer(hwnd, TIMER);
    }
    let state = STATE.with(|s| s.borrow_mut().take());
    if let Some(state) = state {
        if let Some(job) = state.job {
            job.cancel.cancel();
        }
    }
}
pub(super) fn record(hwnd: HWND, event: &str) {
    let enabled = EVIDENCE.with(|s| s.borrow().path.is_some());
    if !enabled {
        return;
    }
    let playback = with_widget(
        |w| serde_json::json!({"status":format!("{:?}",w.queue.playback_status()),"position_ms":w.queue.position_ms(),"queue_count":w.queue.tracks().len(),"active_id":w.queue.active_id(),"smtc_warning":w.media.warning()}),
    );
    let online=STATE.with(|s|s.borrow().as_ref().map(|s|serde_json::json!({"busy":s.job.is_some(),"status":s.status,"results":s.tracks.len(),"offset":s.offset,"generation":s.generation})));
    let visible = unsafe { IsWindowVisible(hwnd) } != 0;
    let lyrics_hwnd = LYRICS.with(|s| s.borrow().as_ref().map(|s| s.window.native_handle()));
    let data=EVIDENCE.with(|s| {
        let mut s=s.borrow_mut();if !matches!(event,"tick") && s.events.len()<1024 {s.events.push(event.into());}
        if let Some(p)=playback {s.last=p;}
        let data=serde_json::json!({"hwnd":hwnd,"visible":visible,"lyrics_hwnd":lyrics_hwnd,"events":s.events,"playback":s.last,"online":online});
        s.path.clone().map(|p|(p,data))
    });
    if let Some((path, data)) = data {
        let temp = path.with_extension("tmp47");
        if let Ok(bytes) = serde_json::to_vec_pretty(&data) {
            if fs::write(&temp, bytes).is_ok() {
                let _ = fs::rename(temp, path);
            }
        }
    }
}
