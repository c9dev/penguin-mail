import PenguinMailModel
import SwiftUI

/// Describe Picture: the words screen readers read in place of a picture
/// in the body, which also show where it does not load.
struct DescribePictureSheet: View {
    let model: ComposeModel
    @State private var words: String
    @FocusState private var typing: Bool

    init(model: ComposeModel, asked: ComposeModel.PictureDescription) {
        self.model = model
        _words = State(initialValue: asked.alt)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(tr("Describe Picture")).font(.headline)
            Text(
                tr(
                    "Screen readers read these words in place of the picture, and they show where the picture does not load."
                )
            )
            .foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
            TextField(tr("Description"), text: $words)
                .focused($typing)
                .onSubmit { model.describePicture(words) }
            HStack {
                Spacer()
                Button(tr("Cancel")) { model.describing = nil }.keyboardShortcut(.cancelAction)
                Button(tr("Save")) { model.describePicture(words) }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
            }
        }
        .padding(20)
        .frame(width: 380)
        .onAppear { typing = true }
    }
}
