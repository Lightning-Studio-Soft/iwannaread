// IWR S6 Runner: test harness for spike S6 (AppKit). Not product code.
//
// This is the only binary that needs TCC grants: "Accessibility" (posting
// synthetic events, kTCCServicePostEvent) and "Screen & System Audio
// Recording" (screencapture). It is an app bundle launched with `open`, so
// LaunchServices makes it its own responsible process; `run` then executes the
// scenario script, and every child (bash, screencapture, this binary's own
// subcommands) inherits that responsibility and therefore the grants.
//
// Coordinates are global top-left points (Quartz event space).

import AppKit
import ApplicationServices
import CoreGraphics
import Foundation
import ImageIO

setvbuf(stdout, nil, _IOLBF, 0)

func out(_ o: Any) {
    guard let data = try? JSONSerialization.data(withJSONObject: o, options: [.sortedKeys]),
          let s = String(data: data, encoding: .utf8) else { fail("json") }
    print(s)
}

func fail(_ msg: String, _ code: Int32 = 2) -> Never {
    FileHandle.standardError.write((msg + "\n").data(using: .utf8)!)
    exit(code)
}

func nowMs() -> Double { Date().timeIntervalSince1970 * 1000 }
func sleepMs(_ ms: Double) { if ms > 0 { usleep(UInt32(ms * 1000)) } }

var args = Array(CommandLine.arguments.dropFirst())
guard let cmd = args.first else { fail("usage: runner <command> ...") }
args.removeFirst()

func num(_ i: Int) -> Double {
    guard i < args.count, let v = Double(args[i]) else { fail("missing number #\(i) for \(cmd)") }
    return v
}

func opt(_ name: String) -> String? {
    if let i = args.firstIndex(of: name), i + 1 < args.count { return args[i + 1] }
    return nil
}

func pids(_ name: String) -> [Int32] {
    (opt(name) ?? "").split(separator: ",").compactMap { Int32($0) }
}

func locked() -> Bool {
    let d = CGSessionCopyCurrentDictionary() as? [String: Any]
    return (d?["CGSSessionScreenIsLocked"] as? Bool) ?? false
}

let source = CGEventSource(stateID: .hidSystemState)

func post(_ type: CGEventType, _ x: Double, _ y: Double) {
    guard let e = CGEvent(mouseEventSource: source, mouseType: type,
                          mouseCursorPosition: CGPoint(x: x, y: y), mouseButton: .left) else { fail("CGEvent") }
    if type == .leftMouseDown || type == .leftMouseUp || type == .leftMouseDragged {
        e.setIntegerValueField(.mouseEventClickState, value: 1)
    }
    e.post(tap: .cghidEventTap)
}

func onscreenWindows() -> [[String: Any]] {
    (CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]]) ?? []
}

func describe(_ w: [String: Any], ours: [Int32]) -> [String: Any] {
    let pid = (w[kCGWindowOwnerPID as String] as? Int32) ?? -1
    var d: [String: Any] = [
        "pid": pid,
        "number": w[kCGWindowNumber as String] ?? 0,
        "layer": w[kCGWindowLayer as String] ?? 0,
        "alpha": w[kCGWindowAlpha as String] ?? 1,
        "onscreen": w[kCGWindowIsOnscreen as String] ?? false,
        "sharing_state": w[kCGWindowSharingState as String] ?? -1,
    ]
    if let b = w[kCGWindowBounds as String] as? [String: Any] {
        d["bounds"] = [b["X"] ?? 0, b["Y"] ?? 0, b["Width"] ?? 0, b["Height"] ?? 0]
    }
    // Only name our own windows: never log what else is on the user's desktop.
    if ours.contains(pid) {
        d["owner"] = w[kCGWindowOwnerName as String] ?? ""
        d["name"] = w[kCGWindowName as String] ?? NSNull()
    } else {
        d["owner"] = "other"
    }
    return d
}

/// The topmost on-screen window under (x, y), skipping `skip` pids and
/// fully transparent windows. Used to refuse any click that could land
/// on something other than the test app or the overlay.
func topWindow(_ x: Double, _ y: Double, skip: [Int32]) -> [String: Any]? {
    for w in onscreenWindows() {
        let pid = (w[kCGWindowOwnerPID as String] as? Int32) ?? -1
        if skip.contains(pid) { continue }
        if ((w[kCGWindowAlpha as String] as? Double) ?? 1) == 0 { continue }
        guard let b = w[kCGWindowBounds as String] as? [String: Any],
              let r = CGRect(dictionaryRepresentation: b as CFDictionary) else { continue }
        if r.contains(CGPoint(x: x, y: y)) { return w }
    }
    return nil
}

