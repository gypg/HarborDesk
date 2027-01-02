#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ScreenPoint {
    pub(crate) horizontal: i32,
    pub(crate) vertical: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ScreenRect {
    pub(crate) left: i32,
    pub(crate) top: i32,
    pub(crate) right: i32,
    pub(crate) bottom: i32,
}

impl ScreenRect {
    pub(super) fn contains(self, point: ScreenPoint) -> bool {
        point.horizontal >= self.left && point.horizontal < self.right
            && point.vertical >= self.top && point.vertical < self.bottom
    }

    fn entry_edge(self, origin: ScreenPoint) -> Option<i32> {
        if self.left >= self.right || self.top >= self.bottom {
            None
        } else if origin.horizontal < self.left {
            Some(self.left)
        } else if origin.horizontal > self.right {
            Some(self.right)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HoverDecision {
    Apply(Option<usize>),
    RetainSubmenu,
}

#[derive(Debug)]
struct Aim {
    parent_row: usize,
    origin: ScreenPoint,
    previous: ScreenPoint,
    child: ScreenRect,
    deadline_ms: Option<u64>,
}

#[derive(Debug, Default)]
pub(crate) struct HoverIntent {
    aim: Option<Aim>,
}

impl HoverIntent {
    pub(crate) const GRACE_MS: u64 = 300;

    pub(crate) fn arm(
        &mut self,
        parent_row: usize,
        origin: ScreenPoint,
        child: ScreenRect,
    ) {
        self.aim = child.entry_edge(origin).map(|_| Aim {
            parent_row,
            origin,
            previous: origin,
            child,
            deadline_ms: None,
        });
    }

    pub(crate) fn cancel(&mut self) {
        self.aim = None;
    }

    pub(crate) fn deadline_reached(&self, now_ms: u64) -> bool {
        self.aim
            .as_ref()
            .and_then(|aim| aim.deadline_ms)
            .is_some_and(|deadline| now_ms >= deadline)
    }

    pub(crate) fn consider(
        &mut self,
        raw_hit: Option<usize>,
        point: ScreenPoint,
        now_ms: u64,
    ) -> HoverDecision {
        let Some(aim) = self.aim.as_mut() else {
            return HoverDecision::Apply(raw_hit);
        };
        if raw_hit == Some(aim.parent_row) {
            aim.origin = point;
            aim.previous = point;
            aim.deadline_ms = None;
            return HoverDecision::Apply(raw_hit);
        }
        let Some(edge) = aim.child.entry_edge(aim.origin) else {
            self.aim = None;
            return HoverDecision::Apply(raw_hit);
        };
        let direction = if edge > aim.origin.horizontal { 1_i64 } else { -1_i64 };
        let progress = (i64::from(point.horizontal) - i64::from(aim.previous.horizontal))
            * direction;
        let forward = progress > 0 || progress == 0 && aim.deadline_ms.is_some();
        let before_edge = (i64::from(edge) - i64::from(point.horizontal)) * direction >= 0;
        let after_origin = (i64::from(point.horizontal) - i64::from(aim.origin.horizontal))
            * direction >= 0;
        let upper = ScreenPoint { horizontal: edge, vertical: aim.child.top };
        let lower = ScreenPoint { horizontal: edge, vertical: aim.child.bottom - 1 };
        let expired = aim.deadline_ms.is_some_and(|deadline| now_ms >= deadline);
        if !forward || !before_edge || !after_origin || expired
            || !inside_triangle(point, aim.origin, upper, lower)
        {
            self.aim = None;
            return HoverDecision::Apply(raw_hit);
        }
        aim.previous = point;
        aim.deadline_ms.get_or_insert_with(|| now_ms.saturating_add(Self::GRACE_MS));
        HoverDecision::RetainSubmenu
    }
}

fn oriented_area(first: ScreenPoint, second: ScreenPoint, point: ScreenPoint) -> i128 {
    let horizontal_edge = i128::from(second.horizontal) - i128::from(first.horizontal);
    let vertical_edge = i128::from(second.vertical) - i128::from(first.vertical);
    let horizontal_point = i128::from(point.horizontal) - i128::from(first.horizontal);
    let vertical_point = i128::from(point.vertical) - i128::from(first.vertical);
    horizontal_edge * vertical_point - vertical_edge * horizontal_point
}

fn inside_triangle(
    point: ScreenPoint,
    origin: ScreenPoint,
    upper: ScreenPoint,
    lower: ScreenPoint,
) -> bool {
    let areas = [
        oriented_area(origin, upper, point),
        oriented_area(upper, lower, point),
        oriented_area(lower, origin, point),
    ];
    !areas.iter().any(|area| *area < 0) || !areas.iter().any(|area| *area > 0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PaneKind {
    Root,
    Child,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FocusTarget {
    pub(crate) pane: PaneKind,
    pub(crate) row: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FocusToken {
    pub(crate) session_id: u64,
    pub(crate) generation: u64,
    pub(crate) target: FocusTarget,
}

#[derive(Debug)]
struct ChildRows {
    parent_row: usize,
    interactive: Vec<bool>,
}

#[derive(Debug)]
pub(crate) struct MenuFocus {
    session_id: u64,
    generation: u64,
    root: Vec<bool>,
    child: Option<ChildRows>,
    focused: Option<FocusTarget>,
}

impl MenuFocus {
    pub(crate) fn new(session_id: u64, root: Vec<bool>) -> Self {
        Self { session_id, generation: 1, root, child: None, focused: None }
    }

    pub(crate) fn focused(&self) -> Option<FocusTarget> {
        self.focused
    }

    pub(super) fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn set_focus(&mut self, target: FocusTarget) -> bool {
        if !self.is_interactive(target) {
            return false;
        }
        self.focused = Some(target);
        true
    }

    pub(crate) fn step(&mut self, forward: bool) -> Option<FocusTarget> {
        let pane = if self.child.is_some() { PaneKind::Child } else { PaneKind::Root };
        let current = self.focused.filter(|target| target.pane == pane).map(|target| target.row);
        let valid: Vec<usize> = self.rows(pane)?
            .iter()
            .enumerate()
            .filter_map(|(index, interactive)| interactive.then_some(index))
            .collect();
        if valid.is_empty() {
            return None;
        }
        let position = current.and_then(|index| valid.iter().position(|row| *row == index));
        let next = match (position, forward) {
            (Some(position), true) => (position + 1) % valid.len(),
            (Some(0), false) | (None, false) => valid.len() - 1,
            (Some(position), false) => position - 1,
            (None, true) => 0,
        };
        let target = FocusTarget { pane, row: valid[next] };
        self.focused = Some(target);
        Some(target)
    }

    pub(crate) fn child_opened(
        &mut self,
        parent_row: usize,
        interactive: Vec<bool>,
        select_first: bool,
    ) -> bool {
        let parent = FocusTarget { pane: PaneKind::Root, row: parent_row };
        if !self.is_interactive(parent) {
            return false;
        }
        self.advance_generation();
        self.child = Some(ChildRows { parent_row, interactive });
        self.focused = Some(parent);
        if select_first {
            let _ = self.enter_child();
        }
        true
    }

    pub(crate) fn enter_child(&mut self) -> Option<FocusTarget> {
        let row = self.child.as_ref()?.interactive.iter().position(|interactive| *interactive)?;
        let target = FocusTarget { pane: PaneKind::Child, row };
        self.focused = Some(target);
        Some(target)
    }

    pub(crate) fn close_child(&mut self) -> bool {
        let Some(child) = self.child.take() else {
            return false;
        };
        self.advance_generation();
        self.focused = Some(FocusTarget { pane: PaneKind::Root, row: child.parent_row });
        true
    }

    pub(crate) fn token_for(&self, target: FocusTarget) -> Option<FocusToken> {
        self.is_interactive(target).then_some(FocusToken {
            session_id: self.session_id,
            generation: self.generation,
            target,
        })
    }

    pub(crate) fn resolve(&self, token: FocusToken) -> Option<FocusTarget> {
        (token.session_id == self.session_id
            && token.generation == self.generation
            && self.is_interactive(token.target))
            .then_some(token.target)
    }

    fn rows(&self, pane: PaneKind) -> Option<&[bool]> {
        match pane {
            PaneKind::Root => Some(&self.root),
            PaneKind::Child => self.child.as_ref().map(|child| child.interactive.as_slice()),
        }
    }

    fn is_interactive(&self, target: FocusTarget) -> bool {
        self.rows(target.pane)
            .and_then(|rows| rows.get(target.row))
            .copied()
            .unwrap_or(false)
    }

    fn advance_generation(&mut self) {
        self.generation = self.generation.checked_add(1).expect("menu generation exhausted");
    }
}

#[derive(Debug, Default)]
pub(crate) struct EscapeEdge {
    down: bool,
}

impl EscapeEdge {
    pub(super) fn key_event(&mut self, down: bool, repeat: bool) -> bool {
        self.observe(down) && !repeat
    }

    pub(crate) fn observe(&mut self, down: bool) -> bool {
        let pressed = down && !self.down;
        self.down = down;
        pressed
    }
}

#[cfg(test)]
#[path = "interaction_tests.rs"]
mod tests;
