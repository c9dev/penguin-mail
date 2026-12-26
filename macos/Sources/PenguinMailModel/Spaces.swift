import Foundation
import Observation
import PenguinMailFFI

/// The switch between Mail and the Calendar: which toggles Rust offers,
/// what each counts and says, and the space on screen. Rust decides all of
/// it; this keeps the answer and asks again when the engine says it may
/// have changed.
@MainActor @Observable
public final class Spaces {
    /// What the switch shows, once Rust has answered.
    public private(set) var data: SpaceSwitchData?
    /// The space on screen.
    public var shown: SpaceKind { data?.shown ?? .mail }
    /// Whether the switch is there at all.
    public var visible: Bool { data?.visible ?? false }
    public var toggles: [SpaceToggleData] { data?.toggles ?? [] }
    /// How many times the switch was asked for, which a test reads to know
    /// an event made the window look again.
    public private(set) var reads = 0

    private let mail: PenguinMail
    @ObservationIgnored private var ticket = 0
    /// Times a switch, when the person turned that on.
    @ObservationIgnored public let trace = SwitchTrace()

    public init(mail: PenguinMail) {
        self.mail = mail
    }

    /// Asks Rust how the switch reads now. Only the newest answer counts: a
    /// slow read that comes back after a newer one does not undo it.
    public func refresh() async {
        reads += 1
        ticket += 1
        let mine = ticket
        guard let answer = try? await mail.spaces(), mine == ticket else { return }
        data = answer
    }

    /// Shows `kind`, and remembers it. Rust refuses a space the accounts
    /// leave nothing to show in; the switch then stays as it was.
    public func show(_ kind: SpaceKind) async {
        if kind != shown { trace.begin(from: "\(shown)", to: "\(kind)") }
        ticket += 1
        let mine = ticket
        guard let answer = try? await mail.showSpace(space: kind), mine == ticket else { return }
        trace.note("Rust answered")
        data = answer
    }
}
