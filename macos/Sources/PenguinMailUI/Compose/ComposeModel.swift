import Foundation
import Observation
import PenguinMailFFI
import PenguinMailModel
import SwiftUI
import AppKit

/// The character styles the toolbar and the keyboard change.
public enum TextStyle: CaseIterable, Sendable {
    case bold, italic, strike, code, underline
}

/// The two kinds of list a line can start.
public enum ListStyle: Sendable {
    case bullets, numbers
}

/// One message being written: its fields, its body, what it is waiting on.
/// Rust decides what a draft is, whether it can go, and what it saves;
/// this holds what the person typed and asks. It never assumes which
/// thread the core lives on.
@MainActor @Observable
public final class ComposeModel {
    public enum Phase: Equatable, Sendable {
        case editing
        /// Checking and handing the message over.
        case sending
        /// The core took the message; the window is done.
        case handed
        /// Saving or discarding before the window goes.
        case closing
        /// Closed: the core let the composer go.
        case closed
    }

    public private(set) var phase = Phase.editing
    /// Whether the message takes changes. Not while it is sent or saved on
    /// closing, since what goes out or into the draft was copied by then,
    /// and not while the server holds it.
    public var takesEdits: Bool { phase == .editing && locked == nil }
    /// Whether the body takes the writer's keys and styles: not under the
    /// preview either, which hides it.
    public var bodyTakesEdits: Bool { takesEdits && !previewing }

    public let to: Recipients
    public let cc: Recipients
    public let bcc: Recipients
    public var subject: String { didSet { if subject != oldValue { edited() } } }
    /// The words, as the text view holds them.
    public let body: BodyText
    /// Counts the edits and moves of the selection that change what the
    /// style buttons show.
    public private(set) var bodyState = 0
    /// How the message is written: styled, or as Markdown source.
    public private(set) var format: WritingFormat
    /// Whether the bar that offers to format typed Markdown shows.
    public private(set) var markdownBarShown = false
    /// What a paste of Markdown put in as styled lines, until the next edit,
    /// so the writer can take it back as the words they pasted.
    public private(set) var pastedAsRich: PastedMarkdown?
    /// Whether the preview shows instead of the body.
    public private(set) var previewing = false
    public private(set) var previewPage = ""
    /// Whether the Bcc row shows. Cc always does, as in Mail; Bcc waits
    /// until the writer asks for it or the draft already has one.
    public var showsBcc: Bool
    /// Sign, Encrypt and Request Read Receipt, as the writer has them. Rust
    /// says whether the first two can be offered and what the shield shows.
    public var sign = false
    public var encrypt = false
    public var receipt = false
    /// Send as Plain Text: the message goes out as one text part.
    public private(set) var plainOnly = false
    /// The message carries a forwarded original, which goes out under the
    /// writer's words.
    public private(set) var forwards = false
    /// The forwarded original shows under the editor.
    public private(set) var forwardShown = false
    /// Rust's page of the forwarded original, read-only.
    public private(set) var forwardPage = ""
    /// Rust's line once the writer took the original out, offering Undo.
    public private(set) var forwardRemoved: String?
    public private(set) var protection: ProtectionData?
    /// How the key check reaches Rust, and the writer's choice of Encrypt
    /// when `choosing` says one. A test holds an answer here.
    @ObservationIgnored var protector: (@MainActor (DraftData, _ choosing: Bool?) async throws -> ProtectionData)?
    /// How long the recipients rest before the keys are asked about.
    @ObservationIgnored var keyPause = Duration.milliseconds(400)
    @ObservationIgnored private var keyCheck: Task<Void, Never>?
    /// Counts the questions asked, so an answer for an earlier one is dropped.
    @ObservationIgnored private var keyQuestions = 0
    /// Why the message is read-only: a Send Later message the server still
    /// holds, which nothing here may save, send or change.
    public private(set) var locked: LockedData?
    /// Says something once the window is gone, such as that the server
    /// would not take a message back. The host shows it where it can.
    public var told: (String) -> Void = { _ in }
    /// Opens a draft the server could not take back from Cancel Send.
    public var reopen: (DraftData) -> Void = { _ in }
    /// How Cancel Send reaches Rust. A test holds an answer here.
    @ObservationIgnored var canceller: (@MainActor ([ThreadKey]) async throws -> CancelData)?
    /// The saved templates the Templates menu lists.
    public private(set) var templates: [ComposerTemplate] = []
    /// The Save as Template sheet, the name in it, and what Rust says is
    /// wrong with it.
    public var savingTemplate = false
    public var templateName = ""
    public private(set) var templateProblem: String?
    /// How a template reaches the draft and how one is kept. A test holds an
    /// answer here.
    @ObservationIgnored var templateInserter: (@MainActor (DraftData, Int64) async throws -> DraftData)?
    @ObservationIgnored var templateSaver: (@MainActor (DraftData, String) async throws -> SavedTemplate)?
    /// The writer asked for the link form, from the toolbar or the menu.
    public var linkRequested = false

    public private(set) var account: Int64
    public internal(set) var from: String
    public private(set) var identities: [Identity] = []
    /// What the From row shows of the address: the suffix on it, whether
    /// it takes one, and whether it is a masked address made for this
    /// message. Rust works it out from the address.
    public internal(set) var fromRow: FromRowData?
    public private(set) var attachments: [AttachmentFile]
    /// Why the message cannot go, as the gate says.
    public private(set) var problems: [String] = []
    /// A line about the last save or file that failed.
    public internal(set) var notice: String?
    /// The files being read, in the order they were picked. Each shows from
    /// the start, and Send waits for the last of them.
    public private(set) var reading: [ReadingFile] = []
    /// Send was pressed and waits for a file or for the From address.
    public private(set) var sendQueued = false
    /// What the suffix field holds, committed or not. Send commits it.
    public var typedSuffix = ""
    /// When the message is to go out, until its hour passes with the
    /// window open or a save takes it out of Send Later.
    public private(set) var sendAt: Int64?
    /// The saved draft this composer wrote last.
    public private(set) var savedDraftId: String?
    /// The last close could not save, so the window stayed: the writer may
    /// try again or discard.
    public private(set) var closeFailed = false

    /// What the send gate asks, while the window waits for the answer.
    public private(set) var question: SendQuestion?
    /// The times Send Later offers under Send.
    public private(set) var laterChoices: [LaterChoice] = []
    /// Whether the sheet that asks for a time shows.
    public var choosingTime = false

