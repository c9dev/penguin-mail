import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// Customize Mailboxes: showing and hiding rows, favorites, Restore Defaults.
@Suite(.serialized, .takesTurns) @MainActor
struct CustomizeTests {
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

    func opened() async throws -> (MainModel, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        await model.start()
        try await until("the sidebar") { model.sidebar != nil }
        return (model, mail)
    }

    func titles(_ model: MainModel) -> [String] {
        model.sidebar?.sections.flatMap(\.rows).map(\.title) ?? []
    }

    @Test func hidingARowTakesItOutOfTheSidebar() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        #expect(titles(model).contains("Sent"))
        await model.beginCustomize()
        let sheet = try #require(model.customizing)
        try await until("the sheet") { sheet.data != nil }
        await sheet.make(.show(key: "all:sent", shown: false))
        try await until("the row to go") { !titles(model).contains("Sent") }
        await sheet.make(.show(key: "all:sent", shown: true))
        try await until("the row to return") { titles(model).contains("Sent") }
    }

    @Test func aFavoriteMovedUpMovesUp() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        await model.beginCustomize()
        let sheet = try #require(model.customizing)
        try await until("the sheet") { sheet.data != nil }
        let first = try #require(sheet.data?.favorites.first)
        let second = try #require(sheet.data?.favorites.dropFirst().first)
        #expect(!first.canUp && second.canUp, "Rust says which arrows work")
        await sheet.make(.moveFavorite(key: second.key, up: true))
        #expect(sheet.data?.favorites.first?.key == second.key)
        try await until("the sidebar to follow") { model.sidebar?.sections.first?.rows.first?.title == second.title }
    }

    @Test func restoreDefaultsBringsTheRowsBack() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        await model.beginCustomize()
        let sheet = try #require(model.customizing)
        try await until("the sheet") { sheet.data != nil }
        await sheet.make(.unfavorite(key: "all:inbox"))
        #expect(sheet.data?.favorites.contains { $0.key == "all:inbox" } == false)
        await sheet.make(.restore)
        #expect(sheet.data?.favorites.contains { $0.key == "all:inbox" } == true)
    }

    @Test func anOlderAnswerNeverReplacesANewerOne() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        await model.beginCustomize()
        let sheet = try #require(model.customizing)
        try await until("the sheet") { sheet.data != nil }
        var older = try #require(sheet.data)
        older.favoritesShown = !older.favoritesShown
        var newer = older
        newer.favorites = []
        let (gate, release) = AsyncStream<Void>.makeStream()
        var calls = 0
        sheet.change = { [older, newer] _ in
            calls += 1
            if calls == 1 {
                for await _ in gate { break }
                return older
            }
            return newer
        }
        let first = Task { await sheet.make(.restore) }
        await Task.yield()
        await sheet.make(.restore)
        release.yield()
        await first.value
        #expect(sheet.data == newer, "the answer to the later edit stands")
    }

    @Test func aClosedSheetTakesNoLateAnswer() async throws {
        let (model, mail) = try await opened()
        defer { mail.close() }
        await model.beginCustomize()
        let sheet = try #require(model.customizing)
        try await until("the sheet") { sheet.data != nil }
        let before = sheet.data
        var told = false
        sheet.changed = { told = true }
        // Rust's answer is held until the sheet has closed.
        let (gate, release) = AsyncStream<Void>.makeStream()
        var late = before
        late?.favoritesShown = false
        sheet.change = { [late] _ in
            for await _ in gate { break }
            return late
        }
        let making = Task { await sheet.make(.restore) }
        await Task.yield()
        sheet.stop()
        release.yield()
        await making.value
        #expect(!told && sheet.data == before, "a closed sheet is not changed and tells nobody")
        model.stop()
    }
}

@Suite(.serialized, .takesTurns) @MainActor
struct CustomizeRenderTests {
    @Test func theSheetRenders() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        defer { model.stop(); mail.close() }
        await model.start()
        await model.beginCustomize()
        let sheet = try #require(model.customizing)
        let limit = ContinuousClock.now + .seconds(60)
        while sheet.data == nil {
            if ContinuousClock.now > limit { Issue.record("no sheet"); return }
            try await Task.sleep(for: .milliseconds(10))
        }
        let pictures = ThreadRowRenderTests()
        for dark in [false, true] {
            let drawn = try pictures.render(
                CustomizeMailboxesSheet(model: model, customize: sheet), named: dark ? "customize-dark" : "customize-light",
                dark: dark, size: CGSize(width: 560, height: 640))
            #expect(drawn > 500, "the sheet draws: \(drawn) inked pixels")
        }
    }
}
