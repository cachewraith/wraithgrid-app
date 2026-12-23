//! AppKit's own window buttons (#217), which gpui has no call for: hidden while our dots sit in
//! their place, shown again in full screen or with `WRAITHGRID_MAC_LIGHTS=native`. With that
//! variable set, what AppKit says about them is written once per window to stderr (run the app
//! from Terminal to read it), so a Mac shows why its lights were missing.

use gpui_kit::Window;
use objc2::encode::{Encode, Encoding};
use objc2::msg_send;
use objc2::runtime::{AnyObject, Bool};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

/// `NSWindowButton`: close, miniaturize, zoom.
const BUTTONS: [(usize, &str); 3] = [(0, "close"), (1, "minimize"), (2, "zoom")];

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct CgPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct CgSize {
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct CgRect {
    origin: CgPoint,
    size: CgSize,
}

// SAFETY: the layouts above are CoreGraphics' CGPoint / CGSize / CGRect on 64-bit macOS.
unsafe impl Encode for CgPoint {
    const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}
unsafe impl Encode for CgSize {
    const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}
unsafe impl Encode for CgRect {
    const ENCODING: Encoding = Encoding::Struct("CGRect", &[CgPoint::ENCODING, CgSize::ENCODING]);
}

/// The window's `NSWindow`, from the GPUI view gpui hands out as its AppKit handle.
fn ns_window(window: &Window) -> Option<*mut AnyObject> {
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return None;
    };
    let view = appkit.ns_view.as_ptr().cast::<AnyObject>();
    // SAFETY: `ns_view` is the live GPUI NSView of this window, used on the main thread.
    let ns_window: *mut AnyObject = unsafe { msg_send![view, window] };
    (!ns_window.is_null()).then_some(ns_window)
}

/// Hides (or shows again) AppKit's close / minimize / zoom buttons. Called on every frame:
/// AppKit can make the buttons anew (full screen, appearance changes), and asking costs little.
pub fn sync_native_buttons(window: &Window, hide: bool) {
    let Some(ns_window) = ns_window(window) else {
        return;
    };
    for (kind, _) in BUTTONS {
        // SAFETY: `standardWindowButton:` takes an NSWindowButton (NSUInteger) and returns
        // the button or nil; both calls run on the main thread on live AppKit objects.
        unsafe {
            let button: *mut AnyObject = msg_send![ns_window, standardWindowButton: kind];
            if button.is_null() {
                continue;
            }
            let hidden: Bool = msg_send![button, isHidden];
            if hidden.as_bool() != hide {
                let _: () = msg_send![button, setHidden: Bool::new(hide)];
            }
        }
    }
}

/// macOS's own About panel (name, icon and version from the bundle).
pub fn show_about_panel() {
    // SAFETY: `sharedApplication` is the running NSApplication; the panel takes a nil sender
    // and is opened on the main thread, where menu actions run.
    unsafe {
        let app: *mut AnyObject = msg_send![objc2::class!(NSApplication), sharedApplication];
        let nil: *mut AnyObject = std::ptr::null_mut();
        let _: () = msg_send![app, orderFrontStandardAboutPanel: nil];
    }
}

/// One line about AppKit's buttons: the window's style mask, then for each button whether it
/// exists, is hidden, its alpha, its frame in the window and whether it has a superview.
pub fn describe_native_buttons(window: &Window) -> String {
    let Some(ns_window) = ns_window(window) else {
        return "no NSWindow".into();
    };
    // SAFETY: plain getters on a live NSWindow and its buttons, on the main thread.
    unsafe {
        let mask: usize = msg_send![ns_window, styleMask];
        let transparent: Bool = msg_send![ns_window, titlebarAppearsTransparent];
        let frame: CgRect = msg_send![ns_window, frame];
        let mut out = format!(
            "styleMask={mask:#x} (titled={} closable={} miniaturizable={} resizable={} \
             fullSizeContent={} fullScreen={}) titlebarTransparent={} window={}x{}",
            mask & 1 != 0,
            mask & 2 != 0,
            mask & 4 != 0,
            mask & 8 != 0,
            mask & (1 << 15) != 0,
            mask & (1 << 14) != 0,
            transparent.as_bool(),
            frame.size.width,
            frame.size.height,
        );
        for (kind, name) in BUTTONS {
            let button: *mut AnyObject = msg_send![ns_window, standardWindowButton: kind];
            if button.is_null() {
                out.push_str(&format!("; {name}: none"));
                continue;
            }
            let hidden: Bool = msg_send![button, isHidden];
            let alpha: f64 = msg_send![button, alphaValue];
            let local: CgRect = msg_send![button, frame];
            let nil: *mut AnyObject = std::ptr::null_mut();
            let in_window: CgRect = msg_send![button, convertRect: local, toView: nil];
            let superview: *mut AnyObject = msg_send![button, superview];
            out.push_str(&format!(
                "; {name}: hidden={} alpha={alpha:.2} at ({:.0},{:.0}) {:.0}x{:.0} superview={}",
                hidden.as_bool(),
                in_window.origin.x,
                in_window.origin.y,
                in_window.size.width,
                in_window.size.height,
                !superview.is_null(),
            ));
        }
        out
    }
}
