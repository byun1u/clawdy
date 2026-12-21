// item <width pt> <seconds>: a status item of that width (another app's icon in the menu bar).
import AppKit
let a = CommandLine.arguments
let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let item = NSStatusBar.system.statusItem(withLength: CGFloat(Double(a[1])!))
item.button?.title = String(repeating: "▮", count: 3)
Timer.scheduledTimer(withTimeInterval: Double(a[2])!, repeats: false) { _ in exit(0) }
app.run()
