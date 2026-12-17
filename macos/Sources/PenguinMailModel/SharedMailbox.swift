import Foundation
import Observation
import PenguinMailFFI

/// One Add Shared Mailbox sheet: the address field, the wait while
/// Microsoft signs the person in, and the line in place of the field's
/// error. Rust does the sign-in and words every line; this holds the field
/// and the phase. Closing the sheet ends the wait, and an answer that comes
/// after that goes nowhere.
@MainActor @Observable
public final class SharedMailbox {
    public enum Phase: Equatable {
        /// The field is open for typing.
        case typing
        /// Waiting for the person to finish at Microsoft, then checking
        /// the access.
        case waiting
    }

    public private(set) var description = ""
    public var address = ""
    public private(set) var phase = Phase.typing
    /// What the sheet says under the field: the wait, the check, or why it
    /// did not go through.
    public private(set) var status: String?
    /// The page the browser was sent to.
    public private(set) var pageURL: String?

    /// Opens a page in the browser. The host sets it.
    public var openURL: (URL) -> Void = { _ in }
    /// The mailbox was added: the host closes the sheet.
    public var added: () -> Void = {}

    private var handle: SharedHandle?
    private var closed = false
    private let bridge: SharedBridge

    private init(handle: SharedHandle, bridge: SharedBridge) {
        self.handle = handle
        self.bridge = bridge
    }

    /// Opens the sheet for `owner`, or nothing when it is no Microsoft
    /// account.
    public static func open(mail: PenguinMail, owner: Int64) async -> SharedMailbox? {
        let bridge = SharedBridge()
        guard let handle = try? await mail.openSharedMailbox(owner: owner, sink: bridge) else {
            return nil
        }
        let sheet = SharedMailbox(handle: handle, bridge: bridge)
        bridge.model = sheet
        return sheet
    }

    /// Reads what the sheet says before anything is typed.
    public func load() async {
        guard let handle, let text = try? await handle.description(), !closed else { return }
        description = text
    }

    /// Whether Add Shared Mailbox can go.
    public var canAdd: Bool {
        phase == .typing && !address.trimmingCharacters(in: .whitespaces).isEmpty
    }

    /// Add Shared Mailbox: Microsoft's sign-in, then the check.
    public func add() async {
        guard let handle, phase == .typing else { return }
        phase = .waiting
        status = nil
        let answer = try? await handle.add(typed: address)
        guard !closed else { return }
        phase = .typing
        switch answer {
        case .added:
            status = nil
            added()
        case .failed(let line):
            status = line
        case .nothing, nil:
            status = nil
        }
    }

    /// Cancel under the wait: back to the field.
    public func cancelWait() {
        handle?.cancel()
    }

    /// Open Page Again.
    public func openPageAgain() {
        if let pageURL, let url = URL(string: pageURL) { openURL(url) }
    }

    func pageToOpen(_ url: String) {
        guard !closed else { return }
        pageURL = url
        if let url = URL(string: url) { openURL(url) }
    }

    func said(_ line: String) {
        // A line that comes after the run ended is older than its answer.
        guard !closed, phase == .waiting else { return }
        status = line
    }

    /// Closes the sheet: no answer is wanted, and the wait ends.
    public func close() {
        closed = true
        handle?.close()
        handle = nil
    }
}

/// Hears the core on its owner's thread and tells the model on the main
/// actor.
final class SharedBridge: SharedSink, @unchecked Sendable {
    @MainActor weak var model: SharedMailbox?

    func openUrl(url: String) {
        Task { @MainActor [weak self] in self?.model?.pageToOpen(url) }
    }

    func status(line: String) {
        Task { @MainActor [weak self] in self?.model?.said(line) }
    }
}
