use super::*;
use crate::scene::smooth::{Pin, VISIBLE};
use harbor_dock_core::Rect;
use harbor_studio::tray_popup::favorites;
use std::{
    sync::Arc,
    thread::{Builder, JoinHandle},
};

struct Read {
    revision: usize,
    epoch: u64,
    worker: JoinHandle<Option<Arc<[Pin]>>>,
}

struct Request {
    epoch: u64,
    started: Instant,
    worker: JoinHandle<Result<(), String>>,
}

#[derive(Default)]
pub(in crate::window) struct Feed {
    checked: Option<(Instant, usize)>,
    read: Option<Read>,
    request: Option<Request>,
}

fn snapshot(previous: Arc<[Pin]>) -> Option<Arc<[Pin]>> {
    let saved = favorites::read().ok()?;
    let sources: Vec<_> = saved.iter().take(VISIBLE).map(|item| item.artwork_source()).collect();
    if saved.len() == previous.len() && saved.iter().zip(previous.iter()).enumerate().all(|(index, (item, pin))| {
        *item == pin.favorite && sources.get(index).and_then(Option::as_ref) == pin.artwork.as_ref().map(|(program, _)| program)
    }) {
        return None;
    }
    let mut sources = sources.into_iter();
    let pins = saved.into_iter().map(|favorite| {
        let artwork = sources.next().flatten().map(|program| {
            let icon = previous.iter().filter_map(|pin| pin.artwork.as_ref())
                .find(|(known, _)| *known == program)
                .map(|(_, art)| art.clone()).unwrap_or_else(|| crate::pin_art::load(&program));
            (program, icon)
        });
        let glyph = favorite.name().chars().take(1).collect::<String>().to_ascii_uppercase();
        Pin { favorite, artwork, glyph }
    }).collect::<Vec<_>>();
    Some(pins.into())
}

impl Feed {
    pub(in crate::window) fn invalidate(&mut self) {
        self.checked = None;
    }

    fn poll(&mut self, scene: &mut Scene) -> bool {
        let revision = favorites::revision();
        if let Some(read) = &self.read {
            if !read.worker.is_finished() { return false; }
            let read = self.read.take().unwrap();
            if read.revision != revision || read.epoch != scene.pin_revision {
                self.invalidate();
                return false;
            }
            let Ok(Some(pins)) = read.worker.join() else { return false };
            scene.smooth_pins = pins;
            scene.check_capsule_space();
            scene.pin_revision = scene.pin_revision.wrapping_add(1);
            scene.smooth_hover = None;
            return true;
        }
        let interval = if scene.smooth_pins.is_empty() { 15 } else { 5 };
        if self.checked.is_some_and(|(last, known)| known == revision && last.elapsed() < Duration::from_secs(interval)) {
            return false;
        }
        let previous = scene.smooth_pins.clone();
        self.checked = Some((Instant::now(), revision));
        #[cfg(test)]
        let desktop = unsafe {
            use windows_sys::Win32::System::{StationsAndDesktops::GetThreadDesktop, Threading::GetCurrentThreadId};
            GetThreadDesktop(GetCurrentThreadId())
        };
        self.read = Builder::new().name("harbor-smooth-tray".into())
            .spawn(move || {
                #[cfg(test)]
                unsafe {
                    assert_ne!(windows_sys::Win32::System::StationsAndDesktops::SetThreadDesktop(desktop), 0);
                    assert_eq!(GetShellWindow(), 0);
                }
                snapshot(previous)
            }).ok()
            .map(|worker| Read { revision, epoch: scene.pin_revision, worker });
        false
    }

    fn needs_selection(&mut self, scene: &Scene) -> bool {
        if !self.request.as_ref().is_some_and(|request| request.worker.is_finished()) {
            return false;
        }
        let request = self.request.take().unwrap();
        self.invalidate();
        !matches!(request.worker.join(), Ok(Ok(())))
            && request.epoch == scene.pin_revision && request.started.elapsed() < Duration::from_secs(3)
    }
}

pub(in crate::window) unsafe fn tick(dock: HWND) -> bool {
    let Some((changed, reopen)) = with(|ui| {
        if !available(ui) || ui.pressed.is_some() { return (false, false); }
        let reopen = ui.tray_feed.needs_selection(&ui.scene);
        (ui.tray_feed.poll(&mut ui.scene), reopen)
    }) else { return false };
    if reopen { select(dock); }
    changed
}

unsafe fn select(dock: HWND) {
    let Some(area) = with(|ui| ui.scene.smooth_areas().map(|areas| areas.buttons[3].1)).flatten() else { return };
    let Some(rect) = input::screen_rect(dock, area) else { return };
    let anchor = harbor_control_center::Bounds {
        left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom,
    };
    if let Err(error) = crate::actions::open_tray_favorites(anchor) {
        with(|ui| ui.notice = Some(error));
    }
}

pub(in crate::window) unsafe fn activate(dock: HWND, index: Option<usize>, epoch: u64, menu: bool) {
    let select_required = with(|ui| {
        if !available(ui) || epoch != ui.scene.pin_revision || ui.tray_feed.request.is_some() {
            return false;
        }
        let Some(pin) = index.and_then(|index| ui.scene.smooth_pins.get(index)) else { return true };
        if !pin.favorite.available() { return true; }
        let favorite = pin.favorite.clone();
        let started = Instant::now();
        let worker = Builder::new().name("harbor-smooth-tray-action".into())
            .spawn(move || favorite.invoke(menu, started));
        let Ok(worker) = worker else { return true };
        ui.tray_feed.request = Some(Request { epoch, started, worker });
        false
    });
    if select_required == Some(true) { select(dock); }
}

