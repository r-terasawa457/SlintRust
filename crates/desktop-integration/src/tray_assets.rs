//! Dynamic RGBA8 icon generation and window-close policy helpers for
//! Slint 1.19's built-in `SystemTrayIcon` (Linux `ksni`, Windows `Shell_NotifyIconW`).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayStatusKind {
    Normal,
    Busy,
    Alert,
}

impl TrayStatusKind {
    pub fn next(self) -> Self {
        match self {
            Self::Normal => Self::Busy,
            Self::Busy => Self::Alert,
            Self::Alert => Self::Normal,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Busy => "Busy",
            Self::Alert => "Alert",
        }
    }

    fn badge_rgba(self) -> [u8; 4] {
        match self {
            Self::Normal => [34, 197, 94, 255], // emerald
            Self::Busy => [59, 130, 246, 255],  // blue
            Self::Alert => [245, 158, 11, 255], // amber
        }
    }
}

/// Action taken when the user clicks the main window close button (`X`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAction {
    HideToTray,
    QuitApp,
}

/// Decide whether closing the main window should hide to tray or quit the app.
pub fn resolve_close_action(tray_visible: bool, minimize_to_tray: bool) -> CloseAction {
    if tray_visible && minimize_to_tray {
        CloseAction::HideToTray
    } else {
        CloseAction::QuitApp
    }
}

/// Generate a crisp 32x32 RGBA8 tray icon with a status indicator dot in the
/// bottom-right corner. Suitable for `slint::SharedPixelBuffer::clone_from_slice`.
pub fn generate_tray_icon_rgba(status: TrayStatusKind) -> (u32, u32, Vec<u8>) {
    const SIZE: u32 = 32;
    let mut pixels = vec![0u8; (SIZE * SIZE * 4) as usize];
    let badge = status.badge_rgba();

    for y in 0..SIZE {
        for x in 0..SIZE {
            let idx = ((y * SIZE + x) * 4) as usize;
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;

            // Main rounded-square app glyph (4..28)
            let in_box = (3.0..29.0).contains(&fx) && (3.0..29.0).contains(&fy);
            let corner_dx = (fx - 16.0).abs() - 8.5;
            let corner_dy = (fy - 16.0).abs() - 8.5;
            let in_rounded = in_box
                && (corner_dx <= 0.0
                    || corner_dy <= 0.0
                    || (corner_dx * corner_dx + corner_dy * corner_dy) <= 4.5 * 4.5);

            // Inner "S" geometric bars
            let in_s = (9.0..23.0).contains(&fx)
                && ((8.0..11.5).contains(&fy)
                    || (14.5..17.5).contains(&fy)
                    || (20.5..24.0).contains(&fy))
                || ((9.0..12.5).contains(&fx) && (8.0..17.5).contains(&fy))
                || ((19.5..23.0).contains(&fx) && (14.5..24.0).contains(&fy));

            // Status dot at bottom-right (center 24.5, 24.5, radius 5.2)
            let bdx = fx - 24.5;
            let bdy = fy - 24.5;
            let bdist2 = bdx * bdx + bdy * bdy;

            let color = if bdist2 <= 4.2 * 4.2 {
                badge
            } else if bdist2 <= 5.6 * 5.6 {
                [15, 23, 42, 255] // crisp dark ring around status badge
            } else if in_rounded {
                if in_s {
                    [248, 250, 252, 255]
                } else {
                    // Subtle diagonal gradient indigo -> sky
                    let t = ((x + y) as f32 / 64.0).clamp(0.0, 1.0);
                    let r = (37.0 + t * 14.0) as u8;
                    let g = (99.0 + t * 50.0) as u8;
                    let b = (235.0 - t * 20.0) as u8;
                    [r, g, b, 255]
                }
            } else {
                [0, 0, 0, 0]
            };

            pixels[idx..idx + 4].copy_from_slice(&color);
        }
    }

    (SIZE, SIZE, pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_icon_has_expected_rgba_size_and_distinct_status_colors() {
        let (w1, h1, p_norm) = generate_tray_icon_rgba(TrayStatusKind::Normal);
        let (w2, h2, p_alert) = generate_tray_icon_rgba(TrayStatusKind::Alert);
        assert_eq!((w1, h1), (32, 32));
        assert_eq!((w2, h2), (32, 32));
        assert_eq!(p_norm.len(), 32 * 32 * 4);
        assert_ne!(p_norm, p_alert);
    }

    #[test]
    fn close_policy_respects_tray_visibility() {
        assert_eq!(resolve_close_action(true, true), CloseAction::HideToTray);
        assert_eq!(resolve_close_action(false, true), CloseAction::QuitApp);
        assert_eq!(resolve_close_action(true, false), CloseAction::QuitApp);
    }
}
