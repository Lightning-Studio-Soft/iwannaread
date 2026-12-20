// Types text for the overlay e2e (scripts/mac/overlay-e2e-scenario.sh), only
// while one of the test's own apps is frontmost.
//
//   type-keys TEXT --expect-front PID[,PID...]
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
