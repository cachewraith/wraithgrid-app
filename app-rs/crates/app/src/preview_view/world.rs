//! Runs the agent tools' script (#281) in the preview's page, in a script world of its own: it
//! shares the page's DOM, not its globals, so the page can neither call it, nor change what it
//! uses, nor see what it returns. The answer comes back to the caller, never through the
//! page's own channel (`window.ipc`), which any script there can write to.
//! WebKitGTK and WKWebView have named worlds; WebView2 has them behind its DevTools protocol.

use futures::channel::oneshot;

const WORLD: &str = "wraithgrid-agent";

/// The string the script returned; None when it could not run or the page went away.
pub type Answer = oneshot::Receiver<Option<String>>;

/// Before the first [`eval`]: a named world lasts only while something holds it, and the
/// elements' numbers live in it from one call to the next.
#[cfg(target_os = "linux")]
pub fn prepare(w: &wry::WebView) {
    use webkit2gtk::{UserContentInjectedFrames, UserContentManagerExt as _, UserScript};
    use webkit2gtk::{UserScriptInjectionTime, WebViewExt as _};
    use wry::WebViewExtUnix as _;

    // A script that belongs to it, with nothing to do.
    if let Some(m) = w.webview().user_content_manager() {
        m.add_script(&UserScript::for_world(
            "0",
            UserContentInjectedFrames::TopFrame,
            UserScriptInjectionTime::Start,
            WORLD,
            &[],
            &[],
        ));
    }
}

/// WebKit's own object holds it on macOS (kept in [`eval`]); WebView2 keeps one per document.
#[cfg(not(target_os = "linux"))]
pub fn prepare(_: &wry::WebView) {}

#[cfg(target_os = "linux")]
pub fn eval(w: &wry::WebView, js: &str) -> Answer {
    use javascriptcore::ValueExt as _;
    use webkit2gtk::WebViewExt as _;
    use wry::WebViewExtUnix as _;

    let (tx, rx) = oneshot::channel();
    // Deprecated for a call that needs WebKitGTK 2.40; this one asks no more than wry does.
    #[allow(deprecated)]
    w.webview()
        .run_javascript_in_world(js, WORLD, None::<&gio::Cancellable>, move |r| {
            let text = r
                .ok()
                .and_then(|r| r.js_value())
                .filter(|v| v.is_string())
                .map(|v| v.to_string());
            let _ = tx.send(text);
        });
    rx
}

#[cfg(target_os = "macos")]
pub fn eval(w: &wry::WebView, js: &str) -> Answer {
    use std::cell::RefCell;

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::MainThreadMarker;
    use objc2_foundation::{NSError, NSString};
    use objc2_web_kit::WKContentWorld;
    use wry::WebViewExtMacOS as _;

    let (tx, rx) = oneshot::channel();
    let Some(mtm) = MainThreadMarker::new() else {
        return rx;
    };
    // The block is `Fn`: the sender is taken out on its one call.
    let tx = RefCell::new(Some(tx));
    let done = RcBlock::new(move |value: *mut AnyObject, _error: *mut NSError| {
        // SAFETY: WebKit passes a valid object, or nil on failure, for the length of the call.
        let text = unsafe { value.as_ref() }
            .and_then(|v| v.downcast_ref::<NSString>())
            .map(|s| s.to_string());
        if let Some(tx) = tx.borrow_mut().take() {
            let _ = tx.send(text);
        }
    });
    thread_local! {
        static HELD: RefCell<Option<Retained<WKContentWorld>>> = const { RefCell::new(None) };
    }
    // SAFETY: on the main thread, which owns the webview; WebKit keeps the block until it has
    // called it. No frame: the main one.
    unsafe {
        let world = HELD.with_borrow_mut(|h| {
            h.get_or_insert_with(|| WKContentWorld::worldWithName(&NSString::from_str(WORLD), mtm))
                .clone()
        });
        w.webview()
            .evaluateJavaScript_inFrame_inContentWorld_completionHandler(
                &NSString::from_str(js),
                None,
                &world,
                Some(&done),
            );
    }
    rx
}

/// Three steps of the DevTools protocol: the main frame, its world of our name (made once per
/// document, the same one after that), the script in it.
#[cfg(windows)]
pub fn eval(w: &wry::WebView, js: &str) -> Answer {
    use serde_json::{json, Value};
    use wry::WebViewExtWindows as _;

    let (tx, rx) = oneshot::channel();
    let view = w.webview();
    let js = js.to_string();
    let (then, last) = (view.clone(), view.clone());
    devtools(&view, "Page.getFrameTree", json!({}), move |tree: Value| {
        let frame = tree["frameTree"]["frame"]["id"].clone();
        let world = json!({ "frameId": frame, "worldName": WORLD });
        devtools(&then, "Page.createIsolatedWorld", world, move |made| {
            let run = json!({
                "expression": js,
                "contextId": made["executionContextId"],
                "returnByValue": true,
            });
            // Without a context the script would run in the page's own world.
            if !made["executionContextId"].is_i64() {
                return;
            }
            devtools(&last, "Runtime.evaluate", run, move |r| {
                let _ = tx.send(r["result"]["value"].as_str().map(String::from));
            });
        });
    });
    rx
}

/// One DevTools call; `then` isn't called when it fails (the answer's sender is dropped).
#[cfg(windows)]
fn devtools(
    view: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2,
    method: &str,
    params: serde_json::Value,
    then: impl FnOnce(serde_json::Value) + 'static,
) {
    use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
    use windows::core::HSTRING;

    let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |r, text| {
        if r.is_ok() {
            if let Ok(v) = serde_json::from_str(&text) {
                then(v);
            }
        }
        Ok(())
    }));
    // SAFETY: called on the UI thread that owns the webview; the handler is a COM object
    // WebView2 holds on to until it calls back.
    let _ = unsafe {
        view.CallDevToolsProtocolMethod(
            &HSTRING::from(method),
            &HSTRING::from(params.to_string()),
            &handler,
        )
    };
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub fn eval(_: &wry::WebView, _: &str) -> Answer {
    oneshot::channel().1
}
