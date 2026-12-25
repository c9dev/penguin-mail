import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Writing: how new messages start, and the saved templates. With no
/// account the pane says that a sender and a signature need one.
struct WritingPane: View {
    @Bindable var model: SettingsModel

    var body: some View {
        Form {
            if !model.hasAccounts {
                Section(tr("No Accounts Yet")) {
                    Text(tr("Add an account to choose a sender and write signatures."))
                        .foregroundStyle(.secondary)
                }
            }
            PaneForm(
                groups: model.writing,
                setSwitch: { key, on in Task { await model.set(key, on: on, in: .writing) } },
                choose: { key, index in Task { await model.choose(key, index, in: .writing) } })
            ProtectionGroup(model: model)
            if let spelling = model.spelling, !spelling.accounts.isEmpty {
                SpellingGroup(model: model, spelling: spelling)
            }
            if let words = model.templatesWords {
                Section {
                    ForEach(model.templates, id: \.id) { template in
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(template.name)
                                if !template.summary.isEmpty {
                                    Text(template.summary).font(.callout).foregroundStyle(.secondary)
                                        .lineLimit(1)
                                }
                            }
                            Spacer()
                            Button { Task { await model.editTemplate(template.id) } } label: {
                                Image(systemName: "pencil")
                            }
                            .buttonStyle(.borderless)
                            .help(tr("Edit Template"))
                            .accessibilityLabel(template.editName)
                            Button { model.askToDelete(template) } label: {
                                Image(systemName: "trash")
                            }
                            .buttonStyle(.borderless)
                            .help(tr("Delete Template"))
                            .accessibilityLabel(template.deleteName)
                        }
                    }
                    Button(words.add) { Task { await model.editTemplate(nil) } }
                } header: {
                    Text(words.title)
                } footer: {
                    Text(words.description)
                }
            }
        }
        .formStyle(.grouped)
        .modifier(KeyImportPresenter(model: model))
        .task { await model.load(.writing) }
        .sheet(item: $model.editing) { draft in
            TemplateSheet(model: model, draft: draft)
        }
        .confirmationDialog(
            model.deleting.map { model.deleteQuestion($0) } ?? "",
            isPresented: Binding(
                get: { model.deleting != nil }, set: { if !$0 { model.deleting = nil } }),
            titleVisibility: .visible
        ) {
            Button(model.templatesWords?.deleteConfirm ?? tr("Delete"), role: .destructive) {
                Task { await model.confirmDelete() }
            }
        } message: {
            Text(model.templatesWords?.deleteBody ?? "")
        }
    }
}
