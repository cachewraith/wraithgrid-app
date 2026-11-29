//! `preview:*` (src/main/preview.ts and its ipc.ts handlers) over core::preview: detect a
//! preview pane's dev command, run it in the project folder and report its log, URL and exit
//! as `preview:event`. The page itself is an iframe in Tauri (PreviewView.tsx), cross-origin to
//! the app: `preview:capture` (Electron's web contents) fails cleanly and
//! `preview:requestFailed` is never sent. Instead the frame loader (`preview-frame.js`, in
//! every frame, active only in local pages framed by the app) keeps the page's console errors
//! and failed requests and runs the annotation picker (#171), and `preview:captureFrame`
//! screenshots the frame's part of the window (WebKitGTK; other platforms say it can't).

use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};
use wraithgrid_core::config::Config;
use wraithgrid_core::paths::{contract_home, home_dir, resolve_user_path};
use wraithgrid_core::preview::{
    detect_dev_command, read_project_files, shell_launch, DevServer, PreviewEvent,
};
use wraithgrid_core::types::PaneView;

use super::{fail, ok};

#[derive(Default)]
pub struct DevServers(Mutex<HashMap<String, DevServer>>);

pub fn setup(app: &AppHandle) {
    app.manage(DevServers::default());
    // Dev servers end with the window (src/main/app.ts stopAll on quit).
    if let Some(win) = app.get_webview_window("main") {
        let app = app.clone();
        win.on_window_event(move |e| {
            if matches!(e, tauri::WindowEvent::Destroyed) {
                stop_all(&app);
            }
        });
    }
}

/// Stops every dev server (quit).
pub fn stop_all(app: &AppHandle) {
    if let Some(s) = app.try_state::<DevServers>() {
        s.0.lock().unwrap().clear();
    }
}

/// A preview pane on this computer: its project's command, its folder and, on a Wraithgrid
/// worktree, that worktree's PORT (#168).
fn preview_pane(cfg: &Config, pane_id: &str) -> Option<(String, String, Option<u16>)> {
    for ws in &cfg.workspaces {
        if let Some(p) = ws.panes.iter().find(|p| p.id == pane_id) {
            return (p.view == PaneView::Preview && ws.machine_id.is_none()).then(|| {
                (
                    ws.preview.command.trim().to_string(),
                    p.cwd.clone(),
                    ws.worktree_port(&p.cwd, &home_dir()),
                )
            });
        }
    }
    None
}

fn event_json(e: PreviewEvent) -> Value {
    match e {
        PreviewEvent::Log(line) => json!({ "kind": "log", "line": line }),
        PreviewEvent::Url(url) => json!({ "kind": "url", "url": url }),
        PreviewEvent::Exit {
            code,
            error: Some(error),
        } => json!({ "kind": "exit", "code": code, "error": error }),
        PreviewEvent::Exit { code, error: None } => json!({ "kind": "exit", "code": code }),
    }
}

