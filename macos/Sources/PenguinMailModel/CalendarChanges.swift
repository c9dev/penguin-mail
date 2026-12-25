import Foundation
import Observation
import PenguinMailFFI

/// What Rust tells the window about changes to events: the question a change
/// asks, the Undo offer one waits under, a change the provider turned down,
/// an account that must allow more. Rust decides each and words it; this
/// keeps the question up until it is answered and hands the rest on.
@MainActor @Observable
public final class CalendarChanges {
    /// The question a change asks, while one is up.
    public private(set) var question: EventQuestionData?
    /// The Undo offer that is up.
    public private(set) var offer: CalendarUndoData?

    /// Says a line at the foot of the window.
    @ObservationIgnored public var say: (String) -> Void = { _ in }
    /// Puts an Undo toast up for the offer.
    @ObservationIgnored public var offered: (CalendarUndoData) -> Void = { _ in }
    /// Takes the toast of an offer that ended down.
    @ObservationIgnored public var ended: (CalendarUndoData) -> Void = { _ in }
    /// Asks the person to allow what an account lacks.
    @ObservationIgnored public var needsPermission: (PermissionAskData) -> Void = { _ in }
    /// A change the provider turned down, with its event while the copy
    /// holds it.
    @ObservationIgnored public var turnedDown: (String, EventSpotData?) -> Void = { _, _ in }
    /// The calendar API is switched off in the person's own project.
    @ObservationIgnored public var apiOff: (ApiOffData) -> Void = { _ in }

    @ObservationIgnored let mail: PenguinMail
    @ObservationIgnored private var bridge: CalendarChangesBridge?
    @ObservationIgnored private var closed = false

    public init(mail: PenguinMail) {
        self.mail = mail
    }

    /// Starts hearing Rust.
    public func start() {
        closed = false
        guard bridge == nil else { return }
        let bridge = CalendarChangesBridge(self)
        self.bridge = bridge
        mail.onCalendar(listener: bridge)
    }

    /// The window closed: no question stays up and no late answer lands.
    public func stop() {
        closed = true
        question = nil
        offer = nil
    }

    // MARK: What Rust says

    func heard(question: EventQuestionData) {
        guard !closed else { return }
        self.question = question
    }

    func heard(offer: CalendarUndoData) {
        guard !closed else { return }
        self.offer = offer
        offered(offer)
    }

    func heard(ended token: UInt64) {
        guard !closed, let current = offer, current.token == token else { return }
        offer = nil
        ended(current)
    }

    // MARK: What the person does

    /// A button of the question, with the occurrence picked and the state of
    /// the check that sends the guests an update.
    public func answer(_ response: String, scope: UInt32? = nil, send: Bool = true) async {
        guard let asked = question else { return }
        question = nil
        try? await mail.answerEventQuestion(token: asked.token, response: response, scope: scope, send: send)
    }

    /// Escape, or the alert closing: Rust's own close response.
    public func cancelQuestion() async {
        guard let asked = question else { return }
        await answer(asked.closeResponse)
    }

    /// Undo on the offer `token`, or the one that is up.
    public func undo(_ token: UInt64? = nil) async {
        try? await mail.undoCalendar(token: token ?? offer?.token)
    }

    /// Whether Edit > Undo has a calendar change to take back.
    public var canUndo: Bool { offer != nil }
}

/// Rust's listener for the calendar's changes, handing each to the model on
/// the main actor.
final class CalendarChangesBridge: CalendarListener, @unchecked Sendable {
    @MainActor weak var model: CalendarChanges?

    @MainActor init(_ model: CalendarChanges) {
        self.model = model
    }

    func ask(question: EventQuestionData) {
        Task { @MainActor [weak self] in self?.model?.heard(question: question) }
    }

    func undoOffered(undo: CalendarUndoData) {
        Task { @MainActor [weak self] in self?.model?.heard(offer: undo) }
    }

    func undoEnded(token: UInt64) {
        Task { @MainActor [weak self] in self?.model?.heard(ended: token) }
    }

    func toast(line: String) {
        Task { @MainActor [weak self] in self?.model?.say(line) }
    }

    func needsPermission(ask: PermissionAskData) {
        Task { @MainActor [weak self] in self?.model?.needsPermission(ask) }
    }

    func turnedDown(line: String, spot: EventSpotData?) {
        Task { @MainActor [weak self] in self?.model?.turnedDown(line, spot) }
    }

    func apiOff(off: ApiOffData) {
        Task { @MainActor [weak self] in self?.model?.apiOff(off) }
    }
}
