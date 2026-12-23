import Foundation
import Observation
import PenguinMailFFI

/// One account's Rules: the list in plain words, the form that adds or
/// edits a rule, and the questions around a save. Rust words every line
/// and checks the form; this holds them. Closing it closes the core's side,
/// and an answer that comes after that goes nowhere.
@MainActor @Observable
public final class RulesModel {
    public enum Phase: Equatable {
        case loading
        case list(RulesPageData)
        case permission(heading: String, body: String)
        case problem(heading: String, line: String)
    }

    public let account: Int64
    public private(set) var phase = Phase.loading
    /// The form's sheet, while one is open.
    public var form: RuleDraft?
    /// The question before Penguin Mail's rules take a script's place.
    public private(set) var replace: (heading: String, body: String)?
    /// What the last save or delete said, in place.
    public private(set) var note: String?
    /// The server needs a permission first: the host signs in again.
    public var grant: (Int64) -> Void = { _ in }
    /// Run Rule Now or Run All Rules Now, while its sheet is open.
    public var run: RuleRun?
    /// What the last run said, and whether Undo can take it back.
    public private(set) var ran: (line: String, undo: Bool)?

    @ObservationIgnored private var handle: RulesHandle?
    @ObservationIgnored private(set) var closed = false

    /// Handles open now, which a test counts to see none is left behind.
    nonisolated(unsafe) static var live = 0

    private init(handle: RulesHandle, account: Int64) {
        self.handle = handle
        self.account = account
        Self.live += 1
    }

    /// Opens the rules of `account`, or nothing when it keeps none.
    public static func open(mail: PenguinMail, account: Int64) async -> RulesModel? {
        guard let handle = try? await mail.openRules(account: account) else { return nil }
        return RulesModel(handle: handle, account: account)
    }

    public func load() async {
        guard let handle else { return }
        let answer = try? await handle.load()
        guard !closed, let answer else { return }
        switch answer {
        case .list(let page): phase = .list(page)
        case .needsPermission(let heading, let body): phase = .permission(heading: heading, body: body)
        case .problem(let heading, let line): phase = .problem(heading: heading, line: line)
        case .nothing: break
        }
    }

    /// Opens the form for a new rule, or for the rule `id`, or for a new
    /// rule based on the message `message` names. Rust drops the answer
    /// for a form asked for before another, so a late one never replaces it.
    public func openForm(editing id: String? = nil, from message: ThreadKey? = nil) async {
        guard let handle else { return }
        let data: RuleFormData?
        if let opener {
            data = try? await opener(handle, id, message)
        } else {
            data = try? await handle.form(editing: id, from: message)
        }
        guard !closed, let data else { return }
        form = RuleDraft(data: data)
    }

    /// How a form is asked for; tests put their own here to hold an answer.
    @ObservationIgnored var opener: (@MainActor (RulesHandle, String?, ThreadKey?) async throws -> RuleFormData?)?
    @ObservationIgnored private var started = false

    /// Loads the rules once, however many views ask when they appear.
    public func loadOnce() async {
        guard !started else { return }
        started = true
        await load()
    }

    /// Saves the form. Rust checks it and says what is missing; a refusal
    /// stays in the sheet.
    public func save() async {
        guard let handle, let draft = form else { return }
        draft.problem = nil
        let answer = try? await handle.save(form: draft.input)
        guard !closed, let answer else { return }
        await finished(answer, draft: draft)
    }

    /// Replace, in the question: Penguin Mail's rules take the script's
    /// place, and the save that was refused goes again.
    public func replaceAndRetry() async {
        guard let handle else { return }
        replace = nil
        let answer = try? await handle.replaceAndRetry()
        guard !closed, let answer else { return }
        await finished(answer, draft: form)
    }

    /// Cancel, in the question: nothing changes on the server.
    public func keepScript() {
        replace = nil
    }

    public func delete(_ id: String) async {
        guard let handle else { return }
        let answer = try? await handle.delete(id: id)
        guard !closed, let answer else { return }
        await finished(answer, draft: nil)
    }

    private func finished(_ answer: RuleSaved, draft: RuleDraft?) async {
        switch answer {
        case .added(let line), .saved(let line):
            form = nil
            note = line
            await load()
        case .bothRun(let line):
            form = nil
            note = line
            await load()
        case .needsPermission(let heading, let body):
            form = nil
            phase = .permission(heading: heading, body: body)
        case .wouldReplace(let heading, let body):
            replace = (heading, body)
        case .refused(let line):
            draft?.problem = line
        case .failed(let line):
            if let draft { draft.problem = line } else { note = line }
        case .nothing:
            break
        }
    }

    // MARK: Run Rule Now

