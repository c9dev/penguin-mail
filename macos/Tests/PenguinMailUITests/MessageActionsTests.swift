import AppKit
import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// Message actions: the list and editor in Settings, and running one from
/// the menus, with a script that prints the reply a test wants.
@Suite(.serialized, .takesTurns) @MainActor
struct MessageActionsTests {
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

    /// The command line of a script that prints `reply`.
    func script(_ reply: String) throws -> String {
        let folder = FileManager.default.temporaryDirectory.appending(path: "actions-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let file = folder.appending(path: "run.sh")
        try "cat <<'END'\n\(reply)\nEND\n".write(to: file, atomically: true, encoding: .utf8)
        return "sh '\(file.path)' %f"
    }

    func opened() async throws -> (MainModel, SettingsModel, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        await model.start()
        try await until("the inbox") { model.listState == .loaded && model.rows.count >= 3 }
        let settings = try #require(await SettingsModel.open(mail: mail))
        settings.actions.shown = { model.selection }
        await settings.load(.reading)
        return (model, settings, mail)
    }

    func add(_ reply: String, to settings: SettingsModel, for model: MainModel) async throws {
        settings.actions.edit(nil)
        let draft = try #require(settings.actions.editing)
        draft.name = "File"
        draft.command = try script(reply)
        await settings.actions.save()
        #expect(settings.actions.editing == nil, "\(draft.problem ?? "")")
        model.engineChanged(.settingsChanged(effects: [.messageActions]))
        try await until("the menus") { model.menu.messageActions == ["File"] }
    }

    @Test func theEditorSaysWhatIsMissingAndTestsTheCommandAsTyped() async throws {
        let (model, settings, mail) = try await opened()
        defer { settings.close(); model.stop(); mail.close() }
        let actions = settings.actions
        #expect(actions.data?.rows.isEmpty == true)
        actions.edit(nil)
        let draft = try #require(actions.editing)
        #expect(!draft.changed)
        await actions.save()
        #expect(draft.problem == "Give the action a name")
        draft.name = "File"
        draft.command = try script(#"{"toast": "Case 12", "archive": true}"#)
        #expect(draft.changed)
        await actions.test()
        #expect(draft.problem == nil)
        #expect(draft.answer?.hasPrefix("Open a conversation") == true)
        model.select(thread: model.rows[0].key)
        await actions.test()
        #expect(draft.answer == "It worked and said: Case 12. It asked for: archive")
        #expect(!draft.testing)
        #expect(actions.data?.rows.isEmpty == true, "a test saves nothing")
    }

    @Test func newMailRunsAnActionForOneAccountOutOfTheMenus() async throws {
        let (model, settings, mail) = try await opened()
        defer { settings.close(); model.stop(); mail.close() }
        let actions = settings.actions
        actions.edit(nil)
        let draft = try #require(actions.editing)
        #expect(draft.inMenus && !draft.onNewMail, "new mail waits to be turned on")
        #expect(draft.choices.first?.label == "All Accounts")
        draft.name = "Sort"
        draft.command = "true"
        draft.inMenus = false
        #expect(draft.changed)
        await actions.save()
        #expect(draft.problem == "Turn on Message Menus or New Mail")
        draft.onNewMail = true
        try #require(draft.choices.count > 1)
        draft.chosen = 1
        let address = draft.choices[1].label
        await actions.save()
        #expect(actions.editing == nil, "\(draft.problem ?? "")")
        let row = try #require(actions.data?.rows.first)
        #expect(row.newMailLine == "Runs on new mail in \(address)")
        actions.edit(row)
        let again = try #require(actions.editing)
        #expect(!again.inMenus && again.onNewMail && again.chosen == 1)
        #expect(!again.changed)
        model.engineChanged(.settingsChanged(effects: [.messageActions]))
        await model.readMessageActions()
        #expect(model.menu.messageActions.isEmpty, "no menu lists it")
    }

    @Test func anActionFromTheMenuArchivesWithUndoAndOpensTheReply() async throws {
        let (model, settings, mail) = try await opened()
        defer { settings.close(); model.stop(); mail.close() }
        try await add(#"{"toast": "Case 12", "archive": true, "draft_reply": "On it."}"#, to: settings, for: model)
        var drafts: [DraftData] = []
        model.compose = { drafts.append($0) }
        let first = model.rows[0].key
        model.select(thread: first)
        #expect(model.menuRunsActions)
        await model.menuRunAction("File")
        #expect(model.toast?.hasPrefix("Case 12") == true, "\(model.toast ?? "")")
        #expect(drafts.count == 1)
        #expect(model.selection != first, "the window steps past what left the inbox")
        try await until("the row to go") { !model.rows.contains { $0.key == first } }
        #expect(model.toastCanUndo)
        await model.undo()
        try await until("the row to come back") { model.rows.contains { $0.key == first } }
        if let draft = drafts.first { try await mail.closeComposer(draft: draft) }
    }

    @Test func turnedOffItLeavesEveryMenu() async throws {
        let (model, settings, mail) = try await opened()
        defer { settings.close(); model.stop(); mail.close() }
        try await add(#"{"toast": "Case 12"}"#, to: settings, for: model)
        let row = model.rows[0]
        model.select(thread: row.key)
        try await until("the page") { model.conversation.page != nil }
        let html = try #require(model.conversation.page?.html)
        let start = try #require(html.range(of: "id=\"m-"))
        let id = String(html[start.upperBound...].prefix { $0 != "\"" })
        let asked = PageRequestData.menu(messageId: id, x: 1, y: 2)
        func names() async -> [String] {
            await PageMenuBuilder.menu(for: asked, conversation: model.conversation, host: model)?
                .items.map(\.title) ?? []
        }
        #expect(await names().last == "File")
        await model.runAction("File", on: id, in: row.key)
        #expect(model.toast == "Case 12")
        #expect(!model.toastCanUndo, "nothing changed")
        await settings.actions.set("File", on: false)
        #expect(settings.actions.data?.rows.first?.enabled == false)
        model.engineChanged(.settingsChanged(effects: [.messageActions]))
        try await until("the menus") { model.menu.messageActions.isEmpty }
        #expect(await !names().contains("File"))
        await settings.actions.remove("File")
        #expect(settings.actions.data?.rows.isEmpty == true)
    }

    @Test func aMessageWindowClosesWhenItsMailLeft() async throws {
        let (model, settings, mail) = try await opened()
        defer { settings.close(); model.stop(); mail.close() }
        try await add(#"{"archive": true}"#, to: settings, for: model)
        let window = model.messageModel(for: model.rows[0].key)
        var closed = false
        window.closeWindow = { closed = true }
        await window.menuRunAction("File")
        #expect(closed)
        #expect(model.toastCanUndo, "the main window says it, with Undo")
    }
}
