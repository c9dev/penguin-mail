import Foundation
import Observation
import PenguinMailFFI

/// Importing an OpenPGP key or an S/MIME certificate from a file the person
/// picks. Swift reads the file and shows the chooser and the report; Rust
/// words them both and runs gpg or gpgsm itself, so no passphrase and no
/// keyring path ever reaches this side.
///
/// The bytes of the last file stay here while the report offers Try Again,
/// so a mistyped passphrase does not mean picking the file again. They go
/// when the report is closed without a second try and when the sheet
/// closes.
@MainActor @Observable
public final class KeyImportModel: Identifiable {
    public enum Phase {
        case idle
        case running
        case reported(ImportReportData)
    }

    public let id = UUID()
    public let kind: KeyKind
    public let picker: ImportPickerData
    public private(set) var phase = Phase.idle
    /// The report on screen. It stays up while Try Again runs, so the sheet
    /// does not leave and come back.
    public private(set) var shown: ImportReportData?
    /// The chooser is up. The view presents it and calls `pick` or `cancel`.
    public var picking = true
    public private(set) var closed = false

    /// Called after a report that says something came in or changed, so the
    /// rows that say what the keyring holds read it again.
    @ObservationIgnored public var onImported: () async -> Void = {}
    /// Asks the sheet to go away.
    @ObservationIgnored public var dismiss: () -> Void = {}

    @ObservationIgnored private let mail: PenguinMail
    @ObservationIgnored private var file: Data?
    /// How the bytes are sent; tests hold the answer here.
    @ObservationIgnored var importer: (@MainActor (KeyKind, Data) async throws -> ImportReportData)?

    /// Whether the bytes of the last file are kept for another try.
    public var holdsFile: Bool { file != nil }

    init(mail: PenguinMail, kind: KeyKind, picker: ImportPickerData) {
        self.mail = mail
        self.kind = kind
        self.picker = picker
    }

    /// Asks Rust for the chooser's words, or nothing when the core is closed.
    public static func open(mail: PenguinMail, kind: KeyKind) async -> KeyImportModel? {
        guard let picker = try? await mail.importPicker(kind: kind) else { return nil }
        return KeyImportModel(mail: mail, kind: kind, picker: picker)
    }

    /// The person picked `url`: reads it and has Rust import it.
    public func pick(_ url: URL) async {
        guard !closed, !phase.isRunning else { return }
        picking = false
        let scoped = url.startAccessingSecurityScopedResource()
        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
        let bytes: Data
        do {
            bytes = try Data(contentsOf: url)
        } catch {
            let reason = (error as NSError).localizedFailureReason ?? error.localizedDescription
            let said = try? await mail.unreadableFile(kind: kind, name: url.lastPathComponent, reason: reason)
            guard !closed, let said else { return }
            shown = said
            phase = .reported(said)
            return
        }
        await run(bytes)
    }

    /// Imports the last file again, with the bytes already read.
    public func retry() async {
        guard !closed, !phase.isRunning, let file else { return }
        await run(file)
    }

    private func run(_ bytes: Data) async {
        phase = .running
        file = bytes
        let said: ImportReportData?
        if let importer {
            said = try? await importer(kind, bytes)
        } else {
            said = try? await mail.importKeys(kind: kind, bytes: bytes)
        }
        // What came in is in the keyring whether or not the sheet is still
        // there, so the rows read it again; only the sheet's own words stop.
        if said?.changed == true { await onImported() }
        guard !closed else { return }
        guard let said else {
            file = nil
            shown = nil
            phase = .idle
            return
        }
        if !said.retry { file = nil }
        shown = said
        phase = .reported(said)
    }

    /// The person closed the report: the bytes go unless it was asked for
    /// another try, which is `retry`.
    public func dismissReport() {
        file = nil
        shown = nil
        phase = .idle
        dismiss()
    }

    /// The chooser was canceled.
    public func cancel() {
        picking = false
        close()
        dismiss()
    }

    /// Closes the sheet: the bytes go, and an answer still on its way
    /// is dropped.
    public func close() {
        closed = true
        file = nil
        shown = nil
        phase = .idle
    }
}

extension KeyImportModel.Phase {
    public var isRunning: Bool {
        if case .running = self { true } else { false }
    }
}
