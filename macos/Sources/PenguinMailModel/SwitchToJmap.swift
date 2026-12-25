import Foundation
import Observation
import PenguinMailFFI

/// One Switch to JMAP sheet: what the switch changes and keeps, the
/// password or token it asks for, and the sign-in in the browser. Rust
/// words everything and runs the switch; this holds the field and the
/// phase for the views to draw. Closing the sheet drops the core's handle,
/// and an answer that comes after that goes nowhere.
@MainActor @Observable
public final class SwitchToJmap {
    /// What the sheet is doing.
    public enum Phase: Equatable {
        /// Showing the field, with the person's choices.
        case offer
        /// Matching the mail.
        case running
        /// Waiting for the person to finish on the server's own page.
        case waitingForBrowser
    }

    /// Why the switch did not go through.
    public struct Failure: Equatable {
        public var line: String
        /// Another try may find the mail still.
        public var again: Bool
    }

    /// The account being switched, by address, for the sheet's heading.
    public let address: String
    public private(set) var offer: SwitchOffer?
    public var secret = ""
    public private(set) var phase = Phase.offer
    public private(set) var failure: Failure?
    /// The server takes a sign-in on its own page.
    public private(set) var browserAvailable = false
    /// The page the browser was sent to, for Open Page Again.
    public private(set) var pageURL: String?

    /// Opens a page in the browser. The host sets it.
    public var openURL: (URL) -> Void = { _ in }
    /// The switch went through: the window's line, with the rules it turned
    /// off. The host closes the sheet and says the line.
    public var finished: (_ line: String, _ rulesOff: UInt32) -> Void = { _, _ in }

    private var handle: SwitchHandle?
    private var closed = false
    private let bridge: SwitchBridge

    private init(handle: SwitchHandle, bridge: SwitchBridge, address: String) {
        self.handle = handle
        self.bridge = bridge
        self.address = address
    }

    /// Opens the sheet for `account`, or nothing when no look found a JMAP
    /// session for it.
    public static func open(mail: PenguinMail, account: Int64) async -> SwitchToJmap? {
        let bridge = SwitchBridge()
        guard let handle = try? await mail.openSwitch(account: account, sink: bridge) else {
            return nil
        }
        let address = (try? await mail.accounts())?.first { $0.id == account }?.email ?? ""
        let sheet = SwitchToJmap(handle: handle, bridge: bridge, address: address)
        bridge.model = sheet
        return sheet
    }

    /// Reads what the sheet says, and asks whether the server also takes a
    /// sign-in in the browser.
    public func load() async {
        guard let handle, let read = try? await handle.offer(), !closed else { return }
        offer = read
        let available = (try? await handle.browserAvailable()) ?? false
        guard !closed else { return }
        browserAvailable = available
    }

    /// Whether Switch can go: something is typed and nothing runs.
    public var canSwitch: Bool {
        !secret.isEmpty && phase == .offer
    }

    /// Switch, with what was typed.
    public func switchNow() async {
        guard let handle, canSwitch else { return }
        failure = nil
        phase = .running
        let answer = try? await handle.switchWith(secret: secret)
        guard !closed else { return }
        end(answer)
    }

    /// Sign In With Browser: the server's own page, then the switch.
    public func signInWithBrowser() async {
        guard let handle, phase == .offer else { return }
        failure = nil
        pageURL = nil
        phase = .waitingForBrowser
        let answer = try? await handle.signInWithBrowser()
        guard !closed else { return }
        end(answer)
    }

    private func end(_ answer: SwitchResult?) {
        pageURL = nil
        phase = .offer
        switch answer {
        case .switched(_, let line, let rulesOff):
            finished(line, rulesOff)
        case .failed(let line, let again):
            failure = Failure(line: line, again: again)
        case .nothing, nil:
            break
        }
    }

    /// Cancel under the wait: the sheet goes back to its field.
    public func cancelBrowser() {
        handle?.cancelBrowser()
    }

    /// Open Page Again.
    public func openPageAgain() {
        if let pageURL, let url = URL(string: pageURL) { openURL(url) }
    }

    /// The server's page, from the core: the host opens it.
    func pageToOpen(_ url: String) {
        guard !closed else { return }
        pageURL = url
        if let url = URL(string: url) { openURL(url) }
    }

    /// Closes the sheet: no answer is wanted, and a wait for the browser
    /// ends.
    public func close() {
        closed = true
        secret = ""
        handle?.close()
        handle = nil
    }
}

/// Hears the core on its owner's thread and tells the model on the main
/// actor.
final class SwitchBridge: SwitchSink, @unchecked Sendable {
    @MainActor weak var model: SwitchToJmap?

    func openUrl(url: String) {
        Task { @MainActor [weak self] in self?.model?.pageToOpen(url) }
    }
}