    /// Called once the window can go: after a send, a save, or a discard.
    public var closeWindow: () -> Void = {}
    /// Asks the host's file panel for files to attach.
    public var chooseFiles: () async -> [URL] = { [] }
    /// Asks the host's file panel for pictures to put in the body.
    public var choosePictures: () async -> [URL] = { [] }
    /// How a picture a signature names by address reaches Rust. A test holds
    /// an answer here.
    @ObservationIgnored var webFetcher: (@MainActor (String) async -> Data?)?
    /// How long after the last edit the draft saves. Rust says, and a test
    /// shortens it.
    var autosaveDelay: Duration?
    /// The longest a writer who never pauses goes unsaved. Rust says, and a
    /// test shortens it.
    var autosaveCap: Duration?
    /// A test's stand-in for Rust's say on whether an autosave may happen.
    @ObservationIgnored var autosaveJudge: (@MainActor (AutosaveState) async -> Bool)?
    /// What the last edit is waiting for before it saves, as Rust timed it.
    public private(set) var autosaveWaiting: Duration?
    /// Whether the person turned Autosave Drafts on, read as the window opens.
    @ObservationIgnored var autosaveOn = true
    /// How many saves in a row failed, which Rust turns into a backoff.
    @ObservationIgnored private var saveFailures = 0
    /// How a draft is saved. A test holds an answer here.
    @ObservationIgnored var saver: (@MainActor (DraftData) async throws -> SavedDraftData)?
    /// How a file's bytes are read. A test holds an answer here.
    @ObservationIgnored var fileReader: @Sendable (URL) async throws -> Data = { url in
        try await Task.detached { try Data(contentsOf: url) }.value
    }
    @ObservationIgnored private var lastReading = 0
    /// A file could not be read, or an address could not be made, since a
    /// Send that waits for them was pressed. It then stays with the writer.
    @ObservationIgnored private var waitFailed = false
    /// How Rust hears that the message's hour came. A test answers here.
    @ObservationIgnored var hourAsker: (@MainActor () async -> String?)?
    @ObservationIgnored private var hourWatch: Task<Void, Never>?
    /// How the close question reaches Rust. A test holds an answer here.
    @ObservationIgnored var closeAsker: (@MainActor (DraftData) async throws -> CloseQuestionData)?
    /// The question a window with unsaved words asks on closing, while it asks.
    public private(set) var closeAsked: CloseQuestionData?
    /// Where the draft is kept, said once the writer saved it.
    public private(set) var keptLine: String?

    /// How a message goes to Rust. A test holds an answer here.
    @ObservationIgnored var sender: (@MainActor (DraftData, SendWhenData, SendAnswer?) async throws -> SendOutcome)?
    /// How the From row's suffix and masked address reach Rust. A test holds
    /// an answer here: the suffix to use, or nil for a new masked address.
    @ObservationIgnored var formatChanger: (@MainActor (DraftData, WritingFormat) async throws -> DraftData)?
    /// How long the body rests before it is read for typed Markdown.
    @ObservationIgnored var markdownPause = Duration.milliseconds(600)
    @ObservationIgnored private var markdownCheck: Task<Void, Never>?
    @ObservationIgnored private var barDismissed = false
    @ObservationIgnored var addressMaker: (@MainActor (DraftData, String?) async throws -> DraftData)?
    /// How another identity of the From menu reaches Rust. A test holds an
    /// answer here.
    @ObservationIgnored var identityChanger: (@MainActor (DraftData, Identity) async throws -> DraftData)?
    /// How typed Markdown is styled. A test holds an answer here.
    @ObservationIgnored var markdownStyler: (@MainActor (DraftData) async throws -> DraftData?)?
    /// How a message called back from the server goes back unchanged. A test
    /// answers here.
    @ObservationIgnored var holder: (@MainActor (DraftData) async throws -> String?)?

    let mail: PenguinMail
    private let base: DraftData
    /// Set once the window is gone, so an answer that comes late changes
    /// nothing.
    private var stopped = false
    /// When the message the gate asked about was to go.
    private var askedWhen = SendWhenData.now
    /// How many edits the writer made, and how many of them a save holds.
    private var edits = 0
    /// How many edits the message has had, for a review that must notice
    /// the draft changed under it.
    var editCount: Int { edits }
    /// The Write with AI menu, once Rust said what it holds, and the
    /// review that is open.
    public var writingMenu: WritingMenu?
    public var writingReview: WritingReviewModel?
    private var savedEdits = 0
    /// What the composer opened with, so writing the same thing back
    /// leaves nothing to keep.
    private let opening: Opening
    /// The body as it was last read, or nil once characters changed since:
    /// reading a long body on every key would hold up the typing.
    private var lastBodyHTML: String?
    private let cameBack: Bool
    private var autosave: Task<Void, Never>?
    /// An autosave is waiting out its delay.
    @ObservationIgnored private var autosavePending = false
    /// The message is moving to another address: a masked or suffixed one
    /// being made, or another of the From menu.
    @ObservationIgnored private var movingAddress = false
    @ObservationIgnored private var movesOfFrom = 0
    /// The writer saved a draft with Save Draft.
    @ObservationIgnored private var keptByHand = false
    /// What Rust said when the last save took the message out of Send Later.
    @ObservationIgnored private var unscheduled: String?
    /// When a save last began, or the window opened.
    @ObservationIgnored private var lastAttempt = ContinuousClock.now
    private var chain: Task<Void, Never>?

    private struct Opening: Equatable {
        var from: String
        var to: String
        var cc: String
        var bcc: String
        var subject: String
        var html: String
        var attachments: [AttachmentFile]
    }

    /// `unsaved` is for a message that came back from Undo Send or a failed
    /// send: nothing of it is in Drafts, so closing it keeps it.
    public init(mail: PenguinMail, draft: DraftData, unsaved: Bool = false) {
        self.mail = mail
        base = draft
        account = draft.account
        from = draft.from
        to = Recipients(field: .to, mail: mail, texts: draft.to)
        cc = Recipients(field: .cc, mail: mail, texts: draft.cc)
        bcc = Recipients(field: .bcc, mail: mail, texts: draft.bcc)
        subject = draft.subject
        format = draft.format
        body =
            draft.format == .markdown
            ? BodyText(markdown: draft.markdown) : BodyText(lines: Self.startingLines(of: draft))
        attachments = draft.attachments
        showsBcc = !draft.bcc.isEmpty
        locked = draft.locked
        sign = draft.sign
        encrypt = draft.encrypt
        receipt = draft.receipt
        plainOnly = draft.plainOnly
        forwards = draft.forwards
        sendAt = draft.sendAt
        notice = draft.notice
        savedDraftId = nil
        let html = body.snapshot()
        lastBodyHTML = html
        opening = Opening(
            from: draft.from, to: to.texts.joined(separator: ", "),
            cc: cc.texts.joined(separator: ", "), bcc: bcc.texts.joined(separator: ", "),
            subject: draft.subject, html: html, attachments: draft.attachments)
        cameBack = unsaved
        edits = unsaved ? 1 : 0
        for fields in [to, cc, bcc] {
            fields.changed = { [weak self] in
                self?.edited()
                self?.recipientsChanged()
            }
            fields.sending = { [weak self] in self?.account }
        }
        for file in draft.attachments {
            if let id = file.contentId, let image = NSImage(data: file.data) {
                body.images["cid:\(id)"] = image
            }
        }
        body.showPictures()
        lookForQuote()
        body.onPaste = { [weak self] text, types in self?.pasted(text: text, types: types) ?? false }
        body.onPasteImage = { [weak self] data in self?.pasted(image: data) ?? false }
        body.onFiles = { [weak self] files in
            guard let self, takesEdits else { return false }
            Task { await self.attach(files, inline: true) }
            return true
        }
        body.onChange = { [weak self] characters in self?.bodyChanged(characters) }
        body.onSelection = { [weak self] in self?.bodyState += 1 }
        body.onDescribe = { [weak self] location in self?.beginDescribing(at: location) }
    }

    // MARK: Describe Picture

    /// A picture whose words the writer is changing: where it is and the
    /// words it has.
    public struct PictureDescription: Identifiable, Equatable {
        public let location: Int
        public var alt: String
        public var id: Int { location }
    }

