//! Resizable 3-pane + bottom panel shell layout state and responsive viewport classification.

pub const SIDEBAR_MIN_WIDTH: f32 = 180.0;
pub const SIDEBAR_MAX_WIDTH: f32 = 360.0;
pub const SIDEBAR_COLLAPSED_WIDTH: f32 = 56.0;

pub const INSPECTOR_MIN_WIDTH: f32 = 220.0;
pub const INSPECTOR_MAX_WIDTH: f32 = 380.0;

pub const BOTTOM_PANEL_MIN_HEIGHT: f32 = 110.0;
pub const BOTTOM_PANEL_MAX_HEIGHT: f32 = 320.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewportMode {
    Compact,
    Medium,
    Wide,
}

impl ViewportMode {
    pub fn from_width(width: f32) -> Self {
        if width < 860.0 {
            Self::Compact
        } else if width < 1180.0 {
            Self::Medium
        } else {
            Self::Wide
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Compact => "Compact",
            Self::Medium => "Medium",
            Self::Wide => "Wide",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShellLayoutState {
    pub sidebar_open: bool,
    pub sidebar_width: f32,
    pub nav_collapsed: bool,
    pub inspector_open: bool,
    pub inspector_width: f32,
    pub bottom_panel_open: bool,
    pub bottom_panel_height: f32,
}

impl Default for ShellLayoutState {
    fn default() -> Self {
        Self {
            sidebar_open: true,
            sidebar_width: 236.0,
            nav_collapsed: false,
            inspector_open: true,
            inspector_width: 268.0,
            bottom_panel_open: true,
            bottom_panel_height: 164.0,
        }
    }
}

impl ShellLayoutState {
    pub fn effective_sidebar_width(&self) -> f32 {
        if self.nav_collapsed {
            SIDEBAR_COLLAPSED_WIDTH
        } else {
            self.sidebar_width
        }
    }

    pub fn resize_sidebar(&mut self, delta: f32) -> f32 {
        if self.nav_collapsed {
            return SIDEBAR_COLLAPSED_WIDTH;
        }
        self.sidebar_width = (self.sidebar_width + delta).clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH);
        self.sidebar_width
    }

    /// Dragging the inspector's left handle to the left (negative delta) widens the inspector.
    pub fn resize_inspector(&mut self, delta: f32) -> f32 {
        self.inspector_width =
            (self.inspector_width - delta).clamp(INSPECTOR_MIN_WIDTH, INSPECTOR_MAX_WIDTH);
        self.inspector_width
    }

    /// Dragging the bottom panel's top handle upward (negative delta) increases its height.
    pub fn resize_bottom_panel(&mut self, delta: f32) -> f32 {
        self.bottom_panel_height = (self.bottom_panel_height - delta)
            .clamp(BOTTOM_PANEL_MIN_HEIGHT, BOTTOM_PANEL_MAX_HEIGHT);
        self.bottom_panel_height
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewport_breakpoints_classify_correctly() {
        assert_eq!(ViewportMode::from_width(780.0), ViewportMode::Compact);
        assert_eq!(ViewportMode::from_width(900.0), ViewportMode::Medium);
        assert_eq!(ViewportMode::from_width(1280.0), ViewportMode::Wide);
    }

    #[test]
    fn pane_resize_respects_clamp_bounds() {
        let mut state = ShellLayoutState::default();
        assert_eq!(state.resize_sidebar(-500.0), SIDEBAR_MIN_WIDTH);
        assert_eq!(state.resize_sidebar(900.0), SIDEBAR_MAX_WIDTH);

        assert_eq!(state.resize_inspector(500.0), INSPECTOR_MIN_WIDTH);
        assert_eq!(state.resize_inspector(-500.0), INSPECTOR_MAX_WIDTH);

        assert_eq!(state.resize_bottom_panel(500.0), BOTTOM_PANEL_MIN_HEIGHT);
        assert_eq!(state.resize_bottom_panel(-500.0), BOTTOM_PANEL_MAX_HEIGHT);
    }
}
