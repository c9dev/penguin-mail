import Foundation
import Observation
import PenguinMailFFI

/// How Skills and Other AI Apps reach Rust. The settings window points
/// these at its handle; tests hold the answers.
struct AIOutsideBackend {
    var skills: @MainActor () async throws -> SkillsData
    var enable: @MainActor (String, Bool) async throws -> SkillsData
    var network: @MainActor (String, Bool) async throws -> SkillsData
    var openFolder: @MainActor () async throws -> String
    var outside: @MainActor () async throws -> OutsideData
    var setOutside: @MainActor (Bool) async throws -> OutsideData
}

/// Settings > AI > Skills and Other AI Apps. Every word, and whether
/// scripts can run here, is Rust's.
@MainActor @Observable
public final class AIOutsideModel {
    public private(set) var skills: SkillsData?
    public private(set) var outside: OutsideData?
    /// What a failed Open Folder said.
    public private(set) var folderProblem: String?

    @ObservationIgnored var backend: AIOutsideBackend?
    @ObservationIgnored private(set) var closed = false
    /// Shows a folder in Finder. The host sets it.
    @ObservationIgnored public var reveal: (@MainActor (URL) -> Void)?
    /// Puts text on the pasteboard. The host sets it.
    @ObservationIgnored public var copy: (@MainActor (String) -> Void)?
    /// Says a line to a screen reader. The view sets it.
    @ObservationIgnored public var announce: (@MainActor (String) -> Void)?

    public init() {}

    public func load() async {
        guard let backend, !closed else { return }
        async let readSkills = try? backend.skills()
        async let readOutside = try? backend.outside()
        let (s, o) = await (readSkills, readOutside)
        guard !closed else { return }
        if let s { skills = s }
        if let o { outside = o }
    }

    public func enable(_ id: String, _ on: Bool) async {
        guard let backend, !closed else { return }
        guard let answer = try? await backend.enable(id, on), !closed else { return }
        skills = answer
    }

    public func allowNetwork(_ id: String, _ on: Bool) async {
        guard let backend, !closed else { return }
        guard let answer = try? await backend.network(id, on), !closed else { return }
        skills = answer
    }

    /// Makes the folder when it is missing and shows it in Finder.
    public func openFolder() async {
        guard let backend, !closed else { return }
        do {
            let path = try await backend.openFolder()
            guard !closed else { return }
            folderProblem = nil
            reveal?(URL(fileURLWithPath: path, isDirectory: true))
        } catch {
            guard !closed else { return }
            folderProblem = (error as? FfiError)?.reason ?? error.localizedDescription
        }
    }

    /// The switch. It does nothing where Rust says it is not available.
    public func setOutside(_ on: Bool) async {
        guard let backend, !closed, outside?.available == true else { return }
        guard let answer = try? await backend.setOutside(on), !closed else { return }
        outside = answer
    }

    /// Whether the settings text shows: only while the switch is on and
    /// there is a text to show.
    public var showsSettings: Bool {
        guard let outside else { return false }
        return outside.on && outside.available && !outside.settingsJson.isEmpty
    }

    /// Copies the settings text and says so.
    public func copySettings() {
        guard showsSettings, let outside else { return }
        copy?(outside.settingsJson)
        announce?(outside.copiedLine)
    }

    public func close() {
        closed = true
        backend = nil
    }
}
