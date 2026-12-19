import AppKit
import PenguinMailFFI
import PenguinMailModel
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// What a person does in Contacts that writes, on a demo core.
@Suite(.serialized, .takesTurns) @MainActor
struct ContactsWritesTests {
    func demo() throws -> PenguinMail {
        try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
    }

    func opened(_ mail: PenguinMail) async throws -> ContactsModel {
        let model = ContactsModel(mail: mail)
        await model.open()
        try await until("the people") { model.list?.rows.count == 12 && model.sidebar != nil }
        return model
    }

    func row(_ name: String, _ model: ContactsModel) throws -> ContactRowData {
        try #require(model.list?.rows.first { $0.name.hasPrefix(name) })
    }

    func rows(_ model: ContactsModel) -> Int { model.list?.rows.count ?? 0 }

    /// Selects the person and waits until Rust's page is theirs: Rust
    /// selects the first row on its own, so acting at once would act on it.
    func show(_ name: String, _ model: ContactsModel) async throws {
        let row = try row(name, model)
        model.select(row.id)
        try await until("\(name)'s page") {
            if case .person(let page) = model.page { return model.list?.selected == row.id && page.name == row.name }
            return false
        }
    }

    @Test func deleteAsksRustAndShowsItsLane() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        try await show("Rui Pinto", model)
        model.deleteSelection()
        try await until("the lane") { model.lane != nil && rows(model) == 11 }
        let lane = try #require(model.lane)
        #expect(lane.words.hasPrefix("Deleted Rui Pinto from "))
        #expect(lane.undo)
        #expect(model.canUndo)
        let pictures = ThreadRowRenderTests()
        let drawn = try pictures.render(
            UndoLane(model: model).background(Color(nsColor: .windowBackgroundColor)),
            named: "contacts-lane", dark: false, size: CGSize(width: 340, height: 60))
        #expect(drawn > 150, "the lane draws: \(drawn) inked pixels")
    }

    @Test func commandClickSelectsManyAndDeleteTakesThemAll() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        let ids: Set<String> = [try row("Rui Pinto", model).id, try row("Sam Iyer", model).id]
        model.choose(ids)
        #expect(model.marked == ids)
        let words = model.manyWords()
        #expect(words.title == "2 contacts selected")
        #expect(words.delete == "Delete 2")
        model.deleteSelection()
        // Rust draws the list, then the lane: the lane can come a beat late.
        try await until("both gone and the lane") { rows(model) == 10 && model.lane != nil }
        #expect(model.marked.isEmpty)
        let lane = try #require(model.lane)
        #expect(lane.words.contains("Rui Pinto") && lane.words.contains("Sam Iyer"))
        // One row after many is Rust's selection again.
        model.choose([try row("Mara", model).id])
        #expect(model.marked.isEmpty)
    }

    @Test func undoInTheLaneCallsRust() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        model.delete(row: try row("Rui Pinto", model).id)
        try await until("the delete") { rows(model) == 11 && model.lane?.undo == true }
        await model.undo()
        try await until("Rui back") { rows(model) == 12 && model.lane == nil }
        #expect(!model.canUndo)
    }

    @Test func theLaneGoesWhenItsTimeIsUp() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        // Rust gives ten seconds; the test does not wait for them.
        model.laneClock = { _ in .milliseconds(300) }
        model.delete(row: try row("Rui Pinto", model).id)
        try await until("the lane") { model.lane != nil }
        #expect(model.lane?.seconds == 10)
        try await until("the lane gone") { model.lane == nil }
        #expect(rows(model) == 11, "the delete stays")
    }

    @Test func commandZUndoesTheLastContactChange() async throws {
        let mail = try demo()
        let main = MainModel(mail: mail)
        defer { main.stop(); mail.close() }
        await main.start()
        await main.spaces.show(.contacts)
        let model = main.contacts
        await model.open()
        try await until("the people") { model.list?.rows.count == 12 }
        #expect(!main.contactsCanUndo, "nothing to take back yet")
        model.delete(row: try row("Rui Pinto", model).id)
        try await until("the lane") { model.lane?.undo == true }
        #expect(main.contactsCanUndo)
        await main.spaces.show(.mail)
        #expect(!main.contactsCanUndo, "only while Contacts shows")
        await main.spaces.show(.contacts)
        await model.undo()
        try await until("Rui back") { rows(model) == 12 }
        try await leaveOnMail(main.spaces)
    }

    @Test func turnOffShowsRustsQuestionAsAnAlert() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        let fastmail = try #require(model.sidebar?.accounts.first { $0.email == "dana@fastmail.example" })
        await model.askTurnOff(fastmail.account)
        let asked = try #require(model.turnOffAsk)
        #expect(asked.ask.heading == "Turn Off Contacts?")
        #expect(!asked.ask.ok.isEmpty && !asked.ask.cancel.isEmpty)
        model.cancelTurnOff()
        #expect(model.turnOffAsk == nil)
        await model.askTurnOff(fastmail.account)
        await model.confirmTurnOff()
        try await until("the account off") {
            model.sidebar?.accounts.first { $0.account == fastmail.account }?.state == .off
        }
        #expect(model.lane?.words.contains("off") == true)
        await model.undo()
        try await until("on again") {
            model.sidebar?.accounts.first { $0.account == fastmail.account }?.state != .off
        }
    }

    @Test func mergeShowsRustsPageAndItsDeleteButton() async throws {
        let mail = try demo()
        let main = MainModel(mail: mail)
        defer { main.stop(); mail.close() }
        await main.start()
        try await until("the look") { main.listLook != nil }
        let model = main.contacts
        await model.open()
        try await until("the people") { model.list?.rows.count == 12 }
        await model.show(list: "same-address")
        try await until("the pair") { model.list?.listId == "same-address" && rows(model) == 1 }
        model.select(model.list?.rows.first?.id)
        try await until("the merge page") { if case .merge = model.page { true } else { false } }
        guard case .merge(let page) = model.page else { return }
        #expect(!page.delete.isEmpty)
        #expect(page.which.count == 2)
        let first = page.which.first { $0.on }?.index
        await model.keepContact(page.which.first { !$0.on }!.index)
        try await until("the other kept") {
            if case .merge(let now) = model.page { return now.which.first { $0.on }?.index != first }
            return false
        }
        let pictures = ThreadRowRenderTests()
        let drawn = try pictures.render(
            MergePage(page: page, model: model, palette: main.listLook?.palette ?? [])
                .background(Color(nsColor: .windowBackgroundColor)),
            named: "contacts-merge", dark: false, size: CGSize(width: 560, height: 640))
        #expect(drawn > 600, "the merge page draws: \(drawn) inked pixels")
        await model.merge()
        try await until("merged") { model.lane?.words.hasPrefix("Deleted") == true }
    }

    @Test func linkShowsTheNameChoice() async throws {
        let mail = try demo()
        let main = MainModel(mail: mail)
        defer { main.stop(); mail.close() }
        await main.start()
        try await until("the look") { main.listLook != nil }
        let model = main.contacts
        await model.open()
        try await until("the people") { model.list?.rows.count == 12 }
        await model.show(list: "same-person")
        try await until("the pair") { model.list?.listId == "same-person" && rows(model) == 1 }
        model.select(model.list?.rows.first?.id)
        try await until("the link page") { if case .link = model.page { true } else { false } }
        guard case .link(let page) = model.page else { return }
        #expect(page.names.count == 2)
        #expect(page.names[0].on)
        await model.showNameOf(first: false)
        try await until("the second name") {
            if case .link(let now) = model.page { return now.names[1].on }
            return false
        }
        let pictures = ThreadRowRenderTests()
        let drawn = try pictures.render(
            LinkPage(page: page, model: model, palette: main.listLook?.palette ?? [])
                .background(Color(nsColor: .windowBackgroundColor)),
            named: "contacts-link", dark: false, size: CGSize(width: 560, height: 720))
        #expect(drawn > 600, "the link page draws: \(drawn) inked pixels")
        await model.link()
        try await until("linked") { model.lane?.undo == true }
    }

    @Test func fromMailSavesToTheChosenAccount() async throws {
        let mail = try demo()
        let main = MainModel(mail: mail)
        defer { main.stop(); mail.close() }
        await main.start()
        try await until("the look") { main.listLook != nil }
        let model = main.contacts
        await model.open()
        try await until("the people") { model.list?.rows.count == 12 }
        await model.show(list: "mail")
        try await until("the correspondents") { model.list?.listId == "mail" && rows(model) > 0 }
        model.select(model.list?.rows.first?.id)
        try await until("the From page") { if case .from = model.page { true } else { false } }
        guard case .from(let page) = model.page else { return }
        let target = try #require(page.targets.last)
        let pictures = ThreadRowRenderTests()
        let drawn = try pictures.render(
            FromMailPage(page: page, model: model, palette: main.listLook?.palette ?? [])
                .background(Color(nsColor: .windowBackgroundColor)),
            named: "contacts-from", dark: false, size: CGSize(width: 560, height: 560))
        #expect(drawn > 500, "the From page draws: \(drawn) inked pixels")
        await model.saveFromMail(to: target.account)
        try await until("saved") { model.lane?.words.hasPrefix("Saved ") == true }
        #expect(model.lane?.words.contains(target.short) == true)
    }

    @Test func theVipButtonFlipsItsTitle() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        try await show("Mara", model)
        func title() -> String? {
            if case .person(let page) = model.page { return page.actions.vip.title }
            return nil
        }
        try await until("her page") { title() != nil }
        let before = try #require(title())
        await model.toggleVIP()
        try await until("the title flips") { title() != nil && title() != before }
        await model.toggleVIP()
        try await until("and back") { title() == before }
    }

    @Test func theImagesSwitchWritesThroughRust() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        try await show("Mara", model)
        func images() -> Bool? {
            if case .person(let page) = model.page { return page.local.images.on }
            return nil
        }
        try await until("her page") { images() == false }
        await model.images(true)
        try await until("images on") { images() == true }
        await model.images(false)
        try await until("images off") { images() == false }
    }

    @Test func aWriteAnsweredAfterCloseSaysNothing() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { mail.close() }
        model.delete(row: try row("Rui Pinto", model).id)
        try await until("the lane") { model.lane != nil }
        let late = try #require(model.lane)
        model.close()
        #expect(model.lane == nil)
        model.heard(lane: late)
        #expect(model.lane == nil, "a closed space draws no lane")
        #expect(model.canUndo == false)
        // The write still stands: another space sees the contact gone.
        let again = try await opened11(mail)
        defer { again.close() }
        #expect(rows(again) == 11)
    }

    func opened11(_ mail: PenguinMail) async throws -> ContactsModel {
        let model = ContactsModel(mail: mail)
        await model.open()
        try await until("the people") { model.list?.rows.isEmpty == false }
        return model
    }
}
