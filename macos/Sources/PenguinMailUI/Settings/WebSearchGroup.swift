import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Web Search: the engine, only the fields that engine uses, and a Test
/// that asks it. A saved key is never shown.
struct WebSearchGroup: View {
    @Bindable var model: AIToolsModel

    var body: some View {
        if let web = model.web {
            Section {
                LabeledRow(title: web.engineTitle, line: nil) {
                    Picker(
                        web.engineTitle,
                        selection: Binding(
                            get: { Int(web.selected) },
                            set: { index in Task { await model.chooseEngine(index) } })
                    ) {
                        ForEach(Array(web.engines.enumerated()), id: \.offset) { index, label in
                            Text(label).tag(index)
                        }
                    }
                    .labelsHidden()
                    .fixedSize()
                }
                if web.shows.brave { keyField(web.brave) }
                if web.shows.keenable { keyField(web.keenable) }
                if web.shows.searxng {
                    TextField(web.searxng.title, text: $model.searxngAddress)
                        .onSubmit { Task { await model.setSearxng() } }
                }
                if web.shows.test {
                    HStack {
                        Button(web.testLabel) { Task { await model.testSearch() } }
                            .disabled(model.searching)
                            .accessibilityLabel(web.testTitle)
                        if model.searching {
                            ProgressView().controlSize(.small)
                            Text(web.searching).font(.callout).foregroundStyle(.secondary)
                        } else {
                            Text(model.searchLine ?? web.testLine).font(.callout).foregroundStyle(.secondary)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }
            } header: {
                Text(web.title)
            } footer: {
                Text(web.description)
            }
        }
    }

    private func keyField(_ field: WebKeyData) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack {
                SecureField(
                    field.title,
                    text: Binding(
                        get: { model.typedKeys[field.key] ?? "" },
                        set: { model.typedKeys[field.key] = $0 }))
                Button(tr("Save")) { Task { await model.saveKey(field.key) } }
            }
            if let line = model.keyLines[field.key] {
                Text(line).font(.callout).foregroundStyle(.secondary)
            }
        }
    }
}
