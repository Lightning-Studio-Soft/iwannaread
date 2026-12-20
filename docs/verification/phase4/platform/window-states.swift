// window-states.txt: what the window lists, SCShareableContent and a stream say. Arguments: name=windowNumber from window-states-game.swift.
import AppKit
import Foundation
import ScreenCaptureKit
_ = NSApplication.shared
let t0 = Date(); func ms() -> Int { Int(-t0.timeIntervalSinceNow * 1000) }
let names = CommandLine.arguments.dropFirst().map { $0.split(separator: "=") }.map { (String($0[0]), CGWindowID($0[1])!) }
final class D: NSObject, SCStreamDelegate, SCStreamOutput { let n: String; var last = -1; init(_ n: String) { self.n = n }
  func stream(_ s: SCStream, didStopWithError e: Error) { print(ms(), "STREAM", n, "stopped", (e as NSError).code); fflush(stdout) }
  func stream(_ s: SCStream, didOutputSampleBuffer b: CMSampleBuffer, of t: SCStreamOutputType) {
    guard let a = (CMSampleBufferGetSampleAttachmentsArray(b, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]])?.first, let st = a[.status] as? Int else { return }
    if st != last { print(ms(), "STREAM", n, "status", st); last = st; fflush(stdout) } } }
func content(_ on: Bool) -> SCShareableContent? { let s = DispatchSemaphore(value: 0); var c: SCShareableContent?
  SCShareableContent.getExcludingDesktopWindows(false, onScreenWindowsOnly: on) { x, _ in c = x; s.signal() }; _ = s.wait(timeout: .now() + 5); return c }
var keep: [Any] = []
let c0 = content(false)
for (n, id) in names { guard let w = c0?.windows.first(where: { $0.windowID == id }) else { print("no sc window", n); continue }
  let cfg = SCStreamConfiguration(); cfg.width = 800; cfg.height = 600; let d = D(n)
  let st = SCStream(filter: SCContentFilter(desktopIndependentWindow: w), configuration: cfg, delegate: d)
  try! st.addStreamOutput(d, type: .screen, sampleHandlerQueue: DispatchQueue(label: n)); let s = DispatchSemaphore(value: 0)
  st.startCapture { e in print(ms(), "started", n, e.map { "\(($0 as NSError).code)" } ?? "ok"); s.signal() }; _ = s.wait(timeout: .now() + 5); keep.append(st); keep.append(d) }
var last: [String: String] = [:]
while ms() < 17000 {
  let sc = content(false)
  for (n, id) in names {
    let inc = (CGWindowListCopyWindowInfo(.optionIncludingWindow, id) as? [[String: Any]])?.contains { ($0["kCGWindowNumber"] as? Int) == Int(id) } ?? false
    let all = (CGWindowListCopyWindowInfo(.optionAll, kCGNullWindowID) as? [[String: Any]])?.first { ($0["kCGWindowNumber"] as? Int) == Int(id) }
    let w = sc?.windows.first { $0.windowID == id }
    var a = "absent"; if let d = all { a = d.filter { !["kCGWindowBounds", "kCGWindowNumber", "kCGWindowOwnerPID", "kCGWindowOwnerName"].contains($0.key) }.map { "\($0.key.dropFirst(9))=\($0.value)" }.sorted().joined(separator: ",") }
    let s = "incl=\(inc) all[\(a)] sc=\(w.map { "onScreen=\($0.isOnScreen),active=\($0.isActive)" } ?? "absent")"
    if last[n] != s { print(ms(), n, s); last[n] = s; fflush(stdout) } }
  usleep(100_000) }
