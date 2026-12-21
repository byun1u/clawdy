// Moves the mouse with posted events: move <x> <y> [<x> <y> ...] [--ms <per step>] [--steps n]
// Coordinates are CoreGraphics points (from the top left of the main display). The last
// position stays; `--back` returns to where the mouse was.
import CoreGraphics
import Foundation
var args = Array(CommandLine.arguments.dropFirst())
var ms = 8.0, steps = 20, back = false
var pts: [CGPoint] = []
var holds: [(Int, Double)] = []
var i = 0
while i < args.count {
    switch args[i] {
    case "--ms": ms = Double(args[i + 1])!; i += 2
    case "--steps": steps = Int(args[i + 1])!; i += 2
    case "--back": back = true; i += 1
    case "--hold": holds.append((pts.count, Double(args[i + 1])!)); i += 2
    default: pts.append(CGPoint(x: Double(args[i])!, y: Double(args[i + 1])!)); i += 2
    }
}
let start = CGEvent(source: nil)!.location
func go(_ p: CGPoint) {
    CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: p, mouseButton: .left)?
        .post(tap: .cghidEventTap)
}
var from = start
for (n, p) in pts.enumerated() {
    for h in holds where h.0 == n { usleep(UInt32(h.1 * 1000)) }
    for s in 1...steps {
        let t = Double(s) / Double(steps)
        go(CGPoint(x: from.x + (p.x - from.x) * t, y: from.y + (p.y - from.y) * t))
        usleep(UInt32(ms * 1000))
    }
    from = p
    print(String(format: "at (%.0f, %.0f) %.4f", p.x, p.y, Date().timeIntervalSince1970.truncatingRemainder(dividingBy: 1000)))
    fflush(stdout)
}
if back { usleep(300_000); go(start) }
print("from \(start) to \(from)")
