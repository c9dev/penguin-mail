import AppKit
import Foundation
import Testing

@testable import PenguinMailApp

/// A wake from sleep tells the core, through the same door a network
/// change uses, and stops telling once the watch stops.
@Suite(.serialized) @MainActor
struct WakeTests {
    final class Count: @unchecked Sendable {
        var woke = 0
        var changes: [Bool] = []
    }

    @Test func aWakeFromSleepIsToldToTheCore() {
        let center = NotificationCenter()
        let count = Count()
        let watch = NetworkWatch(
            changed: { count.changes.append($0) }, woke: { count.woke += 1 }, center: center)
        defer { watch.stop() }
        center.post(name: NSWorkspace.didWakeNotification, object: nil)
        center.post(name: NSWorkspace.didWakeNotification, object: nil)
        #expect(count.woke == 2, "each wake is told; the core gathers the burst")
    }

    @Test func aStoppedWatchHearsNoMoreWakes() {
        let center = NotificationCenter()
        let count = Count()
        let watch = NetworkWatch(changed: { _ in }, woke: { count.woke += 1 }, center: center)
        watch.stop()
        center.post(name: NSWorkspace.didWakeNotification, object: nil)
        #expect(count.woke == 0)
    }
}
