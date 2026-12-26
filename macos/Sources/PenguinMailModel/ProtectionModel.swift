import Foundation
import Observation
import PenguinMailFFI

/// What the Signing and Encryption group of Settings > Writing shows: the
/// two switches, the footer and the lines that say what gpg and gpgsm hold.
/// Every line means running a program, so the answer comes back late and
/// can come back again after an import or a switch; an answer older than
/// the newest question is dropped.
@MainActor @Observable
public final class ProtectionModel {
    public enum State: Equatable {
        /// Rust has not answered yet, so nothing is drawn: which rows exist
        /// is Rust's to say.
        case unknown
        /// Neither gpg nor gpgsm is on this computer, so there is no group.
        case absent
        case present(ProtectionSettingsData)
    }

    public private(set) var state = State.unknown
    @ObservationIgnored private var newest = 0
    @ObservationIgnored private var closed = false
    @ObservationIgnored private let mail: PenguinMail
    /// How the group is asked for; tests hold the answer here.
    @ObservationIgnored var asker: (@MainActor () async throws -> ProtectionSettingsData?)?

    public init(mail: PenguinMail) {
        self.mail = mail
    }

    public var data: ProtectionSettingsData? {
        if case .present(let data) = state { data } else { nil }
    }

    /// Asks Rust again. The lines already drawn stay until the answer
    /// comes, so a switch does not blank the group while gpg runs.
    public func refill() async {
        newest += 1
        let ticket = newest
        let answer: ProtectionSettingsData?
        do {
            if let asker {
                answer = try await asker()
            } else {
                answer = try await mail.protectionSettings()
            }
        } catch {
            return
        }
        guard !closed, ticket == newest else { return }
        state = answer.map(State.present) ?? .absent
    }

    /// Puts the two switches as Rust answered them into the group drawn,
    /// without asking the programs anything: what they hold does not depend
    /// on a switch.
    func apply(switches groups: [PaneGroup]) {
        guard case .present(let data) = state else { return }
        state = .present(
            ProtectionSettingsData(
                groups: groups, description: data.description, keys: data.keys,
                certificates: data.certificates))
    }

    public func close() {
        closed = true
    }
}
