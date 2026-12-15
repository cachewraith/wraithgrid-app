//! Which window buttons the app draws, per desktop and window state (#89, #217). On macOS the
//! GPUI window was meant to show AppKit's traffic lights, but on a MacBook none showed (#217)
//! although gpui gives the window Titled|Closable|Miniaturizable|Resizable and nothing of ours
//! sits above AppKit's title bar. Since that can't be seen or proved from Linux, the app draws
//! its own macOS-style three dots where the lights go and hides AppKit's
//! (`WRAITHGRID_MAC_LIGHTS=native` keeps AppKit's instead, to test them on a Mac). In full
//! screen AppKit's own show in the bar that slides down, and the title drops their gap.

use crate::platform::Chrome;

/// The switch: `native` keeps AppKit's traffic lights; unset (or anything else) draws ours.
pub const MAC_LIGHTS_ENV: &str = "WRAITHGRID_MAC_LIGHTS";

/// Left of the title (logo, name) kept for the lights, in px (they don't follow the zoom).
pub const MAC_LIGHTS_GAP: f32 = 80.0;
/// Our dots: 12 px circles, 8 px apart, the first 12 px in (where AppKit's sit).
pub const MAC_DOT: f32 = 12.0;
pub const MAC_DOT_SPACING: f32 = 8.0;
pub const MAC_DOT_LEFT: f32 = 12.0;

/// Who draws the macOS window buttons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MacLights {
    /// Our three dots; AppKit's are hidden.
    #[default]
    Own,
    /// AppKit's traffic lights.
    Native,
}

impl MacLights {
    /// From `WRAITHGRID_MAC_LIGHTS`.
    pub fn from_env(value: Option<&str>) -> Self {
        match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            Some("native" | "appkit" | "system") => MacLights::Native,
            _ => MacLights::Own,
        }
    }
}

/// The window as the compositor / AppKit has it now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    /// The desktop draws the frame (server-side decorations).
    pub server: bool,
    /// Tiled against at least one screen edge (client-side decorations).
    pub tiled_edge: bool,
    pub fullscreen: bool,
}

/// What the title strip shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Buttons {
    /// Our close button (Windows / Linux look).
    pub close: bool,
    /// Our minimize and maximize buttons.
    pub min_max: bool,
    /// Our macOS three dots (close, minimize, full screen).
    pub mac_dots: bool,
    /// AppKit's own buttons hidden, as ours sit in their place.
    pub hide_native: bool,
    /// The title starts after `MAC_LIGHTS_GAP`, the lights' room.
    pub lights_gap: bool,
}

pub fn buttons(chrome: Chrome, frame: Frame, lights: MacLights) -> Buttons {
    match chrome {
        Chrome::Mac => {
            // Full screen: AppKit shows its lights in the bar that slides down; the title
            // moves back to the edge.
            let windowed = !frame.fullscreen;
            let own = windowed && lights == MacLights::Own;
            Buttons {
                mac_dots: own,
                hide_native: own,
                lights_gap: windowed,
                ..Buttons::default()
            }
        }
        Chrome::Tiling => Buttons {
            close: true,
            ..Buttons::default()
        },
        Chrome::Overlay => Buttons {
            close: true,
            min_max: true,
            ..Buttons::default()
        },
        Chrome::Custom => {
            let native_frame = frame.server;
            Buttons {
                close: !native_frame,
                min_max: !native_frame && !frame.tiled_edge,
                ..Buttons::default()
            }
        }
    }
}

/// The left edge of dot `i` (0 close, 1 minimize, 2 full screen), in px from the window's.
pub fn mac_dot_left(i: usize) -> f32 {
    MAC_DOT_LEFT + i as f32 * (MAC_DOT + MAC_DOT_SPACING)
}

/// Which dot is under (`x`, `y`) (window px) when they sit centred in a strip `strip_h` high;
/// None between and around them, where the strip moves the window.
pub fn mac_dot_at(x: f32, y: f32, strip_h: f32) -> Option<usize> {
    let top = (strip_h - MAC_DOT) / 2.0;
    if !(top..=top + MAC_DOT).contains(&y) {
        return None;
    }
    (0..3).find(|&i| (mac_dot_left(i)..=mac_dot_left(i) + MAC_DOT).contains(&x))
}

/// What the green dot does: full screen, or with ⌥ held zoom (fill the screen, windowed).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GreenAction {
    FullScreen,
    Zoom,
}

pub fn green_action(alt: bool) -> GreenAction {
    if alt {
        GreenAction::Zoom
    } else {
        GreenAction::FullScreen
    }
}

