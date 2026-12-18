import Foundation
import Observation
import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The character styles the toolbar and the keyboard change.
public enum TextStyle: CaseIterable, Sendable {
    case bold, italic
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

    public let to: Recipients
    public let cc: Recipients
    public let bcc: Recipients
    public var subject: String { didSet { if subject != oldValue { edited() } } }
    public var body: AttributedString { didSet { bodyChanged() } }
    public var selection = AttributedTextSelection()
    /// Whether the Bcc row shows. Cc always does, as in Mail; Bcc waits
    /// until the writer asks for it or the draft already has one.
    public var showsBcc: Bool

    public private(set) var account: Int64
    public private(set) var from: String
    public private(set) var identities: [Identity] = []
    /// What the From row shows of the address: the suffix on it, whether
    /// it takes one, and whether it is a masked address made for this
    /// message. Rust works it out from the address.
    public internal(set) var fromRow: FromRowData?
    public private(set) var attachments: [AttachmentFile]
    /// Why the message cannot go, as the gate says.
    public private(set) var problems: [String] = []
    /// A line about the last save or file that failed.
    public private(set) var notice: String?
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
    /// How long after the last edit the draft saves.
    var autosaveDelay = Duration.seconds(2)

    /// How a message goes to Rust. A test holds an answer here.
    @ObservationIgnored var sender: (@MainActor (DraftData, SendWhenData, SendAnswer?) async throws -> SendOutcome)?
    /// How the From row's suffix and masked address reach Rust. A test holds
    /// an answer here: the suffix to use, or nil for a new masked address.
    @ObservationIgnored var addressMaker: (@MainActor (DraftData, String?) async throws -> DraftData)?

