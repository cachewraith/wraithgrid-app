// Drives the packaged app on a real Mac (#217): real mouse clicks on the window's three dots, the
// menu bar's keys, the Dock's reopen; what macOS says about the window decides each check, and
// screenshots are kept to look at. Run by .github/workflows/mac-window.yml, always on scratch
// profiles, never on a user's.
// Usage: window-test <Wraithgrid.app> <folder for screenshots>
// The terminal (or runner) needs Accessibility and Screen Recording.
import AppKit
import ApplicationServices

setvbuf(stdout, nil, _IOLBF, 0)
let app = CommandLine.arguments[1]
let shots = CommandLine.arguments[2]
let server = "http://127.0.0.1:9"
var failures = 0

func check(_ ok: Bool, _ what: String) {
    print(ok ? "  ok   \(what)" : "  FAIL \(what)")
    if !ok { failures += 1 }
}

func pause(_ s: Double) { RunLoop.current.run(until: Date(timeIntervalSinceNow: s)) }

func wait(_ seconds: Double = 10, _ done: () -> Bool) -> Bool {
    let end = Date(timeIntervalSinceNow: seconds)
    while Date() < end {
        if done() { return true }
        pause(0.2)
    }
    return done()
}

// ---- The app under test ----------------------------------------------------------------------

struct Profile {
    var theme = "dark"
    var signedIn = true
    /// A job far from due: the close button then keeps the app in the tray.
    var job = false
    /// A terminal pane with a shell running in it: quitting then asks.
    var shell = false
}

final class Run {
    let process = Process()
    let log: String
    var pid: pid_t { process.processIdentifier }
    var ax: AXUIElement { AXUIElementCreateApplication(pid) }

