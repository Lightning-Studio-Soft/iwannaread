// Asks a test app to quit the way macOS does at log-out (the quit Apple event),
// for scripts/mac/run-e2e-scenario.sh. Only a process named iwannaread.
//
//   terminate PID
import AppKit

guard CommandLine.arguments.count == 2, let pid = Int32(CommandLine.arguments[1]),
      let app = NSRunningApplication(processIdentifier: pid),
      app.executableURL?.lastPathComponent == "iwannaread"
else { print("{\"refused\": true}"); exit(3) }
print("{\"asked\": \(app.terminate())}")