    /// The Describe Picture sheet, while it is open.
    public var describing: PictureDescription?

    /// Whether a picture is at the cursor, for the Format menu's item.
    public var canDescribePicture: Bool {
        _ = bodyState
        return takesEdits && format == .rich
            && body.picture(near: body.selection.location) != nil
    }

    /// Opens Describe Picture for the picture at `location`, or beside the
    /// cursor when none is named.
    public func beginDescribing(at location: Int? = nil) {
        guard takesEdits, format == .rich,
            let picture = body.picture(near: location ?? body.selection.location)
        else { return }
        describing = PictureDescription(location: picture.range.location, alt: picture.alt)
    }

    /// Save in Describe Picture: the picture takes the words.
    public func describePicture(_ alt: String) {
        guard let asked = describing else { return }
        describing = nil
        guard takesEdits,
            let picture = body.picture(near: asked.location), picture.range.location == asked.location
        else { return }
        body.describePicture(at: picture.range, alt: alt.trimmingCharacters(in: .whitespacesAndNewlines))
    }

    /// Whether the Bcc row may be hidden: not while it holds an address,
    /// so what goes out is always on screen.
    public var bccCanHide: Bool { bcc.isEmpty }

    /// The field `field` names.
    public func recipients(_ field: RecipientField) -> Recipients {
        switch field {
        case .to: to
        case .cc: cc
        case .bcc: bcc
        }
    }

    /// Moves chip `index` of `from` to the field `target`, showing the Bcc
    /// row when that is where it goes.
    public func move(chip index: Int, from: RecipientField, to target: RecipientField) {
        let source = recipients(from)
        guard takesEdits, from != target, source.chips.indices.contains(index) else { return }
        let chip = source.chips[index]
        source.remove(at: index)
        if target == .bcc { showsBcc = true }
        recipients(target).add([chip])
    }

    /// The id Rust knows this message's composer by.
    var composer: UInt64 { base.composer }

    /// Takes a chip dropped on the field `target`. False for a chip of
    /// another composer's window: its index would name one of this
    /// message's own people.
    func take(_ drag: ChipDrag, into target: RecipientField) -> Bool {
        guard drag.composer == composer else { return false }
        move(chip: drag.index, from: RecipientField(number: drag.field), to: target)
        return true
    }

    /// Reads the spelling settings of the account the message goes from, and
    /// hands them to the body's checker.
    private func readSpelling() async {
        let found = try? await mail.spellingFor(account: account)
        guard !stopped, let found else { return }
        body.spelling = found
    }

    /// The writer taught the spell checker a word: Rust keeps it. This is the
    /// writer's own act, so it counts even when the window has closed.
    public func learned(_ word: String) async {
        try? await mail.keepWord(word: word)
    }

    /// Says why a message came back from a failed send, in the line the
    /// composer keeps for what is wrong. Typing clears it, as it does any.
    public func show(problem: String?) {
        guard let problem, !problem.isEmpty else { return }
        notice = problem
    }

    /// Reads the addresses the message may go out from.
    public func start() async {
        laterChoices = mail.sendLaterChoices()
        autosaveOn = (try? await mail.autosaveDrafts()) ?? true
        let found = (try? await mail.identities()) ?? []
        guard !stopped else { return }
        identities = found
        watchHour()
        await readFromRow()
        body.onLearn = { [weak self] word in
            guard let self else { return }
            Task { await self.learned(word) }
        }
        await readSpelling()
        await readWritingMenu()
        fetchWebPictures()
        await askKeys()
        await loadTemplates()
        // A message that came back from Undo Send has no saved copy yet.
        if edits > savedEdits, !stopped { scheduleAutosave() }
    }

    /// Waits for the hour of a Send Later message this window holds. The
    /// message waits for the window, so nothing goes out then: Rust says
    /// so, and the title stops promising it.
    private func watchHour() {
        guard let at = sendAt, locked == nil, hourWatch == nil else { return }
        hourWatch = Task { [weak self] in
            while true {
                let left = at - Int64(Date.now.timeIntervalSince1970 * 1000)
                if left <= 0 { break }
                // In steps, so a clock set forward meanwhile is noticed.
                try? await Task.sleep(for: .milliseconds(min(left, 60_000)))
                guard !Task.isCancelled else { return }
            }
            await self?.hourCame()
        }
    }

    private func hourCame() async {
        guard !stopped, phase == .editing, sendAt != nil else { return }
        let line: String?
        if let hourAsker {
            line = await hourAsker()
        } else {
            line = (try? await mail.hourPassed(composer: base.composer)) ?? nil
        }
        guard !stopped, let line else { return }
        sendAt = nil
        notice = line
    }

    /// Under the recipients: this reply goes to the address the sender
    /// asked for, while that address is one of them.
    public var redirectLine: String? {
        guard let redirected = base.redirected else { return nil }
        return PenguinMailFFI.redirectLine(
            redirected: redirected, recipients: to.chips.map(\.email))
    }

    // MARK: Templates

    func loadTemplates() async {
        let found = try? await mail.composerTemplates()
        guard !stopped, let found else { return }
        templates = found
    }

    /// Puts template `id` in at the cursor, its placeholders filled for this
    /// message. Rust fills it into an empty body, so only the template comes
    /// back and it goes in where the writer is.
    public func insertTemplate(_ id: Int64) async {
        guard takesEdits else { return }
        var draft = draftData()
        draft.html = ""
        draft.markdown = ""
        do {
            let filled: DraftData
            if let templateInserter {
                filled = try await templateInserter(draft, id)
            } else {
                filled = try await mail.insertTemplate(draft: draft, id: id)
            }
            guard !stopped, takesEdits else { return }
            if format == .markdown {
                body.insertText(filled.markdown)
            } else {
                body.insert(lines: bodyLines(html: filled.html))
            }
            // A template with a subject gives it to a message with none.
            if subject.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty, !filled.subject.isEmpty {
                subject = filled.subject
            }
            edited()
        } catch {
            guard !stopped else { return }
            notice = Self.words(error)
        }
    }

    /// Opens the sheet that keeps what is written as a template.
    public func beginSavingTemplate() {
        templateName = subject.trimmingCharacters(in: .whitespacesAndNewlines)
        templateProblem = nil
        savingTemplate = true
    }

    public func cancelSavingTemplate() {
        savingTemplate = false
        templateProblem = nil
    }

    /// Keeps the message as a template under `templateName`. Rust says what
    /// is wrong with a name, and the words stay under the field.
    public func saveTemplate() async {
        guard savingTemplate else { return }
        let name = templateName
        if let problem = mail.templateNameProblem(name: name) {
            templateProblem = problem
            return
        }
        do {
            let draft = draftData()
            let kept: SavedTemplate
            if let templateSaver {
                kept = try await templateSaver(draft, name)
            } else {
                kept = try await mail.saveAsTemplate(draft: draft, name: name)
            }
            // A sheet the writer closed meanwhile, or a window that is
            // gone, has nobody to tell.
            guard !stopped, savingTemplate else { return }
            savingTemplate = false
            templateProblem = nil
            notice = kept.said
            await loadTemplates()
        } catch {
            guard !stopped, savingTemplate else { return }
            templateProblem = fill(tr("Template not saved: {reason}"), ["reason": Self.words(error)])
        }
    }

