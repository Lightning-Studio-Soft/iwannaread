// event-flags.txt: the modifiers an injected key leaves in the shared event state, by event source.
import AppKit
func st(_ l: String) { usleep(150_000); print(l, "hid", String(CGEventSource.flagsState(.hidSystemState).rawValue, radix: 16), "session", String(CGEventSource.flagsState(.combinedSessionState).rawValue, radix: 16)) }
func key(_ s: CGEventSource?, _ k: CGKeyCode, _ d: Bool, _ f: UInt64) { let e = CGEvent(keyboardEventSource: s, virtualKey: k, keyDown: d)!; e.flags = CGEventFlags(rawValue: f); e.post(tap: .cghidEventTap); usleep(40_000) }
func clear(_ s: CGEventSource?) { let e = CGEvent(source: s)!; e.type = .flagsChanged; e.flags = []; e.post(tap: .cghidEventTap); st("  after a cleared flagsChanged") }
st("start")
key(nil, 0x69, true, 0x860000); key(nil, 0x69, false, 0x860000); st("nil source, F13 with fn+ctrl+shift"); clear(nil)
let p = CGEventSource(stateID: .privateState)
key(p, 0x69, true, 0x860000); key(p, 0x69, false, 0x860000); st("private source, the same"); clear(p)
key(p, 0x69, true, 0x860000); key(p, 0x69, false, 0); st("private source, key up with no flags"); clear(p); clear(nil)
