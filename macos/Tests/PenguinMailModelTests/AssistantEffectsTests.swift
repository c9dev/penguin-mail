import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel

/// What the assistant asks of the windows: a conversation shown, a page
/// opened, text copied, a permission asked for, and the mailing lists it
/// leaves.
@Suite(.serialized, .takesTurns) @MainActor
struct AssistantEffectsTests {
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

    func list(ready: Bool = true, ticked: Bool = false) -> CardLineData {
        CardLineData(
            name: "Trail Notes", text: "Send this request", request: nil, ticked: ticked, ready: ready)
    }

    func card(_ id: UInt64, lines: [CardLineData], answer: String? = nil) -> CardData {
        CardData(id: id, question: "Leave these lists?", always: false, answer: answer, lines: lines)
    }

    @Test func showingAThreadSelectsItInTheMainWindow() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let main = MainModel(mail: mail)
        defer { main.stop(); mail.close() }
        await main.start()
        try await until("the list") { main.rows.count > 1 }
        let target = try #require(main.rows.last).key
        main.assistant.sink.showThread(key: target)
        try await until("the thread to be selected") { main.selection == target }
        #expect(main.selection == target)
    }

    @Test func aPageAToolOpensGoesToTheBrowserOnlyIfItIsWebOrMail() async throws {
        let model = AssistantModel(mail: nil)
        var opened: [URL] = []
        model.openLink = { opened.append($0) }
        model.sink.openUrl(url: "https://trailnotes.example/leave")
        model.sink.openUrl(url: "javascript:alert(1)")
        model.sink.openUrl(url: "file:///etc/passwd")
        model.sink.openUrl(url: "mailto:leave@trailnotes.example")
        try await Task.sleep(for: .milliseconds(80))
        #expect(
            opened.map(\.absoluteString) == ["https://trailnotes.example/leave", "mailto:leave@trailnotes.example"])
    }

    @Test func copiedTextAndPermissionsAndApiOffReachTheirWindows() async throws {
        let model = AssistantModel(mail: nil)
        var copied: [String] = []
        var asked: [String] = []
        var off: [String] = []
        model.copied = { copied.append($0) }
        model.askedPermission = { asked.append($0.heading) }
        model.apiWasOff = { service, url in off.append("\(service) \(url)") }
        model.sink.copy(text: "hello")
        model.sink.permission(
            ask: PermissionAskData(account: 1, heading: "Allow Calendar Access", body: "b", browser: .google))
        model.sink.apiOff(service: "Gmail API", enableUrl: "https://console.cloud.google.test/enable")
        try await Task.sleep(for: .milliseconds(80))
        #expect(copied == ["hello"])
        #expect(asked == ["Allow Calendar Access"])
        #expect(off == ["Gmail API https://console.cloud.google.test/enable"])
    }

    @Test func anUntickedListIsNotSent() {
        let model = AssistantModel(mail: nil)
        var ticks: [String] = []
        model.ticker = { card, line, on in ticks.append("\(card).\(line)=\(on)") }
        model.apply(.added(item: .card(card: card(3, lines: [list(), list(ready: false)]))))
        model.tick(card: 3, line: 0, true)
        model.tick(card: 3, line: 1, true)
        model.tick(card: 3, line: 7, true)
        model.tick(card: 99, line: 0, true)
        #expect(ticks == ["3.0=true"], "a list still being read, and one that is not there, cannot be ticked")
        model.apply(.loose(card: card(3, lines: [list(ticked: true)], answer: "Left 1 list")))
        model.tick(card: 3, line: 0, false)
        #expect(ticks == ["3.0=true"], "an answered card is not changed")
    }

    @Test func aCardAnswerAfterCloseSaysNothing() {
        let model = AssistantModel(mail: nil)
        var heard = 0
        model.answerer = { _, _ in heard += 1 }
        model.apply(.added(item: .card(card: card(4, lines: [list()]))))
        model.close()
        model.decide(card: 4, .allow)
        model.tick(card: 4, line: 0, true)
        #expect(heard == 0)
    }
}