pub async fn handle(
    app: &AppHandle,
    channel: &str,
    payload: Value,
) -> Option<Result<Value, String>> {
    if !channel.starts_with("preview:") {
        return None;
    }
    let pane_id = payload
        .get("paneId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 200)
        .map(String::from);
    let cfg = || {
        app.state::<super::config::Store>()
            .0
            .lock()
            .unwrap()
            .get()
            .clone()
    };
    Some(Ok(match channel {
        "preview:detect" => {
            let Some(found) = pane_id.and_then(|p| preview_pane(&cfg(), &p)) else {
                return Some(Ok(Value::Null));
            };
            let dir = resolve_user_path(&found.1, &home_dir());
            tauri::async_runtime::spawn_blocking(move || {
                detect_dev_command(&read_project_files(&dir)).map_or(
                    Value::Null,
                    |(command, source)| json!({ "command": command, "source": source }),
                )
            })
            .await
            .unwrap_or(Value::Null)
        }
        "preview:start" => {
            let Some(pane_id) = pane_id else {
                eprintln!("wraithgrid: refused preview:start: invalid arguments");
                return Some(Ok(fail("Could not start the dev server")));
            };
            // The renderer saves a new command with config:set just before this call; Tauri
            // runs invokes concurrently, so give that save a moment to land.
            let mut found = preview_pane(&cfg(), &pane_id);
            for _ in 0..10 {
                if found.as_ref().is_none_or(|(c, _, _)| !c.is_empty()) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                found = preview_pane(&cfg(), &pane_id);
            }
            let Some((command, cwd, port)) = found else {
                return Some(Ok(fail("Not a preview on this computer.")));
            };
            if command.is_empty() {
                return Some(Ok(fail("Set the command that starts the dev server.")));
            }
            let mut env = crate::panels::env::spawn_env();
            // The server is shown here: tools that open a browser tab themselves shouldn't.
            env.insert("BROWSER".into(), "none".into());
            if let Some(port) = port {
                env.insert("PORT".into(), port.to_string());
            }
            let (file, args) = shell_launch(
                &command,
                cfg!(windows),
                env.get("ComSpec").map(String::as_str),
            );
            let home = home_dir();
            let dir = resolve_user_path(&cwd, &home);
            eprintln!(
                "wraithgrid: preview {pane_id}: {command} in {}",
                contract_home(&dir.to_string_lossy(), &home.to_string_lossy())
            );
            let servers = app.state::<DevServers>();
            let mut servers = servers.0.lock().unwrap();
            // A restart stops the old server first (quietly).
            servers.remove(&pane_id);
            let sink_app = app.clone();
            let sink_pane = pane_id.clone();
            let sink = move |e: PreviewEvent| {
                super::emit(
                    &sink_app,
                    "preview:event",
                    json!({ "paneId": sink_pane, "event": event_json(e) }),
                );
            };
            match DevServer::start(&file, &args, &dir, &env, sink) {
                Ok(server) => {
                    servers.insert(pane_id, server);
                }
                Err(error) => super::emit(
                    app,
                    "preview:event",
                    json!({ "paneId": pane_id, "event": { "kind": "exit", "code": null, "error": error } }),
                ),
            }
            ok()
        }
        "preview:stop" => {
            if let Some(pane_id) = pane_id {
                app.state::<DevServers>().0.lock().unwrap().remove(&pane_id);
            }
            Value::Null
        }
        // The page is an iframe: no web contents of its own to capture.
        "preview:capture" => {
            fail("Screenshots of the preview aren\u{2019}t available in this version.")
        }
        // The iframe's part of the window instead.
        "preview:captureFrame" => match FrameRegion::parse(&payload) {
            Some(region) => capture_frame(app, region).await,
            None => {
                eprintln!("wraithgrid: refused preview:captureFrame: invalid arguments");
                fail("Could not take the screenshot")
            }
        },
        _ => return None,
    }))
}

/// The frame loader for every frame of the window, told which origins the app's page has.
pub fn frame_script(app: &AppHandle) -> String {
    let mut origins = vec![
        "tauri://localhost".to_string(),
        "http://tauri.localhost".to_string(),
        "https://tauri.localhost".to_string(),
    ];
    // `bun run tauri:dev`: the page comes from the Vite dev server.
    if !cfg!(feature = "custom-protocol") {
        if let Some(url) = app.config().build.dev_url.as_ref() {
            origins.push(url.origin().ascii_serialization());
        }
    }
    let list = serde_json::to_string(&origins).unwrap_or_else(|_| "[]".into());
    include_str!("preview-frame.js").replace("__WG_APP_ORIGINS__", &list)
}

/// Where the preview's frame is in the window, CSS px, and the window's width in CSS px.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameRegion {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub viewport_width: f64,
}

/// A chat image stays small: at most this wide (as Electron's capture).
const SHOT_MAX_WIDTH: f64 = 1600.0;

impl FrameRegion {
    fn parse(v: &Value) -> Option<Self> {
        let n = |k: &str| v.get(k).and_then(Value::as_f64).filter(|n| n.is_finite());
        let r = FrameRegion {
            x: n("x")?,
            y: n("y")?,
            width: n("width")?,
            height: n("height")?,
            viewport_width: n("viewportWidth")?,
        };
        let sane = |n: f64| (0.0..=20_000.0).contains(&n);
        (sane(r.x)
            && sane(r.y)
            && sane(r.width)
            && sane(r.height)
            && r.width >= 1.0
            && r.height >= 1.0
            && r.viewport_width >= 1.0
            && r.viewport_width <= 20_000.0)
            .then_some(r)
    }
}

