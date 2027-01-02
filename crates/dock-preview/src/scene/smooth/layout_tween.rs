use harbor_dock_core::reflection::Edge;
use harbor_dock_core::{Motion, Rect, Spring};

const NODE_COUNT: usize = 5;

#[derive(Clone, Copy, Debug)]
pub(crate) enum Node {
    Tools,
    Apps,
    Status,
    Entry,
    Activity,
}

impl Node {
    fn index(self) -> usize {
        self as usize
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Map {
    pub scale: f32,
    pub origin: [f32; 2],
    pub edge: Edge,
    pub edge_dock: bool,
}

impl Map {
    fn valid(self) -> bool {
        self.scale.is_finite()
            && (0.25..=8.0).contains(&self.scale)
            && self.origin.iter().all(|value| value.is_finite())
    }

    pub(crate) fn screen(self, area: Rect) -> Option<Rect> {
        if !self.valid() || !valid(area) {
            return None;
        }
        let along = area.x * self.scale;
        let depth = area.y * self.scale;
        let width = area.width * self.scale;
        let height = area.height * self.scale;
        let [origin_x, origin_y] = self.origin;
        let mapped = match self.edge {
            Edge::Bottom => Rect {
                x: origin_x + along,
                y: origin_y + depth,
                width,
                height,
            },
            Edge::Top => Rect {
                x: origin_x + along,
                y: origin_y - depth - height,
                width,
                height,
            },
            Edge::Left => Rect {
                x: origin_x - depth - height,
                y: origin_y + along,
                width: height,
                height: width,
            },
            Edge::Right => Rect {
                x: origin_x + depth,
                y: origin_y + along,
                width: height,
                height: width,
            },
        };
        valid(mapped).then_some(mapped)
    }

    pub(crate) fn logical(self, area: Rect) -> Rect {
        let horizontal = area.x - self.origin[0];
        let vertical = area.y - self.origin[1];
        let (along, depth, width, height) = match self.edge {
            Edge::Bottom => (horizontal, vertical, area.width, area.height),
            Edge::Top => (horizontal, -vertical - area.height, area.width, area.height),
            Edge::Left => (vertical, -horizontal - area.width, area.height, area.width),
            Edge::Right => (vertical, horizontal, area.height, area.width),
        };
        Rect {
            x: along / self.scale,
            y: depth / self.scale,
            width: width / self.scale,
            height: height / self.scale,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Pose {
    axes: [Spring; 4],
    target: [f32; 4],
}

impl Pose {
    fn at(area: Rect) -> Self {
        let target = components(area);
        Self {
            axes: target.map(Spring::at),
            target,
        }
    }

    fn moving(self) -> bool {
        self.axes
            .iter()
            .zip(self.target)
            .any(|(axis, target)| axis.value != target || axis.velocity != 0.0)
    }

    fn retarget(&mut self, area: Rect, reflow: bool) {
        let target = components(area);
        if !reflow {
            for (index, next) in target.iter().copied().enumerate() {
                if self.target[index] != next {
                    if self.axes[index].value == self.target[index]
                        && self.axes[index].velocity == 0.0
                    {
                        self.axes[index] = Spring::at(next);
                    } else {
                        self.axes[index].value += next - self.target[index];
                    }
                }
            }
        }
        self.target = target;
        self.project();
    }

    fn project(&mut self) {
        for (index, axis) in self.axes.iter_mut().enumerate() {
            if !axis.value.is_finite()
                || !axis.velocity.is_finite()
                || (index >= 2 && axis.value <= 0.0)
            {
                *axis = Spring::at(self.target[index]);
            }
        }
        if !valid(self.rect()) {
            self.axes = self.target.map(Spring::at);
        }
    }

    fn step(&mut self, elapsed: f32, immediate: bool) {
        for (axis, target) in self.axes.iter_mut().zip(self.target) {
            if immediate {
                *axis = Spring::at(target);
            } else if elapsed.is_finite() && elapsed > 0.0 {
                axis.step(target, elapsed.min(0.05), Motion::Slide, false);
            }
        }
        self.project();
    }

    fn rect(self) -> Rect {
        let [horizontal, vertical, width, height] = self.axes.map(|axis| axis.value);
        Rect {
            x: horizontal,
            y: vertical,
            width,
            height,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct LayoutTween {
    nodes: [Option<Pose>; NODE_COUNT],
    map: Option<Map>,
    revision: Option<u64>,
    joined: bool,
    reflow: bool,
}

impl LayoutTween {
    pub(crate) fn reflow(&mut self) {
        self.reflow = true;
    }

    pub(crate) fn prepare(
        &mut self,
        map: Map,
        targets: [Option<Rect>; NODE_COUNT],
        revision: u64,
        joined: bool,
        immediate: bool,
    ) -> bool {
        if !map.valid() {
            *self = Self::default();
            return false;
        }
        let reset = self.map.is_some_and(|previous| {
            previous.edge != map.edge
                || previous.edge_dock != map.edge_dock
                || self.joined != joined
        });
        if reset {
            self.nodes = [None; NODE_COUNT];
        }
        let reflow = self.reflow || self.revision != Some(revision) || self.map != Some(map);
        for (node, target) in self.nodes.iter_mut().zip(targets) {
            match target.and_then(|area| map.screen(area)) {
                None => *node = None,
                Some(area) if immediate => *node = Some(Pose::at(area)),
                Some(area) => match node {
                    Some(pose) => pose.retarget(area, reflow),
                    None => *node = Some(Pose::at(area)),
                },
            }
        }
        self.map = Some(map);
        self.revision = Some(revision);
        self.joined = joined;
        self.reflow = false;
        self.moving()
    }

    pub(crate) fn step(&mut self, elapsed: f32, immediate: bool) -> bool {
        for pose in self.nodes.iter_mut().flatten() {
            if pose.moving() {
                pose.step(elapsed, immediate);
            }
        }
        self.moving()
    }

    pub(crate) fn moving(&self) -> bool {
        self.nodes.iter().flatten().any(|pose| pose.moving())
    }

    pub(crate) fn rect(&self, node: Node, fallback: Rect) -> Rect {
        match (self.map, self.nodes[node.index()]) {
            (Some(map), Some(pose)) => map.logical(pose.rect()),
            _ => fallback,
        }
    }
}

fn components(area: Rect) -> [f32; 4] {
    [area.x, area.y, area.width, area.height]
}

fn valid(area: Rect) -> bool {
    components(area).iter().all(|value| value.is_finite())
        && area.width > 0.0
        && area.height > 0.0
        && (area.x + area.width).is_finite()
        && (area.y + area.height).is_finite()
        && area.x + area.width > area.x
        && area.y + area.height > area.y
}

#[cfg(test)]
#[path = "layout_tween_tests.rs"]
mod tests;
