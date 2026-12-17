import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// An address an account sends from: its name, default and suffixes. Rust
/// says whether it can be kept; Save waits on that.
struct SenderSheet: View {
    let model: SettingsModel
    @Bindable var draft: SenderDraft

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(tr("Sender Address")).font(.headline)
            Text(tr("Uses this account's outgoing server. Replies use the address the message was sent to."))
                .font(.callout).foregroundStyle(.secondary)
            TextField(tr("Email Address"), text: $draft.email).disabled(draft.own)
            TextField(tr("Sender Name"), text: $draft.name)
            Toggle(tr("Default sender"), isOn: $draft.isDefault)
            Toggle(isOn: $draft.plus) {
                LabeledRow(title: tr("Allow +suffix"), line: tr("For example, user+shop@example.com")) {
                    EmptyView()
                }
            }
            Toggle(isOn: $draft.dot) {
                LabeledRow(title: tr("Allow .suffix"), line: tr("For example, user.shop@example.com")) {
                    EmptyView()
                }
            }
            if !draft.ready {
                Text(tr("Enter a valid address that is not already listed.")).foregroundStyle(.red)
            }
            HStack {
                Button(tr("Cancel")) { model.sender = nil }.keyboardShortcut(.cancelAction)
                if draft.was != nil && !draft.own {
                    Button(tr("Remove"), role: .destructive) { Task { await model.removeSender() } }
                }
                Spacer()
                Button(tr("Save")) { Task { await model.saveSender() } }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
                    .disabled(!draft.ready)
            }
        }
        .padding(20)
        .frame(width: 440)
        .task(id: draft.email + draft.name + String(draft.isDefault)) { await model.checkSender() }
    }
}

/// An address's signature: the account's, its own or none.
struct SenderSignatureSheet: View {
    let model: SettingsModel
    @Bindable var draft: SenderSignatureDraft

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(draft.title).font(.headline)
            Picker(
                draft.title,
                selection: Binding(get: { Int(draft.mode) }, set: { draft.mode = UInt32($0) })
            ) {
                ForEach(Array(draft.modes.enumerated()), id: \.offset) { index, label in
                    Text(label).tag(index)
                }
            }
            .labelsHidden()
            .pickerStyle(.segmented)
            if draft.mode == 1 {
                TextEditor(text: $draft.text)
                    .frame(minHeight: 120)
                    .border(.separator)
                    .accessibilityLabel(draft.title)
                Text(draft.help).font(.callout).foregroundStyle(.secondary)
            }
            HStack {
                Button(tr("Cancel")) { model.senderSignature = nil }.keyboardShortcut(.cancelAction)
                Spacer()
                Button(tr("Save")) { Task { await model.saveSenderSignature() } }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
            }
        }
        .padding(20)
        .frame(width: 440)
    }
}