    let mail: PenguinMail
    private let base: DraftData
    /// Set once the window is gone, so an answer that comes late changes
    /// nothing.
    private var stopped = false
    /// When the message the gate asked about was to go.
    private var askedWhen = SendWhenData.now
    /// How many edits the writer made, and how many of them a save holds.
    private var edits = 0
    private var savedEdits = 0
    /// What the composer opened with, so writing the same thing back
    /// leaves nothing to keep.
    private let opening: Opening
    private var lastBodyHTML: String
    private let cameBack: Bool
    private var autosave: Task<Void, Never>?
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
        let text = RichTextBridge.attributed(fromHTML: draft.html)
        body = text
        attachments = draft.attachments
        showsBcc = !draft.bcc.isEmpty
        savedDraftId = nil
        let html = RichTextBridge.html(from: text)
        lastBodyHTML = html
        opening = Opening(
            from: draft.from, to: to.texts.joined(separator: ", "),
            cc: cc.texts.joined(separator: ", "), bcc: bcc.texts.joined(separator: ", "),
            subject: draft.subject, html: html, attachments: draft.attachments)
        cameBack = unsaved
        edits = unsaved ? 1 : 0
        for fields in [to, cc, bcc] {
            fields.changed = { [weak self] in self?.edited() }
            fields.sending = { [weak self] in self?.account }
        }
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
        guard from != target, source.chips.indices.contains(index) else { return }
        let chip = source.chips[index]
        source.remove(at: index)
        if target == .bcc { showsBcc = true }
        recipients(target).add([chip])
    }

    /// Reads the addresses the message may go out from.
    public func start() async {
        laterChoices = mail.sendLaterChoices()
        let found = (try? await mail.identities()) ?? []
        guard !stopped else { return }
        identities = found
        await readFromRow()
    }

    /// Asks Rust what the From row shows of the address the message is on.
    private func readFromRow() async {
        let row = try? await mail.sender(draft: draftData())
        guard !stopped else { return }
        fromRow = row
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
        guard phase == .editing else { return }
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
            guard !stopped, phase == .editing else { return }
            from = changed.from
            body = RichTextBridge.attributed(fromHTML: changed.html)
            edited()
            await readFromRow()
        } catch {
            guard !stopped else { return }
            notice = Self.words(error)
        }
    }

    /// Lets go of what the model started.
    public func stop() {
        stopped = true
        for fields in [to, cc, bcc] { fields.stop() }
        autosave?.cancel()
        question = nil
        choosingTime = false
    }

    /// The line under the title of a message that waits for its time.
    public var scheduledLine: String? {
        base.sendAt.map { PenguinMailFFI.scheduledLine(at: $0) }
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
        data.html = RichTextBridge.html(from: body)
        data.attachments = attachments
        data.draftId = savedDraftId ?? base.draftId
        return data
    }

    // MARK: Editing

    private func bodyChanged() {
        // The editor may hand the same words back with other bookkeeping.
        let html = RichTextBridge.html(from: body)
        guard html != lastBodyHTML else { return }
        lastBodyHTML = html
        edited()
    }

    private func edited() {
        edits += 1
        notice = nil
        scheduleAutosave()
    }

    private func scheduleAutosave() {
        guard phase == .editing else { return }
        autosave?.cancel()
        let delay = autosaveDelay
        autosave = Task { [weak self] in
            try? await Task.sleep(for: delay)
            guard !Task.isCancelled, let self else { return }
            await self.save()
        }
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
        guard phase == .editing || phase == .closing, edits > savedEdits else { return }
        let seen = edits
        do {
            savedDraftId = try await mail.save(draft: draftData())
            savedEdits = max(savedEdits, seen)
            notice = nil
        } catch {
            notice = Self.words(error)
        }
    }

    public func changeFrom(_ identity: Identity) async {
        guard phase == .editing, identity.email != from || identity.account != account else { return }
        do {
            let changed = try await mail.changeFrom(
                draft: draftData(), account: identity.account, from: identity.email)
            account = changed.account
            from = changed.from
            // Rust's answer is the body, with the other signature in it.
            body = RichTextBridge.attributed(fromHTML: changed.html)
            edited()
            await readFromRow()
        } catch {
            notice = Self.words(error)
        }
    }

    // MARK: Styles

    /// Whether every character of the selection has `style`, or the cursor
    /// would type with it.
    public func isActive(_ style: TextStyle) -> Bool {
        let context = EnvironmentValues().fontResolutionContext
        var any = false
        for attributes in selection.attributes(in: body) {
            any = true
            let flags = RichTextBridge.flags(
                font: attributes.font, intent: attributes.inlinePresentationIntent, in: context)
            let on: Bool =
                switch style {
                case .bold: flags.bold
                case .italic: flags.italic
                }
            if !on { return false }
        }
        return any
    }

    public func toggle(_ style: TextStyle) {
        let on = !isActive(style)
        let context = EnvironmentValues().fontResolutionContext
        body.transformAttributes(in: &selection) { attributes in
            var flags = RichTextBridge.flags(
                font: attributes.font, intent: attributes.inlinePresentationIntent, in: context)
            switch style {
            case .bold: flags.bold = on
            case .italic: flags.italic = on
            }
            attributes.inlinePresentationIntent = nil
            attributes.font = RichTextBridge.font(bold: flags.bold, italic: flags.italic, code: flags.code)
        }
    }

    /// Links the selection to `url`, or takes the link off for none.
    public func setLink(_ url: URL?) {
        body.transformAttributes(in: &selection) { $0.link = url }
    }

    /// The link on the selection, if all of it has one.
    public var selectedLink: URL? {
        var found: URL?
        for attributes in selection.attributes(in: body) {
            guard let link = attributes.link, found == nil || found == link else { return nil }
            found = link
        }
        return found
    }

    /// Starts or ends a list on the lines the selection touches.
    public func toggle(list: ListStyle) {
        let text = String(body.characters)
        let characters = Array(text)
        let offsets: (Int, Int)
        switch selection.indices(in: body) {
        case .insertionPoint(let index):
            let at = body.characters.distance(from: body.startIndex, to: index)
            offsets = (at, at)
        case .ranges(let ranges):
            guard let first = ranges.ranges.first, let last = ranges.ranges.last else { return }
            offsets = (
                body.characters.distance(from: body.startIndex, to: first.lowerBound),
                body.characters.distance(from: body.startIndex, to: last.upperBound)
            )
        }
        // The lines, as ranges of character offsets.
        var lines: [Range<Int>] = []
        var start = 0
        for (offset, character) in characters.enumerated() where character == "\n" {
            lines.append(start..<offset)
            start = offset + 1
        }
        lines.append(start..<characters.count)
        let touched = lines.filter { $0.upperBound >= offsets.0 && ($0.lowerBound <= offsets.1) }
        guard !touched.isEmpty else { return }
        let marked = touched.map { Self.marker(in: characters, line: $0) }
        let wanted: LineKind = list == .bullets ? .bullet : .numbered
        let allWanted = marked.allSatisfy { $0?.kind == wanted }
        body.transform(updating: &selection) { text in
            for (position, line) in touched.enumerated().reversed() {
                let from = text.characters.index(text.startIndex, offsetBy: line.lowerBound)
                if let old = marked[position] {
                    let end = text.characters.index(from, offsetBy: old.length)
                    text.characters.removeSubrange(from..<end)
                }
                if !allWanted {
                    let marker = list == .bullets ? "• " : "\(position + 1). "
                    text.characters.insert(contentsOf: marker, at: from)
                }
            }
        }
    }

    /// The list marker a line starts with, after any quote marks.
    private static func marker(in characters: [Character], line: Range<Int>) -> (kind: LineKind, length: Int)? {
        var at = line.lowerBound
        while at < line.upperBound, characters[at] == ">" {
            at += 1
            if at < line.upperBound, characters[at] == " " { at += 1 }
        }
        let rest = characters[at..<line.upperBound]
        let classified = HTMLWriter.classify(rest.map { ($0, RichTextBridge.Style()) })
        guard classified.kind != .text else { return nil }
        // The marker is what classify took off the front of the line.
        let length = rest.count - classified.pieces.count
        return (classified.kind, length)
    }

    // MARK: Files

    /// Asks the host for files and attaches them.
    public func attachFromPanel() async {
        await attach(chooseFiles())
    }

    /// Reads the files and adds them to the message.
    public func attach(_ urls: [URL]) async {
        for url in urls where url.isFileURL {
            do {
                let data = try await Task.detached { try Data(contentsOf: url) }.value
                attachments.append(
                    // No type: the core guesses it from the name.
                    AttachmentFile(
                        filename: url.lastPathComponent, mimeType: "",
                        data: data, contentId: nil))
                edited()
            } catch {
                notice = fill(tr("Could not open {file}"), ["file": url.lastPathComponent])
            }
        }
    }

    public func removeAttachment(at index: Int) {
        guard attachments.indices.contains(index) else { return }
        attachments.remove(at: index)
        edited()
    }

    // MARK: Send and close

    /// Checks the message and hands it to sending. A problem stays in the
    /// window; a message the core took closes it.
    public func send(when: SendWhenData = .now, answer: SendAnswer? = nil) async {
        guard phase == .editing else { return }
        autosave?.cancel()
        for fields in [to, cc, bcc] { fields.commit() }
        phase = .sending
        question = nil
        do {
            let data = draftData()
            let found = try await mail.check(draft: data)
            guard !stopped else { return }
            if !found.isEmpty {
                problems = found
                phase = .editing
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
                phase = .editing
            case .ask(let asked):
                problems = []
                question = asked
                askedWhen = when
                phase = .editing
            case .handed:
                problems = []
                phase = .handed
                closeWindow()
            }
        } catch {
            guard !stopped else { return }
            problems = [Self.words(error)]
            phase = .editing
        }
    }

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
    private var holdsNothing: Bool {
        let empty =
            to.isEmpty && cc.isEmpty && bcc.isEmpty && subject.isBlank && attachments.isEmpty
            && String(body.characters).isBlank
        // A draft the composer opened on was written over by its saves, so
        // leaving it as it opened still has to keep what they hold.
        if base.draftId != nil, savedDraftId != nil { return empty }
        if empty { return true }
        if cameBack { return false }
        if edits == 0 { return true }
        let now = Opening(
            from: from, to: to.texts.joined(separator: ", "), cc: cc.texts.joined(separator: ", "),
            bcc: bcc.texts.joined(separator: ", "), subject: subject,
            html: RichTextBridge.html(from: body), attachments: attachments)
        return now == opening
    }

    /// Closes the composer as the window closing asks: a message with
    /// words in it is saved first, an empty one goes. If the save fails the
    /// window stays, with the reason, and the words are still here.
    public func close() async {
        guard phase == .editing else { return }
        autosave?.cancel()
        phase = .closing
        if holdsNothing {
            try? await mail.discard(draft: draftData())
            savedDraftId = nil
        } else {
            await save()
            if edits > savedEdits {
                phase = .editing
                closeFailed = true
                return
            }
            try? await mail.closeComposer(draft: draftData())
        }
        phase = .closed
        closeWindow()
    }

    /// The writer chose to throw the message away.
    public func discard() async {
        guard phase == .editing || phase == .closing else { return }
        autosave?.cancel()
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
        autosave?.cancel()
        while phase == .sending || phase == .closing {
            try? await Task.sleep(for: .milliseconds(10))
        }
        guard phase == .editing else { return true }
        if holdsNothing {
            try? await mail.discard(draft: draftData())
            savedDraftId = nil
        } else {
            await save()
            if edits > savedEdits { return false }
            try? await mail.closeComposer(draft: draftData())
        }
        phase = .closed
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
