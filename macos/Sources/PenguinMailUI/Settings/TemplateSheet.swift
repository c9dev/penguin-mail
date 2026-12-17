import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The template editor: a name, an optional subject and the body in
/// Markdown. Rust says what a save needs, in its words.
struct TemplateSheet: View {
    let model: SettingsModel
    @Bindable var draft: TemplateDraft

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(draft.isNew ? tr("New Template") : tr("Edit Template")).font(.headline)
            TextField(tr("Name"), text: $draft.name)
            TextField(tr("Subject"), text: $draft.subject)
            Text(tr("The subject is optional. A template with one gives it to a message that has none."))
                .font(.callout).foregroundStyle(.secondary)
            Text(tr("Body")).font(.subheadline)
            TextEditor(text: $draft.markdown)
                .font(.body)
                .frame(minHeight: 160)
                .border(.separator)
                .accessibilityLabel(tr("Body"))
            if let problem = draft.problem {
                Text(problem).foregroundStyle(.red)
            }
            HStack {
                Button(tr("Cancel")) { model.editing = nil }
                    .keyboardShortcut(.cancelAction)
                Spacer()
                Button(draft.isNew ? tr("Create") : tr("Save")) {
                    Task { await model.saveTemplate() }
                }
                .buttonStyle(.borderedProminent)
                .keyboardShortcut(.defaultAction)
            }
        }
        .padding(20)
        .frame(width: 460)
    }
}
