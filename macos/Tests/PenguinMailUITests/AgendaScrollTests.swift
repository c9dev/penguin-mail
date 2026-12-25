import AppKit
import PenguinMailFFI
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// The agenda in a window, scrolled the way a person scrolls it.
@Suite(.serialized, .takesTurns) @MainActor
struct AgendaScrollTests {
    private func scrollView(in view: NSView) -> NSScrollView? {
        if let found = view as? NSScrollView { return found }
        return view.subviews.lazy.compactMap { scrollView(in: $0) }.first
    }

    private func scroll(_ view: NSScrollView, toEnd: Bool) {
        let room = max(0, (view.documentView?.frame.height ?? 0) - view.contentView.bounds.height)
        view.contentView.scroll(to: NSPoint(x: 0, y: toEnd ? room : 0))
        view.reflectScrolledClipView(view.contentView)
    }

    @Test func eachScrollToTheEndBringsLaterDays() async throws {
        _ = NSApplication.shared
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = CalendarModel(mail: mail)
        let window = NSWindow(
            contentRect: CGRect(x: 100, y: 100, width: 700, height: 500), styleMask: [.titled],
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer {
            window.orderOut(nil)
            window.contentView = nil
            model.close()
            mail.close()
        }
        await model.open()
        model.setView(.agenda)
        try await until("the agenda") { !model.agenda.isEmpty }
        let host = NSHostingView(rootView: AgendaView(model: model, open: { _ in }))
        window.contentView = host
        window.orderFront(nil)
        try await until("the list to draw") { (scrollView(in: host)?.documentView?.frame.height ?? 0) > 1000 }
        for round in 1...3 {
            // What loads by itself when the list comes on screen is not
            // the scroll's doing.
            try await Task.sleep(for: .milliseconds(600))
            let last = try #require(model.agenda.last?.day)
            let list = try #require(scrollView(in: host))
            // The lazy list learns its height as it draws, so the end moves.
            try await until("later days, round \(round)", seconds: 10) {
                scroll(list, toEnd: true)
                return (model.agenda.last?.day ?? "") > last
            }
        }
        #expect(model.agenda.map(\.day) == model.agenda.map(\.day).sorted())
    }

    @Test func restingInTheMiddleAsksForNothing() async throws {
        _ = NSApplication.shared
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = CalendarModel(mail: mail)
        let window = NSWindow(
            contentRect: CGRect(x: 100, y: 100, width: 700, height: 500), styleMask: [.titled],
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer {
            window.orderOut(nil)
            window.contentView = nil
            model.close()
            mail.close()
        }
        await model.open()
        model.setView(.agenda)
        try await until("the agenda") { !model.agenda.isEmpty }
        window.contentView = NSHostingView(rootView: AgendaView(model: model, open: { _ in }))
        window.orderFront(nil)
        try await Task.sleep(for: .seconds(2))
        let days = model.agenda.count
        try await Task.sleep(for: .seconds(2))
        #expect(model.agenda.count == days, "a list nobody scrolls stays as long as it is")
    }
}
