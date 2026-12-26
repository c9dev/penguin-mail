import PenguinMailModel
import SwiftUI

/// A message as it arrived, headers and all, with Save As beside it. Like
/// the GTK window it is read-only, in a monospaced face.
public struct SourceWindow: View {
    let model: SourceModel

    public init(model: SourceModel) { self.model = model }

    public var body: some View {
        ScrollView {
            Text(model.data.text)
                .font(.system(.body, design: .monospaced))
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(14)
                .accessibilityLabel(model.data.title)
        }
        .navigationTitle(model.data.title)
        .navigationSubtitle(model.data.subject)
        .toolbar {
            ToolbarItem {
                Button(tr("Save As…")) { Task { await model.save() } }
                    .help(tr("Save as an .eml file"))
            }
        }
        .frame(minWidth: 480, minHeight: 360)
    }
}