    init(_ name: String, _ profile: Profile, lights: String = "own") throws {
        print("\(name):")
        let dir = NSTemporaryDirectory() + "wg-" + UUID().uuidString.prefix(8)
        try FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        var config: [String: Any] = [
            "version": 1, "claudePath": "/usr/bin/false", "activeWorkspace": "ws1",
            "accounts": [["id": "a1", "name": "Test", "configDir": dir + "/account", "color": "#7c5cff"]],
            "workspaces": [[
                "id": "ws1", "name": "Test project",
                "panes": profile.shell ? [["id": "p1", "accountId": NSNull(), "cwd": "~", "shell": true] as [String: Any]] : [],
                "layout": profile.shell ? ["type": "pane", "paneId": "p1"] : NSNull(),
            ] as [String: Any]],
            "settings": ["theme": profile.theme],
        ]
        if profile.job {
            config["schedules"] = [[
                "id": "s1", "wsId": "ws1", "accountId": "a1", "prompt": "x", "enabled": true,
                "when": ["kind": "once", "at": "2099-01-01T09:00"],
                "nextAt": 4_070_908_800_000, "oneShot": true,
            ] as [String: Any]]
        }
        func write(_ value: [String: Any], _ file: String) throws {
            let path = dir + "/" + file
            try JSONSerialization.data(withJSONObject: value).write(to: URL(fileURLWithPath: path))
            try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: path)
        }
        try write(config, "config.json")
        if profile.signedIn {
            try write([
                "server": server, "token": "test", "expiresAt": "2099-01-01T00:00:00Z", "deviceId": "test",
                "user": ["id": "u1", "name": "Test", "email": "test@example.com"],
            ], "cloud-session.json")
        }
        log = shots + "/" + name + ".log"
        FileManager.default.createFile(atPath: log, contents: nil)
        let out = FileHandle(forWritingAtPath: log)!
        var env = ProcessInfo.processInfo.environment
        env["WRAITHGRID_USER_DATA_DIR"] = dir
        env["WRAITHGRID_SERVER_URL"] = server
        env["WRAITHGRID_MAC_LIGHTS"] = lights
        process.executableURL = URL(fileURLWithPath: app + "/Contents/MacOS/Wraithgrid")
        process.environment = env
        process.standardOutput = out
        process.standardError = out
        try process.run()
        check(wait(40) { self.window != nil }, "a window opens")
        pause(3)
    }

    var windows: [AXUIElement] {
        var v: CFTypeRef?
        AXUIElementCopyAttributeValue(ax, kAXWindowsAttribute as CFString, &v)
        return v as? [AXUIElement] ?? []
    }
    var window: AXUIElement? { windows.first }

    func flag(_ name: String) -> Bool {
        guard let window else { return false }
        var v: CFTypeRef?
        AXUIElementCopyAttributeValue(window, name as CFString, &v)
        return v as? Bool ?? false
    }

    var frame: CGRect {
        guard let window else { return .zero }
        var p: CFTypeRef?
        var s: CFTypeRef?
        AXUIElementCopyAttributeValue(window, kAXPositionAttribute as CFString, &p)
        AXUIElementCopyAttributeValue(window, kAXSizeAttribute as CFString, &s)
        var (origin, size) = (CGPoint.zero, CGSize.zero)
        if let p { AXValueGetValue(p as! AXValue, .cgPoint, &origin) }
        if let s { AXValueGetValue(s as! AXValue, .cgSize, &size) }
        return CGRect(origin: origin, size: size)
    }

    var hidden: Bool { NSRunningApplication(processIdentifier: pid)?.isHidden ?? false }

    func front() {
        NSRunningApplication(processIdentifier: pid)?.activate(options: [.activateIgnoringOtherApps])
        pause(1)
    }

    /// The menu bar: each menu's title with its items' titles.
    var menus: [(String, [String])] {
        func get(_ e: AXUIElement, _ name: String) -> CFTypeRef? {
            var v: CFTypeRef?
            AXUIElementCopyAttributeValue(e, name as CFString, &v)
            return v
        }
        func children(_ e: AXUIElement) -> [AXUIElement] {
            get(e, kAXChildrenAttribute) as? [AXUIElement] ?? []
        }
        func title(_ e: AXUIElement) -> String { get(e, kAXTitleAttribute) as? String ?? "" }
        guard let bar = get(ax, kAXMenuBarAttribute) else { return [] }
        return children(bar as! AXUIElement).map { top in
            (title(top), children(top).flatMap(children).map(title).filter { !$0.isEmpty })
        }
    }

    func end() {
        if process.isRunning { process.terminate() }
        let text = (try? String(contentsOfFile: log, encoding: .utf8)) ?? ""
        for line in text.split(separator: "\n") where line.contains("macOS window buttons") || line.contains("panicked") {
            print("  log  \(line)")
        }
        check(!text.contains("panicked"), "no panic")
        check(!text.contains("config was corrupt"), "the test's config was read")
    }
}

// ---- Mouse, keys, screen ---------------------------------------------------------------------

func move(_ p: CGPoint) {
    CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: p, mouseButton: .left)?
        .post(tap: .cghidEventTap)
    pause(0.4)
}

func key(_ code: CGKeyCode, _ flags: CGEventFlags) {
    for down in [true, false] {
        let e = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: down)
        e?.flags = flags
        e?.post(tap: .cghidEventTap)
        pause(0.05)
    }
}

func click(_ p: CGPoint, option: Bool = false) {
    move(p)
    func modifiers(_ on: Bool) {
        let e = CGEvent(keyboardEventSource: nil, virtualKey: 58, keyDown: on)
        e?.type = .flagsChanged
        e?.flags = on ? .maskAlternate : []
        e?.post(tap: .cghidEventTap)
        pause(0.2)
    }
    if option { modifiers(true) }
    for t in [CGEventType.leftMouseDown, .leftMouseUp] {
        let e = CGEvent(mouseEventSource: nil, mouseType: t, mouseCursorPosition: p, mouseButton: .left)
        if option { e?.flags = .maskAlternate }
        e?.post(tap: .cghidEventTap)
        pause(0.1)
    }
    if option { modifiers(false) }
}

@discardableResult
func shoot(_ name: String) -> NSBitmapImageRep? {
    let path = shots + "/" + name + ".png"
    let p = Process()
    p.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
    p.arguments = ["-x", path]
    try? p.run()
    p.waitUntilExit()
    return (try? Data(contentsOf: URL(fileURLWithPath: path))).flatMap(NSBitmapImageRep.init(data:))
}

