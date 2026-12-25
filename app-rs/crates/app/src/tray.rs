//! The tray icon (`keepInTray` in app.ts, `sys/tray.rs` in 2.16): shown while the window is
//! closed but agents (or scheduled jobs) keep the app running, and for Start in tray. Its menu
//! says how many agents run and opens the window again or quits; a click opens the window.
//! Linux speaks StatusNotifierItem over D-Bus (`ksni`), and only when a StatusNotifierWatcher
//! answers: without one the icon could never be clicked, so there is no tray and the caller
//! doesn't hide the window (#259). macOS and Windows use `tray-icon` (the crate Tauri's tray is).

use futures::channel::mpsc::UnboundedSender;

/// What the tray asks the window side to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayCommand {
    Open,
    StopAndQuit,
    QuitKeep,
}

/// The menu's first line.
fn count_text(live: usize) -> String {
    wraithgrid_i18n::tn!(live, "{n} agent running", "{n} agents running")
}

/// The menu's items by id (`tray-icon` reports a chosen item by its id).
#[cfg_attr(target_os = "linux", allow(dead_code))]
fn command_for(id: &str) -> Option<TrayCommand> {
    match id {
        "open" => Some(TrayCommand::Open),
        "stop" => Some(TrayCommand::StopAndQuit),
        "keep" => Some(TrayCommand::QuitKeep),
        _ => None,
    }
}

/// The app icon at `size`×`size`, RGBA, each tray pixel the average of its square of source
/// pixels (a box filter).
fn icon_rgba(size: usize) -> Option<Vec<u8>> {
    const PNG: &[u8] = include_bytes!("../../../../build/icon.png");
    let decoder = png::Decoder::new(std::io::Cursor::new(PNG));
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    let (w, h) = (info.width as usize, info.height as usize);
    let mut data = Vec::with_capacity(size * size * 4);
    for ty in 0..size {
        for tx in 0..size {
            let (x0, x1) = (tx * w / size, ((tx + 1) * w / size).max(tx * w / size + 1));
            let (y0, y1) = (ty * h / size, ((ty + 1) * h / size).max(ty * h / size + 1));
            let mut sum = [0u32; 4];
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = &buf[(y * w + x) * 4..][..4];
                    for (s, v) in sum.iter_mut().zip(p) {
                        *s += u32::from(*v);
                    }
                }
            }
            let n = ((x1 - x0) * (y1 - y0)) as u32;
            data.extend(sum.map(|s| (s / n) as u8));
        }
    }
    Some(data)
}

#[cfg(target_os = "linux")]
mod imp {
    use super::{count_text, icon_rgba, TrayCommand, UnboundedSender};
    use ksni::blocking::{Handle, TrayMethods};
    use ksni::menu::{MenuItem, StandardItem};
    use ksni::{Icon, ToolTip, Tray as KsniTray};
    use wraithgrid_i18n::t;

    struct WgTray {
        live: usize,
        tx: UnboundedSender<TrayCommand>,
        icon: Vec<Icon>,
    }

    impl WgTray {
        fn send(&self, c: TrayCommand) {
            let _ = self.tx.unbounded_send(c);
        }
    }

    impl KsniTray for WgTray {
        fn id(&self) -> String {
            "wraithgrid".into()
        }

        fn title(&self) -> String {
            "Wraithgrid".into()
        }

        fn icon_name(&self) -> String {
            "wraithgrid".into()
        }

        fn icon_pixmap(&self) -> Vec<Icon> {
            self.icon.clone()
        }

        fn tool_tip(&self) -> ToolTip {
            ToolTip {
                title: t!("Wraithgrid: agents running").into(),
                ..Default::default()
            }
        }

        fn activate(&mut self, _x: i32, _y: i32) {
            self.send(TrayCommand::Open);
        }

        fn menu(&self) -> Vec<MenuItem<Self>> {
            let item = |label: &str, c: TrayCommand| {
                StandardItem {
                    label: label.into(),
                    activate: Box::new(move |t: &mut Self| t.send(c)),
                    ..Default::default()
                }
                .into()
            };
            vec![
                StandardItem {
                    label: count_text(self.live),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
                MenuItem::Separator,
                item(t!("Open Wraithgrid"), TrayCommand::Open),
                item(t!("Stop all agents and quit"), TrayCommand::StopAndQuit),
                item(t!("Quit, keep agents running"), TrayCommand::QuitKeep),
            ]
        }
    }

