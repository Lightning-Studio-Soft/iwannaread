// backdrop x,y,w,h: plain panels of the test's own around a rectangle (the game's
// window, in the global coordinates `runner windows` gives: top-left origin,
// points). A see-through bar or notice outside the game's window then blurs
// these panels, never another app's window. The panels cover the first screen
// around the rectangle and never overlap it, so the game stays visible and
// clickable; a click that misses the game lands on them, not on another app.
// They never take the keyboard (borderless, non-activating). Ends on SIGTERM.
import AppKit

let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let args = CommandLine.arguments
let p = args.count == 2 ? args[1].split(separator: ",").compactMap { Double($0) } : []
guard p.count == 4, let screen = NSScreen.screens.first else {
    FileHandle.standardError.write("usage: backdrop x,y,w,h\n".data(using: .utf8)!)
    exit(2)
}
let s = screen.frame
// AppKit's global coordinates start at the first screen's bottom-left corner.
let hole = NSRect(x: p[0], y: s.maxY - p[1] - p[3], width: p[2], height: p[3])
let rects = [
    NSRect(x: s.minX, y: hole.maxY, width: s.width, height: s.maxY - hole.maxY),
    NSRect(x: s.minX, y: s.minY, width: s.width, height: hole.minY - s.minY),
    NSRect(x: s.minX, y: hole.minY, width: hole.minX - s.minX, height: hole.height),
    NSRect(x: hole.maxX, y: hole.minY, width: s.maxX - hole.maxX, height: hole.height),
]
var panels: [NSPanel] = []
for r in rects where r.width > 0 && r.height > 0 {
    let w = NSPanel(contentRect: r, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
    w.backgroundColor = NSColor(calibratedWhite: 0.17, alpha: 1)
    w.isOpaque = true
    w.hasShadow = false
    w.level = .normal
    w.collectionBehavior = [.canJoinAllSpaces, .stationary, .ignoresCycle]
    w.isReleasedWhenClosed = false
    w.orderFrontRegardless()
    panels.append(w)
}
signal(SIGTERM) { _ in exit(0) }
print("{\"event\":\"backdrop\",\"panels\":\(panels.count)}")
fflush(stdout)
app.run()
