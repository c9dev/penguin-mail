import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// Seasonal touches in the main window's model, against the demo core on a
/// day each test names.
@Suite(.serialized, .takesTurns) @MainActor
struct SeasonTests {
    /// Hands the engine's events to the window, as the app's core does.
    final class Ear: EngineListener, @unchecked Sendable {
        let heard = AsyncStream.makeStream(of: EngineEvent.self)
        func changed(event: EngineEvent) { heard.continuation.yield(event) }
    }

    func opened(on day: String) async throws -> (MainModel, PenguinMail, Task<Void, Never>) {
        pretendToday(day)
        let ear = Ear()
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: ear)
        let model = MainModel(mail: mail)
        let hearing = Task { for await event in ear.heard.stream { model.engineChanged(event) } }
        await model.start()
        await model.season.refresh()
        return (model, mail, hearing)
    }

    func until(_ what: String, _ done: () -> Bool) async throws {
        let limit = ContinuousClock.now + .seconds(20)
        while !done() {
            if ContinuousClock.now > limit { Issue.record("never came: \(what)"); return }
            try await Task.sleep(for: .milliseconds(20))
        }
    }

    @Test func theGreetingShowsOnceAndTurnOffStripsTheWindow() async throws {
        let (model, mail, hearing) = try await opened(on: "2026-12-24")
        defer { hearing.cancel(); model.stop(); mail.close() }
        #expect(model.season.dress?.holiday == .christmas)
        try await until("the greeting") { model.toastButton?.holiday == .christmas }
        #expect(model.toast == "Merry Christmas from Penguin Mail")
        let button = try #require(model.toastButton)
        #expect(button.title == "Turn Off")
        #expect(await model.season.greeting() == nil, "once per holiday and year")
        button.action()
        model.dismissToast()
        try await until("the plain window") { model.season.dress == nil }
    }

    @Test func aGreetingWaitsForTheLineOnScreen() async throws {
        let (model, mail, hearing) = try await opened(on: "2026-10-31")
        defer { hearing.cancel(); model.stop(); mail.close() }
        model.say("Archived")
        model.greetSeason(after: .milliseconds(20))
        try await Task.sleep(for: .milliseconds(200))
        #expect(model.toast == "Archived")
        model.dismissToast()
        try await until("the greeting") { model.toastButton?.holiday == .halloween }
    }

    @Test func anOrdinaryDayHasNoDressAndNoGreeting() async throws {
        let (model, mail, hearing) = try await opened(on: "2026-07-01")
        defer { hearing.cancel(); model.stop(); mail.close() }
        #expect(model.season.dress == nil)
        model.greetSeason(after: .milliseconds(1))
        try await Task.sleep(for: .milliseconds(300))
        #expect(model.toastButton == nil)
    }

    @Test func aMacThatAsksForLessMotionGetsStillDecorations() async throws {
        let (model, mail, hearing) = try await opened(on: "2026-12-24")
        defer { hearing.cancel(); model.stop(); mail.close() }
        model.season.lessMotion = { false }
        await model.season.refresh()
        #expect(model.season.dress?.moves == true)
        model.season.lessMotion = { true }
        await model.season.refresh()
        #expect(model.season.dress?.moves == false)
    }

    @Test func aBurstIsTakenOnceAndAClosedWindowKeepsNoDress() async throws {
        let (model, mail, hearing) = try await opened(on: "2026-12-24")
        defer { hearing.cancel(); mail.close() }
        #expect(!model.season.takeBurst())
        model.season.emptied()
        #expect(model.season.bursts == 1)
        #expect(model.season.takeBurst())
        #expect(!model.season.takeBurst())
        model.stop()
        await model.season.refresh()
        #expect(model.season.dress == nil)
    }
}
