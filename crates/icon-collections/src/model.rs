use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

pub const MAX_COLLECTIONS: usize = 64;
pub const MAX_TITLE_LENGTH: usize = 80;
pub const MAX_ITEMS: usize = 262144; // 序列化状态另受 32 MiB 约束
pub const DEFAULT_COLLECTION_ID: &str = "default";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    File,
    Folder,
    Shortcut,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    Icons,
    List,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Expanded,
    Collapsed,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollectionRole {
    None,
    Applications,
    Files,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}
impl Default for Bounds {
    fn default() -> Self {
        Self {
            x: 180,
            y: 120,
            width: 260,
            height: 680,
        }
    }
}
impl Bounds {
    pub fn validate(self) -> Result<(), String> {
        if !(-100_000..=100_000).contains(&self.x)
            || !(-100_000..=100_000).contains(&self.y)
            || !(160..=4096).contains(&self.width)
            || !(120..=4096).contains(&self.height)
        {
            return Err("窗口位置或尺寸越过边界".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub id: String,
    pub path: String,
    pub original_path: Option<String>,
    pub kind: ItemKind,
    pub automatic: bool,
}
impl Item {
    pub fn name(&self) -> String {
        display_name(&self.path, self.kind)
    }
    pub fn source_key(&self) -> String {
        path_key(self.original_path.as_deref().unwrap_or(&self.path))
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Material {
    #[default]
    Liquid,
    Frosted,
    Transparent,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Appearance {
    pub enabled: bool,
    pub locked: bool,
    pub material: Material,
    pub icon_scale: u16,
    pub icon_spacing: u16,
    pub show_names: bool,
    pub accent: u32,
}
impl Default for Appearance {
    fn default() -> Self {
        Self {
            enabled: true,
            locked: false,
            material: Material::Liquid,
            icon_scale: 70,
            icon_spacing: 8,
            show_names: true,
            accent: 0,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Collection {
    pub id: String,
    pub title: String,
    pub bounds: Option<Bounds>,
    pub mode: Mode,
    pub layout: Layout,
    pub role: CollectionRole,
    pub parent: Option<String>,
    pub active_tab: Option<String>,
    pub items: Vec<Item>,
    pub dismissed: Vec<String>,
    #[serde(default)]
    pub appearance: Appearance,
}
impl Collection {
    fn new(id: &str, title: &str, role: CollectionRole) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            bounds: None,
            mode: Mode::Expanded,
            layout: Layout::Icons,
            role,
            parent: None,
            active_tab: None,
            items: Vec::new(),
            dismissed: Vec::new(),
            appearance: Appearance::default(),
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub collections: Vec<Collection>,
    pub selected_host: String,
    pub dismissed: Vec<String>,
    pub next_id: u64,
    #[serde(default)]
    pub applications_retired: bool,
    #[serde(default)]
    pub files_retired: bool,
    #[serde(default)]
    pub new_entries: NewEntries,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NewEntries {
    pub enabled: bool,
    pub seeded: bool,
    pub collection: Option<String>,
    pub known: Vec<String>,
}
impl Default for NewEntries {
    fn default() -> Self {
        Self {
            enabled: true,
            seeded: false,
            collection: None,
            known: Vec::new(),
        }
    }
}
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub entries: Vec<(Item, bool)>,
    pub complete: bool,
}

impl State {
    pub fn defaults() -> Self {
        let host = Collection::new(
            DEFAULT_COLLECTION_ID,
            "图标收纳",
            CollectionRole::Applications,
        );
        let mut files = Collection::new("files", "文件", CollectionRole::Files);
        files.parent = Some(DEFAULT_COLLECTION_ID.into());
        Self {
            collections: vec![host, files],
            selected_host: DEFAULT_COLLECTION_ID.into(),
            dismissed: Vec::new(),
            next_id: 1,
            applications_retired: false,
            files_retired: false,
            new_entries: NewEntries::default(),
        }
    }
    pub fn collection(&self, id: &str) -> Option<&Collection> {
        self.collections.iter().find(|c| c.id == id)
    }
    pub fn collection_mut(&mut self, id: &str) -> Option<&mut Collection> {
        self.collections.iter_mut().find(|c| c.id == id)
    }
    pub fn host_id(&self, id: &str) -> Option<&str> {
        self.collection(id)
            .map(|c| c.parent.as_deref().unwrap_or(&c.id))
    }
    pub fn tabs(&self, host: &str) -> Vec<&Collection> {
        let Some(owner) = self.collection(host).filter(|c| c.parent.is_none()) else {
            return Vec::new();
        };
        std::iter::once(owner)
            .chain(
                self.collections
                    .iter()
                    .filter(|c| c.parent.as_deref() == Some(host)),
            )
            .collect()
    }
    pub fn active(&self, host: &str) -> Option<&Collection> {
        let owner = self.collection(host).filter(|c| c.parent.is_none())?;
        owner
            .active_tab
            .as_deref()
            .and_then(|id| self.collection(id))
            .or(Some(owner))
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.collections.is_empty()
            || self.collections.len() > MAX_COLLECTIONS
            || self.collection(DEFAULT_COLLECTION_ID).is_none()
        {
            return Err("集合数量须为 1..64，并保留默认集合".into());
        }
        let mut ids = HashSet::new();
        let mut item_ids = HashSet::new();
        let mut paths = HashSet::new();
        let mut roles = [0, 0];
        for c in &self.collections {
            if !valid_id(&c.id) || !ids.insert(c.id.clone()) {
                return Err("集合 ID 无效或重复".into());
            }
            validate_title(&c.title)?;
            if !(50..=120).contains(&c.appearance.icon_scale)
                || c.appearance.icon_spacing > 24
                || c.appearance.accent > 0xffffff
            {
                return Err("图标大小、间距或标记颜色越过边界".into());
            }
            if let Some(bounds) = c.bounds {
                bounds.validate()?;
            }
            match c.role {
                CollectionRole::Applications => roles[0] += 1,
                CollectionRole::Files => roles[1] += 1,
                _ => {}
            }
            if c.items.len() > MAX_ITEMS {
                return Err("单集合项目超出状态资源预算".into());
            }
            for item in &c.items {
                if !valid_id(&item.id) || !item_ids.insert(item.id.clone()) {
                    return Err("项目 ID 无效或重复".into());
                }
                validate_path(&item.path)?;
                if !paths.insert(path_key(&item.path)) {
                    return Err("存在重复项目路径".into());
                }
                if let Some(original) = &item.original_path {
                    validate_path(original)?;
                    if path_key(original) == path_key(&item.path) {
                        return Err("归档原位置与现位置重复".into());
                    }
                }
            }
            unique_paths(&c.dismissed)?;
            if c.role == CollectionRole::None && !c.dismissed.is_empty() {
                return Err("普通集合不保存角色 dismissed".into());
            }
        }
        if roles.iter().any(|count| *count > 1) {
            return Err("Applications/Files 角色重复".into());
        }
        for c in &self.collections {
            if let Some(parent) = &c.parent {
                let host = self.collection(parent).ok_or("tab 宿主不存在")?;
                if c.id == *parent
                    || host.parent.is_some()
                    || c.bounds.is_some()
                    || c.active_tab.is_some()
                {
                    return Err("tab 宿主关系无效".into());
                }
            }
            if let Some(active) = &c.active_tab {
                let tab = self.collection(active).ok_or("活动页不存在")?;
                if tab.id != c.id && tab.parent.as_deref() != Some(&c.id) {
                    return Err("活动页不属于宿主".into());
                }
            }
        }
        if self
            .collection(&self.selected_host)
            .is_none_or(|c| c.parent.is_some())
        {
            return Err("所选宿主不存在或为子页".into());
        }
        if self
            .new_entries
            .collection
            .as_ref()
            .is_some_and(|id| !valid_id(id))
        {
            return Err("新增收纳 ID 无效".into());
        }
        unique_paths(&self.new_entries.known)?;
        unique_paths(&self.dismissed)
    }
    fn allocate_id(&mut self) -> String {
        loop {
            let id = format!("c{:016x}", self.next_id);
            self.next_id = self.next_id.wrapping_add(1);
            if self.collection(&id).is_none() {
                return id;
            }
        }
    }
    pub fn create_collection(&mut self, title: &str) -> Result<String, String> {
        validate_title(title)?;
        if self.collections.len() >= MAX_COLLECTIONS {
            return Err("集合已达 64 个上限".into());
        }
        let id = self.allocate_id();
        self.collections
            .push(Collection::new(&id, title, CollectionRole::None));
        Ok(id)
    }
    pub fn create_tab(&mut self, host: &str, title: &str) -> Result<String, String> {
        if self.collection(host).is_none_or(|c| c.parent.is_some()) {
            return Err("只能在宿主下新建标签页".into());
        }
        let id = self.create_collection(title)?;
        self.collection_mut(&id).unwrap().parent = Some(host.into());
        self.activate_tab(host, &id)?;
        Ok(id)
    }
    pub fn activate_tab(&mut self, host: &str, tab: &str) -> Result<(), String> {
        if self.host_id(tab) != Some(host)
            || self.collection(host).is_none_or(|c| c.parent.is_some())
        {
            return Err("标签页不属于宿主".into());
        }
        self.collection_mut(host).unwrap().active_tab = (host != tab).then(|| tab.into());
        self.selected_host = host.into();
        Ok(())
    }
    pub fn rename(&mut self, id: &str, title: &str) -> Result<(), String> {
        validate_title(title)?;
        self.collection_mut(id).ok_or("集合不存在")?.title = title.into();
        Ok(())
    }
    pub fn reset(&mut self, id: &str) -> Result<(), String> {
        let c = self.collection_mut(id).ok_or("集合不存在")?;
        c.title = match c.role {
            CollectionRole::Applications => "图标收纳",
            CollectionRole::Files => "文件",
            _ => "新建收纳",
        }
        .into();
        c.layout = Layout::Icons;
        c.mode = Mode::Expanded;
        c.bounds = None;
        c.dismissed.clear();
        Ok(())
    }
    fn regroup(&mut self, old: &str, order: &[String], visible: &str, bounds: Option<Bounds>) {
        let host = &order[0];
        let presentation = self
            .collection(old)
            .map(|c| (c.appearance.clone(), c.mode, c.layout));
        let group: Vec<Collection> = order
            .iter()
            .filter_map(|id| self.collection(id).cloned())
            .collect();
        self.collections
            .retain(|c| c.id != old && c.parent.as_deref() != Some(old));
        for mut c in group {
            if let Some((ref p, mode, layout)) = presentation {
                let enabled = c.appearance.enabled;
                let accent = c.appearance.accent;
                c.appearance = p.clone();
                c.appearance.accent = accent;
                if c.id == DEFAULT_COLLECTION_ID {
                    c.appearance.enabled = enabled;
                }
                c.mode = mode;
                c.layout = layout;
            }
            c.parent = (c.id != *host).then(|| host.clone());
            c.bounds = if c.id == *host { bounds } else { None };
            c.active_tab = if c.id == *host && visible != host {
                Some(visible.into())
            } else {
                None
            };
            self.collections.push(c);
        }
        if self.selected_host == old {
            self.selected_host = host.clone();
        }
    }
    pub fn move_tab(&mut self, host: &str, tab: &str, to: usize) -> Result<(), String> {
        let mut order: Vec<String> = self.tabs(host).iter().map(|c| c.id.clone()).collect();
        let from = order
            .iter()
            .position(|id| id == tab)
            .ok_or("标签页不属于宿主")?;
        let to = to.min(order.len() - 1);
        let bounds = self.collection(host).unwrap().bounds;
        let visible = self.active(host).unwrap().id.clone();
        let moving = order.remove(from);
        order.insert(to, moving);
        self.regroup(host, &order, &visible, bounds);
        Ok(())
    }
    pub fn detach_tab(&mut self, tab: &str) -> Result<(), String> {
        let host = self.host_id(tab).ok_or("标签页不存在")?.to_owned();
        let group: Vec<String> = self.tabs(&host).iter().map(|c| c.id.clone()).collect();
        if group.len() == 1 {
            return Ok(());
        }
        let bounds = self.collection(&host).unwrap().bounds;
        let visible = self.active(&host).unwrap().id.clone();
        let remaining: Vec<String> = group.into_iter().filter(|id| id != tab).collect();
        let mut detached = self.collection(tab).unwrap().clone();
        let new_visible = if visible == tab {
            remaining[0].clone()
        } else {
            visible
        };
        self.regroup(&host, &remaining, &new_visible, bounds);
        let accent = detached.appearance.accent;
        detached.appearance = self.collection(&remaining[0]).unwrap().appearance.clone();
        detached.appearance.accent = accent;
        detached.appearance.locked = false;
        detached.appearance.enabled = true;
        detached.mode = Mode::Expanded;
        detached.parent = None;
        detached.active_tab = None;
        detached.bounds = bounds.map(|b| Bounds {
            x: b.x.saturating_add(24),
            y: b.y.saturating_add(24),
            ..b
        });
        self.collections.push(detached);
        Ok(())
    }
    pub fn merge_group(&mut self, source: &str, target: &str) -> Result<(), String> {
        if source == target || self.tabs(source).is_empty() || self.tabs(target).is_empty() {
            return Err("须选择两个不同宿主".into());
        }
        let presentation = self.collection(target).unwrap().clone();
        let moving: Vec<String> = self.tabs(source).iter().map(|c| c.id.clone()).collect();
        for id in &moving {
            let tab = self.collection_mut(id).unwrap();
            let enabled = tab.appearance.enabled;
            let accent = tab.appearance.accent;
            tab.appearance = presentation.appearance.clone();
            tab.appearance.accent = accent;
            if tab.id == DEFAULT_COLLECTION_ID {
                tab.appearance.enabled = enabled;
            }
            tab.mode = presentation.mode;
            tab.layout = presentation.layout;
            tab.parent = Some(target.into());
            tab.bounds = None;
            tab.active_tab = None;
        }
        self.collection_mut(target).unwrap().active_tab = Some(moving[0].clone());
        if self.selected_host == source {
            self.selected_host = target.into();
        }
        Ok(())
    }
    /// 关闭原版标签：可选将引用移入默认集合；归档引用始终保留。
    pub fn close_tab(&mut self, id: &str, transfer: bool) -> Result<(), String> {
        if id == DEFAULT_COLLECTION_ID {
            self.collection_mut(id).unwrap().appearance.enabled = false;
            return Ok(());
        }
        let removed = self.collection(id).cloned().ok_or("标签不存在")?;
        if removed.role == CollectionRole::Applications {
            self.applications_retired = true;
        }
        if removed.role == CollectionRole::Files {
            self.files_retired = true;
        }
        self.delete_collection(id)?;
        if !transfer {
            for item in removed.items.iter().filter(|i| i.original_path.is_none()) {
                if item.automatic
                    && !self
                        .dismissed
                        .iter()
                        .any(|p| path_key(p) == item.source_key())
                {
                    self.dismissed.push(item.path.clone());
                }
                self.collection_mut(DEFAULT_COLLECTION_ID)
                    .unwrap()
                    .items
                    .retain(|i| i.id != item.id);
            }
        }
        Ok(())
    }
    pub fn sync_presentation(&mut self) {
        let hosts: Vec<_> = self
            .collections
            .iter()
            .filter(|c| c.parent.is_none())
            .cloned()
            .collect();
        for host in hosts {
            for tab in self
                .collections
                .iter_mut()
                .filter(|c| c.parent.as_deref() == Some(&host.id))
            {
                let enabled = tab.appearance.enabled;
                let accent = tab.appearance.accent;
                tab.appearance = host.appearance.clone();
                tab.appearance.accent = accent;
                if tab.id == DEFAULT_COLLECTION_ID {
                    tab.appearance.enabled = enabled;
                }
                tab.mode = host.mode;
                tab.layout = host.layout;
            }
        }
    }
    pub fn desktop_sync(&mut self, snapshot: &Snapshot) -> Result<usize, String> {
        if !snapshot.complete {
            return Err("双桌面快照不完整，保留引用与布局".into());
        }
        let before = self.clone();
        let mut next = self.clone();
        // 用户退休的自动角色只在显式重置后恢复。
        for (role, retired, title) in [
            (
                CollectionRole::Applications,
                next.applications_retired,
                "桌面",
            ),
            (CollectionRole::Files, next.files_retired, "文件"),
        ] {
            if !retired
                && !next.collections.iter().any(|c| c.role == role)
                && next.collections.len() < MAX_COLLECTIONS
            {
                let id = next.create_collection(title)?;
                next.collection_mut(&id).unwrap().role = role;
            }
        }
        let known: HashSet<_> = next.new_entries.known.iter().map(|p| path_key(p)).collect();
        let present: HashSet<_> = next
            .collections
            .iter()
            .flat_map(|c| c.items.iter().map(Item::source_key))
            .collect();
        let dismissed: HashSet<_> = next
            .dismissed
            .iter()
            .chain(next.collections.iter().flat_map(|c| &c.dismissed))
            .map(|p| path_key(p))
            .collect();
        let arrivals: Vec<_> = if next.new_entries.enabled && next.new_entries.seeded {
            snapshot
                .entries
                .iter()
                .filter(|(i, _)| {
                    !known.contains(&i.source_key())
                        && !present.contains(&i.source_key())
                        && !dismissed.contains(&i.source_key())
                })
                .map(|(i, _)| i.clone())
                .collect()
        } else {
            Vec::new()
        };
        if !arrivals.is_empty() {
            let inbox = next.new_entries.collection.clone().filter(|id| {
                next.collection(id)
                    .is_some_and(|c| c.role == CollectionRole::None)
            });
            let id = match inbox {
                Some(id) => id,
                None => {
                    let id = next.create_collection("新增项目")?;
                    next.new_entries.collection = Some(id.clone());
                    id
                }
            };
            next.add_items(&id, arrivals)?;
            next.collection_mut(&id).unwrap().appearance.enabled = true;
            if let Some(host) = next.collection(&id).unwrap().parent.clone() {
                if host != DEFAULT_COLLECTION_ID {
                    next.collection_mut(&host).unwrap().appearance.enabled = true;
                }
            }
        }
        // 同一路径的类型或快捷方式目标变化，按最新完整快照重新分类，稳定 ID 与手动集合归属保持。
        let mut moving = Vec::new();
        let have_apps = next
            .collections
            .iter()
            .any(|c| c.role == CollectionRole::Applications);
        let have_files = next
            .collections
            .iter()
            .any(|c| c.role == CollectionRole::Files);
        for c in &mut next.collections {
            let role = c.role;
            let mut keep = Vec::new();
            for mut item in std::mem::take(&mut c.items) {
                if item.original_path.is_none() {
                    if let Some((latest, application)) = snapshot
                        .entries
                        .iter()
                        .find(|(i, _)| i.source_key() == item.source_key())
                    {
                        item.kind = latest.kind;
                        let expected = if *application {
                            CollectionRole::Applications
                        } else {
                            CollectionRole::Files
                        };
                        if role != CollectionRole::None
                            && role != expected
                            && if *application { have_apps } else { have_files }
                        {
                            item.automatic = true;
                            moving.push((item, expected));
                            continue;
                        }
                    }
                }
                keep.push(item);
            }
            c.items = keep;
        }
        for (item, role) in moving {
            next.collections
                .iter_mut()
                .find(|c| c.role == role)
                .unwrap()
                .items
                .push(item);
        }
        next.sync(snapshot)?;
        if next.new_entries.enabled {
            next.new_entries.seeded = true;
            next.new_entries.known = snapshot
                .entries
                .iter()
                .map(|(i, _)| i.path.clone())
                .collect();
        } else {
            next.new_entries.seeded = false;
            next.new_entries.known.clear();
        }
        next.validate()?;
        let count = next
            .collections
            .iter()
            .map(|c| c.items.len())
            .sum::<usize>()
            .saturating_sub(before.collections.iter().map(|c| c.items.len()).sum());
        *self = next;
        Ok(count)
    }
    pub fn delete_collection(&mut self, id: &str) -> Result<(), String> {
        if id == DEFAULT_COLLECTION_ID {
            return Err("默认集合不可删除".into());
        }
        let removed = self.collection(id).cloned().ok_or("集合不存在")?;
        let host = self.host_id(id).unwrap().to_owned();
        let group: Vec<String> = self
            .tabs(&host)
            .iter()
            .map(|c| c.id.clone())
            .filter(|key| key != id)
            .collect();
        if !group.is_empty() {
            let visible = self.active(&host).unwrap().id.clone();
            let visible = if visible == id {
                group[0].clone()
            } else {
                visible
            };
            let bounds = self.collection(&host).unwrap().bounds;
            self.regroup(&host, &group, &visible, bounds);
        }
        self.collections.retain(|c| c.id != id);
        self.collection_mut(DEFAULT_COLLECTION_ID)
            .unwrap()
            .items
            .extend(removed.items);
        if self.selected_host == id {
            self.selected_host = self.host_id(DEFAULT_COLLECTION_ID).unwrap().into();
        }
        Ok(())
    }
    pub fn add_items(&mut self, target: &str, entries: Vec<Item>) -> Result<usize, String> {
        let mut next = self.clone();
        let mut seen: HashSet<String> = next
            .collections
            .iter()
            .flat_map(|c| c.items.iter().map(|item| path_key(&item.path)))
            .collect();
        let mut ids: HashSet<String> = next
            .collections
            .iter()
            .flat_map(|c| c.items.iter().map(|item| item.id.clone()))
            .collect();
        let c = next.collection_mut(target).ok_or("集合不存在")?;
        let mut added = 0;
        for mut item in entries {
            if seen.insert(path_key(&item.path)) {
                item.id = reserve_item_id(&item.id, &mut ids)?;
                c.items.push(item);
                added += 1;
            }
        }
        let added_keys: HashSet<String> = c.items.iter().map(Item::source_key).collect();
        next.dismissed
            .retain(|path| !added_keys.contains(&path_key(path)));
        for c in &mut next.collections {
            c.dismissed
                .retain(|path| !added_keys.contains(&path_key(path)));
        }
        next.validate()?;
        *self = next;
        Ok(added)
    }
    pub fn remove_item(&mut self, from: &str, item_id: &str) -> Result<Item, String> {
        let c = self.collection_mut(from).ok_or("集合不存在")?;
        let index = c
            .items
            .iter()
            .position(|item| item.id == item_id)
            .ok_or("项目不存在")?;
        if c.items[index].original_path.is_some() {
            return Err("归档项目须先还原再移出集合".into());
        }
        let item = c.items.remove(index);
        if item.automatic {
            if c.role != CollectionRole::None
                && !c
                    .dismissed
                    .iter()
                    .any(|path| path_key(path) == item.source_key())
            {
                c.dismissed.push(item.path.clone());
            }
            if !self
                .dismissed
                .iter()
                .any(|path| path_key(path) == item.source_key())
            {
                self.dismissed.push(item.path.clone());
            }
        }
        Ok(item)
    }
    pub fn move_item(&mut self, from: &str, to: &str, item_id: &str) -> Result<bool, String> {
        if from == to {
            return Ok(false);
        }
        let mut next = self.clone();
        let c = next.collection_mut(from).ok_or("来源集合不存在")?;
        let index = c
            .items
            .iter()
            .position(|item| item.id == item_id)
            .ok_or("项目不存在")?;
        let moving = c.items.remove(index);
        let target = next.collection_mut(to).ok_or("目标集合不存在")?;
        let duplicate = target
            .items
            .iter()
            .any(|item| path_key(&item.path) == path_key(&moving.path));
        if !duplicate {
            target.items.push(moving);
        }
        next.validate()?;
        *self = next;
        Ok(!duplicate)
    }
    pub fn reorder(&mut self, id: &str, item_id: &str, to: usize) -> Result<(), String> {
        let c = self.collection_mut(id).ok_or("集合不存在")?;
        let from = c
            .items
            .iter()
            .position(|item| item.id == item_id)
            .ok_or("项目不存在")?;
        let item = c.items.remove(from);
        c.items.insert(to.min(c.items.len()), item);
        Ok(())
    }
    pub fn sync(&mut self, snapshot: &Snapshot) -> Result<usize, String> {
        if !snapshot.complete {
            return Err("根目录快照不完整，保留全部原引用".into());
        }
        let mut next = self.clone();
        let live: HashSet<String> = snapshot
            .entries
            .iter()
            .map(|(item, _)| path_key(&item.path))
            .collect();
        for c in &mut next.collections {
            c.items.retain(|item| {
                !item.automatic
                    || item.original_path.is_some()
                    || live.contains(&path_key(&item.path))
            });
        }
        let mut present: HashSet<String> = next
            .collections
            .iter()
            .flat_map(|c| c.items.iter().map(Item::source_key))
            .collect();
        let mut ids: HashSet<String> = next
            .collections
            .iter()
            .flat_map(|c| c.items.iter().map(|item| item.id.clone()))
            .collect();
        let dismissed: HashSet<String> = next
            .dismissed
            .iter()
            .chain(next.collections.iter().flat_map(|c| c.dismissed.iter()))
            .map(|s| path_key(s))
            .collect();
        let mut added = 0;
        for (item, application) in &snapshot.entries {
            let key = path_key(&item.path);
            if dismissed.contains(&key) || !present.insert(key) {
                continue;
            }
            let role = if *application {
                CollectionRole::Applications
            } else {
                CollectionRole::Files
            };
            if let Some(c) = next.collections.iter_mut().find(|c| c.role == role) {
                let mut item = item.clone();
                item.id = reserve_item_id(&item.id, &mut ids)?;
                c.items.push(item);
                added += 1;
            }
        }
        next.validate()?;
        *self = next;
        Ok(added)
    }
    pub fn search(&self, id: &str, query: &str) -> Vec<&Item> {
        let terms: Vec<String> = search_key(query)
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        self.collection(id)
            .map(|c| {
                c.items
                    .iter()
                    .filter(|item| {
                        let text = search_key(&format!("{} {}", item.name(), item.path));
                        terms.iter().all(|term| text.contains(term))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

pub fn stable_id(value: &str) -> String {
    format!("i{:x}", Sha256::digest(value.as_bytes()))[..33].into()
}
fn reserve_item_id(candidate: &str, used: &mut HashSet<String>) -> Result<String, String> {
    if !valid_id(candidate) {
        return Err("项目 ID 无效".into());
    }
    if used.insert(candidate.into()) {
        return Ok(candidate.into());
    }
    // 改名仍保留旧 ID；旧路径后来出现的新文件须获得独立 ID。
    let base = stable_id(candidate);
    for suffix in 1u64.. {
        let id = format!("{base}-{suffix:x}");
        if used.insert(id.clone()) {
            return Ok(id);
        }
    }
    Err("无法分配独立项目 ID".into())
}
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 80
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}
pub fn path_key(value: &str) -> String {
    value
        .trim_start_matches(r"\\?\")
        .replace('/', "\\")
        .to_lowercase()
}
pub fn display_name(path: &str, kind: ItemKind) -> String {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    if kind == ItemKind::Shortcut && name.to_lowercase().ends_with(".lnk") {
        name[..name.len() - 4].into()
    } else {
        name.into()
    }
}
fn validate_title(title: &str) -> Result<(), String> {
    if title.is_empty()
        || title.trim() != title
        || title.chars().count() > MAX_TITLE_LENGTH
        || title.chars().any(char::is_control)
    {
        return Err("标题须为 1..80 字符，且无首尾空白或控制字符".into());
    }
    Ok(())
}
fn validate_path(path: &str) -> Result<(), String> {
    if path.is_empty() || path.len() > 131_072 || path.chars().any(char::is_control) {
        return Err("项目路径无效".into());
    }
    Ok(())
}
fn unique_paths(paths: &[String]) -> Result<(), String> {
    let mut keys = HashSet::new();
    for path in paths {
        validate_path(path)?;
        if !keys.insert(path_key(path)) {
            return Err("dismissed 路径重复".into());
        }
    }
    Ok(())
}
pub fn search_key(value: &str) -> String {
    #[cfg(windows)]
    {
        #[link(name = "normaliz")]
        extern "system" {
            fn NormalizeString(
                form: i32,
                source: *const u16,
                length: i32,
                target: *mut u16,
                capacity: i32,
            ) -> i32;
        }
        let src: Vec<u16> = value.encode_utf16().collect();
        let needed =
            unsafe { NormalizeString(5, src.as_ptr(), src.len() as i32, std::ptr::null_mut(), 0) };
        if needed > 0 {
            let mut dst = vec![0u16; needed as usize];
            let len = unsafe {
                NormalizeString(5, src.as_ptr(), src.len() as i32, dst.as_mut_ptr(), needed)
            };
            if len > 0 {
                return String::from_utf16_lossy(&dst[..len as usize]).to_lowercase();
            }
        }
    }
    value.to_lowercase()
}
