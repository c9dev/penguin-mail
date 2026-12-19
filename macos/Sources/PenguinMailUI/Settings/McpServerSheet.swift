import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Add or Edit an MCP server: its name, how it is reached (a command or
/// an address), the token, a Test, and Save, which waits while Rust
/// refuses the entry and says why.
struct McpServerSheet: View {
    @Bindable var sheet: McpSheetModel
    let close: () -> Void

    var body: some View {
        let editor = sheet.editor
        VStack(alignment: .leading, spacing: 12) {
            Text(editor.title).font(.title3.bold())
            Text(editor.description).font(.callout).foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            Form {
                TextField(editor.nameTitle, text: $sheet.name)
                Picker(editor.kindTitle, selection: kind) {
                    ForEach(Array(editor.kinds.enumerated()), id: \.offset) { index, label in
                        Text(label).tag(index)
                    }
                }
                if sheet.kind == .command {
                    TextField(editor.commandTitle, text: $sheet.commandLine)
                } else {
                    TextField(editor.urlTitle, text: $sheet.url)
                    HStack {
                        SecureField(editor.tokenTitle, text: $sheet.token)
                        if sheet.tokenSaved {
                            Button(tr("Remove")) { sheet.removeToken() }
                                .accessibilityLabel("\(tr("Remove")) \(editor.tokenTitle)")
                        }
                    }
                }
                HStack {
                    Button(editor.testLabel) { Task { await sheet.test() } }
                        .disabled(sheet.testing)
                        .accessibilityLabel(editor.testTitle)
                    if sheet.testing {
                        ProgressView().controlSize(.small)
                        Text(editor.connecting).font(.callout).foregroundStyle(.secondary)
                    } else if let line = sheet.testLine {
                        Text(line).font(.callout).foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                            .textSelection(.enabled)
                    }
                }
            }
            .formStyle(.columns)
            if let problem = sheet.problem, sheet.saveBlocked {
                Text(problem).font(.callout).foregroundStyle(.red)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityLabel(problem)
            }
            HStack {
                Spacer()
                Button(editor.cancelLabel, role: .cancel) { close() }
                    .keyboardShortcut(.cancelAction)
                Button(editor.saveLabel) { Task { await sheet.save() } }
                    .disabled(sheet.saveBlocked)
                    .keyboardShortcut(.defaultAction)
            }
        }
        .padding(20)
        .frame(width: 460)
    }

    private var kind: Binding<Int> {
        Binding(
            get: { sheet.kind == .command ? 0 : 1 },
            set: { sheet.kind = $0 == 0 ? .command : .url })
    }
}
