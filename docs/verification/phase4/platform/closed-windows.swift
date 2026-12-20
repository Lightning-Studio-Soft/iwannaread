// closed-windows.txt: when a closed window leaves the window list while its app lives on.
import AppKit
// When does a closed window leave the window list while its app lives on?
let app = NSApplication.shared; app.setActivationPolicy(.regular)
let t0 = Date(); func ms() -> Int { Int(-t0.timeIntervalSinceNow * 1000) }
struct V { let name: String; let key, anim, kept: Bool }
let vs = [V(name: "releasedWhenClosed", key: false, anim: true, kept: false), V(name: "noanim", key: false, anim: false, kept: false),
          V(name: "kept-control", key: false, anim: true, kept: true), V(name: "key-noanim", key: true, anim: false, kept: false)]
var refs: [Unmanaged<NSWindow>] = []; var ids: [Int] = []
autoreleasepool {
  for (i, v) in vs.enumerated() {
    let w = NSWindow(contentRect: NSRect(x: 100 + 60 * i, y: 150 + 40 * i, width: 400, height: 300), styleMask: [.titled, .closable], backing: .buffered, defer: false)
    w.title = "GAME \(v.name)"; w.isReleasedWhenClosed = !v.kept; w.backgroundColor = .blue
    if !v.anim { w.animationBehavior = .none }
    if v.key { w.makeKeyAndOrderFront(nil); app.activate(ignoringOtherApps: true) } else { w.orderFrontRegardless() }
    // AppKit releases this reference when the window closes (the default for a window made in code).
    refs.append(Unmanaged.passRetained(w)); ids.append(w.windowNumber) } }
var gone = Set<Int>(); var closedAt = 0
func listed() -> Set<Int> { Set((CGWindowListCopyWindowInfo(.optionAll, kCGNullWindowID) as! [[String: Any]]).compactMap { $0["kCGWindowNumber"] as? Int }) }
DispatchQueue.main.asyncAfter(deadline: .now() + 2) { autoreleasepool { for r in refs { r.takeUnretainedValue().close() } }; closedAt = ms(); print("closed at", closedAt); fflush(stdout) }
let timer = Timer.scheduledTimer(withTimeInterval: 0.05, repeats: true) { _ in autoreleasepool {
  guard closedAt > 0 else { return }; let l = listed()
  for (i, id) in ids.enumerated() where !l.contains(id) && !gone.contains(id) { gone.insert(id); print(vs[i].name, "left the list after", ms() - closedAt, "ms"); fflush(stdout) } } }
func post(_ at: Double, _ what: String) { DispatchQueue.main.asyncAfter(deadline: .now() + at) { print("event:", what, ms() - closedAt); fflush(stdout)
  app.postEvent(NSEvent.otherEvent(with: .applicationDefined, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: 0, context: nil, subtype: 0, data1: 0, data2: 0)!, atStart: false) } }
post(6, "applicationDefined")
DispatchQueue.main.asyncAfter(deadline: .now() + 10) { print("event: another window shown", ms() - closedAt); let w = NSWindow(contentRect: NSRect(x: 300, y: 300, width: 200, height: 100), styleMask: [.titled], backing: .buffered, defer: false); w.title = "GAME new"; w.isReleasedWhenClosed = false; w.makeKeyAndOrderFront(nil); refs.append(Unmanaged.passRetained(w)) }
DispatchQueue.main.asyncAfter(deadline: .now() + 14) { for (i, id) in ids.enumerated() where !gone.contains(id) { print(vs[i].name, "still listed at the end") }; exit(0) }
app.run()