/// What to cut from a snapshot `logical_w`×`logical_h` (its own units) taken at
/// `device_scale` pixels per unit: the source box in those units and the output size in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CropPlan {
    pub sx: f64,
    pub sy: f64,
    pub sw: f64,
    pub sh: f64,
    pub out_w: i32,
    pub out_h: i32,
}

pub fn crop_plan(
    r: &FrameRegion,
    logical_w: f64,
    logical_h: f64,
    device_scale: f64,
) -> Option<CropPlan> {
    if logical_w <= 0.0 || logical_h <= 0.0 || device_scale <= 0.0 {
        return None;
    }
    // CSS px → snapshot units (the app's zoom).
    let f = logical_w / r.viewport_width;
    let sx = (r.x * f).min(logical_w);
    let sy = (r.y * f).min(logical_h);
    let sw = (r.width * f).min(logical_w - sx);
    let sh = (r.height * f).min(logical_h - sy);
    if sw < 1.0 || sh < 1.0 {
        return None;
    }
    let mut out_w = sw * device_scale;
    let mut out_h = sh * device_scale;
    if out_w > SHOT_MAX_WIDTH {
        out_h *= SHOT_MAX_WIDTH / out_w;
        out_w = SHOT_MAX_WIDTH;
    }
    Some(CropPlan {
        sx,
        sy,
        sw,
        sh,
        out_w: out_w.round().max(1.0) as i32,
        out_h: out_h.round().max(1.0) as i32,
    })
}

#[cfg(target_os = "linux")]
async fn capture_frame(app: &AppHandle, region: FrameRegion) -> Value {
    use base64::Engine;
    let Some(win) = app.get_webview_window("main") else {
        return fail("Could not take the screenshot");
    };
    let (tx, rx) = tokio::sync::oneshot::channel::<Result<(Vec<u8>, i32, i32), String>>();
    let sent = win.with_webview(move |pw| {
        use webkit2gtk::{SnapshotOptions, SnapshotRegion, WebViewExt};
        pw.inner().snapshot(
            SnapshotRegion::Visible,
            SnapshotOptions::NONE,
            None::<&webkit2gtk::gio::Cancellable>,
            move |res| {
                let out = res
                    .map_err(|e| e.to_string())
                    .and_then(|surface| crop_png(&surface, &region));
                let _ = tx.send(out);
            },
        );
    });
    if sent.is_err() {
        return fail("Could not take the screenshot");
    }
    match tokio::time::timeout(std::time::Duration::from_secs(10), rx).await {
        Ok(Ok(Ok((png, width, height)))) => {
            if png.len() * 137 / 100 >= wraithgrid_chat::types::CHAT_IMAGE_MAX {
                return fail("The screenshot is too big to attach.");
            }
            json!({
                "ok": true,
                "image": {
                    "mediaType": "image/png",
                    "data": base64::engine::general_purpose::STANDARD.encode(png)
                },
                "width": width,
                "height": height
            })
        }
        Ok(Ok(Err(e))) => {
            eprintln!("wraithgrid: preview screenshot failed: {e}");
            fail("Could not take the screenshot")
        }
        _ => fail("Could not take the screenshot"),
    }
}

