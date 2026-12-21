//! UI-thread state only. No TLS RefCell borrow crosses a USER32 call,
//! DefWindowProc, worker completion or resource destruction.
use super::*;
use harbor_online_music::{Cached, Cancel, Client, Quality, Search, Track,settings::{Settings,Mode},stream::Entry};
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
const PROVIDER:u32=5900;
const MODE:u32=5901;
const VISUAL:u32=5902;
const VISUAL_MODE:u32=5903;
fn quality_options(provider:&str)->&'static [Quality]{Quality::for_provider(provider).unwrap_or(&Quality::ALL)}
fn fill_quality_combo(hwnd:HWND,provider:&str){
    let control=child(hwnd,QUALITY);
    unsafe{SendMessageW(control,0x014b,0,0);}
    for quality in quality_options(provider){let text=wide(quality.wire());unsafe{SendMessageW(control,0x0143,0,text.as_ptr() as isize);}}
    unsafe{SendMessageW(control,0x014e,0,0);}
}
enum Answer {
    Search(Search, String),
    Prepared(Cached, bool),
    StreamEntry(PathBuf,bool),
    Error(String),
}
struct Job {
    cancel: Cancel,
    rx: Receiver<Answer>,
    discarded: bool,
}
struct State {
    client: Client,
    settings:Settings,
    provider:usize,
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
#[derive(Default)]
struct Visual {
    config:Option<harbor_music_visuals::Config>,
    profile:PathBuf,
    runtime:Option<harbor_music_visuals::Runtime>,
    track:Option<PathBuf>,
    doc:Option<harbor_music_lyrics::timed::Document>,
}
thread_local! {
    static STATE: RefCell<Option<State>>=const {RefCell::new(None)};
    static EVIDENCE: RefCell<Evidence>=RefCell::new(Evidence::default());
    static VISUAL_STATE: RefCell<Visual>=RefCell::new(Visual::default());
}
pub(super) fn configure_visual(config:Option<&Path>,profile:&Path)->Result<(),String>{
    let config=config.map(|p|->Result<harbor_music_visuals::Config,String>{
        let file=fs::File::open(p).map_err(|e|e.to_string())?;
        use std::io::Read;
        let mut bytes=Vec::new();file.take(65537).read_to_end(&mut bytes).map_err(|e|e.to_string())?;
        if bytes.len()>65536{return Err("visual-config-size".into());}
        let c=serde_json::from_slice(&bytes).map_err(|e|e.to_string())?;
        harbor_music_visuals::verify(&c)?;Ok(c)
    }).transpose()?;
    VISUAL_STATE.with(|s|*s.borrow_mut()=Visual{config,profile:profile.join("visual-owned"),..Default::default()});Ok(())
}
fn visual_command(hwnd:HWND){
    let mode=unsafe{SendMessageW(child(hwnd,VISUAL_MODE),0x0147,0,0)};
    let mut visual=VISUAL_STATE.with(|s|std::mem::take(&mut *s.borrow_mut()));
    let status=if let Some(mut runtime)=visual.runtime.take(){
        let receipt=runtime.shutdown();format!("视觉已关闭：{receipt}")
    }else if let Some(config)=visual.config.as_ref(){
        let mut config=config.clone();config.mode=harbor_music_visuals::MODES.get(mode.max(0) as usize).unwrap_or(&"mineradio").to_string();
        match harbor_music_visuals::Runtime::start(&config,&visual.profile){
            Ok(runtime)=>{visual.runtime=Some(runtime);visual.track=None;format!("视觉运行时已启动：{}",config.mode)},Err(e)=>e,
        }
    }else{"请用 --visual-config 指定可选视觉资源与浏览器。".into()};
    VISUAL_STATE.with(|s|*s.borrow_mut()=visual);
    STATE.with(|s|if let Some(s)=s.borrow_mut().as_mut(){s.status=status;});
    visual_tick();render(hwnd);record(hwnd,"visual-toggle");
}
pub(super) fn visual_tick(){
    let running=VISUAL_STATE.with(|s|s.borrow().runtime.is_some());if !running{return;}
    let sample=with_widget(|w|{
        let path=w.queue.active_id().and_then(|id|w.queue.tracks().iter().find(|t|t.id()==id)).map(|t|t.path().to_owned());
        let title=path.as_ref().and_then(|p|p.file_stem()).map(|s|s.to_string_lossy().into_owned()).unwrap_or_default();
        (path,w.queue.position_ms().unwrap_or(0),w.queue.playback_status()==PlaybackStatus::Playing,title)
    });
    if let Some((path,position,playing,title))=sample{
        VISUAL_STATE.with(|s|{
            let mut s=s.borrow_mut();
            if s.track!=path{s.track=path.clone();s.doc=path.and_then(|p|harbor_music_lyrics::timed::load(&p).ok().flatten());}
            if let Some(runtime)=&s.runtime{let analysis=runtime.audio_analysis();let _=runtime.publish(harbor_music_visuals::lyric_state(s.doc.as_ref(),position,playing,true,&title,analysis));}
        });
    }
}
pub(super) fn configure(
    config: &Path,
    profile: &Path,
    report: Option<&Path>,
) -> Result<(), String> {
    let settings=Settings::load(config).map_err(|e|e.to_string())?;
    let provider=settings.providers.iter().position(|p|p.provider==settings.default_provider).unwrap();
    let client=settings.client(&settings.default_provider).map_err(|e|e.to_string())?;
    STATE.with(|s| {
        *s.borrow_mut() = Some(State {
            client,
            settings,
            provider,
            cache: profile.join("online-cache"),
            tracks: vec![],
            total: 0,
            offset: 0,
            query: String::new(),
            job: None,
            status: "提供方已配置。选择平台、音质与流式／预取模式。".into(),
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
pub(super) fn settings()->Option<Settings>{STATE.with(|s|s.borrow().as_ref().map(|s|s.settings.clone()))}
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
    add_button(hwnd, "搜索音乐", SEARCH)?;
    for id in [PROVIDER,MODE]{create_control(hwnd,"COMBOBOX","",id,WS_TABSTOP_STYLE|3|WS_VSCROLL_STYLE)?;}
    create_control(hwnd,"COMBOBOX","",VISUAL_MODE,WS_TABSTOP_STYLE|3|WS_VSCROLL_STYLE)?;
    for mode in harbor_music_visuals::MODES{let value=wide(mode);unsafe{SendMessageW(child(hwnd,VISUAL_MODE),0x0143,0,value.as_ptr() as isize);}}
    unsafe{SendMessageW(child(hwnd,VISUAL_MODE),0x014e,0,0);}
    add_button(hwnd,"打开／关闭视觉",VISUAL)?;
    let data=STATE.with(|s|s.borrow().as_ref().map(|s|(s.settings.providers.iter().map(|p|p.provider.clone()).collect::<Vec<_>>(),s.provider,s.settings.playback)));
    if let Some((providers,selected,mode))=data {
        for name in providers {let t=wide(&name);unsafe{SendMessageW(child(hwnd,PROVIDER),0x0143,0,t.as_ptr() as isize);}}
        for name in ["完整预取","HTTP 分段流式"]{let t=wide(name);unsafe{SendMessageW(child(hwnd,MODE),0x0143,0,t.as_ptr() as isize);}}
        unsafe{SendMessageW(child(hwnd,PROVIDER),0x014e,selected,0);SendMessageW(child(hwnd,MODE),0x014e,usize::from(mode==Mode::Stream),0);}
    }
    create_control(
        hwnd,
        "COMBOBOX",
        "",
        QUALITY,
        WS_TABSTOP_STYLE | 3 | WS_VSCROLL_STYLE,
    )?;
    let provider=STATE.with(|s|s.borrow().as_ref().map(|s|s.settings.providers[s.provider].provider.clone())).unwrap_or_default();
    fill_quality_combo(hwnd,&provider);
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
    apply_font(hwnd, with_widget(|w| w.font.handle()).unwrap_or(0));
    render(hwnd);
    Ok(())
}
pub(super) fn apply_font(hwnd: HWND, font: HFONT) {
    if !enabled() || font == 0 {
        return;
    }
    for id in QUERY..=VISUAL_MODE {
        let ctrl = child(hwnd, id);
        if ctrl != 0 {
            unsafe {
                SendMessageW(ctrl, WM_SETFONT, font as usize, 1);
            }
        }
    }
}
pub(super) fn layout(hwnd: HWND, width: i32, height: i32, dpi: u32, interface_scale: u16) {
    if !enabled() {
        return;
    }
    let s = |dip: i32| scale_dip(dip, dpi, interface_scale);
    let margin = s(20);
    let inner = (width - margin * 2).max(s(240));
    let top = s(44);
    let row_h = s(28);
    let gap = s(10);
    let w_prov = s(180);
    let w_mode = s(160);
    let w_vmode = s(160);
    let w_vis = s(180);
    move_child(hwnd, PROVIDER, margin, top, w_prov, s(200));
    move_child(hwnd, MODE, margin + w_prov + gap, top, w_mode, s(160));
    move_child(
        hwnd,
        VISUAL_MODE,
        margin + w_prov + w_mode + gap * 2,
        top,
        w_vmode,
        s(240),
    );
    move_child(
        hwnd,
        VISUAL,
        margin + w_prov + w_mode + w_vmode + gap * 3,
        top,
        w_vis,
        row_h,
    );
    let search_y = top + row_h + s(8);
    let w_search = s(125);
    let w_quality = s(135);
    move_child(
        hwnd,
        QUERY,
        margin,
        search_y,
        (inner - w_search - w_quality - gap * 2).max(s(140)),
        row_h,
    );
    move_child(
        hwnd,
        SEARCH,
        width - margin - w_quality - gap - w_search,
        search_y,
        w_search,
        row_h,
    );
    move_child(
        hwnd,
        QUALITY,
        width - margin - w_quality,
        search_y,
        w_quality,
        s(300),
    );
    let results_y = search_y + row_h + s(8);
    let results_h = s(100);
    move_child(hwnd, RESULTS, margin, results_y, inner, results_h);
    let actions_y = results_y + results_h + s(7);
    let actions_h = s(30);
    let action_gap = s(8);
    for (i, id) in [ENQUEUE, PLAY, CANCEL, PREV, NEXT].into_iter().enumerate() {
        move_child(
            hwnd,
            id,
            margin + i as i32 * (inner / 5),
            actions_y,
            (inner / 5 - action_gap).max(s(40)),
            actions_h,
        );
    }
    let status_y = actions_y + actions_h + s(5);
    let status_h = s(46);
    move_child(hwnd, STATUS, margin, status_y, inner, status_h);
    let queue_y = status_y + status_h + s(6);
    let footer_h = s(120);
    move_child(
        hwnd,
        ids::QUEUE,
        margin,
        queue_y,
        inner,
        (height - queue_y - footer_h).max(s(30)),
    );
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
        for id in [SEARCH, ENQUEUE, PLAY, PREV, NEXT,PROVIDER,MODE] {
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
pub(super) fn selection(hwnd:HWND,id:u32)->bool {
    if id!=PROVIDER{return false;}
    let selected=unsafe{SendMessageW(child(hwnd,PROVIDER),0x0147,0,0)};
    let selected_provider=STATE.with(|state|{
        let mut state=state.borrow_mut();let s=state.as_mut()?;
        if s.job.is_some(){return None;}
        let p=s.settings.providers.get(usize::try_from(selected).ok()?)?;
        s.client=Client::new(p.clone()).ok()?;s.provider=selected as usize;
        s.tracks.clear();s.total=0;s.offset=0;s.generation+=1;s.status=format!("已选择 {}。",p.provider);Some(p.provider.clone())
    });
    if let Some(provider)=selected_provider{fill_quality_combo(hwnd,&provider);render(hwnd);record(hwnd,"provider-changed");}true
}
pub(super) fn command(hwnd: HWND, id: u32) -> bool {
    if id==VISUAL&&enabled(){visual_command(hwnd);return true;}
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
        with_widget(|w|{if w.queue.stream_evidence().is_some(){w.queue.close();}});
        update_controls(hwnd);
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
            s.status = format!("正在搜索 {}…",s.settings.providers[s.provider].provider);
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
        let mode=unsafe{SendMessageW(child(hwnd,MODE),0x0147,0,0)};
        let info = STATE.with(|s| {
            let mut s = s.borrow_mut();
            let s = s.as_mut()?;
            if s.job.is_some() { return None; }
            let track = s.tracks.get(usize::try_from(selected).ok()?)?.clone();
            let provider=s.settings.providers[s.provider].provider.clone();
            let quality = *quality_options(&provider).get(usize::try_from(quality).ok()?)?;
            s.status = format!("正在解析并下载 {}（{}）…", track.title, quality.wire());
            Some((s.client.clone(), s.cache.clone(), track, quality,provider))
        });
        if let Some((client, cache, track, quality,provider)) = info {
            spawn(hwnd, move |cancel| {
                if mode==1 {
                    let entry=Entry{version:1,provider,track,quality};
                    return match cancel.check().and_then(|_|entry.save(&cache)) {Ok(p)=>Answer::StreamEntry(p,id==PLAY),Err(e)=>Answer::Error(e.to_string())};
                }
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
            Answer::StreamEntry(path,play)=>{
                let result=with_widget(|w|->Result<(),String>{
                    w.queue.add_files([&path])?;
                    if play {
                        let i=w.queue.tracks().iter().position(|t|t.path()==path).ok_or("stream-entry-not-queued")?;
                        w.queue.select_index(i)?;w.queue.play_selected()?;
                    }Ok(())
                }).unwrap_or_else(||Err("music-window-closed".into()));
                STATE.with(|s|if let Some(s)=s.borrow_mut().as_mut(){s.status=match result{Ok(())=>"已加入流式队列；播放时使用当前平台会话解析。".into(),Err(e)=>e};});
                update_controls(hwnd);
            }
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
    let visual=VISUAL_STATE.with(|s|std::mem::take(&mut *s.borrow_mut()));
    drop(visual);
}
pub(super) fn record(hwnd: HWND, event: &str) {
    let enabled = EVIDENCE.with(|s| s.borrow().path.is_some());
    if !enabled {
        return;
    }
    let playback = with_widget(
        |w| serde_json::json!({"status":format!("{:?}",w.queue.playback_status()),"position_ms":w.queue.position_ms(),"queue_count":w.queue.tracks().len(),"active_id":w.queue.active_id(),"smtc_warning":w.media.warning(),"stream":w.queue.stream_evidence()}),
    );
    let online=STATE.with(|s|s.borrow().as_ref().map(|s|serde_json::json!({"busy":s.job.is_some(),"status":s.status,"results":s.tracks.len(),"offset":s.offset,"generation":s.generation,"provider":s.settings.providers[s.provider].provider})));
    let visible = unsafe { IsWindowVisible(hwnd) } != 0;
    let lyrics_hwnd = LYRICS.with(|s| s.borrow().as_ref().map(|s| s.window.native_handle()));
    let data=EVIDENCE.with(|s| {
        let mut s=s.borrow_mut();if !matches!(event,"tick") && s.events.len()<1024 {s.events.push(event.into());}
        if let Some(p)=playback {s.last=p;}
        let visual=VISUAL_STATE.with(|s|s.borrow().runtime.as_ref().map(|r|r.evidence()));
        let data=serde_json::json!({"hwnd":hwnd,"visible":visible,"lyrics_hwnd":lyrics_hwnd,"events":s.events,"playback":s.last,"online":online,"visual":visual});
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