    /// Opens the run of the rule at `index` in the list, or of every rule
    /// for none, and checks the first folder.
    public func beginRun(_ index: Int?) async {
        guard case .list(let page) = phase, !page.places.isEmpty else { return }
        let title = index == nil ? (page.runAll ?? page.runOne) : page.runOne
        let state = RuleRun(title: title, rule: index.map(UInt32.init), places: page.places, heading: page.planTitle)
        run = state
        await check(state)
    }

    /// The folder changed: Rust checks it, and a check of the earlier one
    /// answers nothing.
    public func choose(place: Int, in state: RuleRun) async {
        guard state.phase != .running, state.place != place else { return }
        state.place = place
        await check(state)
    }

    private func check(_ state: RuleRun) async {
        guard let handle else { return }
        state.phase = .checking
        let answer = try? await handle.planRun(rule: state.rule, place: UInt32(state.place))
        guard !closed, run === state, let answer else { return }
        switch answer {
        case .plan(let rows, let notes, let canRun):
            state.phase = .plan(rows: rows, notes: notes, canRun: canRun)
        case .failed(let line):
            run = nil
            note = line
        case .nothing:
            break
        }
    }

    /// Run, in the sheet: the rules run over what the check found, with a
    /// progress bar, and the sheet closes on what they did.
    public func runNow(_ state: RuleRun) async {
        guard let handle, state.canRun else { return }
        state.phase = .running
        state.fraction = 0
        let watching = Task { [weak state] in
            while let state, state.phase == .running, !Task.isCancelled {
                if let fraction = try? await handle.runProgress() { state.fraction = fraction }
                try? await Task.sleep(for: .milliseconds(150))
            }
        }
        let answer = try? await handle.runNow()
        watching.cancel()
        guard !closed else { return }
        if run === state { run = nil }
        switch answer {
        case .ran(let changed, let failed)?:
            if let changed { ran = (changed, true) } else { ran = nil }
            if let failed { note = failed }
        case .failed(let line)?:
            note = line
        case .nothing?, nil:
            break
        }
    }

    /// Cancel, in the sheet: a check stops, and a run stops between batches,
    /// keeping what it did.
    public func cancelRun() async {
        guard let state = run else { return }
        if state.phase != .running { run = nil }
        try? await handle?.cancelRun()
    }

    /// Undo, beside what the last run said.
    public func undoRun() async {
        guard let handle, ran?.undo == true else { return }
        ran = nil
        let line = try? await handle.undoRun()
        guard !closed, let line = line ?? nil else { return }
        note = line
    }

    /// Sign in again, for the permission the server asked for.
    public func allow() {
        grant(account)
    }

    public func close() {
        guard !closed else { return }
        closed = true
        Self.live -= 1
        handle?.close()
        handle = nil
    }
}

/// The rule form as the sheet holds it.
@MainActor @Observable
public final class RuleDraft: Identifiable {
    public let words: RuleFormData
    public var senderMode: UInt32 {
        didSet {
            // A form based on a message starts "Sender Contains" with the
            // address and "Sender Domain" with what follows its @.
            guard let source = words.source, senderMode != oldValue else { return }
            if senderMode == 2 { from = source.domain } else if senderMode == 1 { from = source.sender }
        }
    }
    public var from: String
    public var includeSubdomains: Bool
    public var to: String
    public var subject: String
    public var hasWords: String
    public var notWords: String
    public var hasAttachment: Bool
    public var skipInbox: Bool
    public var markRead: Bool
    public var star: Bool
    public var label: String?
    public var neverSpam: Bool
    public var trash: Bool
    public var problem: String?
    /// Which of the message's recipients the rule matches, or none.
    public var recipient = 0 {
        didSet {
            guard let source = words.source else { return }
            to = recipient > 0 && recipient <= source.recipients.count ? source.recipients[recipient - 1] : ""
        }
    }
    /// Whether the rule matches on the message's subject.
    public var useSubject = false {
        didSet { subject = useSubject ? (words.source?.subject ?? "") : "" }
    }

    init(data: RuleFormData) {
        words = data
        let f = data.fields
        senderMode = f.senderMode
        from = f.from
        includeSubdomains = f.includeSubdomains
        to = f.to
        subject = f.subject
        hasWords = f.hasWords
        notWords = f.notWords
        hasAttachment = f.hasAttachment
        skipInbox = f.skipInbox
        markRead = f.markRead
        star = f.star
        label = f.label
        neverSpam = f.neverSpam
        trash = f.trash
    }

    var input: RuleFormInput {
        RuleFormInput(
            senderMode: senderMode, from: from, includeSubdomains: includeSubdomains, to: to,
            subject: subject, hasWords: hasWords, notWords: notWords,
            hasAttachment: hasAttachment, skipInbox: skipInbox, markRead: markRead, star: star,
            label: label, neverSpam: neverSpam, trash: trash)
    }
}

