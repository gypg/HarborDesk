use super::{enqueue_async_reply, CoInitializeEx, ComGuard, COINIT_APARTMENTTHREADED};
use crate::desktop_tools::organizer::{BoxSnapshot, DesktopSnapshot, DesktopWatch};
use serde_json::{json, Value};
use std::{
    cell::OnceCell,
    collections::HashSet,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{sync_channel, SyncSender, TrySendError},
        Arc, Weak,
    },
};

const ICON_BATCH: usize = 24;

pub(super) struct FilingWorker {
    ticks: SyncSender<()>,
    active: Arc<AtomicBool>,
}

impl FilingWorker {
    pub(super) fn start(hwnd: isize) -> Result<Self, String> {
        let (ticks, receiver) = sync_channel(0);
        let active = Arc::new(AtomicBool::new(true));
        let running = active.clone();
        std::thread::Builder::new().name("harbor-auto-filing".into()).spawn(move || {
            let _apartment = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok().map(|_| ComGuard);
            let mut watch = DesktopWatch::default();
            let mut reported = false;
            let enabled = || running.load(Ordering::Acquire);
            loop {
                if enabled() && watch.needs_scan() {
                    let store = crate::widget_store::load();
                    if let Some(baseline) = &store.organizer_auto_new {
                        match watch.poll(baseline, enabled) {
                            Ok(changed) => {
                                reported = false;
                                if changed { super::publish_organizer_change(true); }
                            }
                            Err(error) if enabled() && !reported => {
                                reported = true;
                                harbor_app_preferences::runtime_log::error("organizer", &error);
                                enqueue_async_reply(hwnd, json!({"type":"organizerDrop", "error":error}));
                            }
                            Err(_) => {}
                        }
                    }
                }
                if receiver.recv().is_err() { break; }
            }
        }).map_err(|error| error.to_string())?;
        Ok(Self { ticks, active })
    }

    pub(super) fn tick(&self) -> bool {
        !matches!(self.ticks.try_send(()), Err(TrySendError::Disconnected(_)))
    }
}

impl Drop for FilingWorker {
    fn drop(&mut self) {
        self.active.store(false, Ordering::Release);
    }
}

enum Request {
    Items(Option<u64>),
    Games(u64),
    Icons(Vec<String>),
    BoxIcons(Vec<String>, Weak<()>),
}

impl Request {
    fn parse(message: &Value, active: Option<&BoxSnapshot>) -> Result<Self, String> {
        let payload = &message["payload"];
        if message["action"] == "getDesktopItems" {
            return Ok(Self::Items(payload["generation"].as_u64()));
        }
        if message["action"] == "getDesktopGames" {
            return Ok(Self::Games(payload["generation"].as_u64().ok_or("请刷新桌面列表")?));
        }
        let paths = payload["paths"]
            .as_array()
            .filter(|paths| (1..=ICON_BATCH).contains(&paths.len()))
            .ok_or("图标请求数量无效")?;
        let paths = paths
            .iter()
            .map(|path| path.as_str().map(str::to_owned).ok_or("图标路径无效"))
            .collect::<Result<Vec<_>, _>>()?;
        if message["action"] == "getDesktopIcons" {
            return Ok(Self::Icons(paths));
        }
        if message["action"] != "getOrganizerIcons" {
            return Err("图标请求无效".into());
        }
        let ticket = active.and_then(|snapshot| {
            snapshot.icon_ticket(payload["boxId"].as_str()?, payload["revision"].as_u64()?, &paths)
        }).ok_or("收纳盒内容已变更")?;
        Ok(Self::BoxIcons(paths, ticket))
    }

    fn execute(self, snapshot: &mut DesktopSnapshot) -> Result<Value, String> {
        match self {
            Self::Items(known) => {
                let items = snapshot.scan(known)?;
                Ok(json!({"desktopItems": items, "generation": snapshot.generation}))
            }
            Self::Games(generation) => Ok(json!({"games": snapshot.games(generation)})),
            Self::Icons(paths) => {
                let previews = if paths.iter().any(|path| !snapshot.contains(path)) {
                    crate::widget_store::load()
                        .organizer_boxes
                        .into_iter()
                        .flat_map(|entry| entry.paths.into_iter().take(4))
                        .collect()
                } else {
                    HashSet::new()
                };
                Ok(icon_batch(
                    &paths,
                    |path| snapshot.contains(path) || previews.contains(path),
                    crate::apps::file_icon_data_url,
                ))
            }
            Self::BoxIcons(paths, ticket) => {
                let batch = icon_batch(
                    &paths,
                    |_| ticket.strong_count() != 0,
                    crate::apps::file_icon_data_url,
                );
                if ticket.strong_count() == 0 {
                    return Err("收纳盒内容已变更".into());
                }
                Ok(batch)
            }
        }
    }
}

fn icon_batch(
    paths: &[String],
    allowed: impl Fn(&str) -> bool,
    mut extract: impl FnMut(&Path) -> Option<String>,
) -> Value {
    let mut icons = Vec::new();
    let indices: Vec<_> = paths
        .iter()
        .map(|path| {
            if !allowed(path) {
                return None;
            }
            let icon = extract(Path::new(path))?;
            if let Some(index) = icons.iter().position(|entry| *entry == icon) {
                return Some(index);
            }
            icons.push(icon);
            Some(icons.len() - 1)
        })
        .collect();
    json!({"icons": icons, "indices": indices})
}

