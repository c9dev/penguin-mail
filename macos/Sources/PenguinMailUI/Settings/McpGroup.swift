import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// MCP Servers: each with its on switch, its status line, and Edit and
/// Remove; Add opens the same sheet empty.
struct McpGroup: View {
    @Bindable var model: AIToolsModel

    var body: some View {
        if let mcp = model.mcp {
            Section {
                ForEach(mcp.rows, id: \.name) { row in
                    HStack(alignment: .firstTextBaseline) {
                        Toggle(
                            row.useName,
                            isOn: Binding(
                                get: { row.enabled },
                                set: { on in Task { await model.enable(row.name, on) } })
                        )
                        .labelsHidden()
                        VStack(alignment: .leading, spacing: 2) {
                            Text(row.name)
                            Text(row.summary).font(.callout).foregroundStyle(.secondary)
                            Text(row.status).font(.callout).foregroundStyle(.secondary)
                        }
                        Spacer()
                        Button(row.editLabel) { Task { await model.openSheet(editing: row.name) } }
                            .accessibilityLabel(row.editName)
                        Button(row.removeLabel, role: .destructive) { model.removing = row }
                            .accessibilityLabel(row.removeName)
                    }
                }
                if let problem = model.removeProblem {
                    Text(problem).font(.callout).foregroundStyle(.red)
                }
                Button(mcp.addLabel) { Task { await model.openSheet(editing: nil) } }
            } header: {
                HStack {
                    Text(mcp.title)
                    Spacer()
                    Text(mcp.countLine)
                }
            } footer: {
                VStack(alignment: .leading, spacing: 2) {
                    Text(mcp.aboutTitle).bold()
                    Text(mcp.aboutLine)
                }
            }
            .sheet(item: Binding(get: { model.sheet }, set: { if $0 == nil { model.closeSheet() } })) {
                McpServerSheet(sheet: $0, close: { model.closeSheet() })
            }
            .confirmationDialog(
                model.removing?.removeName ?? "",
                isPresented: Binding(get: { model.removing != nil }, set: { if !$0 { model.removing = nil } }),
                presenting: model.removing
            ) { row in
                Button(row.removeLabel, role: .destructive) { Task { await model.remove(row.name) } }
                Button(tr("Cancel"), role: .cancel) { model.removing = nil }
            }
        }
    }
}

extension McpSheetModel: Identifiable {
    public nonisolated var id: ObjectIdentifier { ObjectIdentifier(self) }
}
