// Types text for the overlay e2e (scripts/mac/overlay-e2e-scenario.sh), only
// while one of the test's own apps is frontmost.
//
//   type-keys TEXT --expect-front PID[,PID...]
//   type-keys --wheel LINES --expect-over PID   (negative scrolls down; only
//       while the window under the pointer is that app's)
//   type-keys --right-click --expect-over PID   (a right click where the
//       pointer is, under the same guard)
//
// Every character is posted as virtual key 0 (A) with the character attached.
// The events come from a private source with no modifier flags: an event from
// the shared HID source carries whatever modifiers another program's injected
// events left set, and Fn+A is macOS's "focus the Dock" shortcut, which takes
// the keyboard from the game. It needs the event-posting grant of the app it
// runs under (the S6 runner) and never asks for one.
import AppKit
import CoreGraphics

func refuse(_ why: String) -> Never {
    print("{\"refused\": \"\(why)\"}")
    exit(3)
}

/// The pointer, if the window under it is `pid`'s (front to back: the first
/// one under the pointer gets the event).
func pointerOver(_ pid: Int32) -> CGPoint {
    guard CGPreflightPostEventAccess() else { refuse("no event-posting grant") }
    guard let at = CGEvent(source: nil)?.location else { refuse("no pointer") }
    let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
        as? [[String: Any]] ?? []
    let top = list.first {
        guard let b = $0[kCGWindowBounds as String] as? NSDictionary,
              let r = CGRect(dictionaryRepresentation: b) else { return false }
        return r.contains(at)
    }
    guard let owner = top?[kCGWindowOwnerPID as String] as? Int32, owner == pid
    else { refuse("the window under the pointer is not the test app's") }
    return at
}

let args = CommandLine.arguments
if args.count == 4, args[1] == "--right-click", args[2] == "--expect-over", let pid = Int32(args[3]) {
    let at = pointerOver(pid)
    guard let source = CGEventSource(stateID: .privateState) else { refuse("no event source") }
    for type in [CGEventType.rightMouseDown, .rightMouseUp] {
        guard let e = CGEvent(mouseEventSource: source, mouseType: type, mouseCursorPosition: at, mouseButton: .right)
        else { refuse("no event") }
        e.flags = []
        e.post(tap: .cghidEventTap)
        usleep(30000)
    }
    print("{\"right_click\": [\(Int(at.x)), \(Int(at.y))]}")
    exit(0)
}
if args.count == 5, args[1] == "--wheel", args[3] == "--expect-over",
   let lines = Int32(args[2]), let pid = Int32(args[4]) {
    _ = pointerOver(pid)
    guard let source = CGEventSource(stateID: .privateState),
          let e = CGEvent(scrollWheelEvent2Source: source, units: .line, wheelCount: 1, wheel1: lines, wheel2: 0, wheel3: 0)
    else { refuse("no event") }
    e.flags = []
    e.post(tap: .cghidEventTap)
    usleep(50000)
    print("{\"wheel\": \(lines)}")
    exit(0)
}
guard args.count == 4, args[2] == "--expect-front" else { refuse("usage") }
let expected = args[3].split(separator: ",").compactMap { Int32($0) }
guard CGPreflightPostEventAccess() else { refuse("no event-posting grant") }
guard let front = NSWorkspace.shared.frontmostApplication, expected.contains(front.processIdentifier)
else { refuse("frontmost is not a test app") }
guard let source = CGEventSource(stateID: .privateState) else { refuse("no event source") }
for unit in args[1].utf16 {
    var c = unit
    for down in [true, false] {
        guard let e = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: down) else { refuse("no event") }
        e.flags = []
        e.keyboardSetUnicodeString(stringLength: 1, unicodeString: &c)
        e.post(tap: .cghidEventTap)
        usleep(15000)
    }
}
print("{\"typed\": \(args[1].utf16.count)}")
