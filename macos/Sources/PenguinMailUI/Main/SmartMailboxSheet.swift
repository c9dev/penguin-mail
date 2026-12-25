import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The sheet that makes or edits a smart mailbox. Rust lists the fields,
/// the choices and what each says; a refusal stays under the form.
struct SmartMailboxSheet: View {
    let model: MainModel
    @Bindable var editor: SmartEditor

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let data = editor.data, editor.form != nil {
                Text(data.choices.heading).font(.headline)
                ScrollView {
                    VStack(alignment: .leading, spacing: 14) {
                        about(data.choices)
                        conditions(data.choices)
                    }
                }
                if let failure = editor.failure {
                    Text(failure).foregroundStyle(.red)
                }
                HStack {
                    Spacer()
                    Button(tr("Cancel"), role: .cancel) { model.endSmartEditor() }
                        .keyboardShortcut(.cancelAction)
                    Button(data.choices.verb) { Task { await editor.save() } }
                        .keyboardShortcut(.defaultAction).seasonFilled()
                        .disabled(editor.working)
                }
            } else {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .padding(20)
        .frame(width: 560, height: 560)
    }

    @ViewBuilder private func about(_ choices: SmartChoicesData) -> some View {
        Form {
            TextField(choices.nameLabel, text: Binding(get: { editor.form?.name ?? "" }, set: { editor.form?.name = $0 }))
            Picker(
                choices.accountsLabel,
                selection: Binding(get: { editor.form?.account ?? "" }, set: { editor.form?.account = $0.isEmpty ? nil : $0 })
            ) {
                Text(choices.allAccounts).tag("")
                ForEach(choices.accounts, id: \.self) { Text($0).tag($0) }
            }
            Picker(
                choices.matchLabel,
                selection: Binding(get: { editor.form?.matchAll ?? true }, set: { editor.form?.matchAll = $0 })
            ) {
                Text(choices.matches[0]).tag(true)
                Text(choices.matches[1]).tag(false)
            }
            Picker(
                choices.unreadLabel,
                selection: Binding(get: { Int(editor.form?.unread ?? 0) }, set: { editor.form?.unread = UInt32($0) })
            ) {
                ForEach(Array(choices.unreadModes.enumerated()), id: \.offset) { Text($1.title).tag($0) }
            }
            Text(choices.unreadModes[Int(editor.form?.unread ?? 0)].explanation)
                .font(.caption).foregroundStyle(.secondary)
            // Delete Sent Messages Without Asking has no effect on the Mac yet:
            // trashing from a smart mailbox does not ask about the Sent copies
            // (see the D18 and review rulings), so the setting stays out of
            // the sheet rather than promising what nothing does. A value set
            // in the GTK app is kept as it is.
        }
        .formStyle(.columns)
    }

    @ViewBuilder private func conditions(_ choices: SmartChoicesData) -> some View {
        HStack {
            Text(choices.conditionsLabel).font(.headline)
            Spacer()
            Button(choices.addCondition, systemImage: "plus") { editor.addCondition() }
        }
        ForEach(Array((editor.form?.conditions ?? []).enumerated()), id: \.offset) { index, condition in
            VStack(alignment: .leading) {
                HStack {
                    Picker(
                        "",
                        selection: Binding(
                            get: { Int(editor.form?.conditions[safe: index]?.field ?? 0) },
                            set: { editor.form?.conditions[index].field = UInt32($0) })
                    ) {
                        ForEach(Array(choices.fields.enumerated()), id: \.offset) { Text($1.title).tag($0) }
                    }
                    .labelsHidden()
                    .accessibilityLabel(choices.conditionsLabel)
                    if choices.fields[Int(condition.field)].inMailbox {
                        Menu(choices.chooseMailboxes) {
                            ForEach(choices.picks, id: \.id) { pick in
                                Toggle(
                                    pick.account.isEmpty ? pick.title : "\(pick.title) (\(pick.account))",
                                    isOn: Binding(
                                        get: { editor.form?.conditions[safe: index]?.picked.contains(pick.id) ?? false },
                                        set: { _ in editor.toggle(pick: pick.id, in: index) }))
                            }
                        }
                    } else {
                        TextField(
                            "",
                            text: Binding(
                                get: { editor.form?.conditions[safe: index]?.text ?? "" },
                                set: { editor.form?.conditions[index].text = $0 })
                        )
                        .disabled(!choices.fields[Int(condition.field)].takesValue)
                        .accessibilityLabel(choices.fields[Int(condition.field)].title)
                    }
                    Button(choices.removeCondition, systemImage: "minus.circle") { editor.removeCondition(at: index) }
                        .labelStyle(.iconOnly)
                        .buttonStyle(.borderless)
                        .accessibilityLabel(choices.removeCondition)
                }
            }
        }
    }
}

extension Array {
    /// The element at `index`, or none when the list is shorter.
    subscript(safe index: Int) -> Element? {
        indices.contains(index) ? self[index] : nil
    }
}
