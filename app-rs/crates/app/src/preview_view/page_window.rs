//! The preview's page in a window of its own, for native Wayland (#281): WebKitGTK embeds only
//! into an X11 window, and the app's is a Wayland one there. The rest of the app stays native;
//! this one window is GTK's, over XWayland, as the app already runs GTK on X11
//! (`runtime::force_gdk_x11`). A GTK window on Wayland itself would do without XWayland, but
//! GDK ends the whole process on a Wayland protocol error, which WebKitGTK is known to cause on
//! NVIDIA, and every chat runs in this process.

use gpui_kit::{App, Entity};
use gpui_webview::WebView;

#[cfg(target_os = "linux")]
pub use linux::PageWindow;

/// Where the page is: in the pane, or in its own window.
pub enum Page {
    Pane(Entity<WebView>),
    Own(Box<PageWindow>),
}

impl Page {
    pub fn raw<'a>(&'a self, cx: &'a App) -> Option<&'a wry::WebView> {
        match self {
            Page::Pane(w) => Some(w.read(cx).raw()),
            Page::Own(w) => w.raw(),
        }
    }

    /// Its size in the page's own pixels.
    pub fn size(&self, cx: &App) -> (u32, u32) {
        match self {
            Page::Pane(w) => {
                let s = w.read(cx).bounds().size;
                (f32::from(s.width) as u32, f32::from(s.height) as u32)
            }
            Page::Own(w) => w.size(),
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::time::Duration;

    use gpui_kit::{App, Global, Window};
    use gtk::prelude::*;
    use wry::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use wry::WebViewBuilderExtUnix as _;

    /// How often GTK's pending events are handled between GPUI's own (as gpui-webview does).
    const GTK_POLL: Duration = Duration::from_millis(16);

    /// GTK runs, driven by GPUI.
    struct GtkLoop;
    impl Global for GtkLoop {}

    pub struct PageWindow {
        window: gtk::Window,
        webview: Option<wry::WebView>,
    }

    impl PageWindow {
        /// Whether this window can't hold the page itself.
        pub fn needed(window: &Window) -> bool {
            HasWindowHandle::window_handle(window)
                .is_ok_and(|h| matches!(h.as_raw(), RawWindowHandle::Wayland(_)))
        }

        /// Opens the page; `closed` is told when the user closes the window (it only hides:
        /// the page goes on, and [`Self::present`] brings it back).
        pub fn open(
            builder: wry::WebViewBuilder,
            title: &str,
            closed: impl Fn() + 'static,
            cx: &mut App,
        ) -> Result<PageWindow, String> {
            ensure_gtk(cx)?;
            let window = gtk::Window::new(gtk::WindowType::Toplevel);
            window.set_title(title);
            window.set_default_size(1200, 800);
            window.connect_delete_event(move |w, _| {
                w.hide();
                closed();
                gtk::glib::Propagation::Stop
            });
            let webview = builder.build_gtk(&window).map_err(|e| e.to_string())?;
            window.show_all();
            Ok(PageWindow {
                window,
                webview: Some(webview),
            })
        }

        pub fn raw(&self) -> Option<&wry::WebView> {
            self.webview.as_ref()
        }

        pub fn present(&self) {
            self.window.show_all();
            self.window.present();
        }

        pub fn shown(&self) -> bool {
            self.window.is_visible()
        }

        /// The page's size in its own pixels.
        pub fn size(&self) -> (u32, u32) {
            let (w, h) = self.window.size();
            (w.max(0) as u32, h.max(0) as u32)
        }
    }

    impl Drop for PageWindow {
        fn drop(&mut self) {
            // The page first: it is a child of the window.
            self.webview = None;
            // SAFETY: our own window, on the thread that made it; nothing uses it after this.
            unsafe { self.window.destroy() };
        }
    }

    fn ensure_gtk(cx: &mut App) -> Result<(), String> {
        if cx.has_global::<GtkLoop>() {
            return Ok(());
        }
        if !gtk::is_initialized_main_thread() {
            gtk::gdk::set_allowed_backends("x11");
            gtk::init().map_err(|e| e.to_string())?;
        }
        cx.set_global(GtkLoop);
        cx.spawn(async move |cx| loop {
            while gtk::events_pending() {
                gtk::main_iteration_do(false);
            }
            cx.background_executor().timer(GTK_POLL).await;
        })
        .detach();
        Ok(())
    }
}

/// Elsewhere the page always fits in the app's own window.
#[cfg(not(target_os = "linux"))]
pub struct PageWindow(std::convert::Infallible);

#[cfg(not(target_os = "linux"))]
impl PageWindow {
    pub fn needed(_: &gpui_kit::Window) -> bool {
        false
    }

    pub fn open(
        _: wry::WebViewBuilder,
        _: &str,
        _: impl Fn() + 'static,
        _: &mut gpui_kit::App,
    ) -> Result<PageWindow, String> {
        Err(wraithgrid_i18n::t!("The page opens in the pane.").into())
    }

    pub fn raw(&self) -> Option<&wry::WebView> {
        match self.0 {}
    }

    pub fn present(&self) {
        match self.0 {}
    }

    pub fn shown(&self) -> bool {
        match self.0 {}
    }

    pub fn size(&self) -> (u32, u32) {
        match self.0 {}
    }
}
