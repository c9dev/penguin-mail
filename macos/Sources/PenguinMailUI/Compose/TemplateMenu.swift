import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The saved templates, one row each, and the way to keep this message as
/// another.
struct TemplateMenu: View {
    @Bindable var model: ComposeModel

    var body: some View {
        Menu {
            if model.templates.isEmpty {
                Text(tr("No Templates Yet"))
            }
            ForEach(model.templates, id: \.id) { template in
                Button(template.name) { Task { await model.insertTemplate(template.id) } }
            }
            Divider()
            Button(tr("Save as Template…")) { model.beginSavingTemplate() }
        } label: {
            Label(tr("Templates"), systemImage: "doc.text")
        }
        .disabled(model.phase != .editing)
        .help(tr("Templates"))
        .accessibilityLabel(tr("Templates"))
    }
}

/// The sheet that names a new template. Rust's refusal stands under the
/// field.
struct ComposeTemplateSheet: View {
    @Bindable var model: ComposeModel

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(tr("Save as Template")).font(.headline)
            Text(tr("Placeholders such as {{first_name}} fill in each time you use it."))
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            TextField(tr("Name"), text: $model.templateName)
                .onSubmit { Task { await model.saveTemplate() } }
                .accessibilityLabel(tr("Name"))
            if let problem = model.templateProblem {
                Text(problem).foregroundStyle(.red).font(.callout)
                    .accessibilityLabel(problem)
            }
            HStack {
                Spacer()
                Button(tr("Cancel")) { model.cancelSavingTemplate() }
                    .keyboardShortcut(.cancelAction)
                Button(tr("Save")) { Task { await model.saveTemplate() } }
                    .keyboardShortcut(.defaultAction)
            }
        }
        .padding(20)
        .frame(width: 380)
    }
}