pub(in crate::window) fn hint(ui: &Ui) -> Option<(Rect, String)> {
    if ui.scene.edit.is_some() { return None; }
    let zone = ui.scene.smooth_hover?;
    let language = ui.prefs.language;
    let text = match zone {
        Zone::Favorite(index) => {
            let pin = ui.scene.smooth_pins.get(index)?;
            let mut name = pin.favorite.name().to_owned();
            let ordinal = pin.favorite.ordinal();
            if ordinal > 1 || ui.scene.smooth_pins.iter().any(|other| {
                other.favorite.name() == name && other.favorite.ordinal() != ordinal
            }) {
                name.push_str(&format!(" · #{ordinal}"));
            }
            if pin.favorite.available() {
                name
            } else {
                let choose = tr(language, "请重选", "請重選", "Select again");
                format!("{name} · {choose}")
            }
        }
        Zone::Overflow(count) => format!("{} · +{count}", tr(language, "常用托盘", "常用托盤", "Favorites")),
        Zone::Tray => tr(language, "后台托盘 · 设置常用", "後台托盤 · 設定常用", "Tray · Edit favorites").to_owned(),
        _ => return None,
    };
    let (_, area) = ui.scene.smooth_areas()?.all().find(|(candidate, _)| *candidate == zone)?;
    Some((area, text))
}

#[cfg(test)]
pub(in crate::window) unsafe fn check(dock: HWND) -> Result<(), String> {
    use harbor_tray_favorites::{Key, Store, LIMIT};
    use std::os::windows::fs::OpenOptionsExt;
    assert_eq!(GetShellWindow(), 0);
    let local = harbor_app_preferences::local_app_data_from_env().unwrap();
    assert_eq!(local.as_os_str(), std::env::var_os("HARBOR_PRIVATE_SIZE_CHECK").unwrap());
    let store = Store::open_in(local.join("HarborDesk/Tray")).unwrap();
    assert!(store.read().unwrap().is_empty());
    let reload = |total| {
        with(|ui| ui.tray_feed.invalidate());
        let deadline = Instant::now() + Duration::from_secs(6);
        loop {
            let ready = with(|ui| {
                assert!(ui.action_log.is_some());
                ui.tray_feed.poll(&mut ui.scene);
                ui.tray_feed.read.is_none() && ui.scene.smooth_pins.len() == total
            });
            if ready == Some(true) { break; }
            assert!(Instant::now() < deadline, "waiting for {total} tray favorites");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    reload(0);
    let keys: Vec<_> = (0..LIMIT).map(|index| Key::new(format!("验收项目 {index}"), 1).unwrap()).collect();
    for key in &keys { store.set(key, true).unwrap(); }
    reload(LIMIT);
    let (areas, epoch) = with(|ui| {
        assert!(ui.scene.smooth_pins.iter().all(|pin| !pin.favorite.available()));
        (ui.scene.smooth_areas().unwrap(), ui.scene.pin_revision)
    }).unwrap();
    let locked = std::fs::OpenOptions::new().read(true).share_mode(0)
        .open(local.join("HarborDesk/Tray").join(harbor_tray_favorites::FILE_NAME)).unwrap();
    assert!(store.read().is_err());
    reload(LIMIT);
    assert_eq!(with(|ui| ui.scene.pin_revision), Some(epoch));
    drop(locked);
    let viewport = view(dock);
    let mut pins = 0;
    let mut overflow = None;
    let mut first = None;
    for (zone, rect) in areas.all() {
        let index = match zone {
            Zone::Favorite(index) => { pins += 1; Some(index) }
            Zone::Overflow(count) => { overflow = Some(count); None }
            _ => continue,
        };
        let bounds = viewport.rect(rect.x, rect.y, rect.x + rect.width, rect.y + rect.height);
        let left = (bounds.left + bounds.right) / 2;
        let top = (bounds.top + bounds.bottom) / 2;
        assert!(input::target(dock, left, top) == Some(input::Target::Favorite(index, epoch)));
        if index == Some(0) { first = Some((left, top, bounds)); }
    }
    assert_eq!((pins, overflow), (VISIBLE, Some(LIMIT - VISIBLE)));
    let (left, top, bounds) = first.unwrap();
    let patch = || -> Result<Vec<u32>, String> {
        refresh(dock);
        UpdateWindow(dock);
        let pixels = with(|ui| ui.live.as_ref().unwrap().capture()).unwrap()?;
        let mut result = Vec::new();
        for row in bounds.top..bounds.bottom {
            let offset = row * viewport.w;
            result.extend_from_slice(&pixels[(offset + bounds.left) as usize..(offset + bounds.right) as usize]);
        }
        Ok(result)
    };
    let glyph = patch()?;
    let program = harbor_dock_pins::Program::resolve(&std::env::current_exe().unwrap())?;
    let art = crate::pin_art::load(&program);
    with(|ui| {
        Arc::get_mut(&mut ui.scene.smooth_pins).unwrap()[0].artwork = Some((program, art));
    });
    assert_ne!(glyph, patch()?);
    let pressed = input::target(dock, left, top);
    store.set(&keys[0], false).unwrap();
    reload(LIMIT - 1);
    assert!(input::target(dock, left, top) != pressed);
    with(|ui| {
        assert_eq!(ui.scene.smooth_pins[0].favorite.name(), keys[1].name());
        ui.set_style(DockStyle::Fusion);
        assert!(ui.scene.smooth_pins.is_empty());
        ui.set_style(DockStyle::Smooth);
    });
    reload(LIMIT - 1);
    for key in &keys[1..] { store.set(key, false).unwrap(); }
    reload(0);
    assert!(store.read().unwrap().is_empty());
    println!("Smooth 50%: 4 favorite hits +20, locked config preserved, glyph and bitmap readback, invalidated old press, style reload, removal");
    Ok(())
}