/// One account's Automatic Reply sheet.
@MainActor @Observable
public final class AutoReplyModel {
    public enum Phase: Equatable {
        case loading
        case form
        case elsewhere(line: String, url: String, label: String)
        case problem(heading: String, line: String)
        case permission(heading: String, body: String)
    }

    public let account: Int64
    public private(set) var phase = Phase.loading
    public private(set) var fields: AutoReplyFields?
    public var enabled = false
    public var dated = false
    public var first = Date()
    public var last = Date()
    public var subject = ""
    public var body = ""
    public var contactsOnly = false
    /// Why the last save did not go through.
    public private(set) var failure: String?
    public private(set) var saving = false
    /// The save went through: the host closes the sheet and says the line.
    public var saved: (String) -> Void = { _ in }
    public var grant: (Int64) -> Void = { _ in }

    @ObservationIgnored private var handle: AutoReplyHandle?
    @ObservationIgnored private(set) var closed = false

    private init(handle: AutoReplyHandle, account: Int64) {
        self.handle = handle
        self.account = account
    }

    public static func open(mail: PenguinMail, account: Int64) async -> AutoReplyModel? {
        guard let handle = try? await mail.openAutoReply(account: account) else { return nil }
        return AutoReplyModel(handle: handle, account: account)
    }

    public func load() async {
        guard let handle else { return }
        let answer = try? await handle.load()
        guard !closed, let answer else { return }
        switch answer {
        case .form(let f):
            fields = f
            enabled = f.enabled
            dated = f.dated
            first = Self.date(f.first)
            last = Self.date(f.last)
            subject = f.subject
            body = f.body
            contactsOnly = f.contactsOnly
            loaded = typed
            phase = .form
        case .elsewhere(let line, let url, let label): phase = .elsewhere(line: line, url: url, label: label)
        case .notSyncing(let line): phase = .problem(heading: tr("Could Not Load the Automatic Reply"), line: line)
        case .needsPermission(let heading, let body): phase = .permission(heading: heading, body: body)
        case .problem(let heading, let line): phase = .problem(heading: heading, line: line)
        case .nothing: break
        }
    }

    /// Save: Rust moves a last day that is before the first, trims the
    /// text and keeps what the sheet does not show.
    public func save() async {
        guard let handle, !saving else { return }
        saving = true
        failure = nil
        let answer = try? await handle.save(typed: typed)
        saving = false
        guard !closed, let answer else { return }
        switch answer {
        case .done(let line): saved(line)
        case .needsPermission(let line): failure = line
        case .failed(let line): failure = line
        case .nothing: break
        }
    }

    /// What the sheet holds, as Rust reads it.
    private var typed: AutoReplyInput {
        AutoReplyInput(
            enabled: enabled, dated: dated, first: Self.text(first), last: Self.text(last),
            subject: subject, body: body, contactsOnly: contactsOnly)
    }

    /// The reply as it was loaded.
    private var loaded: AutoReplyInput?

    /// Whether closing the sheet would lose something.
    public var changed: Bool { phase == .form && loaded.map { $0 != typed } ?? false }

    public func allow() {
        grant(account)
    }

    public func close() {
        closed = true
        handle?.close()
        handle = nil
    }

    /// "YYYY-MM-DD" as a day in the person's calendar, which is all Rust
    /// reads of it.
    static func date(_ text: String) -> Date {
        let f = DateFormatter()
        f.calendar = Calendar(identifier: .gregorian)
        f.locale = Locale(identifier: "en_US_POSIX")
        f.dateFormat = "yyyy-MM-dd"
        return f.date(from: text) ?? Date()
    }

    static func text(_ date: Date) -> String {
        let f = DateFormatter()
        f.calendar = Calendar(identifier: .gregorian)
        f.locale = Locale(identifier: "en_US_POSIX")
        f.dateFormat = "yyyy-MM-dd"
        return f.string(from: date)
    }
}

/// One Run Rule Now or Run All Rules Now sheet: the folder it looks in and
/// what Rust found there.
@MainActor @Observable
public final class RuleRun: Identifiable {
    public enum Phase: Equatable {
        case checking
        case plan(rows: [RunRowData], notes: [String], canRun: Bool)
        case running
    }

    public let title: String
    public let rule: UInt32?
    public let places: [String]
    /// "What Would Change".
    public let heading: String
    public internal(set) var place = 0
    public internal(set) var phase = Phase.checking
    /// How far a run has come, from 0 to 1.
    public internal(set) var fraction = 0.0

    /// The check found something to change, and nothing runs yet.
    public var canRun: Bool {
        if case .plan(_, _, true) = phase { return true }
        return false
    }

    init(title: String, rule: UInt32?, places: [String], heading: String) {
        self.title = title
        self.rule = rule
        self.places = places
        self.heading = heading
    }
}
