import Foundation
import Observation
import PenguinMailFFI
import SwiftUI

/// The character styles the toolbar and the keyboard change.
public enum TextStyle: CaseIterable, Sendable {
    case bold, italic, underline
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

    public var to: String { didSet { if to != oldValue { edited() } } }
    public var cc: String { didSet { if cc != oldValue { edited() } } }
    public var bcc: String { didSet { if bcc != oldValue { edited() } } }
    public var subject: String { didSet { if subject != oldValue { edited() } } }
    public var body: AttributedString { didSet { bodyChanged() } }
    public var selection = AttributedTextSelection()
    /// Whether the Cc and Bcc rows show.
    public var showsCopies: Bool

    public private(set) var account: Int64
    public private(set) var from: String
    public private(set) var identities: [Identity] = []
    public private(set) var attachments: [AttachmentFile]
    /// Why the message cannot go, as the gate says.
    public private(set) var problems: [String] = []
    /// A line about the last save or file that failed.
    public private(set) var notice: String?
    /// The saved draft this composer wrote last.
    public private(set) var savedDraftId: String?

    /// Called once the window can go: after a send, a save, or a discard.
    public var closeWindow: () -> Void = {}
    /// Asks the host's file panel for files to attach.
    public var chooseFiles: () async -> [URL] = { [] }
    /// How long after the last edit the draft saves.
    var autosaveDelay = Duration.seconds(2)

    private let mail: PenguinMail
    private let base: DraftData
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
        to = draft.to.joined(separator: ", ")
        cc = draft.cc.joined(separator: ", ")
        bcc = draft.bcc.joined(separator: ", ")
        subject = draft.subject
        let text = RichTextBridge.attributed(fromHTML: draft.html)
        body = text
        attachments = draft.attachments
        showsCopies = !draft.cc.isEmpty || !draft.bcc.isEmpty
        savedDraftId = nil
        let html = RichTextBridge.html(from: text)
        lastBodyHTML = html
        opening = Opening(
            from: draft.from, to: draft.to.joined(separator: ", "),
            cc: draft.cc.joined(separator: ", "), bcc: draft.bcc.joined(separator: ", "),
            subject: draft.subject, html: html, attachments: draft.attachments)
        cameBack = unsaved
        edits = unsaved ? 1 : 0
    }

    /// Reads the addresses the message may go out from.
    public func start() async {
        identities = (try? await mail.identities()) ?? []
    }

    /// Lets go of what the model started.
    public func stop() {
        autosave?.cancel()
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
        data.to = Self.people(to)
        data.cc = Self.people(cc)
        data.bcc = Self.people(bcc)
        data.subject = subject
        data.html = RichTextBridge.html(from: body)
        data.attachments = attachments
        data.draftId = savedDraftId ?? base.draftId
        return data
    }

    /// The field as the core reads it: one string it splits into
    /// addresses itself, so a name with a comma in quotes stays whole.
    private static func people(_ field: String) -> [String] {
        let trimmed = field.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? [] : [trimmed]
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
                case .underline: attributes.underlineStyle != nil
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
            case .underline: attributes.underlineStyle = on ? .single : nil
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
                    AttachmentFile(
                        filename: url.lastPathComponent, mimeType: Self.mimeType(of: url),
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

    /// The media type a file's extension names; the core takes any.
    static func mimeType(of url: URL) -> String {
        let types = [
            "pdf": "application/pdf", "png": "image/png", "jpg": "image/jpeg", "jpeg": "image/jpeg",
            "gif": "image/gif", "heic": "image/heic", "webp": "image/webp", "svg": "image/svg+xml",
            "txt": "text/plain", "csv": "text/csv", "html": "text/html", "md": "text/markdown",
            "json": "application/json", "zip": "application/zip", "ics": "text/calendar",
            "doc": "application/msword",
            "docx": "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            "xlsx": "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            "pptx": "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            "mp3": "audio/mpeg", "m4a": "audio/mp4", "wav": "audio/wav", "mp4": "video/mp4",
            "mov": "video/quicktime",
        ]
        return types[url.pathExtension.lowercased()] ?? "application/octet-stream"
    }

    // MARK: Send and close

    /// Checks the message and hands it to sending. A problem stays in the
    /// window; a message the core took closes it.
    public func send() async {
        guard phase == .editing else { return }
        autosave?.cancel()
        phase = .sending
        do {
            let data = draftData()
            let found = try await mail.check(draft: data)
            if !found.isEmpty {
                problems = found
                phase = .editing
                return
            }
            switch try await mail.send(draft: data) {
            case .refused(let found):
                problems = found
                phase = .editing
            case .handed:
                problems = []
                phase = .handed
                closeWindow()
            }
        } catch {
            problems = [Self.words(error)]
            phase = .editing
        }
    }

    /// Whether leaving the message would lose nothing: nothing is in it, or
    /// it is as it was opened. A message that came back from Undo has no
    /// saved copy, so only an empty one counts.
    private var holdsNothing: Bool {
        let empty =
            to.isBlank && cc.isBlank && bcc.isBlank && subject.isBlank && attachments.isEmpty
            && String(body.characters).isBlank
        if empty { return true }
        if cameBack { return false }
        if edits == 0 { return true }
        let now = Opening(
            from: from, to: to, cc: cc, bcc: bcc, subject: subject,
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

    /// Saves what is unsaved now, for the app quitting with the window open.
    public func flush() async {
        autosave?.cancel()
        await save()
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
