import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// The address fields against a demo core on its own thread.
@Suite(.serialized, .takesTurns) @MainActor
struct RecipientsTests {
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

    func model(_ mail: PenguinMail) async throws -> ComposeModel {
        ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
    }

    @Test func aCommaMakesAChipAndTheWordAfterItStaysTyped() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let compose = try await model(mail)
        compose.to.typing = "Ann Lee <ann@example.org>, bo"
        #expect(compose.to.chips.map(\.shown) == ["Ann Lee"])
        #expect(compose.to.typing == "bo")
        #expect(compose.to.texts == ["Ann Lee <ann@example.org>", "bo"])
        compose.to.commit()
        #expect(compose.to.chips.count == 2)
        #expect(compose.to.chips[1].valid == false)
        #expect(compose.to.typing == "")
    }

    @Test func aQuotedCommaDoesNotEndARecipient() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let compose = try await model(mail)
        compose.to.typing = "\"Lee, Ann\" <ann@example.org"
        #expect(compose.to.chips.isEmpty)
    }

    @Test func aPickBecomesAChipFromRustsText() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let compose = try await model(mail)
        compose.to.typing = "mara"
        try await until("the suggestions") { !compose.to.suggestions.isEmpty }
        #expect(compose.to.suggestions.first?.email == "mara.okafor@example.org")
        #expect(compose.to.chosen == 0)
        compose.to.pick(0)
        #expect(compose.to.chips.map(\.email) == ["mara.okafor@example.org"])
        #expect(compose.to.typing == "")
        #expect(compose.to.suggestions.isEmpty)
    }

    @Test func aMovedChipLeavesOneFieldAndLandsInTheOther() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let compose = try await model(mail)
        compose.to.typing = "ann@example.org, bo@example.org, "
        #expect(compose.to.chips.count == 2)
        compose.move(chip: 0, from: .to, to: .bcc)
        #expect(compose.to.chips.map(\.email) == ["bo@example.org"])
        #expect(compose.bcc.chips.map(\.email) == ["ann@example.org"])
        #expect(compose.showsBcc, "the row a chip lands in shows")
    }

    @Test func bccHoldingAnAddressCannotBeHidden() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let compose = try await model(mail)
        #expect(compose.bccCanHide)
        compose.bcc.typing = "ann@example.org, "
        #expect(!compose.bccCanHide)
        let data = compose.draftData()
        #expect(data.bcc == ["ann@example.org"], "a hidden Bcc is never sent: it cannot be hidden")
    }

    @Test func removingAChipSaysWhereTheSelectionGoes() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let compose = try await model(mail)
        compose.to.typing = "a@example.org, b@example.org, c@example.org, d@example.org, e@example.org, "
        compose.to.selected = 2
        compose.to.removeSelected(backspace: true)
        #expect(compose.to.chips.map(\.email) == ["a@example.org", "b@example.org", "d@example.org", "e@example.org"])
        #expect(compose.to.selected == 1, "Backspace goes back a chip")
    }

    @Test func aLateSuggestionForAWordTheWriterMovedOnFromIsDropped() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let compose = try await model(mail)
        let first = AsyncStream<Void>.makeStream()
        var calls = 0
        compose.to.suggester = { word, _, _ in
            calls += 1
            if calls == 1 { for await _ in first.0 { break } }
            return [
                RecipientSuggestion(
                    text: word, name: nil, email: word, cue: "", spoken: "", accounts: [])
            ]
        }
        compose.to.typing = "ma"
        try await until("the first question") { calls == 1 }
        compose.to.typing = "mar"
        try await until("the second answer") { compose.to.suggestions.first?.email == "mar" }
        first.1.yield()
        await Task.yield()
        try await Task.sleep(for: .milliseconds(50))
        #expect(compose.to.suggestions.first?.email == "mar", "the older answer changes nothing")
    }

    @Test func aClosedComposerDropsLateSuggestions() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let compose = try await model(mail)
        let (gate, release) = AsyncStream<Void>.makeStream()
        var asked = false
        compose.to.suggester = { word, _, _ in
            asked = true
            for await _ in gate { break }
            return [
                RecipientSuggestion(
                    text: word, name: nil, email: word, cue: "", spoken: "", accounts: [])
            ]
        }
        compose.to.typing = "ma"
        try await until("the question") { asked }
        compose.stop()
        release.yield()
        try await Task.sleep(for: .milliseconds(50))
        #expect(compose.to.suggestions.isEmpty, "a closed window keeps no late suggestions")
    }

    @Test func returnKeepsAWholeAddressOverALongerSuggestion() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let compose = try await model(mail)
        compose.to.typing = "mara.okafor@example.or"
        try await until("the longer address") { !compose.to.suggestions.isEmpty }
        #expect(compose.to.chosen == nil, "a whole address is the writer's to keep")
        await compose.to.submit()
        #expect(compose.to.chips.map(\.email) == ["mara.okafor@example.or"])
        // The arrows still reach the longer one.
        compose.to.typing = "mara.okafor@example.or"
        try await until("the longer address again") { !compose.to.suggestions.isEmpty }
        compose.to.step(1)
        await compose.to.submit()
        #expect(compose.to.chips.last?.email == "mara.okafor@example.org")
    }

    @Test func returnBeforeTheAnswerTakesNobodyFoundForAnEarlierWord() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let compose = try await model(mail)
        let gate = AsyncStream<Void>.makeStream()
        compose.to.suggester = { word, _, _ in
            if word == "mark" { for await _ in gate.0 { break } }
            return [
                RecipientSuggestion(
                    text: "\(word)@found.example", name: nil, email: "\(word)@found.example", cue: "",
                    spoken: "", accounts: [])
            ]
        }
        compose.to.typing = "mar"
        try await until("the first answer") { compose.to.chosen == 0 }
        compose.to.typing = "mark"
        #expect(compose.to.chosen == nil, "nobody found for \"mar\" is highlighted now")
        let pressed = Task { await compose.to.submit() }
        await Task.yield()
        #expect(compose.to.chips.isEmpty, "the key waits for the answer")
        gate.1.yield()
        await pressed.value
        #expect(compose.to.chips.map(\.email) == ["mark@found.example"])
    }
}
