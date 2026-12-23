import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The programs a message can be handed to: a row each with its switch,
/// Edit and Remove, and Add Action.
struct MessageActionsGroup: View {
    @Bindable var model: MessageActionsModel

    var body: some View {
        if let data = model.data {
            Section {
                ForEach(data.rows, id: \.name) { row in
                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(row.name)
                            Text(row.command).font(.callout).foregroundStyle(.secondary)
                                .lineLimit(2)
                        }
                        Spacer()
                        Button { model.edit(row) } label: {
                            Image(systemName: "pencil")
                        }
                        .buttonStyle(.borderless)
                        .help(tr("Edit"))
                        .accessibilityLabel(row.editName)
                        Button { Task { await model.remove(row.name) } } label: {
                            Image(systemName: "trash")
                        }
                        .buttonStyle(.borderless)
                        .help(tr("Remove"))
                        .accessibilityLabel(row.removeName)
                        Toggle(
                            row.switchName,
                            isOn: Binding(
                                get: { row.enabled },
                                set: { on in Task { await model.set(row.name, on: on) } })
                        )
                        .labelsHidden()
                    }
                }
                Button(tr("Add Action")) { model.edit(nil) }
            } header: {
                Text(tr("Message Actions"))
            } footer: {
                Text(data.line)
            }
            .sheet(item: $model.editing) { draft in
                ActionSheet(model: model, draft: draft, data: data)
            }
        }
    }
}

/// The Add Action and Edit Action sheet: a name, the command line, and a
/// test, which runs the command as typed and changes nothing.
struct ActionSheet: View {
    let model: MessageActionsModel
    @Bindable var draft: ActionDraft
    let data: MessageActionsData

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(draft.isNew ? tr("Add Action") : tr("Edit Action")).font(.headline)
            TextField(tr("Name"), text: $draft.name)
            TextField(tr("Command Line"), text: $draft.command)
                .autocorrectionDisabled()
                .fontDesign(.monospaced)
            note(data.aboutCommand)
            Divider()
            HStack {
                Button(tr("Send Test Message")) { Task { await model.test() } }
                    .disabled(draft.testing)
                if draft.testing {
                    ProgressView().controlSize(.small)
                    Text(fill(tr("Testing {action}…"), ["action": draft.name]))
                        .foregroundStyle(.secondary)
                }
            }
            if let answer = draft.answer {
                Text(answer)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityLabel(tr("Test Result"))
                    .accessibilityValue(answer)
            }
            note(data.aboutTest)
            if let problem = draft.problem {
                Text(problem).foregroundStyle(.red)
                    .fixedSize(horizontal: false, vertical: true)
            }
            HStack {
                DiscardingCancel(changed: draft.changed) { model.editing = nil }
                Spacer()
                Button(draft.isNew ? tr("Add") : tr("Save")) { Task { await model.save() } }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
            }
        }
        .padding(20)
        .frame(width: 480)
        // VoiceOver says nothing of a line that appears on its own.
        .onChange(of: draft.answer) {
            if let answer = draft.answer { AccessibilityNotification.Announcement(answer).post() }
        }
        .onChange(of: draft.problem) {
            if let problem = draft.problem { AccessibilityNotification.Announcement(problem).post() }
        }
    }

    private func note(_ text: String) -> some View {
        Text(text).font(.callout).foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
    }
}
