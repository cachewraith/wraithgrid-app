//! The preview's screenshot (#230; 2.16's `api.preview.capture`): the system webview's own
//! picture of the page as shown, as PNG, for "Attach to chat" and Annotate's "Send to chat".
//! Each platform asks the webview wry builds on: webkit2gtk's snapshot on Linux, WKWebView's
//! takeSnapshot on macOS, WebView2's CapturePreview on Windows. The answer comes on the UI
//! thread through a channel; None when the webview gave no way to ask (then the report goes
//! as text).

use futures::channel::oneshot;

/// The PNG once the webview has drawn it; None inside when it couldn't.
pub type Shot = oneshot::Receiver<Option<Vec<u8>>>;

#[cfg(target_os = "linux")]
pub fn capture(w: &wry::WebView) -> Option<Shot> {
    use webkit2gtk::WebViewExt as _;
    use wry::WebViewExtUnix as _;
    let view = w.webview();
    let (tx, rx) = oneshot::channel();
    view.snapshot(
        webkit2gtk::SnapshotRegion::Visible,
        webkit2gtk::SnapshotOptions::NONE,
        None::<&gio::Cancellable>,
        move |r| {
            let png = r.ok().and_then(|surface| {
                let image = cairo::ImageSurface::try_from(surface).ok()?;
                let mut out = Vec::new();
                image.write_to_png(&mut out).ok()?;
                Some(out)
            });
            let _ = tx.send(png);
        },
    );
    Some(rx)
}

#[cfg(target_os = "macos")]
pub fn capture(w: &wry::WebView) -> Option<Shot> {
    use std::cell::RefCell;

    use block2::RcBlock;
    use objc2_app_kit::NSImage;
    use objc2_foundation::NSError;
    use wry::WebViewExtMacOS as _;

    let view = w.webview();
    let (tx, rx) = oneshot::channel();
    // The block is `Fn`: the sender is taken out on its one call.
    let tx = RefCell::new(Some(tx));
    let done = RcBlock::new(move |image: *mut NSImage, _error: *mut NSError| {
        // SAFETY: WebKit passes a valid NSImage, or nil on failure, for the length of the call.
        let png = unsafe { image.as_ref() }.and_then(png_of);
        if let Some(tx) = tx.borrow_mut().take() {
            let _ = tx.send(png);
        }
    });
    // SAFETY: called on the main thread, which owns the webview; no configuration takes the
    // page's visible part at its size, and WebKit keeps the block until it has called it.
    unsafe { view.takeSnapshotWithConfiguration_completionHandler(None, &done) };
    Some(rx)
}

/// An NSImage as PNG bytes (through its TIFF data, as AppKit converts between them).
#[cfg(target_os = "macos")]
fn png_of(image: &objc2_app_kit::NSImage) -> Option<Vec<u8>> {
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep};
    use objc2_foundation::NSDictionary;

    let tiff = image.TIFFRepresentation()?;
    let rep = NSBitmapImageRep::imageRepWithData(&tiff)?;
    // SAFETY: an empty property dictionary is valid for every file type.
    let png = unsafe {
        rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    }?;
    Some(png.to_vec())
}

#[cfg(windows)]
pub fn capture(w: &wry::WebView) -> Option<Shot> {
    use webview2_com::CapturePreviewCompletedHandler;
    use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG;
    use windows::Win32::UI::Shell::SHCreateMemStream;
    use wry::WebViewExtWindows as _;

    let view = w.webview();
    // SAFETY: a new, empty in-memory stream; no data is passed in.
    let stream = unsafe { SHCreateMemStream(None) }?;
    let (tx, rx) = oneshot::channel();
    let written = stream.clone();
    let handler = CapturePreviewCompletedHandler::create(Box::new(move |result| {
        let png = result.ok().and_then(|()| read_all(&written));
        let _ = tx.send(png);
        Ok(())
    }));
    // SAFETY: called on the UI thread that owns the webview; the stream and handler are COM
    // objects WebView2 holds on to until it calls back.
    unsafe {
        view.CapturePreview(
            COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
            &stream,
            &handler,
        )
    }
    .ok()?;
    Some(rx)
}

/// Everything written to `stream`, from its start.
#[cfg(windows)]
fn read_all(stream: &windows::Win32::System::Com::IStream) -> Option<Vec<u8>> {
    use windows::Win32::System::Com::STREAM_SEEK_SET;

    let mut out = Vec::new();
    let mut buf = vec![0u8; 64 * 1024];
    // SAFETY: `buf` outlives each read and `n` says how much of it was filled.
    unsafe {
        stream.Seek(0, STREAM_SEEK_SET, None).ok()?;
        loop {
            let mut n = 0u32;
            stream
                .Read(buf.as_mut_ptr().cast(), buf.len() as u32, Some(&mut n))
                .ok()
                .ok()?;
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n as usize]);
        }
    }
    Some(out)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub fn capture(_: &wry::WebView) -> Option<Shot> {
    None
}