    // MARK: Security

    /// The recipients changed. The keys are asked about once they stop.
    func recipientsChanged() {
        keyCheck?.cancel()
        keyCheck = Task { [weak self] in
            guard let pause = self?.keyPause else { return }
            try? await Task.sleep(for: pause)
            guard !Task.isCancelled else { return }
            await self?.askKeys()
        }
    }

    /// Asks Rust what Sign and Encrypt offer now and takes the answer, unless
    /// the window is gone or a later question took the place of this one.
    func askKeys() async {
        keyQuestions += 1
        let mine = keyQuestions
        let draft = draftData()
        let answer: ProtectionData?
        if let protector {
            answer = try? await protector(draft, nil)
        } else {
            answer = try? await mail.protectionOptions(draft: draft)
        }
        guard !stopped, mine == keyQuestions, let answer else { return }
        take(answer)
    }

    /// The writer chose Encrypt on or off. It turns on only when the keys allow.
    public func chooseEncrypt(_ on: Bool) async {
        guard takesEdits else { return }
        keyQuestions += 1
        let draft = draftData()
        let answer: ProtectionData?
        if let protector {
            answer = try? await protector(draft, on)
        } else {
            answer = try? await mail.chooseEncrypt(draft: draft, on: on)
        }
        guard !stopped, let answer else { return }
        take(answer)
        edited()
    }

    /// The writer chose Sign on or off.
    public func chooseSign(_ on: Bool) async {
        guard takesEdits else { return }
        sign = on
        edited()
        await askKeys()
    }

    private func take(_ answer: ProtectionData) {
        protection = answer
        // Encrypt turning itself off for want of a key is the engines'
        // answer, not an edit by the writer: counting it would save a
        // sealed draft readable, or ask about one nobody touched.
        if encrypt != answer.encrypt { encrypt = answer.encrypt }
    }

    public func setPlainOnly(_ on: Bool) {
        guard takesEdits, plainOnly != on else { return }
        plainOnly = on
        edited()
    }

    /// Whether the body holds a reply's quote that Remove Quoted Text can
    /// take out. Rust finds it, once the writer rests: the menus ask on every
    /// key, and finding it reads the whole body.
    public private(set) var hasQuote = false

    private func lookForQuote() {
        let found = quotedPart() != nil
        if found != hasQuote { hasQuote = found }
    }

    private func quotedPart() -> QuotedPartData? {
        body.isMarkdown ? mail.quotedMarkdownPart(markdown: body.string) : mail.quotedPart(lines: body.lines())
    }

    /// Remove Quoted Text: the lines Rust names as the reply's quote go,
    /// through the editor, so Undo brings them back.
    public func removeQuotedText() {
        guard bodyTakesEdits, let part = quotedPart() else { return }
        body.remove(lines: Int(part.first)..<Int(part.first + part.count))
        lookForQuote()
        notice = part.said
    }

    /// Shows the forwarded original under the editor as it will go out, or
    /// hides it again.
    public func toggleForward(dark: Bool) async {
        guard forwards else { return }
        if forwardShown {
            forwardShown = false
            return
        }
        guard let page = (try? await mail.forwardedPage(draft: draftData(), dark: dark)) ?? nil else { return }
        forwardPage = page
        forwardShown = true
    }

    /// Do Not Forward the Original: the message goes without it, and the
    /// line under the editor offers it back.
    public func dropForward() async {
        guard takesEdits, forwards else { return }
        guard let line = (try? await mail.dropForwarded(composer: base.composer)) ?? nil else { return }
        forwards = false
        forwardShown = false
        edited()
        forwardRemoved = line
    }

    /// Undo after Do Not Forward the Original.
    public func restoreForward() async {
        guard takesEdits, forwardRemoved != nil else { return }
        guard (try? await mail.restoreForwarded(composer: base.composer)) == true else { return }
        forwardRemoved = nil
        forwards = true
        edited()
    }

    public func setReceipt(_ on: Bool) {
        guard takesEdits, receipt != on else { return }
        receipt = on
        edited()
    }

    /// Asks Rust what the From row shows of the address the message is on.
    private func readFromRow() async {
        let row = try? await mail.sender(draft: draftData())
        guard !stopped else { return }
        fromRow = row
        typedSuffix = row?.suffix ?? ""
    }

    /// The writer typed a suffix the message does not go out from yet.
    private var suffixWaits: Bool {
        guard let fromRow, fromRow.suffixes, !fromRow.masked else { return false }
        return typedSuffix.trimmingCharacters(in: .whitespaces) != fromRow.suffix
    }

    /// The suffix field was left, or Return pressed in it.
    public func commitSuffix() async {
        if suffixWaits { await useSuffix(typedSuffix.trimmingCharacters(in: .whitespaces)) }
    }

    /// Sends from the base address with `suffix` added, or from the base
    /// itself for an empty one. Rust says what an address does not allow.
    public func useSuffix(_ suffix: String) async {
        await moveToAddress(suffix: suffix)
    }

    /// Makes a masked address for the message and sends from it.
    public func makeMaskedAddress() async {
        await moveToAddress(suffix: nil)
    }

    private func moveToAddress(suffix: String?) async {
        guard takesEdits, !movingAddress else { return }
        movingAddress = true
        defer { movingAddress = false }
        let seen = edits
        let draft = draftData()
        do {
            let changed: DraftData
            if let addressMaker {
                changed = try await addressMaker(draft, suffix)
            } else if let suffix {
                changed = try await mail.useSuffix(draft: draft, suffix: suffix)
            } else {
                changed = try await mail.makeMaskedAddress(draft: draft)
            }
            // The writer moved the From row to another account meanwhile:
            // the address belongs to the one it was made for.
            guard !stopped, takesEdits, account == draft.account else { return }
            from = changed.from
            // Rust's answer carries the body as it was when asked. Words typed
            // while it worked are kept, and the signature stays as it was.
            if edits == seen { show(changed) }
            edited()
            await readFromRow()
            recipientsChanged()
        } catch {
            waitFailed = true
            guard !stopped else { return }
            notice = Self.words(error)
        }
    }

    /// Lets go of what the model started.
    public func stop() {
        stopped = true
        for fields in [to, cc, bcc] { fields.stop() }
        autosave?.cancel()
        markdownCheck?.cancel()
        keyCheck?.cancel()
        hourWatch?.cancel()
        question = nil
        choosingTime = false
    }

    /// The line under the title of a message that waits for its time.
    public var scheduledLine: String? {
        sendAt.map { PenguinMailFFI.scheduledLine(at: $0) }
    }

    public var title: String {
        let trimmed = subject.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? tr("New Message") : trimmed
    }

    /// Whether the writer changed something no save holds yet.
    var hasUnsavedEdits: Bool { edits > savedEdits }

    /// Whether the window may go without asking the model.
    public var isFinished: Bool {
        phase == .handed || phase == .closed
    }

    /// The message as the core takes it, with the id of its composer.
    public func draftData() -> DraftData {
        var data = base
        data.account = account
        data.from = from
        data.to = to.texts
        data.cc = cc.texts
        data.bcc = bcc.texts
        data.subject = subject
        data.sendAt = sendAt
        data.format = format
        if format == .markdown {
            data.markdown = body.string
            data.html = ""
        } else {
            data.html = body.html()
            data.markdown = ""
        }
        data.attachments = attachments
        data.sign = sign
        data.encrypt = encrypt
        data.receipt = receipt
        data.plainOnly = plainOnly
        data.draftId = savedDraftId ?? base.draftId
        return data
    }