enum Dot: Int, CaseIterable { case red, yellow, green }

/// The dots' centres on screen, found by colour in the window's top-left corner (the strip's
/// height differs between the app and the sign-in screen).
func dots(_ run: Run, _ image: NSBitmapImageRep?) -> [Dot: CGPoint] {
    guard let image, let screen = NSScreen.main else { return [:] }
    let scale = CGFloat(image.pixelsWide) / screen.frame.width
    let at = run.frame.origin
    var found: [Dot: (CGFloat, CGFloat, CGFloat)] = [:]
    for y in 0..<48 {
        for x in 0..<80 {
            let (px, py) = (Int((at.x + CGFloat(x)) * scale), Int((at.y + CGFloat(y)) * scale))
            guard px >= 0, py >= 0, px < image.pixelsWide, py < image.pixelsHigh,
                let c = image.colorAt(x: px, y: py) else { continue }
            let (r, g, b) = (c.redComponent, c.greenComponent, c.blueComponent)
            let dot: Dot
            if r > 0.8, g < 0.5, b < 0.5 { dot = .red }
            else if r > 0.8, g > 0.6, b < 0.45 { dot = .yellow }
            else if r < 0.5, g > 0.65, b < 0.5 { dot = .green }
            else { continue }
            let f = found[dot] ?? (0, 0, 0)
            found[dot] = (f.0 + CGFloat(x), f.1 + CGFloat(y), f.2 + 1)
        }
    }
    return found.filter { $0.value.2 >= 40 }.mapValues {
        CGPoint(x: at.x + $0.0 / $0.2 + 0.5, y: at.y + $0.1 / $0.2 + 0.5)
    }
}

/// Checks the three dots are drawn where macOS puts them; their centres.
func checkDots(_ run: Run, _ shot: String) -> [Dot: CGPoint] {
    run.front()
    move(CGPoint(x: run.frame.midX, y: run.frame.midY))
    let found = dots(run, shoot(shot))
    let o = run.frame.origin
    for d in Dot.allCases {
        let x = found[d].map { $0.x - o.x }
        check(x.map { abs($0 - CGFloat(18 + 20 * d.rawValue)) <= 2 } ?? false,
              "\(d) dot shows (x \(x.map { "\(Int($0))" } ?? "none"), \(shot).png)")
    }
    return found
}

let (cmd, ctrl) = (CGEventFlags.maskCommand, CGEventFlags.maskControl)
let (H, F, Q, M): (CGKeyCode, CGKeyCode, CGKeyCode, CGKeyCode) = (4, 3, 12, 46)

// ---- The checks --------------------------------------------------------------------------------

print("macOS \(ProcessInfo.processInfo.operatingSystemVersionString), accessibility \(AXIsProcessTrusted()), screen \(NSScreen.main?.frame.size ?? .zero)")

