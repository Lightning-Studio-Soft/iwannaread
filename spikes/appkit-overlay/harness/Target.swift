// IWR S6 Target: the "game" under the overlay for spike S6 (AppKit). Not product code.
//
// A normal, activating app with one titled window in a flat colour. It logs
// every click, key, activation, key-window and full-screen change as JSONL,
// with positions in global top-left points. A control file (`<dir>/cmd`)
// toggles full screen, activates or quits it.
//
// Usage: target --log FILE --control DIR --frame x,y,w,h [--max-seconds N]

import AppKit

func arg(_ name: String) -> String? {
    let a = CommandLine.arguments
    if let i = a.firstIndex(of: name), i + 1 < a.count { return a[i + 1] }
    return nil
}

let logPath = arg("--log") ?? "/dev/null"
let ctlDir = arg("--control") ?? "/tmp"
let maxSeconds = Double(arg("--max-seconds") ?? "120") ?? 120
FileManager.default.createFile(atPath: logPath, contents: nil)
let logHandle = FileHandle(forWritingAtPath: logPath)!
let started = Date()

func log(_ d: [String: Any]) {
    var d = d
    d["t"] = Date().timeIntervalSince1970 * 1000
    guard let data = try? JSONSerialization.data(withJSONObject: d, options: [.sortedKeys]) else { return }
    var line = data
    line.append(10)
    logHandle.write(line) // one write per line, so readers never see half a line
}

func mainHeight() -> CGFloat { NSScreen.screens.first?.frame.height ?? 0 }
func cgPoint(_ p: NSPoint) -> [Double] { [Double(p.x), Double(mainHeight() - p.y)] }
func cgRect(_ r: NSRect) -> [Double] {
    [Double(r.origin.x), Double(mainHeight() - r.origin.y - r.size.height), Double(r.size.width), Double(r.size.height)]
}

var clicks = 0
var keys = 0

final class TargetView: NSView {
    override var isFlipped: Bool { true }
    override var acceptsFirstResponder: Bool { true }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    override func draw(_ dirtyRect: NSRect) {
        // Flat sRGB (70, 120, 180): pixel probes compare against this.
        NSColor(srgbRed: 70 / 255, green: 120 / 255, blue: 180 / 255, alpha: 1).setFill()
        bounds.fill()
        let attrs: [NSAttributedString.Key: Any] = [
            .font: NSFont.systemFont(ofSize: 20, weight: .semibold),
            .foregroundColor: NSColor.white,
        ]
        ("S6 test app (the \"game\"): clicks and keys are logged" as NSString)
            .draw(at: NSPoint(x: 24, y: 18), withAttributes: attrs)
        ("clicks \(clicks)   keys \(keys)" as NSString).draw(at: NSPoint(x: 24, y: 50), withAttributes: attrs)
    }

    override func mouseDown(with e: NSEvent) {
        clicks += 1
        log(["ev": "mouse_down", "xy": cgPoint(NSEvent.mouseLocation), "n": clicks])
        needsDisplay = true
    }

    override func mouseUp(with e: NSEvent) {
        log(["ev": "mouse_up", "xy": cgPoint(NSEvent.mouseLocation)])
    }

    override func keyDown(with e: NSEvent) {
        keys += 1
        log(["ev": "key_down", "chars": e.characters ?? "", "n": keys])
        needsDisplay = true
    }
}

final class Delegate: NSObject, NSApplicationDelegate {
    var window: NSWindow!

    func applicationDidFinishLaunching(_ n: Notification) {
        let parts = (arg("--frame") ?? "200,200,900,560").split(separator: ",").compactMap { Double($0) }
        let (x, y, w, h) = (parts[0], parts[1], parts[2], parts[3])
        // Content rect in AppKit coordinates (bottom-left origin).
        let content = NSRect(x: x, y: Double(mainHeight()) - y - h, width: w, height: h)
        window = NSWindow(contentRect: content, styleMask: [.titled, .closable, .miniaturizable, .resizable],
                          backing: .buffered, defer: false)
        window.title = "IWR S6 Target"
        window.isReleasedWhenClosed = false
        window.collectionBehavior = [.fullScreenPrimary]
        window.contentView = TargetView(frame: NSRect(x: 0, y: 0, width: w, height: h))
        window.makeKeyAndOrderFront(nil)
        window.makeFirstResponder(window.contentView)
        NSApp.activate()

        let nc = NotificationCenter.default
        let events: [(Notification.Name, String)] = [
            (NSApplication.didBecomeActiveNotification, "app_active"),
            (NSApplication.didResignActiveNotification, "app_inactive"),
            (NSWindow.didBecomeKeyNotification, "window_key"),
            (NSWindow.didResignKeyNotification, "window_resign_key"),
            (NSWindow.didEnterFullScreenNotification, "fullscreen_entered"),
            (NSWindow.didExitFullScreenNotification, "fullscreen_exited"),
        ]
        for (name, ev) in events {
            nc.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                guard let self else { return }
                log(["ev": ev, "frame": cgRect(self.window.frame),
                     "content": cgRect(self.window.contentLayoutRect.offsetBy(dx: self.window.frame.origin.x,
                                                                             dy: self.window.frame.origin.y))])
            }
        }
        log(["ev": "ready", "pid": ProcessInfo.processInfo.processIdentifier,
             "window_number": window.windowNumber, "frame": cgRect(window.frame),
             "backing_scale": window.backingScaleFactor])

        Timer.scheduledTimer(withTimeInterval: 0.03, repeats: true) { [weak self] _ in
            guard let self else { return }
            if Date().timeIntervalSince(started) > maxSeconds {
                log(["ev": "quit", "why": "watchdog"])
                NSApp.terminate(nil)
            }
            let path = ctlDir + "/cmd"
            guard let text = try? String(contentsOfFile: path, encoding: .utf8) else { return }
            try? FileManager.default.removeItem(atPath: path)
            for line in text.split(separator: "\n") {
                log(["ev": "cmd", "line": String(line)])
                switch line {
                case "fullscreen": self.window.toggleFullScreen(nil)
                case "activate": NSApp.activate()
                case "quit": log(["ev": "quit", "why": "cmd"]); NSApp.terminate(nil)
                default: break
                }
            }
        }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ s: NSApplication) -> Bool { true }
}

let app = NSApplication.shared
let delegate = Delegate()
app.delegate = delegate
app.setActivationPolicy(.regular)
app.run()
