// Holder and second process of second-process.txt: swiftc -O second-process.swift; run it with 40 (stay alive), then again with 0. No iwannaread code.
// Reference: start a display stream, take a frame, stop, stay alive. No code of ours.
import Foundation
import ScreenCaptureKit
final class Out: NSObject, SCStreamOutput { let s = DispatchSemaphore(value: 0)
  func stream(_ st: SCStream, didOutputSampleBuffer b: CMSampleBuffer, of t: SCStreamOutputType) { s.signal() } }
func go() {
  let sem = DispatchSemaphore(value: 0); var content: SCShareableContent?
  SCShareableContent.getExcludingDesktopWindows(true, onScreenWindowsOnly: false) { c, e in content = c; sem.signal() }
  guard sem.wait(timeout: .now() + 5) == .success, let c = content, let d = c.displays.first else { print("{\"ref\":\"no content\"}"); return }
  let cfg = SCStreamConfiguration(); cfg.width = 640; cfg.height = 400
  let st = SCStream(filter: SCContentFilter(display: d, excludingWindows: []), configuration: cfg, delegate: nil)
  let o = Out(); try! st.addStreamOutput(o, type: .screen, sampleHandlerQueue: DispatchQueue(label: "q"))
  let t = Date(); var err = "none"; let s2 = DispatchSemaphore(value: 0)
  st.startCapture { e in if let e { err = "\((e as NSError).code)" }; s2.signal() }
  let ok = s2.wait(timeout: .now() + 5) == .success
  let f = ok && o.s.wait(timeout: .now() + 2) == .success
  let s3 = DispatchSemaphore(value: 0); st.stopCapture { _ in s3.signal() }
  let stopped = s3.wait(timeout: .now() + 5) == .success
  print("{\"ref_started\":\(ok),\"error\":\"\(err)\",\"frame\":\(f),\"stopped\":\(stopped),\"ms\":\(Int(-t.timeIntervalSinceNow * 1000))}")
}
autoreleasepool { go() }
fflush(stdout)
Thread.sleep(forTimeInterval: Double(CommandLine.arguments.dropFirst().first ?? "0")!)