    // MARK: Editing

    private func bodyChanged(_ characters: Bool) {
        bodyState += 1
        if characters {
            lastBodyHTML = nil
        } else {
            // The editor may hand the same words back with other bookkeeping.
            let html = body.snapshot()
            guard html != lastBodyHTML else { return }
            lastBodyHTML = html
        }
        pastedAsRich = nil
        edited()
        readBodySoon()
    }

    private func edited() {
        edits += 1
        notice = nil
        scheduleAutosave()
    }

    private func scheduleAutosave() {
        guard phase == .editing, locked == nil else { return }
        // After failures the retry is measured from the attempt that failed,
        // so typing on does not push it away.
        if saveFailures > 0, autosavePending { return }
        autosave?.cancel()
        // Rust times it: the quiet time while saves work, the backoff after
        // they fail.
        let rust = Duration.seconds(mail.autosaveWait(fails: UInt32(saveFailures), quiet: false))
        var delay = autosaveDelay ?? rust
        autosaveWaiting = rust
        if saveFailures == 0 {
            // A writer who never pauses is still saved every so often.
            let cap = autosaveCap ?? .seconds(mail.autosaveCap())
            let left = max(.zero, cap - (ContinuousClock.now - lastAttempt))
            delay = min(delay, left)
        }
        autosavePending = true
        autosave = Task { [weak self] in
            try? await Task.sleep(for: delay)
            guard !Task.isCancelled, let self else { return }
            self.autosavePending = false
            await self.autosaveNow()
        }
    }

    /// Lets go of an autosave that waits. The next one may then be set again,
    /// also after a save that failed.
    private func cancelAutosave() {
        autosave?.cancel()
        autosavePending = false
    }

    /// The message did not go, or could not be kept: it is the writer's again,
    /// and what no save holds is saved in a while.
    private func backToEditing() {
        phase = .editing
        if edits > savedEdits, !stopped { scheduleAutosave() }
    }

    /// The autosave's look at the message: Rust says whether it may save now.
    func autosaveNow() async {
        let state = AutosaveState(
            enabled: autosaveOn, locked: locked != nil, handed: phase == .handed,
            closing: phase == .closing, prompting: question != nil || closeAsked != nil,
            sendQueued: sendQueued, holding: false, busy: phase == .sending || phase == .closing,
            dirty: hasUnsavedEdits, blank: isBlank, secret: encrypt)
        // Rust knows what the writer meant for the message, which Encrypt
        // being off for the moment does not say.
        let allowed: Bool
        if let autosaveJudge {
            allowed = await autosaveJudge(state)
        } else {
            allowed = (try? await mail.autosaveAllowed(draft: draftData(), state: state)) ?? false
        }
        guard !stopped, allowed else { return }
        await save()
    }

    /// The writer saved the draft by hand: it saves now, whatever the
    /// autosave setting says, and the line says where it is kept.
    public func saveDraft() async {
        guard phase == .editing, locked == nil else { return }
        cancelAutosave()
        // Saving by hand saves a message that was not touched too, such as a
        // forward: the writer asked for a draft, and one must exist.
        if edits == savedEdits, !isBlank { edits += 1 }
        await save()
        guard !stopped, savedEdits >= edits else { return }
        keptByHand = true
        // The message leaving Send Later is the news, not the save.
        guard unscheduled == nil else { return }
        notice = encrypt ? tr("Draft saved, encrypted to your own key") : tr("Draft saved")
        keptLine = try? await mail.draftKeptLine(draft: draftData())
    }

    /// Saves what the writer has now, once any save running is over.
    /// Saves of one composer never overlap.
    public func save() async {
        let before = chain
        let run = Task { [weak self] in
            await before?.value
            await self?.saveOnce()
        }
        chain = run
        await run.value
    }

    private func saveOnce() async {
        guard locked == nil, phase == .editing || phase == .closing, edits > savedEdits else { return }
        lastAttempt = .now
        let seen = edits
        do {
            let saved: SavedDraftData
            if let saver {
                saved = try await saver(draftData())
            } else {
                saved = try await mail.save(draft: draftData())
            }
            savedDraftId = saved.draftId
            savedEdits = max(savedEdits, seen)
            saveFailures = 0
            closeFailed = false
            unscheduled = saved.unscheduled
            if unscheduled != nil { sendAt = nil }
            notice = unscheduled
        } catch {
            saveFailures += 1
            notice = Self.words(error)
            // A save that failed tries again after the backoff.
            if !stopped, phase == .editing { scheduleAutosave() }
        }
    }

    /// Asks for the body made over, and asks again when the writer typed
    /// while the answer was on its way: it holds the words as they were, and
    /// showing it would lose the new ones. Nothing once the message takes no
    /// more changes.
    private func madeOver(_ ask: (DraftData) async throws -> DraftData?) async throws -> DraftData? {
        while true {
            let seen = edits
            let made = try await ask(draftData())
            guard !stopped, takesEdits else { return nil }
            if edits == seen { return made }
        }
    }

    public func changeFrom(_ identity: Identity) async {
        guard takesEdits, identity.email != from || identity.account != account else { return }
        movesOfFrom += 1
        defer { movesOfFrom -= 1 }
        do {
            let changed = try await madeOver { draft in
                if let identityChanger { return try await identityChanger(draft, identity) }
                return try await mail.changeFrom(
                    draft: draft, account: identity.account, from: identity.email)
            }
            guard let changed else { return }
            account = changed.account
            from = changed.from
            // Rust's answer is the body, with the other signature in it.
            show(changed)
            edited()
            await readFromRow()
            await readSpelling()
            recipientsChanged()
        } catch {
            waitFailed = true
            guard !stopped else { return }
            notice = Self.words(error)
        }
    }

    /// The identity the message goes out from, found among those it may. An
    /// address with a suffix, or a masked one, is found by its base.
    public var currentIdentity: Identity? {
        let base = fromRow?.base
        func same(_ a: String, _ b: String?) -> Bool { b.map { a.caseInsensitiveCompare($0) == .orderedSame } ?? false }
        return identities.first { $0.account == account && (same($0.email, from) || same($0.email, base)) }
    }

    /// Shows a draft Rust sent back as the body: its styled lines, or its
    /// Markdown source.
    private func show(_ draft: DraftData) {
        if draft.format == .markdown {
            body.load(markdown: draft.markdown)
        } else {
            body.load(bodyLines(html: draft.html))
        }
        format = draft.format
        lastBodyHTML = body.snapshot()
        lookForQuote()
        fetchWebPictures()
    }

    // MARK: Markdown

    /// Writes the message the other way: its styles as source, or its
    /// source as styles. The words stay.
    public func switchFormat(to wanted: WritingFormat) async {
        guard takesEdits, wanted != format else { return }
        do {
            guard let changed = try await rewritten(as: wanted) else { return }
            show(changed)
            markdownBarShown = false
            previewing = false
            pastedAsRich = nil
            edited()
            notice = wanted == .markdown ? tr("Editing as Markdown") : tr("Markdown formatted")
        } catch {
            guard !stopped else { return }
            notice = Self.words(error)
        }
    }

