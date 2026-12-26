import AppKit
import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// A calendar file in a window of its own, on the demo core.
@Suite(.serialized, .takesTurns) @MainActor
struct CalendarFileTests {
    static let two =
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:a@x\r\n"
        + "DTSTART:20261105T083000Z\r\nDTEND:20261105T093000Z\r\nSUMMARY:Review\r\nEND:VEVENT\r\n"
        + "BEGIN:VEVENT\r\nUID:b@x\r\nDTSTART:20261106T083000Z\r\nDTEND:20261106T093000Z\r\n"
        + "SUMMARY:Retro\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"

    func until(_ what: String, _ done: () -> Bool) async throws {
        let limit = ContinuousClock.now + .seconds(60)
        while !done() {
            if ContinuousClock.now > limit {
                Issue.record("timed out waiting for \(what)")
                throw CancellationError()
            }
            try await Task.sleep(for: .milliseconds(5))
        }
    }

    func write(_ text: String, named name: String = "invite.ics") throws -> URL {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let url = folder.appendingPathComponent(name)
        try Data(text.utf8).write(to: url)
        return url
    }

    @Test func theCardAppearsWhenTheFileReads() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = CalendarFileModel(mail: mail, url: try write(Self.two))
        defer { model.stop() }
        model.start()
        try await until("the card and its calendars") { model.canAdd }
        #expect(model.card?.title == "2 events")
        #expect(model.card?.events.count == 2)
        #expect(model.card?.answerable == false, "a file has nobody to answer to")
        #expect(model.title == "invite.ics")
        #expect(model.problem == nil)
    }

    @Test func aProblemShowsItsTitleAndReason() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let empty = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nEND:VCALENDAR\r\n"
        let model = CalendarFileModel(mail: mail, url: try write(empty))
        defer { model.stop() }
        model.start()
        try await until("the problem") { model.problem != nil }
        #expect(model.problem?.title == "No Events in This File")
        #expect(model.problem?.why == "Penguin Mail found no event to add in it.")
        #expect(model.card == nil)
        #expect(!model.canAdd)
    }

    @Test func addUsesTheChosenCalendar() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = CalendarFileModel(mail: mail, url: try write(Self.two))
        defer { model.stop() }
        model.start()
        try await until("the calendars") { model.canAdd }
        let target = try #require(model.card?.targets.last)
        await model.add(to: target, picked: [])
        try await until("the card to say where they went") { model.card?.calendar == .show }
        let went = try #require(model.card?.went)
        #expect(went.hasPrefix("Added 2 events to "))
        #expect(went.contains(target.label.components(separatedBy: " (").first ?? target.label))
    }

    @Test func closingTheWindowDropsALateOffer() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = CalendarFileModel(mail: mail, url: try write(Self.two))
        model.start()
        model.stop()
        try await Task.sleep(for: .milliseconds(400))
        #expect(model.card == nil)
        #expect(!model.canAdd)
    }

    @Test func showInCalendarWithNoCalendarOpenChangesNothing() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = CalendarFileModel(mail: mail, url: try write(Self.two))
        defer { model.stop() }
        var raised = false
        var closed = false
        model.showCalendar = { raised = true }
        model.closeWindow = { closed = true }
        model.start()
        try await until("the calendars") { model.canAdd }
        await model.showInCalendar()
        #expect(!raised && !closed, "the event is not on a calendar yet")
    }

    @Test func aFileWindowRendersItsCard() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = CalendarFileModel(mail: mail, url: try write(Self.two))
        defer { model.stop() }
        model.start()
        try await until("the calendars") { model.canAdd }
        for dark in [false, true] {
            let size = CGSize(width: 520, height: 360)
            let host = NSHostingView(
                rootView: CalendarFileView(model: model).frame(width: size.width, height: size.height)
                    .background(Color(nsColor: .windowBackgroundColor)))
            let window = NSWindow(
                contentRect: CGRect(origin: .zero, size: size), styleMask: [.titled],
                backing: .buffered, defer: false)
            window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
            window.contentView = host
            host.frame = CGRect(origin: .zero, size: size)
            host.layoutSubtreeIfNeeded()
            host.displayIfNeeded()
            let bitmap = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
            host.cacheDisplay(in: host.bounds, to: bitmap)
            if let folder = ProcessInfo.processInfo.environment["PENGUIN_RENDER_DIR"] {
                let png = try #require(bitmap.representation(using: .png, properties: [:]))
                try png.write(
                    to: URL(fileURLWithPath: folder).appendingPathComponent(
                        "calendar-file-\(dark ? "dark" : "light").png"))
            }
        }
    }
}