for theme in ["dark", "light"] {
    let run = try Run("app-\(theme)", Profile(theme: theme))
    let d = checkDots(run, "app-\(theme)")
    if theme == "dark", let red = d[.red], let yellow = d[.yellow], let green = d[.green] {
        move(yellow)
        shoot("app-hover")
        click(yellow)
        check(wait { run.flag(kAXMinimizedAttribute) }, "yellow minimizes")
        AXUIElementSetAttributeValue(run.window!, kAXMinimizedAttribute as CFString, kCFBooleanFalse)
        check(wait { !run.flag(kAXMinimizedAttribute) }, "comes back from the Dock")
        run.front()
        key(M, cmd)
        check(wait { run.flag(kAXMinimizedAttribute) }, "⌘M minimizes")
        AXUIElementSetAttributeValue(run.window!, kAXMinimizedAttribute as CFString, kCFBooleanFalse)
        _ = wait { !run.flag(kAXMinimizedAttribute) }
        run.front()

        let before = run.frame
        click(green, option: true)
        check(wait { run.frame != before }, "⌥-click on green zooms (\(before.size) → \(run.frame.size))")
        pause(1)
        check(!run.flag("AXFullScreen"), "and not full screen")

        let zoomed = dots(run, shoot("app-zoomed"))
        click(zoomed[.green] ?? green)
        check(wait { run.flag("AXFullScreen") }, "green enters full screen")
        pause(2)
        shoot("app-fullscreen")
        key(F, [cmd, ctrl])
        check(wait { !run.flag("AXFullScreen") }, "⌃⌘F leaves full screen")
        pause(2)
        _ = checkDots(run, "app-after-fullscreen")
        key(F, [cmd, ctrl])
        check(wait { run.flag("AXFullScreen") }, "⌃⌘F enters full screen")
        pause(2)
        key(F, [cmd, ctrl])
        _ = wait { !run.flag("AXFullScreen") }
        pause(2)

        run.front()
        key(H, cmd)
        check(wait { run.hidden }, "⌘H hides the app")
        NSRunningApplication(processIdentifier: run.pid)?.unhide()
        run.front()

        let menus = run.menus
        for (title, items) in menus { print("  menu \(title): \(items.joined(separator: ", "))") }
        check(menus.flatMap { $0.1 }.filter { $0.contains("Full Screen") && !$0.contains("Tile") }.count == 1,
              "one Full Screen item")
        for name in ["Wraithgrid", "Edit", "Window"] {
            check(menus.contains { $0.0 == name && !$0.1.isEmpty }, "the menu bar has \(name)")
        }
        // Nothing runs: the close button quits.
        let now = checkDots(run, "app-before-close")
        click(now[.red] ?? red)
        check(wait { !run.process.isRunning }, "red closes (nothing running: quits)")
    }
    run.end()
}

do {
    let run = try Run("signin", Profile(signedIn: false))
    let d = checkDots(run, "signin")
    if let red = d[.red] {
        click(red)
        check(wait { !run.process.isRunning }, "red closes the sign-in screen")
    }
    run.end()
}

do {
    let run = try Run("tray", Profile(job: true))
    let d = checkDots(run, "tray-before")
    if let red = d[.red] {
        click(red)
        check(wait { run.windows.isEmpty }, "red closes the window with a scheduled job left")
        pause(2)
        check(run.process.isRunning, "and the app stays in the tray")
        // What a click on the Dock icon does.
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/usr/bin/open")
        p.arguments = [app]
        try p.run()
        p.waitUntilExit()
        check(wait { !run.windows.isEmpty }, "the Dock icon opens the window again")
        pause(3)
        let again = checkDots(run, "tray-after")
        if let yellow = again[.yellow] {
            click(yellow)
            check(wait { run.flag(kAXMinimizedAttribute) }, "its dots work")
            AXUIElementSetAttributeValue(run.window!, kAXMinimizedAttribute as CFString, kCFBooleanFalse)
            _ = wait { !run.flag(kAXMinimizedAttribute) }
        }
        run.front()
        check(run.process.isRunning, "still running before ⌘Q")
        key(Q, cmd)
        check(wait(20) { !run.process.isRunning }, "⌘Q quits, not to the tray")
    }
    run.end()
}

do {
    let run = try Run("quit-asks", Profile(shell: true))
    run.front()
    pause(2)
    key(Q, cmd)
    pause(3)
    shoot("quit-asks")
    check(run.process.isRunning, "⌘Q asks while a terminal runs (quit-asks.png)")
    key(53, [])
    pause(1)
    check(run.process.isRunning, "Esc cancels")
    key(Q, cmd)
    pause(3)
    key(36, [])
    check(wait(20) { !run.process.isRunning }, "Keep running quits the app, not to the tray")
    run.end()
}

// AppKit's own lights, to know whether they show (the cause in #217); reported, not a check.
do {
    let run = try Run("native", Profile(), lights: "native")
    run.front()
    let d = dots(run, shoot("native"))
    print("  info AppKit's own lights: \(d.isEmpty ? "not visible" : "visible, \(d.count) of 3")")
    run.end()
}

print(failures == 0 ? "all checks passed" : "\(failures) checks failed")
exit(failures == 0 ? 0 : 1)