    /// The message written as `wanted`, with every word typed meanwhile.
    private func rewritten(as wanted: WritingFormat) async throws -> DraftData? {
        try await madeOver { draft in
            if let formatChanger { return try await formatChanger(draft, wanted) }
            return try await mail.switchFormat(draft: draft, to: wanted)
        }
    }

    /// Turn Markdown into Formatting: in Markdown source, the styles it
    /// names; in a styled body, the Markdown typed in its plain lines.
    public func formatMarkdown() async {
        guard takesEdits else { return }
        if format == .markdown { return await switchFormat(to: .rich) }
        do {
            guard let changed = try await rewritten(as: .rich), format == .rich else { return }
            show(changed)
            markdownBarShown = false
            edited()
            notice = tr("Markdown formatted")
        } catch {
            guard !stopped else { return }
            notice = Self.words(error)
        }
    }

    /// The bar's Format: styles the Markdown where it stands, and says
    /// nothing is there when there is nothing.
    public func formatTyped() async {
        guard takesEdits, format == .rich else { return }
        markdownBarShown = false
        do {
            let found = try await madeOver { draft in
                if let markdownStyler { return try await markdownStyler(draft) }
                return try await mail.formatStrayMarkdown(draft: draft)
            }
            guard let found, format == .rich else { return }
            show(found)
            edited()
        } catch {
            guard !stopped else { return }
            notice = Self.words(error)
        }
    }

    /// The bar's close: it stays closed for this message.
    public func dismissMarkdownBar() {
        barDismissed = true
        markdownBarShown = false
    }

    /// Looks for a quote and for typed Markdown in the body once the writer
    /// rests, rather than reading it on every key.
    private func readBodySoon() {
        markdownCheck?.cancel()
        let pause = markdownPause
        markdownCheck = Task { [weak self] in
            try? await Task.sleep(for: pause)
            guard !Task.isCancelled, let self, !self.stopped else { return }
            self.lookForQuote()
            guard self.format == .rich, !self.barDismissed else { return }
            self.markdownBarShown = self.mail.markdownLeft(html: self.body.html())
        }
    }

    /// Text pasted into a styled body: Markdown arrives as styled lines and
    /// the writer may take it back as the words. False leaves the paste to
    /// the text view.
    func pasted(text: String, types: [String]) -> Bool {
        guard bodyTakesEdits, format == .rich,
            let html = mail.pasteAsRich(text: text, mimeTypes: types)
        else { return false }
        var lines = bodyLines(html: html)
        // A heading, a list or code starts on a line of its own.
        if let first = lines.first, first.kind != .paragraph, !body.atStartOfLine {
            lines.insert(BodyLine(kind: .paragraph, quote: 0, spans: []), at: 0)
        }
        let range = body.insert(lines: lines)
        pastedAsRich = PastedMarkdown(text: text, range: range, shown: body.substring(range))
        notice = tr("Pasted as rich text")
        return true
    }

    /// Paste as Plain Text: the pasted lines go, and the words the writer
    /// pasted take their place. Nothing changes when the lines were edited.
    public func pasteAsPlainText() {
        guard bodyTakesEdits else { return }
        guard let pasted = pastedAsRich, body.substring(pasted.range) == pasted.shown else {
            pastedAsRich = nil
            return
        }
        pastedAsRich = nil
        body.select(pasted.range)
        body.insertText(pasted.text)
        notice = nil
    }

    /// Shows the preview instead of the body, or the body again.
    public func setPreviewing(_ on: Bool, dark: Bool) {
        previewing = on
        if on { previewPage = mail.previewPage(draft: draftData(), dark: dark) }
    }

    // MARK: Styles

    /// Whether every character of the selection has `style`, or the cursor
    /// would type with it.
    public func isActive(_ style: TextStyle) -> Bool {
        _ = bodyState
        return body.isActive(style)
    }

    public func toggle(_ style: TextStyle) {
        guard bodyTakesEdits else { return }
        body.toggle(style)
        bodyState += 1
    }

    /// Links the selection to `url`, or takes the link off for none.
    public func setLink(_ url: URL?) {
        guard bodyTakesEdits else { return }
        body.setLink(url)
    }

    /// The face, size and colors where the selection starts.
    public var looks: BodyText.Looks {
        _ = bodyState
        return body.looks
    }

    /// Sets the font of the selection, or none for the mail's own.
    public func setFace(_ face: BodyFont?) {
        guard bodyTakesEdits else { return }
        body.setLooks { $0.face = face }
        bodyState += 1
    }

    /// Sets the size of the selection in points, or none for the default.
    public func setSize(_ points: UInt8?) {
        guard bodyTakesEdits else { return }
        body.setLooks { $0.points = points }
        bodyState += 1
    }

    /// Colors the selection's words, or takes the color off for none.
    public func setColor(_ hex: String?) {
        guard bodyTakesEdits else { return }
        body.setLooks { $0.color = hex }
        bodyState += 1
    }

    /// Highlights the selection, or takes the highlight off for none.
    public func setHighlight(_ hex: String?) {
        guard bodyTakesEdits else { return }
        body.setLooks { $0.highlight = hex }
        bodyState += 1
    }

    /// How the lines the selection touches sit across the width.
    public var alignment: BodyAlign {
        _ = bodyState
        return body.alignment
    }

    public func align(_ align: BodyAlign) {
        guard bodyTakesEdits else { return }
        body.align(align)
        bodyState += 1
    }

    /// The selected words, which Add Link starts its Text field with.
    public var selectedWords: String {
        _ = bodyState
        return body.substring(body.selection)
    }

    /// Add Link: links the selection, or the cursor's place, to the address
    /// typed, showing `words`. Rust fills in a missing scheme and gives the
    /// words when there are none. False when there is no address.
    @discardableResult
    public func addLink(words: String, address: String) -> Bool {
        guard bodyTakesEdits, let made = newBodyLink(words: words, address: address),
            let url = URL(string: made.address)
        else { return false }
        body.link(url, words: made.words)
        return true
    }

    /// The link on the selection, if all of it has one.
    public var selectedLink: URL? {
        _ = bodyState
        return body.selectedLink
    }

    /// Starts or ends a list on the lines the selection touches.
    public func toggle(list: ListStyle) {
        guard bodyTakesEdits else { return }
        body.toggle(list: list)
    }

    /// Makes the lines the selection touches a paragraph, a heading or code.
    public func setStyle(_ kind: BodyKind) {
        guard bodyTakesEdits else { return }
        body.setKind(kind)
    }

    /// Moves the selected lines deeper into a quote, or out of one.
    public func quote(by delta: Int) {
        guard bodyTakesEdits else { return }
        body.quote(by: delta)
    }

    /// Takes every style off the selection, or off the whole body.
    public func clearFormatting() {
        guard bodyTakesEdits else { return }
        body.clearFormatting()
    }

    // MARK: Files

    /// Asks the host for files and attaches them.
    public func attachFromPanel() async {
        await attach(chooseFiles())
    }

    /// Asks the host for pictures and puts them in the body.
    public func insertPicturesFromPanel() async {
        await attach(choosePictures(), inline: true)
    }

    /// A file on its way into the message.
    public struct ReadingFile: Identifiable, Equatable, Sendable {
        public let id: Int
        public let name: String
    }