func guardClick(_ x: Double, _ y: Double) {
    let expect = pids("--expect")
    if expect.isEmpty { fail("refusing to click without --expect <test-app pid>") }
    let skip = pids("--skip")
    guard let w = topWindow(x, y, skip: skip) else {
        out(["refused": true, "x": x, "y": y, "why": "no window"]); exit(3)
    }
    let pid = (w[kCGWindowOwnerPID as String] as? Int32) ?? -1
    if !expect.contains(pid) {
        out(["refused": true, "x": x, "y": y, "blocker": describe(w, ours: expect + skip)]); exit(3)
    }
}

func frontmost() -> [String: Any] {
    guard let a = NSWorkspace.shared.frontmostApplication else { return ["pid": -1] }
    return ["pid": a.processIdentifier, "bundle": a.bundleIdentifier ?? "", "name": a.localizedName ?? ""]
}

func loadImage(_ path: String) -> CGImage {
    guard let src = CGImageSourceCreateWithURL(URL(fileURLWithPath: path) as CFURL, nil),
          let img = CGImageSourceCreateImageAtIndex(src, 0, nil) else { fail("cannot read \(path)") }
    return img
}

/// The stored RGB value at pixel (x, y), top-left origin, no colour conversion.
func pixel(_ img: CGImage, _ x: Int, _ y: Int) -> [Int] {
    let cs = img.colorSpace ?? CGColorSpace(name: CGColorSpace.sRGB)!
    var buf = [UInt8](repeating: 0, count: 4)
    buf.withUnsafeMutableBytes { raw in
        guard let ctx = CGContext(data: raw.baseAddress, width: 1, height: 1, bitsPerComponent: 8,
                                  bytesPerRow: 4, space: cs,
                                  bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return }
        ctx.interpolationQuality = .none
        ctx.draw(img, in: CGRect(x: -x, y: -(img.height - 1 - y), width: img.width, height: img.height))
    }
    return [Int(buf[0]), Int(buf[1]), Int(buf[2])]
}

switch cmd {
case "preflight":
    out(["screen_capture": CGPreflightScreenCaptureAccess(),
         "post_event": CGPreflightPostEventAccess(),
         "ax_trusted": AXIsProcessTrusted(),
         "bundle_id": Bundle.main.bundleIdentifier ?? "none",
         "pid": getpid(), "ppid": getppid(), "locked": locked()])

case "request":
    // Shows the system prompts; the user must enable the app in System Settings.
    let post = CGRequestPostEventAccess()
    let shot = CGRequestScreenCaptureAccess()
    out(["requested": true, "post_event": post, "screen_capture": shot])
    // Stay alive so the prompts are not tied to a process that already quit.
    let deadline = Date().addingTimeInterval(Double(opt("--wait") ?? "180") ?? 180)
    while Date() < deadline {
        if CGPreflightPostEventAccess() && CGPreflightScreenCaptureAccess() { break }
        sleep(1)
    }
    out(["post_event": CGPreflightPostEventAccess(), "screen_capture": CGPreflightScreenCaptureAccess()])

case "session":
    out(["locked": locked()])

case "frontmost":
    out(frontmost())

case "mouse":
    let p = CGEvent(source: nil)?.location ?? .zero
    out(["x": p.x, "y": p.y])

case "move":
    post(.mouseMoved, num(0), num(1))
    out(["t": nowMs(), "move": [num(0), num(1)]])

case "warp":
    // Restores the pointer without generating an event (used at cleanup).
    CGWarpMouseCursorPosition(CGPoint(x: num(0), y: num(1)))
    out(["warp": [num(0), num(1)]])

case "click":
    let (x, y) = (num(0), num(1))
    guardClick(x, y)
    let hold = Double(opt("--hold-ms") ?? "30") ?? 30
    post(.mouseMoved, x - 1, y)
    sleepMs(40)
    post(.mouseMoved, x, y)
    sleepMs(Double(opt("--settle-ms") ?? "60") ?? 60)
    let t = nowMs()
    post(.leftMouseDown, x, y)
    sleepMs(hold)
    post(.leftMouseUp, x, y)
    out(["t_down": t, "click": [x, y]])

case "race":
    // From (fx, fy) wait `settle` ms, move to (tx, ty), wait `delay` ms, click.
    let (fx, fy, tx, ty, settle, delay) = (num(0), num(1), num(2), num(3), num(4), num(5))
    guardClick(fx, fy)
    guardClick(tx, ty)
    post(.mouseMoved, fx, fy)
    sleepMs(settle)
    let tMove = nowMs()
    post(.mouseMoved, tx, ty)
    sleepMs(delay)
    let tDown = nowMs()
    post(.leftMouseDown, tx, ty)
    sleepMs(20)
    post(.leftMouseUp, tx, ty)
    out(["t_move": tMove, "t_down": tDown, "from": [fx, fy], "to": [tx, ty], "delay_ms": delay])

case "drag":
    let (x1, y1, x2, y2) = (num(0), num(1), num(2), num(3))
    let steps = Int(num(4))
    guardClick(x1, y1)
    post(.mouseMoved, x1 - 1, y1)
    sleepMs(40)
    post(.mouseMoved, x1, y1)
    sleepMs(80)
    post(.leftMouseDown, x1, y1)
    sleepMs(60)
    for i in 1...max(steps, 1) {
        let f = Double(i) / Double(max(steps, 1))
        post(.leftMouseDragged, x1 + (x2 - x1) * f, y1 + (y2 - y1) * f)
        sleepMs(25)
    }
    sleepMs(60)
    post(.leftMouseUp, x2, y2)
    out(["drag": [x1, y1, x2, y2], "steps": steps])

case "keys":
    let text = args.first ?? ""
    let expect = pids("--expect-front")
    let front = frontmost()
    guard let fp = front["pid"] as? Int32, expect.contains(fp) else {
        out(["refused": true, "why": "frontmost is not the test app", "frontmost_pid": front["pid"] ?? -1]); exit(3)
    }
    for ch in text.utf16 {
        var c = ch
        for down in [true, false] {
            guard let e = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: down) else { fail("key") }
            e.keyboardSetUnicodeString(stringLength: 1, unicodeString: &c)
            e.post(tap: .cghidEventTap)
            sleepMs(15)
        }
    }
    out(["keys": text])

