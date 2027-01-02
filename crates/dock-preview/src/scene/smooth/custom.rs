use harbor_app_preferences::smooth_layout::{Item, Module, Section, BUILTIN_MODULES, DEFAULT_ITEMS as LEGACY_ITEMS};

pub const MAX_MODULES: usize = BUILTIN_MODULES.len();
pub const MIN_WIDTH: f32 = 32.0;
const INSET: f32 = 6.0;
const MODULE_GAP: f32 = 4.0;
const SECTION_GAP: f32 = 16.0;
const MAX_EXTENT: f32 = 32768.0;
const ACTIVITY_MIN_WIDTH: f32 = 134.0;
const ACTIVITY_MAX_WIDTH: f32 = 260.0;
const ACTIVITY_HEIGHT: f32 = 138.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub span: f32,
    pub bar_top: f32,
    pub bar_height: f32,
    pub apps_envelope: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub along: f32,
    pub depth: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn end(self) -> f32 {
        self.along + self.width
    }

    pub fn bottom(self) -> f32 {
        self.depth + self.height
    }

    #[cfg(test)]
    pub fn contains(self, along: f32, depth: f32) -> bool {
        (self.along..self.end()).contains(&along) && (self.depth..self.bottom()).contains(&depth)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModuleArea {
    pub item: Item,
    pub rest: Rect,
    pub allocation: Rect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    #[cfg(test)]
    Module(Module),
    Overflow,
    Edit,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entry {
    pub target: Target,
    pub rect: Rect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuEntry {
    Module(Module),
    Edit,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AppsFrame {
    Absent,
    Menu { anchor: Rect },
    Slots { lane: Rect, rest_start: f32, live_start: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Activity {
    pub rest: Rect,
    pub expanded: Rect,
    pub extra: f32,
    pub can_expand: bool,
}

impl Activity {
    pub fn at(self, phase: f32) -> Rect {
        let phase = if self.can_expand && phase.is_finite() { phase.clamp(0.0, 1.0) } else { 0.0 };
        let height = self.rest.height + (self.expanded.height - self.rest.height) * phase;
        Rect {
            width: self.rest.width + self.extra * phase,
            depth: self.rest.bottom() - height,
            height,
            ..self.rest
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    modules: [Option<ModuleArea>; MAX_MODULES],
    sections: [Option<Rect>; 3],
    overflow: [Option<Item>; MAX_MODULES],
    pub entry: Option<Entry>,
    pub activity: Option<Activity>,
    pub needs_host_menu: bool,
    pub force_apps_menu: bool,
}

impl Geometry {
    pub fn modules(&self) -> impl Iterator<Item = ModuleArea> + '_ {
        self.modules.iter().flatten().copied()
    }

    pub fn module(&self, module: Module) -> Option<ModuleArea> {
        self.modules().find(|area| area.item.module == module)
    }

    pub fn section(&self, section: Section) -> Option<Rect> {
        self.sections[section_index(section)]
    }

    pub fn overflow_items(&self) -> impl Iterator<Item = Item> + '_ {
        self.overflow.iter().flatten().copied()
    }

    pub fn menu_entries(&self) -> impl Iterator<Item = MenuEntry> + '_ {
        self.overflow_items()
            .map(|item| MenuEntry::Module(item.module))
            .chain(core::iter::once(MenuEntry::Edit))
    }

    pub fn apps_frame(&self, rest_width: f32, live_width: f32) -> AppsFrame {
        let Some(area) = self.module(Module::Apps) else { return AppsFrame::Absent };
        if self.force_apps_menu
            || area.item.compact
            || !rest_width.is_finite()
            || !live_width.is_finite()
            || rest_width <= 0.0
            || live_width <= 0.0
            || rest_width > area.rest.width
            || live_width > area.rest.width
        {
            return AppsFrame::Menu { anchor: area.rest };
        }
        AppsFrame::Slots {
            lane: area.rest,
            rest_start: area.rest.along + (area.rest.width - rest_width) * 0.5,
            live_start: area.rest.along + (area.rest.width - live_width) * 0.5,
        }
    }

    #[cfg(test)]
    pub fn hit(&self, along: f32, depth: f32, phase: f32) -> Option<Target> {
        if let Some(entry) = self.entry.filter(|entry| entry.rect.contains(along, depth)) {
            return Some(entry.target);
        }
        self.modules().find_map(|area| {
            let rect = if area.item.module == Module::Activity {
                self.activity.map_or(area.rest, |activity| activity.at(phase))
            } else {
                area.rest
            };
            rect.contains(along, depth).then_some(Target::Module(area.item.module))
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    TooManyItems,
    DuplicateModule(Module),
    InvalidWidth(Module),
    InvalidSectionOrder,
    InvalidMetrics,
}

#[derive(Clone, Copy)]
struct Slot {
    item: Item,
    width: f32,
}

pub fn uses_legacy_geometry(items: &[Item]) -> bool {
    items == LEGACY_ITEMS.as_slice()
}

pub fn app_capacity(items: &[Item], hidden: &[Module], span: f32) -> Option<f32> {
    let mut previous = None;
    let mut remaining = span - 2.0 * INSET;
    let mut apps = None;
    for section in [Section::Tools, Section::Apps, Section::Status] {
        for &item in items {
            if item.section != section || hidden.contains(&item.module) {
                continue;
            }
            remaining -= spacing(previous, section);
            if item.module == Module::Apps {
                apps = Some(item);
            } else {
                remaining -= preferred_width(item, 0.);
            }
            previous = Some(section);
        }
    }
    let apps = apps?;
    Some(if apps.compact { MIN_WIDTH } else if apps.width > 0 { apps.width as f32 } else { remaining.max(MIN_WIDTH) })
}

pub fn geometry(
    items: &[Item],
    hidden_modules: &[Module],
    section_order: [Section; 3],
    metrics: Metrics,
) -> Result<Option<Geometry>, Error> {
    if uses_legacy_geometry(items) {
        return Ok(None);
    }
    validate(items, section_order, metrics)?;
    let mut ordered = [None; MAX_MODULES];
    let mut count = 0;
    let mut required = 0.0;
    let mut previous = None;
    for section in section_order {
        for &item in items {
            if item.section != section || hidden_modules.contains(&item.module) {
                continue;
            }
            let width = preferred_width(item, metrics.apps_envelope);
            required = required + spacing(previous, section) + width;
            previous = Some(section);
            ordered[count] = Some(Slot { item, width });
            count += 1;
        }
    }
    let mut result = Geometry {
        modules: [None; MAX_MODULES],
        sections: [None; 3],
        overflow: [None; MAX_MODULES],
        entry: None,
        activity: None,
        force_apps_menu: false,
        needs_host_menu: metrics.span == 0.0 || metrics.bar_height == 0.0,
    };
    let bar = Rect { along: 0.0, depth: metrics.bar_top, width: metrics.span, height: metrics.bar_height };
    if count == 0 {
        if !result.needs_host_menu {
            let width = 56.0_f32.min(metrics.span);
            let rect = Rect { along: (metrics.span - width) * 0.5, width, ..bar };
            result.entry = Some(Entry { target: Target::Edit, rect });
        }
        return Ok(Some(result));
    }
    let inset = if metrics.span >= MIN_WIDTH + 2.0 * INSET { INSET } else { 0.0 };
    let mut available = (metrics.span - 2.0 * inset).max(0.0);
    if required > available || result.needs_host_menu {
        if !result.needs_host_menu {
            let width = MIN_WIDTH.min(available);
            let rect = Rect { along: metrics.span - inset - width, width, ..bar };
            result.entry = Some(Entry { target: Target::Overflow, rect });
        }
        available = (available - MIN_WIDTH - SECTION_GAP).max(0.0);
    }
    let mut used = 0.0;
    let mut shown = 0;
    let mut groups = 0;
    previous = None;
    for slot in ordered.iter().flatten() {
        let next = used + spacing(previous, slot.item.section) + slot.width;
        if next > available || result.needs_host_menu {
            break;
        }
        if previous != Some(slot.item.section) {
            groups += 1;
        }
        used = next;
        shown += 1;
        previous = Some(slot.item.section);
    }
    for (index, slot) in ordered.iter().flatten().skip(shown).enumerate() {
        result.overflow[index] = Some(slot.item);
    }
    if shown == 0 {
        return Ok(Some(result));
    }
    let mut growth = 0.0;
    let mut can_expand = false;
    for slot in ordered.iter().flatten().take(shown) {
        if slot.item.module == Module::Activity && !slot.item.compact {
            let expanded = (slot.width + available - used).min(ACTIVITY_MAX_WIDTH);
            can_expand = expanded >= ACTIVITY_MIN_WIDTH && bar.bottom() >= ACTIVITY_HEIGHT;
            if can_expand {
                growth = (expanded - slot.width).max(0.0);
            }
        }
    }
    let spare = (available - used - growth).max(0.0);
    let group_extra = if groups > 1 { spare / (groups - 1) as f32 } else { 0.0 };
    let mut cursor = inset + if groups == 1 { spare * 0.5 } else { 0.0 };
    let content_end = inset + available;
    previous = None;
    for (index, slot) in ordered.iter().flatten().take(shown).enumerate() {
        cursor += spacing(previous, slot.item.section);
        if previous.is_some() && previous != Some(slot.item.section) {
            cursor += group_extra;
        }
        let extra = if slot.item.module == Module::Activity { growth } else { 0.0 };
        cursor = cursor.min(content_end);
        let allocation =
            Rect { along: cursor, width: (slot.width + extra).min((content_end - cursor).max(0.0)), ..bar };
        let rest = Rect { width: slot.width.min(allocation.width), ..allocation };
        result.modules[index] = Some(ModuleArea { item: slot.item, rest, allocation });
        let section = &mut result.sections[section_index(slot.item.section)];
        *section = Some(match *section {
            Some(start) => Rect { width: allocation.end() - start.along, ..start },
            None => allocation,
        });
        if slot.item.module == Module::Activity {
            let can_expand = can_expand && allocation.width >= ACTIVITY_MIN_WIDTH;
            let height = if can_expand { ACTIVITY_HEIGHT.max(bar.height) } else { bar.height };
            let expanded = Rect {
                width: if can_expand { allocation.width } else { rest.width },
                depth: bar.bottom() - height,
                height,
                ..rest
            };
            result.activity =
                Some(Activity { rest, expanded, extra: expanded.width - rest.width, can_expand });
        }
        cursor = allocation.end();
        previous = Some(slot.item.section);
    }
    Ok(Some(result))
}

fn validate(items: &[Item], order: [Section; 3], metrics: Metrics) -> Result<(), Error> {
    if items.len() > MAX_MODULES {
        return Err(Error::TooManyItems);
    }
    if order[0] == order[1] || order[0] == order[2] || order[1] == order[2] {
        return Err(Error::InvalidSectionOrder);
    }
    for (index, item) in items.iter().enumerate() {
        if items[..index].iter().any(|before| before.module == item.module) {
            return Err(Error::DuplicateModule(item.module));
        }
        if item.width != 0 && !(32..=240).contains(&item.width) {
            return Err(Error::InvalidWidth(item.module));
        }
    }
    if [metrics.span, metrics.bar_top, metrics.bar_height, metrics.apps_envelope]
        .iter()
        .any(|value| !value.is_finite() || !(0.0..=MAX_EXTENT).contains(value))
        || metrics.bar_top + metrics.bar_height > MAX_EXTENT
    {
        return Err(Error::InvalidMetrics);
    }
    Ok(())
}

fn preferred_width(item: Item, apps_envelope: f32) -> f32 {
    if item.width != 0 {
        return item.width as f32;
    }
    if item.compact {
        return MIN_WIDTH;
    }
    match item.module {
        Module::Launcher | Module::Search | Module::Overview | Module::Controls => 36.0,
        Module::Apps => apps_envelope.max(MIN_WIDTH),
        Module::Tray => 32.0,
        Module::Activity => 96.0,
        Module::Clock | Module::Desktops => 80.0,
        Module::Weather => 104.0,
        Module::Resources => 112.0,
        Module::Wallpaper => 40.0,
    }
}

fn spacing(previous: Option<Section>, section: Section) -> f32 {
    match previous {
        None => 0.0,
        Some(previous) if previous == section => MODULE_GAP,
        Some(_) => SECTION_GAP,
    }
}

fn section_index(section: Section) -> usize {
    match section {
        Section::Tools => 0,
        Section::Apps => 1,
        Section::Status => 2,
    }
}

#[cfg(test)]
#[path = "custom_tests.rs"]
mod tests;
