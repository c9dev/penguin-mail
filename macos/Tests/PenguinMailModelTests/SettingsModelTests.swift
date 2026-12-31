import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel

/// The Settings window's model on a demo core: Rust builds every row, and
/// this holds them. Demo cores share the demo's folders, so these take
/// turns.
@Suite(.serialized, .takesTurns) @MainActor
struct SettingsModelTests {
    func opened() async throws -> (SettingsModel, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = try #require(await SettingsModel.open(mail: mail))
        return (model, mail)
    }

    func row(_ groups: [PaneGroup], _ wanted: String) -> PaneRow? {
        groups.flatMap(\.rows).first {
            switch $0 {
            case .switch(let key, _, _, _, _), .choice(let key, _, _, _, _, _): key == wanted
            }
        }
    }

    @Test func aSwitchSavesAndReadsBack() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.reading)
        guard case .switch(_, _, _, let before, _)? = row(model.reading, "threading") else {
            Issue.record("no Threading switch")
            return
        }
        await model.set("threading", on: !before, in: .reading)
        guard case .switch(_, _, _, let after, _)? = row(model.reading, "threading") else {
            Issue.record("the row went away")
            return
        }
        #expect(after == !before)
    }

    @Test func theSignatureSeparatorSwitchIsInWriting() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.writing)
        guard case .switch(_, let title, _, let before, _)? = row(model.writing, "signature-separator") else {
            Issue.record("no Signature Separator switch")
            return
        }
        #expect(title == tr("Signature Separator"))
        await model.set("signature-separator", on: !before, in: .writing)
        guard case .switch(_, _, _, let after, _)? = row(model.writing, "signature-separator") else {
            Issue.record("the row went away")
            return
        }
        #expect(after == !before, "Rust keeps it")
    }

    @Test func aRowRustTurnsOffIsDisabled() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.reading)
        // No model is chosen for the assistant in the demo.
        guard case .switch(_, _, _, _, let enabled)? = row(model.reading, "read-bookings-with-assistant")
        else {
            Issue.record("no Read Bookings switch")
            return
        }
        #expect(!enabled)
    }

    @Test func forgettingAnImageSenderLeavesTheListAsRustHasIt() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.privacy)
        let before = try #require(model.imageSenders)
        #expect(before.rows.isEmpty, "the demo allows no sender")
        await model.forgetImageSender("someone@example.com")
        let after = try #require(model.imageSenders)
        #expect(after.rows.isEmpty)
        #expect(after.summary == before.summary)
    }

    @Test func theStyleIsTheCoresToAskFor() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.appearance)
        guard case .choice(_, _, _, let labels, _, _)? = row(model.appearance, "style") else {
            Issue.record("no Style choice")
            return
        }
        #expect(labels.count == 3)
        await model.choose("style", 2, in: .appearance)
        #expect(try await mail.appearance().scheme == .dark)
        await model.choose("style", 0, in: .appearance)
        #expect(try await mail.appearance().scheme == .system)
    }

    /// Review Focus 3: the window closes before the core answers.
    @Test func aClosedSettingsWindowDropsTheReadingAnswer() async throws {
        let (model, mail) = try await opened()
        defer { mail.close() }
        let loading = Task { await model.load(.reading) }
        model.close()
        await loading.value
        try await Task.sleep(for: .milliseconds(300))
        #expect(model.reading.isEmpty, "the answer reached a window that is gone")
        #expect(model.imageSenders == nil)
        // The core is still there for the next window.
        #expect(!(try await mail.accounts()).isEmpty)
    }

    @Test func neverTranslateListsLanguagesAndKeepsAChoice() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.appearance)
        let first = try #require(model.neverTranslate.first)
        await model.setNeverTranslate(first.code, !first.never)
        #expect(model.neverTranslate.first { $0.code == first.code }?.never == !first.never)
    }

    @Test func notificationRowsFollowTheMainSwitch() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.set("notifications", on: false, in: .notifications)
        guard case .switch(_, _, _, _, let off)? = row(model.notifications, "notification-previews")
        else {
            Issue.record("no Show Message Preview row")
            return
        }
        #expect(!off, "Rust turned the row off with the main switch")
        await model.set("notifications", on: true, in: .notifications)
        guard case .switch(_, _, _, _, let on)? = row(model.notifications, "notification-previews")
        else { return }
        #expect(on)
    }

    @Test func anEndBeforeTheStartMovesTheStart() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.calendar)
        #expect(model.workingHours?.days.count == 7)
        await model.setWorkingEnd(8)
        #expect(model.workingHours?.start == 7, "Rust moved the start, not Swift")
        #expect(model.workingHours?.end == 8)
        await model.setWorkingStart(20)
        #expect(model.workingHours?.end == 21)
        await model.setWorkingDay(6, true)
        #expect(model.workingHours?.days[6].on == true)
    }

    @Test func aSyncChoiceAppliesAtOnce() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.storage)
        guard case .choice(_, _, _, _, _, _)? = row(model.storage, "window") else {
            Issue.record("no sync window choice")
            return
        }
        await model.setSync("window", 1)
        guard case .choice(_, _, _, _, let selected, _)? = row(model.storage, "window") else { return }
        #expect(selected == 1)
    }

    /// Review Focus 3: the window closes before the core answers.
    @Test func aClosedSettingsWindowDropsTheSyncAnswer() async throws {
        let (model, mail) = try await opened()
        defer { mail.close() }
        let loading = Task { await model.setSync("window", 1) }
        model.close()
        await loading.value
        try await Task.sleep(for: .milliseconds(300))
        #expect(model.storage.isEmpty, "the answer reached a window that is gone")
    }

    @Test func aTemplateWithoutANameSaysRustsWords() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.writing)
        await model.editTemplate(nil)
        let draft = try #require(model.editing)
        draft.name = "   "
        draft.markdown = "Thanks"
        await model.saveTemplate()
        #expect(draft.problem == "Give the template a name")
        #expect(model.editing != nil, "the sheet stays for another try")
    }

    @Test func aSavedTemplateListsWithItsSummary() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.writing)
        await model.editTemplate(nil)
        let draft = try #require(model.editing)
        draft.name = "Thanks"
        draft.markdown = "Thank you for your help"
        await model.saveTemplate()
        #expect(model.editing == nil)
        let saved = try #require(model.templates.first)
        #expect(saved.name == "Thanks")
        #expect(saved.summary == "Thank you for your help")
        #expect(saved.deleteName == "Delete Thanks")
        model.askToDelete(saved)
        #expect(model.deleteQuestion(saved) == "Delete Thanks?")
        await model.confirmDelete()
        #expect(model.templates.isEmpty)
        #expect(model.deleting == nil)
    }

    @Test func theSpellingGroupListsTheAccountsLanguages() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.writing)
        let before = try #require(model.spelling)
        #expect(before.accounts.count >= 2)
        #expect(before.accounts.allSatisfy { $0.languages.isEmpty }, "the system's language is the start")
        let first = before.accounts[0].id
        await model.setSpellLanguages(account: first, ["pt_PT"])
        #expect(model.spelling?.accounts.first { $0.id == first }?.languages == ["pt_PT"])
        #expect(model.spelling?.accounts.filter { $0.id != first }.allSatisfy { $0.languages.isEmpty } == true)
        await model.setSpellLanguages(account: first, [])
        #expect(model.spelling?.accounts.first { $0.id == first }?.languages == [])
    }

    @Test func aWordTheComposerLearnedShowsInTheList() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        try await mail.keepWord(word: "Penguinmail")
        await model.load(.writing)
        #expect(model.spelling?.words == ["penguinmail"])
        await model.forgetWord("Penguinmail")
        #expect(model.spelling?.words == [])
    }

    /// Review Focus 3: the window closes before the core answers.
    @Test func aClosedTemplateEditorDropsItsAnswer() async throws {
        let (model, mail) = try await opened()
        defer { mail.close() }
        await model.load(.writing)
        await model.editTemplate(nil)
        let draft = try #require(model.editing)
        draft.name = ""
        let saving = Task { await model.saveTemplate() }
        model.close()
        await saving.value
        try await Task.sleep(for: .milliseconds(300))
        #expect(draft.problem == nil, "Rust's words reached a window that is gone")
    }

    @Test func theWritingPaneKnowsWhetherAnAccountExists() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.writing)
        #expect(model.hasAccounts)
        #expect(row(model.writing, "undo-send") != nil)
        #expect(model.templatesWords?.add == "Add Template")
    }

    /// The number Rust knows the first row titled like `word` by.
    func number(of word: String, in model: SettingsModel) throws -> UInt32 {
        let rows = try #require(model.keyboard).sections.flatMap(\.rows)
        return UInt32(try #require(rows.firstIndex { $0.title.localizedCaseInsensitiveContains(word) }))
    }

    func press(_ code: UInt16, _ characters: String) -> KeyPressData {
        KeyPressData(
            keyCode: code, characters: characters, command: false, shift: false, option: false,
            control: false)
    }

    @Test func recordingATakenKeyOffersASwap() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.keyboard)
        let archive = try number(of: "Archive", in: model)
        model.beginRecording(row: archive, title: "Archive", heading: "Press a Key for Archive")
        let sheet = try #require(model.recording)
        // `r` is Reply's key.
        await model.press(press(15, "r"))
        #expect(sheet.asking && sheet.canSwap)
        #expect(sheet.body.contains("already runs"))
        await model.swapKeys()
        #expect(model.recording == nil)
        #expect(model.keyboard?.canReset == true, "the swap is an override now")
        await model.resetKeys()
        #expect(model.keyboard?.canReset == false)
    }

    @Test func escapeEndsTheRecordingWithNoChange() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.keyboard)
        model.beginRecording(row: try number(of: "Archive", in: model), title: "Archive", heading: "h")
        await model.press(press(53, "\u{1b}"))
        #expect(model.recording == nil)
        #expect(model.keyboard?.canReset == false)
    }

    @Test func aFreeKeyIsSetAndTheRowCanBeRestored() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.keyboard)
        let archive = try number(of: "Archive", in: model)
        model.beginRecording(row: archive, title: "Archive", heading: "h")
        await model.press(press(16, "y"))
        #expect(model.recording == nil)
        let rows = try #require(model.keyboard).sections.flatMap(\.rows)
        #expect(rows[Int(archive)].changed)
        #expect(rows[Int(archive)].labels.contains { $0.localizedCaseInsensitiveContains("y") })
        await model.restoreKey(row: archive)
        #expect(model.keyboard?.canReset == false)
    }

    @Test func theGmailPresetRedrawsTheRows() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.keyboard)
        let before = try #require(model.keyboard).sections.flatMap(\.rows).map(\.labels)
        await model.choose("shortcut-preset", 1, in: .keyboard)
        let pane = try #require(model.keyboard)
        #expect(pane.presetSelected == 1)
        #expect(pane.sections.flatMap(\.rows).map(\.labels) != before)
    }

    /// Review Focus 3: the window closes before the core answers.
    @Test func aClosedRecordingSheetDropsItsPlan() async throws {
        let (model, mail) = try await opened()
        defer { mail.close() }
        await model.load(.keyboard)
        model.beginRecording(row: try number(of: "Archive", in: model), title: "Archive", heading: "h")
        let sheet = try #require(model.recording)
        let pressing = Task { await model.press(press(15, "r")) }
        model.close()
        await pressing.value
        try await Task.sleep(for: .milliseconds(300))
        #expect(!sheet.asking, "Rust's question reached a window that is gone")
        #expect(sheet.body == model.keyboard?.recordBody)
    }

    @Test func theAccountsListMovesAnAccountAndKeepsADefault() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.accounts)
        let list = try #require(model.accountsList)
        #expect(list.rows.count >= 3)
        let first = list.rows[0]
        #expect(!first.canMoveUp && first.canMoveDown)
        await model.moveAccount(first.id, step: 1)
        #expect(model.accountsList?.rows[1].id == first.id)
        await model.setDefault(task: nil, 2)
        #expect(model.accountsList?.general.selected == 2)
        await model.setUseForAll(true)
        #expect(model.accountsList?.tasksEnabled == false)
    }

    @Test func aSignatureIsKeptAndShownInTheList() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.accounts)
        let id = try #require(model.accountsList?.rows.first?.id)
        await model.open(account: id)
        await model.setSignature(id, "Dana\nPenguin Mail")
        #expect(model.accountsList?.rows.first { $0.id == id }?.preview.contains("Dana") == true)
        #expect(model.accountPages[id]?.signature == "Dana\nPenguin Mail")
        #expect(model.spaces[id] != nil)
    }

    @Test func theAddressSheetWaitsOnRustsAnswer() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.accounts)
        let id = try #require(model.accountsList?.rows.first?.id)
        await model.open(account: id)
        let own = try #require(model.accountPages[id]?.senders.rows.first)
        model.editSender(account: id, nil)
        let draft = try #require(model.sender)
        draft.email = own.sender.email
        await model.checkSender()
        #expect(!draft.ready, "the account's own address is listed already")
        draft.email = "dana+shop@example.org"
        await model.checkSender()
        #expect(draft.ready)
        await model.saveSender()
        #expect(model.sender == nil)
        #expect(model.accountPages[id]?.senders.rows.contains { $0.sender.email == "dana+shop@example.org" } == true)
        let added = try #require(model.accountPages[id]?.senders.rows.first { $0.sender.email == "dana+shop@example.org" })
        model.editSender(account: id, added)
        await model.removeSender()
        #expect(model.accountPages[id]?.senders.rows.contains { $0.sender.email == "dana+shop@example.org" } == false)
    }

    @Test func grantAccessHandsRustsAnswerToTheHost() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.accounts)
        let id = try #require(model.accountsList?.rows.first?.id)
        var heard: [(Int64, GrantData)] = []
        model.grant = { heard.append(($0, $1)) }
        await model.grantAccess(id)
        #expect(heard.count == 1 && heard[0].0 == id)
    }

    /// Review Focus 3: the window closes before the core answers.
    @Test func aClosedAccountsPaneDropsItsAnswer() async throws {
        let (model, mail) = try await opened()
        defer { mail.close() }
        let loading = Task { await model.load(.accounts) }
        model.close()
        await loading.value
        try await Task.sleep(for: .milliseconds(300))
        #expect(model.accountsList == nil, "the answer reached a window that is gone")
        #expect(model.accountPages.isEmpty)
        var heard = 0
        model.grant = { _, _ in heard += 1 }
        await model.grantAccess(1)
        #expect(heard == 0)
    }

    func list(_ model: RulesModel) -> RulesPageData? {
        if case .list(let page) = model.phase { return page }
        return nil
    }

    @Test func theRulesPaneListsAddsEditsAndDeletes() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.rules)
        let rules = try #require(model.rules)
        #expect(!model.rulesAccounts.isEmpty)
        let before = try #require(list(rules)).rows.count
        await rules.openForm()
        let draft = try #require(rules.form)
        #expect(draft.words.title == "New Rule")
        draft.senderMode = 1
        draft.from = "ann@example.com"
        draft.star = true
        await rules.save()
        #expect(rules.form == nil)
        #expect(rules.note == "Rule added")
        let page = try #require(list(rules))
        #expect(page.rows.count == before + 1)
        let row = try #require(page.rows.first { $0.criteria.contains("ann@example.com") })
        await rules.openForm(editing: row.id)
        #expect(rules.form?.words.title == "Edit Rule")
        #expect(rules.form?.from == "ann@example.com")
        rules.form = nil
        await rules.delete(try #require(row.id))
        #expect(rules.note == "Rule deleted")
        #expect(list(rules)?.rows.count == before)
    }

    @Test func aBadDomainStaysInTheSheetInRustsWords() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.rules)
        let rules = try #require(model.rules)
        await rules.openForm()
        let draft = try #require(rules.form)
        draft.senderMode = 2
        draft.from = "@example.com"
        draft.star = true
        await rules.save()
        #expect(rules.form != nil)
        #expect(draft.problem == "Enter a domain such as example.com, without @ or wildcards")
    }

    /// Review Focus 3: the window closes before the core answers.
    @Test func aClosedRulesPaneDropsItsList() async throws {
        let (model, mail) = try await opened()
        defer { mail.close() }
        await model.load(.rules)
        let rules = try #require(model.rules)
        let loading = Task { await rules.load() }
        model.close()
        await loading.value
        try await Task.sleep(for: .milliseconds(300))
        // The list that was read first stays; the late one changed nothing.
        #expect(rules.closed)
        await rules.openForm()
        #expect(rules.form == nil, "a closed Rules opens no form")
    }

    @Test func aSheetKnowsWhetherClosingItLosesSomething() async throws {
        let template = TemplateDraft(id: 3, name: "Thanks", subject: "", markdown: "Hi")
        #expect(!template.changed)
        template.name = " Thanks "
        #expect(!template.changed, "spaces around a name are not kept anyway")
        template.markdown = "Hi there"
        #expect(template.changed)
        template.markdown = "Hi"
        #expect(!template.changed, "taken back")

        let signature = SenderSignatureDraft(
            account: 1, email: "me@example.org",
            data: SenderSignatureData(title: "", help: "", modes: ["a", "b"], selected: 1, text: "Dana"))
        #expect(!signature.changed)
        signature.mode = 0
        #expect(signature.changed)
        signature.mode = 1
        signature.text = "Dana R."
        #expect(signature.changed)
    }

    @Test func theAutomaticReplySheetLoadsSavesAndSaysItsLine() async throws {
        let (_, mail) = try await opened()
        defer { mail.close() }
        let gmail = try #require(try await mail.accounts().first { $0.email.contains("example.com") })
        let reply = try #require(await AutoReplyModel.open(mail: mail, account: gmail.id))
        defer { reply.close() }
        await reply.load()
        #expect(reply.phase == .form)
        #expect(reply.fields?.awayLine.contains("answers new mail") == true)
        var said: String?
        reply.saved = { said = $0 }
        reply.enabled = true
        reply.enabled = false
        #expect(!reply.changed, "as it was loaded")
        reply.enabled = true
        reply.body = "Back soon."
        #expect(reply.changed, "closing the sheet would lose the words")
        await reply.save()
        #expect(said == "Automatic reply is on")
    }

    /// Review Focus 3: the sheet closes before the core answers.
    @Test func aClosedAutomaticReplyDropsItsAnswer() async throws {
        let (_, mail) = try await opened()
        defer { mail.close() }
        let gmail = try #require(try await mail.accounts().first { $0.email.contains("example.com") })
        let reply = try #require(await AutoReplyModel.open(mail: mail, account: gmail.id))
        await reply.load()
        var said = 0
        reply.saved = { _ in said += 1 }
        let saving = Task { await reply.save() }
        reply.close()
        await saving.value
        try await Task.sleep(for: .milliseconds(300))
        #expect(said == 0, "the line reached a sheet that is gone")
    }

    @Test func aSearchFindsARowAndOpensItsPane() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        model.query = "undo send"
        await model.search()
        let hit = try #require(model.hits.first)
        #expect(hit.pane == .writing && hit.title == "Undo Send")
        model.open(hit: hit)
        #expect(model.selected == .writing)
        #expect(model.query.isEmpty && model.hits.isEmpty)
        model.query = "   "
        await model.search()
        #expect(model.hits.isEmpty)
    }

    /// Review Focus 3: the window closes before the core answers.
    @Test func aClosedSettingsWindowDropsTheSearchAnswer() async throws {
        let (model, mail) = try await opened()
        defer { mail.close() }
        model.query = "undo"
        let searching = Task { await model.search() }
        model.close()
        await searching.value
        try await Task.sleep(for: .milliseconds(300))
        #expect(model.hits.isEmpty)
    }

    @Test func theAccountsPaneLoadsEachAccountsLook() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.accounts)
        let id = try #require(model.accountsList?.rows.first?.id)
        await model.open(account: id)
        #expect(model.looks[id]?.colors.count == 9)
    }

    /// Closing Settings in the 600 ms after the last key must not lose it.
    @Test func aSignatureTypedJustBeforeClosingIsKept() async throws {
        let (model, mail) = try await opened()
        defer { mail.close() }
        await model.load(.accounts)
        let id = try #require(model.accountsList?.rows.first?.id)
        model.typeSignature(id, "Typed at the last moment")
        model.close()
        try await Task.sleep(for: .milliseconds(800))
        let again = try #require(await SettingsModel.open(mail: mail))
        defer { again.close() }
        await again.open(account: id)
        #expect(again.accountPages[id]?.signature == "Typed at the last moment")
    }

    /// The engine says the accounts or their space changed: the pane reads again.
    @Test func theAccountsPaneReadsAgainWhenTheAccountsChange() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.accounts)
        let rows = try #require(model.accountsList?.rows)
        let id = try #require(rows.first?.id)
        await model.open(account: id)
        #expect(model.looks[id]?.name == "")
        try await mail.renameAccount(account: id, name: "Renamed")
        await model.accountsChanged()
        #expect(model.looks[id]?.name == "Renamed")
        // An account that went takes its section with it.
        let last = try #require(rows.last)
        await model.open(account: last.id)
        if case .removed = try await mail.removeAccount(account: last.id, anyway: true) {
            await model.accountsChanged()
            #expect(model.accountsList?.rows.contains { $0.id == last.id } == false)
            #expect(model.selectedAccount == nil)
        }
    }
    /// The sheets are the Settings window's own: no main window is needed.
    @Test func aRemovalFromSettingsWorksWithNoMainWindow() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.accounts)
        let rows = try #require(model.accountsList?.rows)
        let last = try #require(rows.last)
        var said: [String] = []
        model.say = { said.append($0) }
        await model.sheets.beginRemove(account: last.id)
        let sheet = try #require(model.sheets.removing)
        #expect(!sheet.question.confirm.isEmpty)
        await model.sheets.confirmRemove()
        #expect(model.sheets.removing == nil || model.sheets.removing?.failure != nil)
        if model.sheets.removing == nil {
            #expect(said.count == 1, "the answer is said on the window that shows toasts")
            let left = try await mail.accounts()
            #expect(!left.contains { $0.id == last.id })
        }
    }

    @Test func aRenameFromSettingsSavesThroughItsOwnSheet() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.accounts)
        let id = try #require(model.accountsList?.rows.first?.id)
        await model.sheets.beginRename(account: id)
        let naming = try #require(model.sheets.naming)
        naming.name = "Work"
        await model.sheets.saveRename()
        #expect(model.sheets.naming == nil)
        let look = try await mail.accountLook(account: id)
        #expect(look?.name == "Work")
        try await mail.renameAccount(account: id, name: "")
    }

    @Test func cancelIsOffWhileTheRemovalRuns() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.accounts)
        let id = try #require(model.accountsList?.rows.first?.id)
        await model.sheets.beginRemove(account: id)
        let sheet = try #require(model.sheets.removing)
        sheet.work(true)
        model.sheets.cancelRemoval()
        #expect(model.sheets.removing === sheet, "Cancel does nothing while the removal runs")
        sheet.work(false)
        model.sheets.cancelRemoval()
        #expect(model.sheets.removing == nil)
    }

    @Test func showRulesTwiceOpensOneHandle() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.rules)
        let account = try #require(model.rulesAccounts.first?.id)
        await model.openRules(nil)
        let before = RulesModel.live
        async let first: Void = model.openRules(account)
        async let second: Void = model.openRules(account)
        _ = await (first, second)
        #expect(model.rules?.account == account)
        #expect(RulesModel.live == before + 1, "a handle was left open: \(RulesModel.live - before)")
    }

    @Test func runRuleNowChecksTheInboxRunsAndUndoes() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.rules)
        let rules = try #require(model.rules)
        await rules.openForm()
        let draft = try #require(rules.form)
        draft.senderMode = 1
        draft.from = "theo@example.net"
        draft.skipInbox = true
        await rules.save()
        let page = try #require(list(rules))
        #expect(page.runAll == "Run All Rules Now")
        let index = try #require(page.rows.firstIndex { $0.criteria.contains("theo@example.net") })
        #expect(page.rows[index].runBlocked == nil)
        await rules.beginRun(index)
        let run = try #require(rules.run)
        #expect(run.title == "Run Rule Now")
        #expect(run.places.first == "Inbox")
        #expect(run.canRun, "Theo's photos are in the Inbox: \(run.phase)")
        await rules.runNow(run)
        #expect(rules.run == nil, "the sheet closes on what the run did")
        let ran = try #require(rules.ran)
        #expect(ran.line.hasSuffix("changed") && ran.undo)
        await rules.undoRun()
        #expect(rules.ran == nil)
        #expect(rules.note?.hasSuffix("restored") == true, "\(rules.note ?? "")")
    }

    @Test func cancelClosesARunBeforeItStarts() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.rules)
        let rules = try #require(model.rules)
        await rules.openForm()
        let draft = try #require(rules.form)
        draft.senderMode = 1
        draft.from = "nobody@example.net"
        draft.star = true
        await rules.save()
        await rules.beginRun(nil)
        let run = try #require(rules.run)
        #expect(run.title == "Run All Rules Now")
        await rules.cancelRun()
        #expect(rules.run == nil)
        #expect(rules.ran == nil)
    }

    @Test func aClosedRuleSheetDropsItsForm() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.rules)
        let rules = try #require(model.rules)
        var release: CheckedContinuation<Void, Never>?
        rules.opener = { handle, id, message in
            let data = try await handle.form(editing: id, from: message)
            await withCheckedContinuation { release = $0 }
            return data
        }
        let asking = Task { await rules.openForm() }
        for _ in 0..<200 where release == nil { try await Task.sleep(for: .milliseconds(50)) }
        #expect(release != nil)
        rules.close()
        release?.resume()
        await asking.value
        #expect(rules.form == nil, "a form for rules that closed")
    }
}