/// The frame's part of the window's snapshot, as PNG (on the GTK main loop).
#[cfg(target_os = "linux")]
fn crop_png(src: &gtk::cairo::Surface, r: &FrameRegion) -> Result<(Vec<u8>, i32, i32), String> {
    use gtk::cairo::{Context, Format, ImageSurface};
    let img = ImageSurface::try_from(src.clone()).map_err(|_| "not an image surface")?;
    let (scale, _) = src.device_scale();
    let plan = crop_plan(
        r,
        f64::from(img.width()) / scale,
        f64::from(img.height()) / scale,
        scale,
    )
    .ok_or("the frame is outside the window")?;
    let out =
        ImageSurface::create(Format::Rgb24, plan.out_w, plan.out_h).map_err(|e| e.to_string())?;
    {
        let cr = Context::new(&out).map_err(|e| e.to_string())?;
        cr.scale(
            f64::from(plan.out_w) / plan.sw,
            f64::from(plan.out_h) / plan.sh,
        );
        cr.set_source_surface(src, -plan.sx, -plan.sy)
            .map_err(|e| e.to_string())?;
        cr.paint().map_err(|e| e.to_string())?;
    }
    out.flush();
    let pixbuf =
        gtk::gdk::pixbuf_get_from_surface(&out, 0, 0, plan.out_w, plan.out_h).ok_or("no pixels")?;
    let png = pixbuf
        .save_to_bufferv("png", &[])
        .map_err(|e| e.to_string())?;
    Ok((png, plan.out_w, plan.out_h))
}

#[cfg(not(target_os = "linux"))]
async fn capture_frame(_app: &AppHandle, _region: FrameRegion) -> Value {
    fail("Screenshots of the preview need Linux in this version; the notes go as text.")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn region(x: f64, y: f64, w: f64, h: f64, vw: f64) -> FrameRegion {
        FrameRegion {
            x,
            y,
            width: w,
            height: h,
            viewport_width: vw,
        }
    }

    #[test]
    fn regions_are_checked() {
        let ok = json!({ "x": 10, "y": 20.5, "width": 800, "height": 600, "viewportWidth": 1440 });
        assert_eq!(
            FrameRegion::parse(&ok),
            Some(region(10.0, 20.5, 800.0, 600.0, 1440.0))
        );
        for bad in [
            json!({ "x": -1, "y": 0, "width": 10, "height": 10, "viewportWidth": 100 }),
            json!({ "x": 0, "y": 0, "width": 0, "height": 10, "viewportWidth": 100 }),
            json!({ "x": 0, "y": 0, "width": 10, "height": 10, "viewportWidth": 0 }),
            json!({ "x": 0, "y": 0, "width": 1e9, "height": 10, "viewportWidth": 100 }),
            json!({ "x": "0", "y": 0, "width": 10, "height": 10, "viewportWidth": 100 }),
            json!(null),
        ] {
            assert_eq!(FrameRegion::parse(&bad), None, "{bad}");
        }
    }

    #[test]
    fn crops_follow_zoom_and_device_scale() {
        // 1440 CSS px wide window, no zoom, 1x: the box as is.
        let p = crop_plan(
            &region(300.0, 80.0, 1000.0, 700.0, 1440.0),
            1440.0,
            900.0,
            1.0,
        )
        .unwrap();
        assert_eq!(
            (p.sx, p.sy, p.sw, p.sh, p.out_w, p.out_h),
            (300.0, 80.0, 1000.0, 700.0, 1000, 700)
        );
        // Zoom 1.25 (CSS viewport 1152 of 1440 units), HiDPI 2x: capped at 1600 wide.
        let p = crop_plan(
            &region(240.0, 64.0, 800.0, 560.0, 1152.0),
            1440.0,
            900.0,
            2.0,
        )
        .unwrap();
        assert_eq!((p.sx, p.sy, p.sw, p.sh), (300.0, 80.0, 1000.0, 700.0));
        assert_eq!((p.out_w, p.out_h), (1600, 1120));
        // Past the window's edge: cut to it; wholly outside: nothing.
        let p = crop_plan(
            &region(1000.0, 0.0, 800.0, 100.0, 1440.0),
            1440.0,
            900.0,
            1.0,
        )
        .unwrap();
        assert_eq!(p.sw, 440.0);
        assert!(crop_plan(&region(1440.0, 0.0, 10.0, 10.0, 1440.0), 1440.0, 900.0, 1.0).is_none());
    }

    #[test]
    fn the_frame_script_knows_the_app_origins() {
        let js = include_str!("preview-frame.js");
        assert!(js.contains("__WG_APP_ORIGINS__"));
        // Only a local page framed by the app itself.
        assert!(js.contains("window.top === window || window.parent !== window.top"));
        assert!(js.contains("APP_ORIGINS.indexOf(e.origin) < 0"));
    }
}
