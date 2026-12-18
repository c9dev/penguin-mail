import Foundation
import Observation
import PenguinMailFFI

/// A sheet that asks for a label or folder's name: to make one, or to
/// rename one. Rust words it and keeps what it refuses; a failure stays on
/// the sheet so the person can fix the name.
@MainActor @Observable
public final class FolderForm: Identifiable {
    public enum Kind: Equatable {
        case create
        case rename(id: String)
    }

    public let id = UUID()
    public let account: Int64
    public let kind: Kind
    public let data: NameFormData
    public var text: String
    /// What Rust or the server said against the name.
    public fileprivate(set) var failure: String?
    public fileprivate(set) var working = false

    init(account: Int64, kind: Kind, data: NameFormData) {
        self.account = account
        self.kind = kind
        self.data = data
        text = data.start
    }
}

/// The question before a label or folder is deleted.
@MainActor @Observable
public final class FolderDeletion: Identifiable {
    public let id = UUID()
    public let account: Int64
    public let label: String
    public let question: QuestionData
    public fileprivate(set) var failure: String?

    init(account: Int64, label: String, question: QuestionData) {
        self.account = account
        self.label = label
        self.question = question
    }
}

/// Making, renaming, coloring, moving and deleting an account's labels or
/// folders. Rust words every sheet and decides what it refuses; this holds
/// the sheets. A sheet closed, or a window closed, while Rust is answering
/// takes the answer for nothing, though a change the server has stays.
@MainActor @Observable
public final class Organize {
    public private(set) var form: FolderForm?
    public private(set) var deleting: FolderDeletion?

    @ObservationIgnored private let mail: PenguinMail
    @ObservationIgnored private var handles: [Int64: OrganizeHandle] = [:]
    @ObservationIgnored private var closed = false

    /// Says a line at the bottom of the window.
    @ObservationIgnored public var say: (String) -> Void = { _ in }
    /// Reads the sidebar again after a change to the labels.
    @ObservationIgnored public var changed: () -> Void = {}

    public init(mail: PenguinMail) {
        self.mail = mail
    }

    private func handle(_ account: Int64) async -> OrganizeHandle? {
        if let known = handles[account] { return known }
        guard let opened = try? await mail.openOrganize(account: account) else { return nil }
        guard !closed else {
            opened.close()
            return nil
        }
        // Another call opened one while this waited: keep the first.
        if let known = handles[account] {
            opened.close()
            return known
        }
        handles[account] = opened
        return opened
    }

    /// Opens the sheet for a new one, inside `parent` when given.
    public func beginCreate(account: Int64, inside parent: String? = nil) async {
        guard let handle = await handle(account), let data = try? await handle.newForm(parent: parent) else { return }
        guard !closed else { return }
        form = FolderForm(account: account, kind: .create, data: data)
    }

    /// Opens the sheet that renames `id`.
    public func beginRename(account: Int64, id: String) async {
        guard let handle = await handle(account), let data = try? await handle.renameForm(id: id), !closed else { return }
        form = FolderForm(account: account, kind: .rename(id: id), data: data)
    }

    /// Sends the typed name. A failure stays on the sheet.
    /// How the name goes to Rust; tests put their own here to hold an answer.
    @ObservationIgnored var send: (@MainActor () async -> OrganizeAnswer?)?

    public func submit() async {
        guard let form, !form.working, let handle = handles[form.account] else { return }
        form.working = true
        form.failure = nil
        let answer: OrganizeAnswer?
        if let send {
            answer = await send()
        } else {
        switch form.kind {
        case .create: answer = try? await handle.create(name: form.text)
        case .rename(let id): answer = try? await handle.rename(id: id, name: form.text)
        }
        }
        // The sheet was closed or replaced, or the window went, meanwhile.
        guard !closed, self.form === form else { return }
        form.working = false
        switch answer {
        case .done(let line):
            self.form = nil
            if let line { say(line) }
            changed()
        case .refused(let line), .failed(let line): form.failure = line
        case .nothing, nil: self.form = nil
        }
    }

    public func cancelForm() {
        form = nil
    }

    /// Opens the question before `id` is deleted.
    public func beginDelete(account: Int64, id: String, label: String) async {
        guard let handle = await handle(account), let question = try? await handle.deleteQuestion(id: id) else { return }
        guard !closed else { return }
        deleting = FolderDeletion(account: account, label: label, question: question)
        pendingDelete = id
    }

    @ObservationIgnored private var pendingDelete: String?

    /// The person's answer to the delete question.
    public func answerDelete(_ yes: Bool) async {
        guard let asked = deleting, let id = pendingDelete else { return }
        deleting = nil
        pendingDelete = nil
        guard yes, let handle = handles[asked.account] else { return }
        let answer = try? await handle.delete(id: id)
        guard !closed else { return }
        switch answer {
        case .done(let line)?:
            if let line { say(line) }
            changed()
        case .refused(let line)?, .failed(let line)?: say(line)
        default: break
        }
    }

    /// Gives the label color `index` of its account's palette.
    public func color(account: Int64, id: String, index: UInt32) async {
        guard let handle = await handle(account), let answer = try? await handle.color(id: id, index: index) else { return }
        guard !closed else { return }
        report(answer)
    }

    /// Moves the label a place up or down among its siblings.
    public func step(account: Int64, id: String, up: Bool) async {
        guard let handle = await handle(account), let answer = try? await handle.step(id: id, up: up) else { return }
        guard !closed else { return }
        report(answer)
    }

    /// Drops label `id` inside label `on`; Rust says what it refuses.
    public func drop(account: Int64, id: String, on target: String) async {
        guard let handle = await handle(account), let answer = try? await handle.dropOn(id: id, on: target, zone: .inside) else { return }
        guard !closed else { return }
        report(answer)
    }

    private func report(_ answer: OrganizeAnswer) {
        switch answer {
        case .done(let line):
            if let line { say(line) }
            changed()
        case .refused(let line), .failed(let line): say(line)
        case .nothing: break
        }
    }

    /// Lets go of every sheet: an answer still on its way changes nothing.
    public func close() {
        closed = true
        form = nil
        deleting = nil
        for handle in handles.values { handle.close() }
        handles = [:]
    }

    public func reopen() {
        closed = false
    }
}
