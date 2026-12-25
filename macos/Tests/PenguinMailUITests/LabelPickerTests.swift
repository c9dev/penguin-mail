import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// The label and folder picker, and a drag onto a sidebar row.
@Suite(.serialized, .takesTurns) @MainActor
struct LabelPickerTests {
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
        try await until("rows") { model.sidebar != nil && model.rows.count >= 3 }
        return (model, mail)
    }

    @Test func searchingShowsRustsRows() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        await model.beginFiling(on: model.rows[0].key)
        let picker = try #require(model.filing)
        try await until("the rows") { picker.data != nil }
        #expect(picker.data?.title.isEmpty == false)
        // A name nothing has finds no row, and Rust's words say so.
        await picker.search("zzzz-nothing-matches")
        #expect(picker.rows.isEmpty)
        #expect(picker.data?.noMatch.isEmpty == false)
        await picker.search("")
        #expect(picker.rows.count == picker.data?.rows.count)
    }

    @Test func pickingALabelAppliesIt() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let row = model.rows[0]
        await model.beginFiling(on: row.key)
        let picker = try #require(model.filing)
        try await until("the rows") { picker.data != nil }
        let kind = picker.data?.title
        if picker.data?.newItem != nil, kind == tr("Labels") {
            // A label the account lacks is made as typed and put on the mail.
            await picker.search("Receipts")
            await picker.createAndApply()
            try await until("Rust's toast") { model.toast != nil }
            #expect(model.undoToken != nil, "one Undo for the label")
            #expect(model.filing == nil, "the picker closes after a pick")
        } else if let target = picker.rows.first(where: { $0.enabled }) {
            await picker.pick(target)
            try await until("Rust's toast") { model.toast != nil }
            #expect(model.filing == nil)
        } else {
            Issue.record("the first demo row has neither labels nor folders to pick")
        }
    }

    @Test func theTagsPickerPutsAnOutlookTagOn() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let outlook = try #require(try await mail.accounts().first { $0.email.hasSuffix("@outlook.com") })
        try await until("an Outlook row") { model.rows.contains { $0.key.account == outlook.id } }
        let row = try #require(model.rows.first { $0.key.account == outlook.id })
        await model.beginFiling(on: row.key, tags: true)
        let picker = try #require(model.filing)
        #expect(model.filingTags)
        try await until("the rows") { picker.data != nil }
        #expect(picker.data?.title == "Tags")
        #expect(picker.data?.newItem == nil, "Outlook makes tags")
        let tag = try #require(picker.rows.first { $0.mark == .off })
        #expect(tag.color != nil, "a tag's dot has its color")
        await picker.pick(tag)
        try await until("Rust's toast") { model.toast != nil }
        #expect(model.filing == nil, "the picker closes after a pick")
    }

    @Test func aDropOnTheArchiveMovesTheSelection() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let row = model.rows[0]
        let archive = MailboxKey.folder(account: row.account, folder: .archive)
        await model.drop([row.key], on: archive)
        try await until("the row to go") { model.row(row.key) == nil }
        #expect(model.toast != nil)
        #expect(model.undoToken != nil, "a drop can be undone")
    }

    @Test func aDragCarriesTheWholeSelection() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.select(many: Set(model.rows.prefix(2).map(\.key)))
        let dragged = model.dragged(model.rows[0].key)
        #expect(Set(dragged) == Set(model.rows.prefix(2).map(\.key)), "a drag of a selected row takes them all")
        #expect(model.dragged(model.rows[2].key) == [model.rows[2].key], "a drag of another row takes it alone")
    }

    @Test func aClosedPickerDropsItsRows() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let key = model.rows[0].key
        let opening = Task { await model.beginFiling(on: key) }
        model.stop()
        await opening.value
        #expect(model.filing == nil, "a window that closed keeps no picker")
        #expect(model.toast == nil)
    }

    @Test func aPickerThatClosesDropsItsLateRows() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        await model.beginFiling(on: model.rows[0].key)
        let picker = try #require(model.filing)
        try await until("the rows") { picker.data != nil }
        let searching = Task { await picker.search("zzzz-nothing-matches") }
        picker.stop()
        await searching.value
        #expect(picker.rows.count == picker.data?.rows.count, "a closed picker takes no late search")
    }
}

/// Draws the picker off screen, to look at.
@Suite(.serialized, .takesTurns) @MainActor
struct LabelPickerRenderTests {
    @Test func theDemoPickerRenders() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        defer { model.stop(); mail.close() }
        await model.start()
        let limit = ContinuousClock.now + .seconds(60)
        while model.rows.count < 3 {
            if ContinuousClock.now > limit { Issue.record("no rows"); return }
            try await Task.sleep(for: .milliseconds(10))
        }
        await model.beginFiling(on: model.rows[0].key)
        let picker = try #require(model.filing)
        while picker.data == nil {
            if ContinuousClock.now > limit { Issue.record("no picker"); return }
            try await Task.sleep(for: .milliseconds(10))
        }
        let pictures = ThreadRowRenderTests()
        for dark in [false, true] {
            let drawn = try pictures.render(
                LabelPicker(picker: picker), named: dark ? "picker-dark" : "picker-light", dark: dark,
                size: CGSize(width: 260, height: 360))
            #expect(drawn > 300, "the picker draws its title and rows: \(drawn) inked pixels")
        }
        let outlook = try #require(try await mail.accounts().first { $0.email.hasSuffix("@outlook.com") })
        guard let row = model.rows.first(where: { $0.key.account == outlook.id }) else {
            Issue.record("no Outlook row")
            return
        }
        await model.beginFiling(on: row.key, tags: true)
        let tags = try #require(model.filing)
        while tags.data == nil {
            if ContinuousClock.now > limit { Issue.record("no tags picker"); return }
            try await Task.sleep(for: .milliseconds(10))
        }
        let drawn = try pictures.render(
            LabelPicker(picker: tags), named: "picker-tags", dark: false, size: CGSize(width: 260, height: 360))
        #expect(drawn > 300, "the tags picker draws its rows: \(drawn) inked pixels")
    }
}