    /// Reads the files and adds them to the message. With `inline`, a
    /// picture goes into the body where the cursor is and any other file
    /// attaches. Every file counts as being read from the start, so a send
    /// waits for the last one and not only for the one under way.
    public func attach(_ urls: [URL], inline: Bool = false) async {
        guard takesEdits else { return }
        let files = urls.filter(\.isFileURL).map { url in
            lastReading += 1
            return (url, ReadingFile(id: lastReading, name: url.lastPathComponent))
        }
        reading += files.map(\.1)
        var unread: [String] = []
        for (url, file) in files {
            let read: Result<Data, Error>
            do {
                read = .success(try await fileReader(url))
            } catch {
                read = .failure(error)
            }
            guard !stopped else { return }
            switch read {
            case .success(let data):
                if !(inline && put(picture: data, named: file.name)) {
                    attachments.append(
                        // No type: the core guesses it from the name.
                        AttachmentFile(filename: file.name, mimeType: "", data: data, contentId: nil))
                    edited()
                }
            case .failure(let error):
                waitFailed = true
                unread.append(
                    fill(
                        tr("Could not read {file}: {reason}"),
                        ["file": file.name, "reason": error.localizedDescription]))
            }
            reading.removeAll { $0.id == file.id }
            // A file read after it clears the line, as any edit does.
            if !unread.isEmpty { notice = unread.joined(separator: "\n") }
        }
    }

    /// A picture on the pasteboard goes into the body as a picture of its
    /// own, called "Pasted image".
    public func pasted(image data: Data) -> Bool {
        guard bodyTakesEdits else { return false }
        return put(picture: data, named: "Pasted image.png")
    }

    /// Puts a picture in the body and in the files the message carries,
    /// under a content id Rust makes. False when the file is no picture.
    @discardableResult
    private func put(picture data: Data, named name: String) -> Bool {
        guard takesEdits, let made = mail.inlinePicture(filename: name, data: data),
            let image = NSImage(data: data)
        else { return false }
        let source = "cid:\(made.cid)"
        attachments.append(
            AttachmentFile(
                filename: made.filename, mimeType: made.mimeType, data: data, contentId: made.cid))
        if format == .markdown {
            body.insertText("![\(made.alt)](\(source))")
        } else {
            body.insert(picture: source, alt: made.alt, image: image)
        }
        edited()
        return true
    }

    /// Asks for the pictures the body names by an address, which are the
    /// writer's own lines' and a signature's, and draws each when it comes.
    /// One that does not come stays as its alt text.
    func fetchWebPictures() {
        guard format == .rich else { return }
        let wanted = Set(
            body.lines().filter { $0.quote == 0 }.flatMap(\.spans).compactMap(\.image)
                .filter { $0.hasPrefix("http") && body.images[$0] == nil })
        for source in wanted {
            Task { [weak self] in
                guard let self else { return }
                let data: Data?
                if let fetch = self.webFetcher {
                    data = await fetch(source)
                } else {
                    data = try? await self.mail.webPicture(src: source, inQuote: false)
                }
                guard !self.stopped, self.format == .rich, let data, let image = NSImage(data: data)
                else { return }
                self.body.images[source] = image
                self.body.showPictures()
            }
        }
    }

    /// Shows a scratch copy in Quick Look and calls `closed` once its panel
    /// closes. The host sets it.
    public var quickLook: (URL, @escaping @MainActor () -> Void) -> Void = { _, _ in }

    /// Opens the file at `index` in Quick Look, from the bytes the draft
    /// carries, so what shows is what goes out even when the file on disk
    /// changed since. Rust writes the copy and deletes it after.
    public func previewAttachment(at index: Int) async {
        guard attachments.indices.contains(index) else { return }
        let (file, composer, mail) = (attachments[index], base.composer, mail)
        guard let shown = try? await mail.previewDraftFile(composer: composer, file: file), !stopped else {
            return
        }
        switch shown {
        case .file(let path):
            // A draft's file may have come by mail, as a forwarded
            // message's does, so the copy is marked as one, as a
            // conversation's are: Open With then asks before running it.
            let copy = URL(fileURLWithPath: path)
            guard Conversation.mayQuickLook(copy) else {
                try? await mail.forgetDraftPreview(composer: composer, path: path)
                notice = fill(tr("Could not open {file}"), ["file": copy.lastPathComponent])
                return
            }
            quickLook(copy) {
                Task { try? await mail.forgetDraftPreview(composer: composer, path: path) }
            }
        case .failed(let line):
            notice = line
        case .message:
            break
        }
    }

    public func removeAttachment(at index: Int) {
        guard takesEdits, attachments.indices.contains(index) else { return }
        let removed = attachments.remove(at: index)
        // A picture whose file is gone has nothing to show.
        if let id = removed.contentId { body.remove(picture: "cid:\(id)") }
        edited()
    }

    // MARK: Send and close

    /// Checks the message and hands it to sending. A problem stays in the
    /// window; a message the core took closes it.
    public func send(when: SendWhenData = .now, answer: SendAnswer? = nil) async {
        guard phase == .editing, locked == nil, !sendQueued else { return }
        guard await readyToGo() else { return }
        cancelAutosave()
        for fields in [to, cc, bcc] { fields.commit() }
        phase = .sending
        question = nil
        do {
            let data = draftData()
            let found = try await mail.check(draft: data)
            guard !stopped else { return }
            if !found.isEmpty {
                problems = found
                backToEditing()
                return
            }
            let outcome: SendOutcome
            if let sender {
                outcome = try await sender(data, when, answer)
            } else {
                outcome = try await mail.send(draft: data, when: when, answer: answer)
            }
            guard !stopped else { return }
            switch outcome {
            case .refused(let found):
                problems = found
                backToEditing()
            case .ask(let asked):
                problems = []
                question = asked
                askedWhen = when
                backToEditing()
            case .handed:
                problems = []
                phase = .handed
                closeWindow()
            }
        } catch {
            guard !stopped else { return }
            problems = [Self.words(error)]
            backToEditing()
        }
    }

    /// Waits for what the message still lacks: files being read, and the
    /// address the writer asked for, since until that is made it would go
    /// out from the one they are hiding. A suffix typed and not committed
    /// is committed. False when one of them failed, or the window went or
    /// asks something else by then: the message stays with the writer.
    private func readyToGo() async -> Bool {
        guard waits || suffixWaits else { return true }
        sendQueued = true
        waitFailed = false
        defer { sendQueued = false }
        repeat {
            guard await Self.wait(while: { [self] in waits && !stopped }) else { return false }
            if !stopped, !waitFailed { await commitSuffix() }
        } while waits && !stopped
        return !stopped && !waitFailed && phase == .editing && closeAsked == nil
    }

    private var waits: Bool { !reading.isEmpty || movingAddress || movesOfFrom > 0 }

    /// The writer answered the gate's question with the button that lets
    /// the message go.
    public func goAnyway() async {
        guard let asked = question else { return }
        let answer: SendAnswer = asked.kind == .readable ? .sendReadable : .sendAnyway
        await send(when: askedWhen, answer: answer)
    }

    /// The writer answered with the button that keeps the message here:
    /// for a missing file the file panel opens, as Add Attachment says.
    public func stayAndFix() async {
        guard let asked = question else { return }
        question = nil
        // No autosave runs while the question is open, and one that came
        // due then set no other.
        if edits > savedEdits, !stopped { scheduleAutosave() }
        if asked.kind == .missingFile { await attachFromPanel() }
    }