type Sender = SyncSender<(Value, Request)>;

#[derive(Default)]
pub(super) struct DesktopWorker(OnceCell<Result<Sender, String>>);

impl DesktopWorker {
    pub(super) fn submit(&self, hwnd: isize, message: &Value, active: Option<&BoxSnapshot>) -> Result<(), String> {
        let request = Request::parse(message, active)?;
        let sender = self
            .0
            .get_or_init(|| Self::start(hwnd))
            .as_ref()
            .map_err(Clone::clone)?;
        sender
            .try_send((message["id"].clone(), request))
            .map_err(|_| "收纳列表繁忙，请稍后刷新".into())
    }

    fn start(hwnd: isize) -> Result<Sender, String> {
        let (sender, jobs) = sync_channel::<(Value, Request)>(4);
        std::thread::Builder::new()
            .name("harbor-desktop-items".into())
            .spawn(move || {
                let apartment = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
                    .ok()
                    .map(|_| ComGuard)
                    .map_err(|error| format!("初始化桌面图标服务失败：{error}"));
                let mut snapshot = DesktopSnapshot::default();
                for (id, request) in jobs {
                    let response = apartment
                        .as_ref()
                        .map_err(Clone::clone)
                        .and_then(|_| request.execute(&mut snapshot));
                    let mut payload = match response {
                        Ok(mut result) => {
                            result["ok"] = json!(true);
                            result
                        }
                        Err(error) => json!({"ok":false, "error":error}),
                    };
                    payload["type"] = json!("result");
                    payload["replyTo"] = id;
                    enqueue_async_reply(hwnd, payload);
                }
            })
            .map_err(|error| format!("启动桌面读取服务失败：{error}"))?;
        Ok(sender)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_batches_are_bounded_and_only_resolve_known_paths() {
        for paths in [json!([]), json!([42]), json!(vec!["one"; ICON_BATCH + 1])] {
            assert!(
                Request::parse(&json!({"action":"getDesktopIcons","payload":{"paths":paths}}), None)
                    .is_err()
            );
        }
        let paths = ["first", "unknown", "second", "missing", "third"].map(str::to_owned);
        let previews: HashSet<_> = ["first", "second", "third", "missing"]
            .map(str::to_owned)
            .into();
        let batch = icon_batch(
            &paths,
            |path| previews.contains(path),
            |path| match path.to_str().unwrap() {
                "first" | "second" => Some("shared".into()),
                "third" => Some("unique".into()),
                "missing" => None,
                _ => panic!("unknown path reached icon extraction"),
            },
        );
        assert_eq!(batch["icons"], json!(["shared", "unique"]));
        assert_eq!(batch["indices"], json!([0, null, 0, null, 1]));
    }

    #[test]
    fn box_icons_require_current_visible_members_and_cancel_on_change() {
        let member = std::env::current_exe().unwrap().display().to_string();
        let mut entry = crate::widget_store::OrganizerBox {
            id: "box-docs".into(),
            paths: vec![member.clone()],
            ..Default::default()
        };
        let mut active = BoxSnapshot::default();
        let items = active.refresh(&entry, true).unwrap();
        assert_eq!(items.len(), 1);
        assert!(items[0].icon.is_none());
        let request = |id: &str, revision: u64, paths: Value| json!({
            "action":"getOrganizerIcons", "payload":{"boxId":id,"revision":revision,"paths":paths}
        });
        let valid = request(&entry.id, active.revision, json!([member]));
        assert!(Request::parse(&valid, None).is_err());
        for invalid in [
            request("box-other", active.revision, json!([member])),
            request(&entry.id, active.revision - 1, json!([member])),
            request(&entry.id, active.revision, json!([member, "other"])),
            request(&entry.id, active.revision, json!([])),
            request(&entry.id, active.revision, json!(vec![&member; ICON_BATCH + 1])),
        ] {
            assert!(Request::parse(&invalid, Some(&active)).is_err());
        }
        let queued = Request::parse(&valid, Some(&active)).unwrap();
        entry.title = "资料".into();
        assert!(active.refresh(&entry, false).is_none());
        assert!(Request::parse(&valid, Some(&active)).is_ok());
        active.refresh(&entry, true).unwrap();
        assert!(queued.execute(&mut DesktopSnapshot::default()).is_err());
        assert!(Request::parse(&valid, Some(&active)).is_err());

        let current = request(&entry.id, active.revision, json!(vec![&member; ICON_BATCH]));
        let pending = Request::parse(&current, Some(&active)).unwrap();
        entry.collapsed = true;
        assert!(active.refresh(&entry, false).is_none());
        assert!(pending.execute(&mut DesktopSnapshot::default()).is_err());
        let collapsed = request(&entry.id, active.revision, json!([member]));
        assert!(Request::parse(&collapsed, Some(&active)).is_err());
    }
}