    /// The app icon at 22×22 (Electron's Linux tray size), ARGB in network order.
    fn icon() -> Vec<Icon> {
        const SIZE: usize = 22;
        let Some(rgba) = icon_rgba(SIZE) else {
            return vec![];
        };
        let data = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[3], p[0], p[1], p[2]])
            .collect();
        vec![Icon {
            width: SIZE as i32,
            height: SIZE as i32,
            data,
        }]
    }

    pub struct Tray(Handle<WgTray>);

    impl Tray {
        /// The icon, or None when no StatusNotifierWatcher (or host) answers: then there would
        /// be no way back to a hidden window (2.16 `tray::available`).
        pub fn show(tx: UnboundedSender<TrayCommand>) -> Option<Tray> {
            let tray = WgTray {
                live: 0,
                tx,
                icon: icon(),
            };
            match tray.assume_sni_available(false).spawn() {
                Ok(h) => Some(Tray(h)),
                Err(e) => {
                    eprintln!("[wraithgrid] tray: {e}");
                    None
                }
            }
        }

        pub fn set_live(&self, live: usize) {
            self.0.update(|t| t.live = live);
        }
    }

    impl Drop for Tray {
        fn drop(&mut self) {
            drop(self.0.shutdown());
        }
    }
}

#[cfg(any(target_os = "macos", windows))]
mod imp {
    use super::{command_for, count_text, icon_rgba, TrayCommand, UnboundedSender};
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
    use wraithgrid_i18n::t;

    /// 32 px: Windows scales it to the tray's 16 (or 24/32 at higher DPI); macOS shows it at
    /// the menu bar's height.
    const SIZE: u32 = 32;

    pub struct Tray {
        _icon: TrayIcon,
        count: MenuItem,
    }

    impl Tray {
        /// The icon in the menu bar (macOS) or notification area (Windows), on the main thread.
        pub fn show(tx: UnboundedSender<TrayCommand>) -> Option<Tray> {
            let count = MenuItem::with_id("count", count_text(0), false, None);
            let open = MenuItem::with_id("open", t!("Open Wraithgrid"), true, None);
            let stop = MenuItem::with_id("stop", t!("Stop all agents and quit"), true, None);
            let keep = MenuItem::with_id("keep", t!("Quit, keep agents running"), true, None);
            let sep = PredefinedMenuItem::separator();
            let menu = Menu::new();
            if let Err(e) = menu.append_items(&[&count, &sep, &open, &stop, &keep]) {
                eprintln!("[wraithgrid] tray: {e}");
                return None;
            }
            let on_menu = tx.clone();
            MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
                if let Some(c) = command_for(e.id().as_ref()) {
                    let _ = on_menu.unbounded_send(c);
                }
            }));
            TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = e
                {
                    let _ = tx.unbounded_send(TrayCommand::Open);
                }
            }));
            let mut builder = TrayIconBuilder::new()
                .with_id("wraithgrid")
                .with_tooltip(t!("Wraithgrid: agents running"))
                .with_menu(Box::new(menu))
                .with_menu_on_left_click(false);
            if let Some(icon) = icon_rgba(SIZE as usize)
                .and_then(|rgba| tray_icon::Icon::from_rgba(rgba, SIZE, SIZE).ok())
            {
                builder = builder.with_icon(icon);
            }
            match builder.build() {
                Ok(icon) => Some(Tray { _icon: icon, count }),
                Err(e) => {
                    eprintln!("[wraithgrid] tray: {e}");
                    None
                }
            }
        }

        pub fn set_live(&self, live: usize) {
            self.count.set_text(count_text(live));
        }
    }

    impl Drop for Tray {
        fn drop(&mut self) {
            // The icon goes with `_icon`; the handlers would hold the old window's sender.
            MenuEvent::set_event_handler(None::<fn(MenuEvent)>);
            TrayIconEvent::set_event_handler(None::<fn(TrayIconEvent)>);
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod imp {
    use super::{TrayCommand, UnboundedSender};

    pub struct Tray;

    impl Tray {
        pub fn show(_tx: UnboundedSender<TrayCommand>) -> Option<Tray> {
            None
        }

        pub fn set_live(&self, _live: usize) {}
    }
}

pub use imp::Tray;

#[cfg(test)]
mod tests {
    use super::{command_for, count_text, icon_rgba, TrayCommand};

    #[test]
    fn menu_words_and_ids() {
        assert_eq!(count_text(0), "0 agents running");
        assert_eq!(count_text(1), "1 agent running");
        assert_eq!(count_text(3), "3 agents running");
        assert_eq!(command_for("open"), Some(TrayCommand::Open));
        assert_eq!(command_for("stop"), Some(TrayCommand::StopAndQuit));
        assert_eq!(command_for("keep"), Some(TrayCommand::QuitKeep));
        assert_eq!(command_for("count"), None);
    }

    #[test]
    fn icon_scales_to_the_tray() {
        for size in [22, 32] {
            let rgba = icon_rgba(size).expect("build/icon.png is 8-bit RGBA");
            assert_eq!(rgba.len(), size * size * 4);
            let (pixels, _) = rgba.as_chunks::<4>();
            assert!(pixels.iter().any(|p| p[3] > 0), "not all transparent");
        }
    }
}