case "windows":
    let ours = pids("--pids")
    let list = onscreenWindows().filter { ours.contains(($0[kCGWindowOwnerPID as String] as? Int32) ?? -1) }
    out(list.map { describe($0, ours: ours) })

case "window":
    // One window by number, on screen or not.
    let n = CGWindowID(num(0))
    let list = (CGWindowListCopyWindowInfo([.optionIncludingWindow], n) as? [[String: Any]]) ?? []
    out(list.map { describe($0, ours: [($0[kCGWindowOwnerPID as String] as? Int32) ?? -1]) })

case "hit":
    // What the window server reports as the window a mouse-down at (x, y) would hit.
    _ = NSApplication.shared
    let mainH = NSScreen.screens.first?.frame.height ?? 0
    let n = NSWindow.windowNumber(at: NSPoint(x: num(0), y: mainH - num(1)), belowWindowWithWindowNumber: 0)
    let info = (CGWindowListCopyWindowInfo([.optionIncludingWindow], CGWindowID(n)) as? [[String: Any]])?.first
    out(["x": num(0), "y": num(1), "number": n,
         "pid": info?[kCGWindowOwnerPID as String] ?? -1, "layer": info?[kCGWindowLayer as String] ?? NSNull()])

case "pixel":
    let img = loadImage(args[0])
    var res: [[String: Any]] = []
    var i = 1
    while i + 1 < args.count {
        guard let x = Int(args[i]), let y = Int(args[i + 1]) else { break }
        res.append(["x": x, "y": y, "rgb": pixel(img, x, y)])
        i += 2
    }
    out(["file": args[0], "width": img.width, "height": img.height,
         "colorspace": (img.colorSpace?.name as String?) ?? "", "pixels": res])

case "run":
    guard let script = args.first else { fail("run <script> [args]") }
    let p = Process()
    p.executableURL = URL(fileURLWithPath: "/bin/bash")
    p.arguments = args
    var env = ProcessInfo.processInfo.environment
    env["RUNNER"] = Bundle.main.executablePath ?? CommandLine.arguments[0]
    p.environment = env
    do { try p.run() } catch { fail("cannot run \(script): \(error)") }
    p.waitUntilExit()
    exit(p.terminationStatus)

default:
    fail("unknown command \(cmd)")
}
