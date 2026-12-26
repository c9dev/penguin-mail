import Foundation
import Observation
import PenguinMailFFI

/// What the core says of the messages it was asked to send, as the views
/// show it: an Undo offer while the delay runs, a line once it is over, and
/// a message that came back to be written again.
///
/// The core has one listener for sending, so the app makes one of these.
@MainActor @Observable
public final class SendingModel {
    /// A message waiting out the person's Undo Send delay.
    public struct Waiting: Equatable, Sendable {
        public var token: UInt64
        public var seconds: UInt32
    }

    public private(set) var waiting: Waiting?
    /// People the last message went to whom the sending account's address
    /// book lacks, offered with the line that says it went.
    public private(set) var offering: SaveOfferData?
    /// Whether the pointer is over the offer, which keeps it up.
    public var hovering = false
    /// A line to say once: the message went, or why it did not.
    public private(set) var notice: String?
    /// Where a message goes that Undo or a failure gave back, with its
    /// changes unsaved. The host sets it to open the composer window.
    public var reopen: (DraftData) -> Void = { _ in }
    /// Where a message goes that could not be sent, with Rust's reason, which
    /// its composer says in the notices line. The host sets it; unset, the
    /// message opens by `reopen` and the reason is said here only.
    public var reopenFailed: ((DraftData, String) -> Void)?
    /// Where a message the core wrote goes, as the assistant's drafts do.
    /// The host sets it to open the composer window, its changes saved.
    public var compose: (DraftData) -> Void = { _ in }

    private let mail: PenguinMail
    private var task: Task<Void, Never>?
    private var expiry: Task<Void, Never>?
    private var noticeExpiry: Task<Void, Never>?
    private var offerTimer: Task<Void, Never>?
    private var stopped = false
    /// How an offer is saved. A test holds Rust's answer here.
    @ObservationIgnored var saver: (@MainActor (SaveOfferData) async throws -> SavedData)?
    /// How long an offer stays, and how much longer after it is read, in
    /// seconds. Rust says; a test shortens them.
    @ObservationIgnored var offerSeconds: (stay: Double, after: Double)?
    /// How long a line stays up, in seconds.
    var noticeSeconds: Double = 5

    public init(mail: PenguinMail) {
        self.mail = mail
        let (events, sink) = SendBridge.make()
        mail.onSending(listener: sink)
        task = Task { [weak self] in
            for await event in events {
                guard let self else { return }
                self.apply(event)
            }
        }
    }

    public func stop() {
        stopped = true
        offerTimer?.cancel()
        offering = nil
        task?.cancel()
        expiry?.cancel()
        noticeExpiry?.cancel()
    }

    /// Calls the newest waiting message back; the core then hands it to
    /// `reopen`.
    public func undo() async {
        guard let offer = waiting else { return }
        waiting = nil
        expiry?.cancel()
        do {
            if try await mail.undoSend(token: offer.token) == false {
                say(tr("Message sent"))
            }
        } catch {
            say((error as? FfiError).flatMap(\.reason) ?? error.localizedDescription)
        }
    }

    func apply(_ event: SendEvent) {
        switch event {
        case .queued(let seconds, let token):
            waiting = Waiting(token: token, seconds: seconds)
            expiry?.cancel()
            expiry = Task { [weak self] in
                try? await Task.sleep(for: .seconds(Double(seconds)))
                guard !Task.isCancelled, let self, self.waiting?.token == token else { return }
                self.waiting = nil
            }
        case .sent(let said):
            // An older message going says nothing of a newer one's Undo,
            // which its own expiry ends.
            say(said)
        case .failed(let reason, let draft):
            say(reason)
            if let reopenFailed {
                reopenFailed(draft, reason)
            } else {
                reopen(draft)
            }
        case .undone(let draft):
            waiting = nil
            reopen(draft)
        case .toast(let text):
            say(text)
        case .offered(let said, let offer):
            show(said, offering: offer)
        case .compose(let draft):
            compose(draft)
        }
    }

    /// Says the message went and asks whether to save its new recipients.
    private func show(_ said: String, offering offer: SaveOfferData) {
        // A newer offer ends an older one the way a closed one ends.
        if let older = offering { end(older, .closed) }
        noticeExpiry?.cancel()
        notice = said
        offering = offer
        let times = mail.offerTimes()
        let seconds = offerSeconds ?? (Double(times.stay), Double(times.afterReading))
        offerTimer?.cancel()
        offerTimer = Task { [weak self] in
            try? await Task.sleep(for: .seconds(seconds.stay))
            // Someone reading it keeps it a little longer, each time.
            while !Task.isCancelled, let self, self.offering == offer {
                guard self.mail.offerWaits(hovered: self.hovering, focused: false) else {
                    self.timedOut(offer)
                    return
                }
                try? await Task.sleep(for: .seconds(seconds.after))
            }
        }
    }

    private func timedOut(_ offer: SaveOfferData) {
        guard offering == offer else { return }
        offering = nil
        notice = nil
        end(offer, .timedOut)
    }

    /// The writer pressed Save: the people become contacts and Rust says so.
    public func saveOffer() async {
        guard let offer = offering else { return }
        offering = nil
        offerTimer?.cancel()
        do {
            let saved: SavedData
            if let saver {
                saved = try await saver(offer)
            } else {
                saved = try await mail.saveOffered(offer: offer)
            }
            guard !stopped else { return }
            say(saved.line)
        } catch {
            guard !stopped else { return }
            say((error as? FfiError).flatMap(\.reason) ?? error.localizedDescription)
        }
    }

    /// The writer closed the offer: those people are not offered again.
    public func closeOffer() {
        guard let offer = offering else { return }
        offering = nil
        notice = nil
        offerTimer?.cancel()
        end(offer, .closed)
    }

    private func end(_ offer: SaveOfferData, _ how: OfferEndData) {
        Task { [mail] in try? await mail.endOffer(offer: offer, end: how) }
    }

    private func say(_ text: String) {
        notice = text
        noticeExpiry?.cancel()
        let seconds = noticeSeconds
        noticeExpiry = Task { [weak self] in
            try? await Task.sleep(for: .seconds(seconds))
            guard !Task.isCancelled else { return }
            self?.notice = nil
        }
    }
}

/// What the sending listener heard.
enum SendEvent: Sendable {
    case queued(seconds: UInt32, token: UInt64)
    case sent(String)
    case failed(String, DraftData)
    case undone(DraftData)
    case toast(String)
    case offered(String, SaveOfferData)
    case compose(DraftData)
}

/// The core's listener for sending. It is called on the owner's thread and
/// hands each event, in order, to the main actor.
final class SendBridge: SendListener {
    private let events: AsyncStream<SendEvent>.Continuation

    private init(_ events: AsyncStream<SendEvent>.Continuation) {
        self.events = events
    }

    static func make() -> (AsyncStream<SendEvent>, SendBridge) {
        let (stream, continuation) = AsyncStream.makeStream(of: SendEvent.self)
        return (stream, SendBridge(continuation))
    }

    func queued(undoSeconds: UInt32, token: UInt64) {
        events.yield(.queued(seconds: undoSeconds, token: token))
    }
    func sent(said: String) { events.yield(.sent(said)) }
    func failed(reason: String, draft: DraftData) { events.yield(.failed(reason, draft)) }
    func undone(draft: DraftData) { events.yield(.undone(draft)) }
    func toast(text: String) { events.yield(.toast(text)) }
    func offered(said: String, offer: SaveOfferData) { events.yield(.offered(said, offer)) }
    func compose(draft: DraftData) { events.yield(.compose(draft)) }
}
