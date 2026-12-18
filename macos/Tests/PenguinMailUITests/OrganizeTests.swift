import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// Making, renaming and deleting labels and folders, and Manage Folders.
@Suite(.serialized, .takesTurns) @MainActor
struct OrganizeTests {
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

    func opened() async throws -> (MainModel, PenguinMail, Int64) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        await model.start()
        try await until("the sidebar") { model.sidebar != nil && model.rows.count >= 3 }
        let account = try #require(model.sidebar?.accounts.first { $0.heading.title.contains("example.com") }).heading.account
        return (model, mail, account)
    }

    /// The row of the account's own label called `title`, once the sidebar lists it.
    func labelRow(_ model: MainModel, _ title: String) -> SidebarRowData? {
        model.sidebar?.accounts.flatMap(\.rows).first { $0.title == title }
    }

    @Test func aNewFolderShowsInTheSidebar() async throws {
        let (model, mail, account) = try await opened()
        defer { model.stop(); mail.close() }
        await model.organize.beginCreate(account: account)
        let form = try #require(model.organize.form)
        #expect(form.data.verb == tr("Create"))
        form.text = "Fresh"
        await model.organize.submit()
        #expect(model.organize.form == nil, "the sheet closes once the label is made")
        try await until("the label in the sidebar") { labelRow(model, "Fresh") != nil }
    }

    @Test func aNameTakenSaysRustsWords() async throws {
        let (model, mail, account) = try await opened()
        defer { model.stop(); mail.close() }
        await model.organize.beginCreate(account: account)
        model.organize.form?.text = "Outer"
        await model.organize.submit()
        await model.organize.beginCreate(account: account)
        model.organize.form?.text = "Outer/Inner"
        await model.organize.submit()
        try await until("both labels") { labelRow(model, "Outer") != nil && labelRow(model, "Inner") != nil }
        let outer = try #require(labelRow(model, "Outer")), inner = try #require(labelRow(model, "Inner"))
        guard case .label(_, let outerId) = outer.key, case .label(_, let innerId) = inner.key else {
            Issue.record("label keys")
            return
        }
        // Dropping a label inside one nested under it is turned down.
        await model.organize.drop(account: account, id: outerId, on: innerId)
        try await until("Rust's refusal") { model.toast?.isEmpty == false }
        #expect(model.toast?.lowercased().contains("inside") == true, "\(model.toast ?? "")")
    }

    @Test func aRenameKeepsTheSheetOpenForAFailure() async throws {
        let (model, mail, account) = try await opened()
        defer { model.stop(); mail.close() }
        await model.organize.beginCreate(account: account)
        model.organize.form?.text = "Before"
        await model.organize.submit()
        try await until("the label") { labelRow(model, "Before") != nil }
        guard case .label(_, let id) = try #require(labelRow(model, "Before")).key else { return }
        await model.organize.beginRename(account: account, id: id)
        let form = try #require(model.organize.form)
        #expect(form.text == "Before", "a rename starts on the current name")
        form.text = "After"
        await model.organize.submit()
        try await until("the new name") { labelRow(model, "After") != nil }
    }

    @Test func manageFoldersSavesACheckbox() async throws {
        let (model, mail, _) = try await opened()
        defer { model.stop(); mail.close() }
        var found: ManageFolders?
        for block in model.sidebar?.accounts ?? [] {
            await model.beginManageFolders(account: block.heading.account)
            if let folders = model.folders {
                found = folders
                break
            }
        }
        let folders = try #require(found, "the demo has an IMAP account")
        try await until("the folders") { folders.page != nil }
        let page = try #require(folders.page)
        #expect(page.rows.first?.id.uppercased() == "INBOX")
        let row = try #require(page.rows.first { $0.check == .toggle })
        await folders.set(row, on: !row.on)
        let now = try #require(folders.page?.rows.first { $0.id == row.id })
        #expect(now.on == !row.on, "the box shows what the server has")
    }

    @Test func aClosedFolderSheetDropsItsAnswer() async throws {
        let (model, mail, account) = try await opened()
        defer { mail.close() }
        await model.organize.beginCreate(account: account)
        model.organize.form?.text = "Late"
        // Rust's answer is held until the window has closed.
        let (gate, release) = AsyncStream<Void>.makeStream()
        model.organize.send = {
            for await _ in gate { break }
            return .done(line: "Created Late")
        }
        let submitting = Task { await model.organize.submit() }
        await Task.yield()
        model.stop()
        release.yield()
        await submitting.value
        #expect(model.organize.form == nil, "a closed window keeps no sheet and says nothing")
        #expect(model.toast == nil)
    }

    @Test func aClosedManageFoldersDropsItsList() async throws {
        let (model, mail, _) = try await opened()
        defer { mail.close() }
        var opening: ManageFolders?
        for block in model.sidebar?.accounts ?? [] {
            if let folders = await ManageFolders.open(mail: mail, account: block.heading.account, email: "") {
                opening = folders
                break
            }
        }
        let folders = try #require(opening)
        await folders.load()
        let shown = try #require(folders.page)
        // Rust's answer to a search is held until the sheet has closed.
        let (gate, release) = AsyncStream<Void>.makeStream()
        folders.searcher = { _ in
            for await _ in gate { break }
            var empty = shown
            empty.rows = []
            return empty
        }
        let searching = Task { await folders.search("zzzz-nothing-matches") }
        await Task.yield()
        folders.stop()
        release.yield()
        await searching.value
        #expect(folders.page == shown, "a closed sheet keeps no late list")
        model.stop()
    }
}

@Suite(.serialized, .takesTurns) @MainActor
struct FolderSheetsRenderTests {
    @Test func theFolderSheetsRender() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        defer { model.stop(); mail.close() }
        await model.start()
        let limit = ContinuousClock.now + .seconds(60)
        while model.sidebar == nil {
            if ContinuousClock.now > limit { Issue.record("no sidebar"); return }
            try await Task.sleep(for: .milliseconds(10))
        }
        let pictures = ThreadRowRenderTests()
        let account = try #require(model.sidebar?.accounts.first { $0.heading.title.contains("example.com") }).heading.account
        await model.organize.beginCreate(account: account, inside: nil)
        let form = try #require(model.organize.form)
        form.text = "Receipts/2026"
        for dark in [false, true] {
            let drawn = try pictures.render(
                FolderFormSheet(organize: model.organize, form: form), named: dark ? "folder-form-dark" : "folder-form-light",
                dark: dark, size: CGSize(width: 380, height: 160))
            #expect(drawn > 200, "the form draws: \(drawn) inked pixels")
        }
        for block in model.sidebar?.accounts ?? [] {
            await model.beginManageFolders(account: block.heading.account)
            if let folders = model.folders {
                while folders.page == nil {
                    if ContinuousClock.now > limit { Issue.record("no folders"); return }
                    try await Task.sleep(for: .milliseconds(10))
                }
                for dark in [false, true] {
                    let drawn = try pictures.render(
                        ManageFoldersSheet(model: model, folders: folders), named: dark ? "manage-folders-dark" : "manage-folders-light",
                        dark: dark, size: CGSize(width: 440, height: 580))
                    #expect(drawn > 500, "Manage Folders draws: \(drawn) inked pixels")
                }
                return
            }
        }
        Issue.record("the demo has an IMAP account")
    }
}
