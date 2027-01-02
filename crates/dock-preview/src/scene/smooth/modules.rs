use super::{custom, Areas, Module, Rect, Scene, Section, Zone, VISIBLE};
use crate::scene::Tile;

#[cfg(test)]
mod tests;

impl From<Module> for Zone {
    fn from(module: Module) -> Self {
        match module {
            Module::Launcher => Self::Launcher,
            Module::Search => Self::Search,
            Module::Overview => Self::Overview,
            Module::Apps => Self::Apps,
            Module::Tray => Self::Tray,
            Module::Activity => Self::Activity,
            Module::Controls => Self::Controls,
            Module::Clock => Self::Clock,
            Module::Weather => Self::Weather,
            Module::Resources => Self::Resources,
            Module::Wallpaper => Self::Wallpaper,
            Module::Desktops => Self::Desktops,
        }
    }
}

fn bounds(area: custom::Rect) -> Rect {
    Rect { x: area.along, y: area.depth, width: area.width, height: area.height }
}

impl Scene {
    pub(super) fn fit_modules(&mut self, width: f32, fixed: f32) -> f32 {
        let capacity = custom::app_capacity(&self.smooth_items, &self.hidden_modules, self.canvas_width);
        let icons = self.kinds.iter().filter(|tile| **tile == Tile::Icon).count();
        let variable = width - fixed + icons as f32 * self.full_icon_size() * (self.max_scale() - 1.);
        let reserve = fixed + 40.1;
        let density = ((capacity.unwrap_or(0.) - reserve) / variable.max(1.)).min(1.);
        let menu = density < 0.72;
        let apps_envelope = if menu { custom::MIN_WIDTH } else { reserve + variable * density };
        let metrics = custom::Metrics {
            span: self.canvas_width,
            bar_top: self.bar_top(),
            bar_height: self.bar_height(),
            apps_envelope,
        };
        self.custom = custom::geometry(&self.smooth_items, &self.hidden_modules, self.section_order, metrics)
            .ok()
            .flatten();
        if let Some(layout) = &mut self.custom {
            layout.force_apps_menu = menu;
        }
        if menu { width } else { fixed + (width - fixed) * density }
    }

    pub(crate) fn overflow_modules(&self) -> impl Iterator<Item = Module> + '_ {
        self.custom.iter().flat_map(custom::Geometry::menu_entries).filter_map(|entry| match entry {
            custom::MenuEntry::Module(module) => Some(module),
            custom::MenuEntry::Edit => None,
        })
    }

    pub(super) fn module_areas(&self, layout: &custom::Geometry, count: usize) -> Areas {
        let islands = [Section::Tools, Section::Apps, Section::Status]
            .map(|section| layout.section(section).map(bounds).unwrap_or_default());
        let mut areas = Areas {
            islands,
            buttons: [Zone::Launcher, Zone::Search, Zone::Overview, Zone::Tray, Zone::Activity, Zone::Controls]
                .map(|zone| (zone, Rect::default())),
            extra: [None; 7],
            pins: [None; VISIBLE + 1],
            entry: layout.entry.map(|entry| bounds(entry.rect)),
            can_expand: layout.activity.is_some_and(|activity| activity.can_expand),
        };
        let mut extra = 0;
        for area in layout.modules() {
            let zone = Zone::from(area.item.module);
            let mut rect = bounds(area.rest);
            match zone {
                Zone::Apps if self.apps_visible() => continue,
                Zone::Activity => {
                    if let Some(activity) = layout.activity {
                        rect = bounds(activity.at(self.capsule.phase()));
                    }
                }
                Zone::Tray if !area.item.compact && count > 0 => {
                    let cell = (3200. / self.strip.size.scale.max(1) as f32).clamp(32., 48.);
                    let slots = ((rect.width - 32.) / cell).floor() as usize;
                    let slots = slots.min(count).min(VISIBLE + 1);
                    let shown = if slots < count || count > VISIBLE { slots.saturating_sub(1) } else { slots };
                    rect.width -= cell * slots as f32;
                    for index in 0..slots {
                        let pin = if index < shown { Zone::Favorite(index) } else { Zone::Overflow(count - shown) };
                        let start = rect.x + rect.width + index as f32 * cell;
                        areas.pins[index] = Some((pin, Rect { x: start, width: cell, ..rect }));
                    }
                }
                _ => {}
            }
            if let Some((_, button)) = areas.buttons.iter_mut().find(|(target, _)| *target == zone) {
                *button = rect;
            } else {
                areas.extra[extra] = Some((zone, rect));
                extra += 1;
            }
        }
        if let Some(entry) = layout.entry {
            let zone = if entry.target == custom::Target::Edit { Zone::Edit } else { Zone::More };
            areas.extra[extra] = Some((zone, bounds(entry.rect)));
        }
        areas
    }
}
