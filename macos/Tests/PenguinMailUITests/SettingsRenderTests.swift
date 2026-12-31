import AppKit
import PenguinMailFFI
@testable import PenguinMailModel
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailUI

/// Draws the Settings panes off screen, to look at. With
/// `PENGUIN_RENDER_DIR` set the pictures land there; without it the panes
/// are still drawn, which shows they build their views.
@Suite(.serialized, .takesTurns) @MainActor
struct SettingsRenderTests {
    func render<V: View>(_ view: V, named name: String, size: CGSize = CGSize(width: 600, height: 700))
        throws
    {
        let host = NSHostingView(
            rootView: view.frame(width: size.width, height: size.height)
                .background(Color(nsColor: .windowBackgroundColor)))
        let window = NSWindow(
            contentRect: CGRect(origin: .zero, size: size), styleMask: [.titled], backing: .buffered,
            defer: false)
        window.appearance = NSAppearance(named: .aqua)
        window.contentView = host
        host.frame = CGRect(origin: .zero, size: size)
        host.layoutSubtreeIfNeeded()
        host.displayIfNeeded()
        let bitmap = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: bitmap)
        guard let folder = ProcessInfo.processInfo.environment["PENGUIN_RENDER_DIR"] else { return }
        let png = try #require(bitmap.representation(using: .png, properties: [:]))
        try png.write(to: URL(fileURLWithPath: folder).appendingPathComponent("\(name).png"))
    }

    func opened() async throws -> (SettingsModel, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = try #require(await SettingsModel.open(mail: mail))
        return (model, mail)
    }

    @Test func anAliasModelCarriesItsMark() throws {
        let alias = PickRowData(id: "m-latest", name: "M latest", alias: true, chosen: true, subtitle: "m-latest")
        let own = PickRowData(id: "m-1", name: "M 1", alias: false, chosen: false, subtitle: nil)
        #expect(PickRow.mark(alias) == tr("alias"))
        #expect(PickRow.mark(own) == nil, "a model of its own has no mark")
        try render(
            VStack { PickRow(pick: alias); PickRow(pick: own) }.padding(), named: "settings-ai-alias",
            size: CGSize(width: 320, height: 90))
    }

    @Test func theReadingAndAppearancePanesDraw() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.reading)
        await model.load(.appearance)
        model.actions.edit(nil)
        let action = try #require(model.actions.editing)
        action.name = "File a Case"
        action.command = "file-message --to support %f"
        await model.actions.save()
        model.actions.edit(model.actions.data?.rows.first)
        let editing = try #require(model.actions.editing)
        editing.problem = "Another action has that name"
        editing.answer = "It worked and said: Case 12. It asked for: archive"
        try render(
            ActionSheet(model: model.actions, draft: editing, data: try #require(model.actions.data)),
            named: "settings-action-sheet", size: CGSize(width: 480, height: 440))
        model.actions.editing = nil
        try render(ReadingPane(model: model), named: "settings-reading", size: CGSize(width: 600, height: 1500))
        try render(AppearancePane(model: model), named: "settings-appearance")
    }

    @Test func theStartupGroupDrawsWithAnApprovalWaiting() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        model.login = LoginItemModel(read: { .needsApproval }, change: { _ in })
        await model.load(.sync)
        await model.set("menu-bar-icon", on: true, in: .sync)
        #expect(model.startup.first?.rows.count == 1)
        try await Task.sleep(for: .milliseconds(300))
        try render(SyncPane(model: model), named: "settings-startup", size: CGSize(width: 600, height: 620))
    }

    @Test func theAIPaneDrawsWithItsGroups() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.ai)
        let page = try #require(model.ai.page)
        #expect(!page.safety.rows.isEmpty)
        #expect(page.allowed.tools.isEmpty, "nothing was answered Always Allow, so the group hides")
        try await Task.sleep(for: .milliseconds(500))
        try render(AIPane(model: model), named: "settings-ai", size: CGSize(width: 600, height: 1500))
        // Other shows the name field.
        await model.ai.change("language", .index(index: page.language.other))
        #expect(model.ai.page?.language.showsName == true)
        try render(AIPane(model: model), named: "settings-ai-other", size: CGSize(width: 600, height: 900))
    }

    @Test func theMcpSheetAndWebSearchDraw() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.ai)
        let tools = model.ai.tools
        await tools.chooseEngine(2)
        try render(WebSearchGroup(model: tools).formStyleForTest, named: "settings-web", size: CGSize(width: 560, height: 360))
        await tools.openSheet(editing: nil)
        let sheet = try #require(tools.sheet)
        sheet.name = "files"
        sheet.url = "https://files.example/mcp"
        try render(McpServerSheet(sheet: sheet, close: {}), named: "settings-mcp-sheet", size: CGSize(width: 500, height: 420))
    }

    @Test func theNotificationsCalendarAndSyncPanesDraw() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.notifications)
        await model.load(.calendar)
        await model.load(.sync)
        await model.load(.storage)
        await model.load(.privacy)
        try render(StoragePane(model: model), named: "settings-storage")
        try render(PrivacyPane(model: model), named: "settings-privacy", size: CGSize(width: 600, height: 900))
        try render(NotificationsPane(model: model), named: "settings-notifications")
        try render(CalendarPane(model: model), named: "settings-calendar")
        try render(SyncPane(model: model), named: "settings-startup")
    }

    @Test func theWritingPaneAndTheTemplateSheetDraw() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.editTemplate(nil)
        await model.load(.writing)
        let draft = try #require(model.editing)
        draft.name = "Thanks"
        draft.markdown = "Thank you for your help"
        await model.saveTemplate()
        try render(WritingPane(model: model), named: "settings-writing")
        await model.editTemplate(nil)
        try render(TemplateSheet(model: model, draft: try #require(model.editing)), named: "settings-template", size: CGSize(width: 460, height: 420))
    }

    @Test func theKeyboardPaneAndItsSheetDraw() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.keyboard)
        try render(KeyboardSettings(model: model), named: "settings-keyboard", size: CGSize(width: 600, height: 900))
    }

    @Test func aKeyPressReachesRustAsAppKitReportsIt() throws {
        let event = try #require(
            NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: [.command, .shift], timestamp: 0,
                windowNumber: 0, context: nil, characters: "N", charactersIgnoringModifiers: "n",
                isARepeat: false, keyCode: 45))
        let press = KeyPressData(event: event)
        #expect(press.keyCode == 45)
        #expect(press.characters == "n")
        #expect(press.command && press.shift && !press.option && !press.control)
    }

    @Test func theSignatureBoxDrawsItsButtons() throws {
        try render(
            SignatureEditor(
                text: .constant("**Dana** Scully"), label: "Signature", email: "dana@example.com"
            ).padding(),
            named: "settings-signature", size: CGSize(width: 420, height: 160))
    }

    @Test func theAccountsPaneDraws() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.accounts)
        let id = try #require(model.accountsList?.rows.first?.id)
        await model.open(account: id)
        try render(AccountsSettings(model: model), named: "settings-accounts", size: CGSize(width: 600, height: 1500))
        let imap = try #require(model.accountsList?.rows.last?.id)
        await model.open(account: imap)
        try render(AccountsSettings(model: model), named: "settings-accounts-last", size: CGSize(width: 600, height: 1500))
        model.editSender(account: id, model.accountPages[id]?.senders.rows.first)
        try render(SenderSheet(model: model, draft: try #require(model.sender)), named: "settings-sender", size: CGSize(width: 440, height: 420))
    }

    @Test func importFromGmailBringsTheSignatureAndSaysSo() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        var said: [String] = []
        model.say = { said.append($0) }
        await model.load(.accounts)
        let id = try #require(model.accountsList?.rows.first?.id)
        await model.open(account: id)
        #expect(model.accountPages[id]?.gmailImport == tr("Import from Gmail"), "a Gmail account offers it")
        let limit = ContinuousClock.now + .seconds(30)
        var text = await model.importGmailSignature(id)
        while text == nil {
            try #require(ContinuousClock.now < limit, "the demo's Gmail account starts")
            try await Task.sleep(for: .milliseconds(100))
            text = await model.importGmailSignature(id)
        }
        #expect(text?.contains("Penguin Mail") == true)
        #expect(said.last == tr("Imported the signature from Gmail"))
        #expect(model.importingSignature.isEmpty)
        try render(AccountsSettings(model: model), named: "settings-account-gmail-import", size: CGSize(width: 600, height: 1500))
    }

    @Test func anAccountKeepsWhereInvitationsAndNewContactsGo() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.accounts)
        let id = try #require(model.accountsList?.rows.first?.id)
        await model.open(account: id)
        let limit = ContinuousClock.now + .seconds(30)
        while model.accountPages[id]?.destinations.first.map({ $0.labels.count > 1 }) != true {
            try #require(ContinuousClock.now < limit, "the demo's calendars reach the row")
            try await Task.sleep(for: .milliseconds(100))
            await model.loadAccount(id)
        }
        let rows = try #require(model.accountPages[id]?.destinations)
        #expect(rows.map(\.title) == [tr("Calendar for Invitations"), tr("Save New Contacts To")])
        await model.setDestination(id, row: 0, 1)
        await model.setDestination(id, row: 1, 1)
        #expect(model.accountPages[id]?.destinations.map(\.selected) == [1, 1], "Rust keeps both")
        await model.setDestination(id, row: 0, 0)
        #expect(model.accountPages[id]?.destinations.first?.selected == 0, "Default again")
        await model.findServersAgain(id)
        #expect(model.findingServers.isEmpty, "Find Again ends")
        try render(AccountsSettings(model: model), named: "settings-account-destinations", size: CGSize(width: 600, height: 1500))
    }

    @Test func theRulesPaneTheFormAndTheReplySheetDraw() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.rules)
        let rules = try #require(model.rules)
        await rules.openForm()
        rules.form?.senderMode = 1
        rules.form?.from = "ann@example.com"
        rules.form?.star = true
        await rules.save()
        try render(RulesSettings(model: model), named: "settings-rules")
        await rules.openForm()
        try render(RuleSheet(model: rules, draft: try #require(rules.form)), named: "settings-rule", size: CGSize(width: 520, height: 640))
        rules.form = nil
        await rules.beginRun(nil)
        try render(RuleRunSheet(model: rules, state: try #require(rules.run)), named: "settings-rule-run", size: CGSize(width: 460, height: 360))
        await rules.cancelRun()
        let gmail = try #require(try await mail.accounts().first { $0.email.contains("example.com") })
        let reply = try #require(await AutoReplyModel.open(mail: mail, account: gmail.id))
        defer { reply.close() }
        await reply.load()
        try render(AutoReplySheet(model: reply) {}, named: "settings-reply", size: CGSize(width: 480, height: 640))
    }

    /// A sheet asking about a taken key must answer to Return and Escape.
    @Test func theRecorderLetsPressesThroughWhileTheSheetAsks() throws {
        let window = NSWindow(contentRect: .init(x: 0, y: 0, width: 200, height: 100), styleMask: [.titled], backing: .buffered, defer: true)
        let other = NSWindow(contentRect: .init(x: 0, y: 0, width: 50, height: 50), styleMask: [.titled], backing: .buffered, defer: true)
        let listener = KeyRecorder.Listener(press: { _ in })
        window.contentView = listener
        #expect(listener.takes(from: window))
        #expect(!listener.takes(from: other), "a press in another window is not taken")
        listener.listening = false
        #expect(!listener.takes(from: window), "asking: the buttons get the press")
    }
}

private extension View {
    /// A group needs a form around it to draw as the pane does.
    var formStyleForTest: some View { Form { self }.formStyle(.grouped) }
}
