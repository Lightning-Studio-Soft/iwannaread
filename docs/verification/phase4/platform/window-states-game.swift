// The windows of window-states.txt: minimised, ordered out, closed but kept, closed and released.
import AppKit
// One app that stays alive; windows: A minimised, B ordered out, C closed but kept, D closed and released.
let app = NSApplication.shared; app.setActivationPolicy(.regular)
var ws: [String: NSWindow] = [:]
autoreleasepool {
  for (i, n) in ["mini", "out", "closekeep", "closefree"].enumerated() {
    let w = NSWindow(contentRect: NSRect(x: 100 + 60 * i, y: 150 + 40 * i, width: 400, height: 300), styleMask: [.titled, .closable, .miniaturizable], backing: .buffered, defer: false)
    w.title = "GAME \(n)"; w.isReleasedWhenClosed = false; w.backgroundColor = .blue; w.orderFrontRegardless(); ws[n] = w
    print(n, w.windowNumber)
  }
}
print("ready"); fflush(stdout)
DispatchQueue.main.asyncAfter(deadline: .now() + 5) { autoreleasepool {
  ws["mini"]!.miniaturize(nil); ws["out"]!.orderOut(nil); ws["closekeep"]!.close(); ws["closefree"]!.close(); ws["closefree"] = nil
  print("acted"); fflush(stdout) } }
DispatchQueue.main.asyncAfter(deadline: .now() + 12) { autoreleasepool { ws["mini"]!.deminiaturize(nil); ws["out"]!.orderFrontRegardless() } }
DispatchQueue.main.asyncAfter(deadline: .now() + 20) { exit(0) }
app.run()