    /// The sheet's Schedule: sends the message at `date`.
    public func schedule(at date: Date) async {
        choosingTime = false
        await send(when: .at(millis: Int64(date.timeIntervalSince1970 * 1000)))
    }

    /// Whether leaving the message would lose nothing: nothing is in it, or
    /// it is as it was opened. A message that came back from Undo has no
    /// saved copy, so only an empty one counts.
    /// Nothing is written: no address, subject, file or word.
    private var isBlank: Bool {
        to.isEmpty && cc.isEmpty && bcc.isEmpty && subject.isBlank && attachments.isEmpty
            && body.string.isBlank
    }

    private var holdsNothing: Bool {
        let empty = isBlank
        // A draft the writer saved by hand is kept, as written.
        if keptByHand { return empty }
        // A draft the composer opened on was written over by its saves, so
        // leaving it as it opened still has to keep what they hold.
        if base.draftId != nil, savedDraftId != nil { return empty }
        if empty { return true }
        if cameBack { return false }
        if edits == 0 { return true }
        let now = Opening(
            from: from, to: to.texts.joined(separator: ", "), cc: cc.texts.joined(separator: ", "),
            bcc: bcc.texts.joined(separator: ", "), subject: subject,
            html: body.snapshot(), attachments: attachments)
        return now == opening
    }

    /// The lines a message opens with. A reply or forward that has just been
    /// made starts on two empty lines, the first for the cursor: the HTML
    /// Rust writes keeps no blank line at the top, so the quote, or the
    /// signature above it, would be the first thing in the window.
    static func startingLines(of draft: DraftData) -> [BodyLine] {
        let lines = bodyLines(html: draft.html)
        guard draft.replyTo != nil, draft.draftId == nil, let first = lines.first,
            first.spans.contains(where: {
                $0.image != nil || !$0.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            })
        else { return lines }
        let blank = BodyLine(kind: .paragraph, quote: 0, spans: [])
        return [blank, blank] + lines
    }

    /// The window is closing. Words nothing has saved ask first, in Rust's
    /// words; a message that is saved, empty or locked just closes.
    public func closeRequested() async {
        guard phase == .editing, closeAsked == nil else { return }
        if locked != nil || (reading.isEmpty && (holdsNothing || edits <= savedEdits)) {
            await close()
            return
        }
        cancelAutosave()
        let draft = draftData()
        let asked: CloseQuestionData
        do {
            if let closeAsker {
                asked = try await closeAsker(draft)
            } else {
                asked = try await mail.closeQuestion(draft: draft)
            }
        } catch {
            // With no words to ask in, closing keeps what is written.
            guard !stopped else { return }
            await close()
            return
        }
        guard !stopped, phase == .editing else { return }
        closeAsked = asked
    }

    public enum CloseAnswer: Sendable {
        case save, discard, cancel
    }

    /// The writer answered the close question.
    public func answerClose(_ answer: CloseAnswer) async {
        guard closeAsked != nil else { return }
        closeAsked = nil
        switch answer {
        case .save:
            // The draft takes along the files still being read. One that
            // cannot be read keeps the window, which names it.
            waitFailed = false
            guard await Self.wait(while: { [self] in !reading.isEmpty && !stopped }), !waitFailed else { return }
            await close()
        case .discard: await discard()
        case .cancel: scheduleAutosave()
        }
    }

    /// Closes the composer as the window closing asks: a message with
    /// words in it is saved first, an empty one goes. If the save fails the
    /// window stays, with the reason, and the words are still here.
    public func close() async {
        guard phase == .editing else { return }
        cancelAutosave()
        phase = .closing
        guard await letGo() else {
            backToEditing()
            closeFailed = true
            return
        }
        phase = .closed
        closeWindow()
    }

    /// Leaves the message where it belongs and lets the composer go: saved,
    /// or gone when nothing is in it. False when a save failed, with the
    /// words still here. The caller has set `phase` to closing.
    private func letGo() async -> Bool {
        if locked != nil {
            // The server holds the message: there is nothing here to keep.
            try? await mail.closeComposer(draft: draftData())
            return true
        }
        // An address still being typed becomes a chip now. Its field loses the
        // cursor while the message closes and would do it in the middle of
        // the save, which then would not hold everything.
        for fields in [to, cc, bcc] { fields.commit() }
        // A draft called back from the server for this window, closed as it
        // opened, goes back for its hour. Rust says when there was nothing to
        // give back, and what to tell the writer when the server would not.
        if edits == 0, savedDraftId == nil, base.draftId != nil {
            let words: String?
            if let holder {
                words = try? await holder(draftData())
            } else {
                words = try? await mail.holdUnchanged(draft: draftData())
            }
            if let words { told(words) }
        }
        if holdsNothing {
            try? await mail.discard(draft: draftData())
            savedDraftId = nil
            return true
        }
        await save()
        if edits > savedEdits { return false }
        try? await mail.closeComposer(draft: draftData())
        return true
    }

    /// Cancel Send on the banner: the message goes back to Drafts, and this
    /// window, which showed it read-only, goes.
    public func cancelLockedSend() async {
        guard let key = locked?.cancel, phase == .editing else { return }
        do {
            let done: CancelData
            if let canceller {
                done = try await canceller([key])
            } else {
                done = try await mail.cancelScheduled(keys: [key])
            }
            // A message the server could not take is in `reopen` and nowhere
            // else, so it opens even when this window has gone.
            for draft in done.reopen { reopen(draft) }
            guard !stopped else { return }
            for line in done.lines { told(line) }
            try? await mail.closeComposer(draft: draftData())
            phase = .closed
            closeWindow()
        } catch {
            guard !stopped else { return }
            notice = Self.words(error)
        }
    }

    /// The writer chose to throw the message away.
    public func discard() async {
        guard phase == .editing || phase == .closing else { return }
        cancelAutosave()
        phase = .closing
        try? await mail.discard(draft: draftData())
        savedDraftId = nil
        phase = .closed
        closeWindow()
    }

    /// Keeps what the composer holds, for the app quitting with the window
    /// open, and lets the composer go. Says whether nothing was lost: a
    /// message still being handed over is waited for, an untouched one
    /// saves nothing, and a save that fails answers false.
    public func flush() async -> Bool {
        cancelAutosave()
        guard
            await Self.wait(while: { [self] in
                phase == .sending || phase == .closing || sendQueued || !reading.isEmpty
            })
        else { return false }
        guard phase == .editing else { return true }
        // Nothing typed from here on would be in the draft.
        phase = .closing
        let kept = await letGo()
        if kept { phase = .closed } else { backToEditing() }
        return kept
    }

    /// Waits while `busy` holds. False when the waiting itself was canceled:
    /// a canceled sleep returns at once, so a loop that ignored it would
    /// spin the main actor, and the phase it waits on can change only there.
    static func wait(while busy: @MainActor () -> Bool) async -> Bool {
        while busy() {
            do {
                try await Task.sleep(for: .milliseconds(10))
            } catch {
                return false
            }
        }
        return true
    }

    static func words(_ error: Error) -> String {
        (error as? FfiError).flatMap(\.reason) ?? error.localizedDescription
    }
}

extension String {
    fileprivate var isBlank: Bool {
        allSatisfy(\.isWhitespace)
    }
}
