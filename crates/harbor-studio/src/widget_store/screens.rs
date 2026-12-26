use super::WidgetPlacement;
use harbor_app_preferences::display::{connected, selected, Target};

impl WidgetPlacement {
    fn anchor_on(&mut self, displays: &[Target]) {
        let (Some(left), Some(top)) = (self.x, self.y) else {
            return;
        };
        let center_x = left.saturating_add(self.width.unwrap_or_default() / 2);
        let center_y = top.saturating_add(self.height.unwrap_or_default() / 2);
        self.display_anchor = displays
            .iter()
            .find(|screen| {
                (screen.left..screen.left.saturating_add(screen.width)).contains(&center_x)
                    && (screen.top..screen.top.saturating_add(screen.height)).contains(&center_y)
            })
            .map(|screen| {
                (
                    screen.key.clone(),
                    left.saturating_sub(screen.left),
                    top.saturating_sub(screen.top),
                )
            });
    }

    pub(crate) fn remember_display(&mut self) {
        self.anchor_on(&connected());
    }

    fn projected(&self, displays: &[Target]) -> Option<(i32, i32)> {
        if let Some((key, offset_x, offset_y)) = &self.display_anchor {
            if let Some(display) = selected(key, displays) {
                let width = self.width.unwrap_or(1).clamp(1, 1280);
                let height = self.height.unwrap_or(1).clamp(1, 960);
                return Some((
                    display
                        .left
                        .saturating_add((*offset_x).clamp(0, (display.width - width).max(0))),
                    display
                        .top
                        .saturating_add((*offset_y).clamp(0, (display.height - height).max(0))),
                ));
            }
        }
        Some((self.x?, self.y?))
    }

    pub(crate) fn position(&self) -> Option<(i32, i32)> {
        self.projected(&connected())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(key: &str, left: i32, primary: bool) -> Target {
        Target {
            key: key.into(),
            left,
            primary,
            width: 1920,
            height: 1080,
            ..Default::default()
        }
    }

    #[test]
    fn unplug_reorder_and_reconnect_preserve_preferred_screen_across_restart() {
        let mut placement = WidgetPlacement {
            x: Some(-400),
            y: Some(580),
            width: Some(360),
            height: Some(250),
            ..Default::default()
        };
        let original = [screen("main", 0, true), screen("side", -1920, false)];
        assert_eq!(placement.projected(&original), Some((-400, 580)));
        placement.anchor_on(&original);
        let small = Target {
            width: 1024,
            height: 720,
            ..screen("main", 0, true)
        };
        assert_eq!(placement.projected(&[small]), Some((664, 470)));
        let restored: WidgetPlacement =
            serde_json::from_slice(&serde_json::to_vec(&placement).unwrap()).unwrap();
        let reordered = [screen("side", 0, true), screen("main", 1920, false)];
        assert_eq!(restored.projected(&reordered), Some((1520, 580)));
        assert_eq!(restored.projected(&original), Some((-400, 580)));
        assert_eq!(placement, restored);
    }
}