/// The dots wear their colours while the window is focused or the pointer is on them; else
/// they are grey, as AppKit's dim in a window in the background.
pub fn dots_lit(window_active: bool, hovered: bool) -> bool {
    window_active || hovered
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOWED: Frame = Frame {
        server: false,
        tiled_edge: false,
        fullscreen: false,
    };
    const FULL: Frame = Frame {
        server: false,
        tiled_edge: false,
        fullscreen: true,
    };

    #[test]
    fn switch_reads_the_env() {
        assert_eq!(MacLights::from_env(None), MacLights::Own);
        assert_eq!(MacLights::from_env(Some("")), MacLights::Own);
        assert_eq!(MacLights::from_env(Some("own")), MacLights::Own);
        assert_eq!(MacLights::from_env(Some("nonsense")), MacLights::Own);
        assert_eq!(MacLights::from_env(Some("native")), MacLights::Native);
        assert_eq!(MacLights::from_env(Some(" Native\n")), MacLights::Native);
        assert_eq!(MacLights::from_env(Some("appkit")), MacLights::Native);
    }

    #[test]
    fn mac_windowed_draws_our_dots_and_hides_appkits() {
        let b = buttons(Chrome::Mac, WINDOWED, MacLights::Own);
        assert!(b.mac_dots && b.hide_native && b.lights_gap);
        // Never the Windows-style buttons on a Mac.
        assert!(!b.close && !b.min_max);
    }

    #[test]
    fn mac_native_keeps_appkits_and_the_gap() {
        let b = buttons(Chrome::Mac, WINDOWED, MacLights::Native);
        assert!(!b.mac_dots && !b.hide_native && b.lights_gap);
        assert!(!b.close && !b.min_max);
    }

    #[test]
    fn mac_full_screen_shows_appkits_and_drops_the_gap() {
        for lights in [MacLights::Own, MacLights::Native] {
            assert_eq!(buttons(Chrome::Mac, FULL, lights), Buttons::default());
        }
    }

    #[test]
    fn other_desktops_are_unchanged() {
        let none = MacLights::Own;
        let b = buttons(Chrome::Overlay, WINDOWED, none);
        assert!(b.close && b.min_max && !b.mac_dots && !b.hide_native && !b.lights_gap);
        let b = buttons(Chrome::Tiling, WINDOWED, none);
        assert!(b.close && !b.min_max && !b.mac_dots);
        let b = buttons(Chrome::Custom, WINDOWED, none);
        assert!(b.close && b.min_max && !b.mac_dots);
        // Tiled against an edge: no maximize; a desktop-drawn frame: none of ours.
        let tiled = Frame {
            tiled_edge: true,
            ..WINDOWED
        };
        let b = buttons(Chrome::Custom, tiled, none);
        assert!(b.close && !b.min_max);
        let server = Frame {
            server: true,
            ..WINDOWED
        };
        let b = buttons(Chrome::Custom, server, none);
        assert!(!b.close && !b.min_max);
        // The switch only matters on a Mac.
        assert_eq!(
            buttons(Chrome::Custom, WINDOWED, MacLights::Native),
            buttons(Chrome::Custom, WINDOWED, MacLights::Own)
        );
    }

    #[test]
    fn dots_sit_where_appkits_lights_go() {
        assert_eq!(mac_dot_left(0), 12.0);
        assert_eq!(mac_dot_left(1), 32.0);
        assert_eq!(mac_dot_left(2), 52.0);
        // The last ends before the title's gap.
        assert!(mac_dot_left(2) + MAC_DOT < MAC_LIGHTS_GAP);
    }

    #[test]
    fn finds_the_dot_under_the_pointer() {
        // A 36 px strip: the dots span y 12..24.
        assert_eq!(mac_dot_at(18.0, 18.0, 36.0), Some(0));
        assert_eq!(mac_dot_at(38.0, 13.0, 36.0), Some(1));
        assert_eq!(mac_dot_at(63.5, 23.5, 36.0), Some(2));
        // Between the dots, left of them, above them, past them: the strip's.
        assert_eq!(mac_dot_at(28.0, 18.0, 36.0), None);
        assert_eq!(mac_dot_at(6.0, 18.0, 36.0), None);
        assert_eq!(mac_dot_at(18.0, 5.0, 36.0), None);
        assert_eq!(mac_dot_at(70.0, 18.0, 36.0), None);
        // The sign-in gate's 40 px strip moves them down 2 px.
        assert_eq!(mac_dot_at(18.0, 25.5, 40.0), Some(0));
        assert_eq!(mac_dot_at(18.0, 12.5, 40.0), None);
    }

    #[test]
    fn green_and_dimming() {
        assert_eq!(green_action(false), GreenAction::FullScreen);
        assert_eq!(green_action(true), GreenAction::Zoom);
        assert!(dots_lit(true, false));
        assert!(dots_lit(false, true));
        assert!(!dots_lit(false, false));
    }
}
