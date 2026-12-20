// Types text for the overlay e2e (scripts/mac/overlay-e2e-scenario.sh), only
// while one of the test's own apps is frontmost.
//
//   type-keys TEXT --expect-front PID[,PID...]
//   type-keys --wheel LINES --expect-over PID   (negative scrolls down; only
//       while the window under the pointer is that app's)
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

let args = CommandLine.arguments
if args.count == 5, args[1] == "--wheel", args[3] == "--expect-over",
   let lines = Int32(args[2]), let pid = Int32(args[4]) {
    guard CGPreflightPostEventAccess() else { refuse("no event-posting grant") }
    guard let at = CGEvent(source: nil)?.location else { refuse("no pointer") }
    let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
        as? [[String: Any]] ?? []
    // Front to back: the first one under the pointer gets the wheel.
    let top = list.first {
        guard let b = $0[kCGWindowBounds as String] as? NSDictionary,
              let r = CGRect(dictionaryRepresentation: b) else { return false }
        return r.contains(at)
    }
    guard let owner = top?[kCGWindowOwnerPID as String] as? Int32, owner == pid
    else { refuse("the window under the pointer is not the test app's") }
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
