import PenguinMailFFI
import PenguinMailModel
import SwiftUI
import UniformTypeIdentifiers

/// One of the two lines that say what a program holds: which program, in
/// Rust's words, and what its Import button is called out loud.
struct ProtectionLine: Equatable {
    let kind: KeyKind
    let title: String
    let line: String
    let buttonName: String
}

enum ProtectionLines {
    /// A row for each program the computer has, which is the one Rust gave
    /// a line for.
    static func of(_ data: ProtectionSettingsData) -> [ProtectionLine] {
        var lines: [ProtectionLine] = []
        if let keys = data.keys {
            lines.append(
                ProtectionLine(
                    kind: .openPgp, title: tr("Your OpenPGP Keys"), line: keys,
                    buttonName: tr("Import OpenPGP Keys")))
        }
        if let certificates = data.certificates {
            lines.append(
                ProtectionLine(
                    kind: .smime, title: tr("Your S/MIME Certificates"), line: certificates,
                    buttonName: tr("Import S/MIME Certificates")))
        }
        return lines
    }
}

/// The group's Section: the programs and what they hold, with Import, then
/// Rust's two switches. Nothing is drawn with no engine on the computer.
struct ProtectionRows: View {
    let data: ProtectionSettingsData
    let importing: Bool
    let setSwitch: (String, Bool) -> Void
    let importKeys: (KeyKind) -> Void

    var body: some View {
        Section {
            ForEach(ProtectionLines.of(data), id: \.kind) { line in
                LabeledRow(title: line.title, line: line.line) {
                    Button {
                        importKeys(line.kind)
                    } label: {
                        if importing {
                            ProgressView().controlSize(.small)
                        } else {
                            Text(tr("Import…"))
                        }
                    }
                    .disabled(importing)
                    .accessibilityLabel(line.buttonName)
                }
            }
            ForEach(Array(data.groups.flatMap(\.rows).enumerated()), id: \.offset) { _, row in
                RowView(row: row, setSwitch: setSwitch, choose: { _, _ in })
            }
        } header: {
            Text(tr("Signing and Encryption"))
        } footer: {
            Text(data.description)
        }
    }
}

/// The group in the Writing pane.
struct ProtectionGroup: View {
    let model: SettingsModel

    var body: some View {
        if let data = model.protection.data {
            ProtectionRows(
                data: data,
                importing: model.keyImport?.phase.isRunning == true,
                setSwitch: { key, on in Task { await model.setProtection(key, on: on) } },
                importKeys: { kind in
                    Task { await model.importKeys(kind) { await model.protection.refill() } }
                })
        }
    }
}

/// Shows the file chooser and then the report of the import `model` holds.
struct KeyImportPresenter: ViewModifier {
    let model: SettingsModel

    private var picking: Binding<Bool> {
        Binding(
            get: { model.keyImport?.picking == true },
            // The chooser sets this to false on a pick too; what it picked
            // comes through the completion and a cancel through
            // `onCancellation`, so only the flag is put down here.
            set: { shown in if !shown { model.keyImport?.picking = false } })
    }

    private var reported: Binding<Bool> {
        Binding(
            get: { model.keyImport?.shown != nil },
            set: { shown in
                if !shown, model.keyImport?.phase.isRunning != true { model.keyImport?.dismissReport() }
            })
    }

    func body(content: Content) -> some View {
        content
            .fileImporter(
                isPresented: picking,
                allowedContentTypes: types(model.keyImport?.picker.suffixes ?? []),
                allowsMultipleSelection: false,
                onCompletion: { result in
                    // A canceled chooser does not come here; `onCancellation`
                    // does. A failure to open the chosen file does.
                    guard let sheet = model.keyImport else { return }
                    switch result {
                    case .success(let urls):
                        if let url = urls.first { Task { await sheet.pick(url) } } else { sheet.cancel() }
                    case .failure: sheet.cancel()
                    }
                },
                onCancellation: { model.keyImport?.cancel() }
            )
            .fileDialogMessage(model.keyImport?.picker.title ?? "")
            .sheet(isPresented: reported) {
                if let sheet = model.keyImport, let report = sheet.shown {
                    KeyImportSheet(model: sheet, report: report, busy: sheet.phase.isRunning)
                }
            }
    }

    /// The suffixes Rust lists, then every file, since a key saved under
    /// another name is still a key.
    private func types(_ suffixes: [String]) -> [UTType] {
        suffixes.compactMap { UTType(filenameExtension: $0) } + [.data]
    }
}
