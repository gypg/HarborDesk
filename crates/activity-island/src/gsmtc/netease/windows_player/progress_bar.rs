use super::{class_name, collect, owns_window, progress::{Key, Reading}, Duration, Instant, SongWindow};
use std::sync::mpsc::{self, Receiver, SyncSender};
use windows::{
    core::Interface,
    Win32::{
        Foundation::HWND,
        System::{Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED}, Variant::VARIANT},
        UI::Accessibility::{AccessibleObjectFromWindow, IAccessible},
    },
};
use windows_sys::Win32::UI::WindowsAndMessaging::{EnumChildWindows, IsChild, OBJID_CLIENT};

fn client(window: isize) -> Option<IAccessible> {
    unsafe {
        let mut raw = std::ptr::null_mut();
        AccessibleObjectFromWindow(HWND(window as *mut _), OBJID_CLIENT as u32, &IAccessible::IID, &mut raw).ok()?;
        (!raw.is_null()).then(|| IAccessible::from_raw(raw))
    }
}

fn child(node: &IAccessible, index: i32) -> Option<IAccessible> {
    unsafe { node.get_accChild(&VARIANT::from(index)).ok()?.cast().ok() }
}

fn is_progress(node: &IAccessible) -> bool {
    unsafe { node.get_accName(&VARIANT::from(0)) }.is_ok_and(|name| matches!(name.to_string().as_str(), "播放进度调节" | "播放進度調節"))
}

fn find(node: &IAccessible, depth: usize, budget: &mut usize, deadline: Instant) -> Option<IAccessible> {
    if depth > 16 || *budget == 0 || Instant::now() >= deadline { return None; }
    let children = unsafe { node.accChildCount() }.ok()?;
    if (3..=4).contains(&children) && is_progress(node) { return Some(node.clone()); }
    for index in (1..=children.min(160)).rev() {
        if *budget == 0 || Instant::now() >= deadline { return None; }
        *budget -= 1;
        let Some(branch) = child(node, index) else { continue };
        if let Some(bar) = find(&branch, depth + 1, budget, deadline) { return Some(bar); }
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Bounds {
    left: i32,
    top: i32,
    width: i32,
    height: i32,
}

fn bounds(node: &IAccessible) -> Option<Bounds> {
    let (mut left, mut top, mut width, mut height) = (0, 0, 0, 0);
    unsafe { node.accLocation(&mut left, &mut top, &mut width, &mut height, &VARIANT::from(0)).ok()?; }
    Some(Bounds { left, top, width, height })
}

fn valid(bar: Bounds, background: Bounds, fill: Bounds) -> bool {
    (80..=32768).contains(&bar.width) && (1..=60).contains(&bar.height) && background == bar
        && (0..=bar.width).contains(&fill.width) && Bounds { width: bar.width, ..fill } == bar
}

struct Bar {
    frame: isize,
    node: IAccessible,
}

impl Bar {
    fn locate(song: &SongWindow) -> Option<Self> {
        let mut frames = Vec::<(isize, u32)>::new();
        unsafe { EnumChildWindows(song.handle, Some(collect), &mut frames as *mut _ as isize); }
        let mut budget = 300;
        let deadline = Instant::now() + Duration::from_secs(3);
        for (frame, owner) in frames {
            if owner != song.pid || !matches!(class_name(frame).as_str(), "Chrome_WidgetWin_0" | "Chrome_RenderWidgetHostHWND") { continue; }
            if budget == 0 || Instant::now() >= deadline { break; }
            let Some(root) = client(frame) else { continue };
            if let Some(node) = find(&root, 0, &mut budget, deadline) { return Some(Self { frame, node }); }
        }
        None
    }

    fn read(&self, song: &SongWindow) -> Option<Reading> {
        if !owns_window(self.frame, song.pid) || unsafe { IsChild(song.handle, self.frame) } == 0 { return None; }
        let visible = song.visible();
        let count = unsafe { self.node.accChildCount() }.ok()?;
        if !(3..=4).contains(&count) || !is_progress(&self.node) { return None; }
        let bar = bounds(&self.node)?;
        let background = bounds(&child(&self.node, 2)?)?;
        let fill = bounds(&child(&self.node, 3)?)?;
        if !valid(bar, background, fill) || song.visible() != visible || !song.current() { return None; }
        Some(Reading { captured: Instant::now(), visible, filled: fill.width, width: bar.width })
    }
}

struct Worker {
    requests: SyncSender<(Key, Instant)>,
    replies: Receiver<(Key, Reading)>,
}

impl Worker {
    fn start() -> Option<Self> {
        let (requests, incoming) = mpsc::sync_channel::<(Key, Instant)>(1);
        let (outgoing, replies) = mpsc::sync_channel(1);
        std::thread::Builder::new().name("harbor-cloudmusic-bar".into()).spawn(move || {
            if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() { return; }
            let mut cached: Option<Bar> = None;
            let mut retry = Instant::now();
            while let Ok((key, sent)) = incoming.recv() {
                if sent.elapsed() > Duration::from_secs(2) || Instant::now() < retry || !key.song.current() { continue; }
                if cached.is_none() { cached = Bar::locate(&key.song); }
                if let Some(reading) = cached.as_ref().and_then(|bar| bar.read(&key.song)) {
                    if matches!(outgoing.try_send((key, reading)), Err(mpsc::TrySendError::Disconnected(_))) { break; }
                } else {
                    cached = None;
                    retry = Instant::now() + Duration::from_secs(5);
                }
            }
            drop(cached);
            unsafe { CoUninitialize(); }
        }).ok()?;
        Some(Self { requests, replies })
    }
}

#[derive(Default)]
pub(super) struct Reader(Option<Worker>);

impl Reader {
    pub fn poll(&mut self, key: &Key, request: bool) -> Option<Reading> {
        if self.0.is_none() && request { self.0 = Worker::start(); }
        let worker = self.0.as_ref()?;
        let reading = worker.replies.try_recv().ok().filter(|(observed, _)| observed == key).map(|(_, value)| value);
        if request && matches!(worker.requests.try_send((key.clone(), Instant::now())), Err(mpsc::TrySendError::Disconnected(_))) {
            self.0 = None;
        }
        reading
    }
}

#[test]
fn progress_requires_a_full_background_and_aligned_fill_not_a_thumb_or_cue() {
    let bar = Bounds { left: -200, top: 300, width: 1057, height: 3 };
    let fill = Bounds { width: 946, ..bar };
    assert!(valid(bar, bar, fill));
    assert!(valid(bar, bar, Bounds { width: 0, ..bar }));
    assert!(!valid(bar, fill, bar));
    assert!(!valid(bar, bar, Bounds { left: -185, width: 4, ..bar }));
    assert!(!valid(bar, bar, Bounds { width: 1060, ..bar }));
    assert!(!valid(bar, bar, Bounds { top: 301, ..fill }));
}
