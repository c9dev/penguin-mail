import AppKit
import PenguinMailFFI
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// Pulling the message list past its top checks for mail.
@Suite(.serialized, .takesTurns) @MainActor
struct PullToCheckTests {
    /// One event of a touchpad, as the system sends it: `dy` points down.
    func touch(_ phase: NSEvent.Phase, dy: Int32 = 0) throws -> NSEvent {
        let made = try #require(
            CGEvent(
                scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 2, wheel1: dy, wheel2: 0,
                wheel3: 0))
        // 99 is the scroll phase and 88 says the device scrolls by points.
        made.setIntegerValueField(try #require(CGEventField(rawValue: 99)), value: Int64(phase.rawValue == 1 ? 1 : phase == .changed ? 2 : 4))
        made.setIntegerValueField(.scrollWheelEventIsContinuous, value: 1)
        let event = try #require(NSEvent(cgEvent: made))
        try #require(event.phase == phase)
        try #require(event.scrollingDeltaY == CGFloat(dy))
        return event
    }

    func watcher(in view: NSView) -> PullWatcherView? {
        (view as? PullWatcherView) ?? view.subviews.lazy.compactMap { watcher(in: $0) }.first
    }

    @Test func aSlowPullAtTheTopChecksOnceAndTheListScrolledDownDoesNot() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        let window = NSWindow(
            contentRect: CGRect(x: 0, y: 0, width: 420, height: 400), styleMask: [.titled],
            backing: .buffered, defer: false)
        defer { window.orderOut(nil); window.contentView = nil; model.stop(); mail.close() }
        await model.start()
        let host = NSHostingView(rootView: ThreadList(model: model))
        window.contentView = host
        window.orderFront(nil)
        let limit = ContinuousClock.now + .seconds(60)
        while model.rows.count < 10 || watcher(in: host)?.listOnScreen()?.documentView?.frame.height ?? 0 < 500 {
            if ContinuousClock.now > limit { Issue.record("no list"); return }
            try await Task.sleep(for: .milliseconds(20))
        }
        let view = try #require(watcher(in: host))
        #expect(!view.enabled, "off until the setting is on")
        #expect(view.atTop)

        var checks = 0
        let pull = ListPull { checks += 1 }
        let heard = PullWatcherView(pull: pull)
        heard.frame = host.bounds
        host.addSubview(heard)
        #expect(heard.atTop)
        heard.take(try touch(.began))
        heard.take(try touch(.changed, dy: 70))
        #expect(pull.shown?.fraction == 0.5)
        heard.take(try touch(.changed, dy: 200))
        #expect(checks == 0, "a flick checks nothing")
        try await Task.sleep(for: .milliseconds(400))
        heard.take(try touch(.changed, dy: 2))
        heard.take(try touch(.changed, dy: 2))
        #expect(checks == 1)
        heard.take(try touch(.ended))
        #expect(pull.shown == nil)

        let scroll = try #require(heard.listOnScreen())
        scroll.contentView.scroll(to: NSPoint(x: 0, y: scroll.contentView.bounds.minY + 120))
        #expect(!heard.atTop)
        heard.take(try touch(.began))
        heard.take(try touch(.changed, dy: 200))
        #expect(pull.shown == nil, "scrolling back up is no pull")
        heard.take(try touch(.ended))
    }

    @Test func theSettingTurnsTheWatcherOn() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        defer { model.stop(); mail.close() }
        await model.start()
        #expect(model.listLook?.pullToCheck == false)
        let settings = try await mail.openSettings()
        #expect(try await settings.setSwitch(key: "pull-to-refresh", on: true))
        model.engineChanged(.settingsChanged(effects: [.pullToRefresh]))
        let limit = ContinuousClock.now + .seconds(30)
        while model.listLook?.pullToCheck != true {
            if ContinuousClock.now > limit { Issue.record("the list never heard"); return }
            try await Task.sleep(for: .milliseconds(10))
        }
    }

    @Test func theIndicatorDraws() async throws {
        let drawn = try ThreadRowRenderTests().render(
            PullIndicator(pull: PullData(fraction: 0.6, words: "Pull to check for mail", check: false))
                .background(.white),
            named: "pull", dark: false, size: CGSize(width: 260, height: 90))
        #expect(drawn > 200, "\(drawn) inked pixels")
    }
}
