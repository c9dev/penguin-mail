import Foundation
import Observation
import PenguinMailFFI

/// The Customize Mailboxes sheet: which rows the sidebar shows, in what
/// order, and the favorites. Rust lists the rows and decides each edit;
/// this holds the sheet. An answer that comes after the sheet closed
/// changes nothing on screen, though the edit itself stands.
@MainActor @Observable
public final class Customize: Identifiable {
    public let id = UUID()
    public private(set) var data: CustomizeData?

    @ObservationIgnored private let mail: PenguinMail
    @ObservationIgnored private var closed = false
    @ObservationIgnored var change: (@MainActor (CustomizeChange) async -> CustomizeData?)?

    /// Says the sidebar should be read again.
    @ObservationIgnored public var changed: () -> Void = {}

    public init(mail: PenguinMail) {
        self.mail = mail
    }

    public func load() async {
        guard let sheet = try? await mail.customizeSidebar() else { return }
        guard !closed else { return }
        data = sheet
    }

    /// Makes `edit` and shows the sheet as it is after.
    public func make(_ edit: CustomizeChange) async {
        let answer: CustomizeData?
        if let change {
            answer = await change(edit)
        } else {
            answer = try? await mail.customize(change: edit)
        }
        guard !closed, let answer else { return }
        data = answer
        changed()
    }

    public func stop() {
        closed = true
    }
}
