// A ScreenCaptureKit screenshot of a screen region, the way another app
// would capture it: a display filter that leaves no window out. The overlay
// e2e (scripts/mac/overlay-e2e-scenario.sh) uses it to record whether the
// overlay's `sharingType = .none` keeps it out of ScreenCaptureKit captures.
//
//   sck-shot OUT.png X Y W H      (global top-left points)
//
// It needs the screen-recording grant of the app it runs under (the S6
// runner). macOS 14 or later (SCScreenshotManager).
import CoreGraphics
import Foundation
import ImageIO
import ScreenCaptureKit
import UniformTypeIdentifiers

func fail(_ s: String) -> Never {
    FileHandle.standardError.write("sck-shot: \(s)\n".data(using: .utf8)!)
    exit(1)
}

let a = CommandLine.arguments
guard a.count == 6, let x = Double(a[2]), let y = Double(a[3]), let w = Double(a[4]),
      let h = Double(a[5]) else { fail("usage: sck-shot OUT.png X Y W H") }

let done = DispatchSemaphore(value: 0)
var image: CGImage?
var problem: String?
Task {
    do {
        let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
        let centre = CGPoint(x: x + w / 2, y: y + h / 2)
        guard let d = content.displays.first(where: { CGDisplayBounds($0.displayID).contains(centre) })
            ?? content.displays.first else { throw NSError(domain: "sck-shot: no display", code: 1) }
        let bounds = CGDisplayBounds(d.displayID)
        let filter = SCContentFilter(display: d, excludingWindows: [])
        let scale = Double(filter.pointPixelScale)
        let cfg = SCStreamConfiguration()
        cfg.sourceRect = CGRect(x: x - bounds.minX, y: y - bounds.minY, width: w, height: h)
        cfg.width = Int(w * scale)
        cfg.height = Int(h * scale)
        cfg.showsCursor = false
        image = try await SCScreenshotManager.captureImage(contentFilter: filter, configuration: cfg)
    } catch {
        problem = "\(error)"
    }
    done.signal()
}
done.wait()
guard let img = image else { fail(problem ?? "no image") }
guard let dst = CGImageDestinationCreateWithURL(URL(fileURLWithPath: a[1]) as CFURL,
                                                UTType.png.identifier as CFString, 1, nil)
else { fail("cannot write \(a[1])") }
CGImageDestinationAddImage(dst, img, nil)
if !CGImageDestinationFinalize(dst) { fail("cannot write \(a[1])") }
