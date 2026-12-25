import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The picked photo, with the square Rust places over it: Zoom and the two
/// positions move the square, and Use Photo keeps what is inside it.
struct PhotoCropSheet: View {
    let form: ContactFormModel

    var body: some View {
        VStack(spacing: 14) {
            Text(tr("Crop Photo")).font(.headline)
            preview
                .frame(width: 300, height: 300)
                .clipShape(RoundedRectangle(cornerRadius: 6))
                .accessibilityLabel(tr("Crop Photo"))
            slider(tr("Zoom"), 1...4, \.zoom)
            slider(tr("Horizontal Position"), 0...1, \.x)
            slider(tr("Vertical Position"), 0...1, \.y)
            HStack {
                Button(tr("Cancel"), role: .cancel) { form.cancelCrop() }
                    .keyboardShortcut(.cancelAction)
                Button(tr("Use Photo")) { form.usePhoto() }
                    .keyboardShortcut(.defaultAction)
                    .buttonStyle(.borderedProminent).seasonFilled()
            }
        }
        .padding(20)
        .frame(width: 340)
    }

    /// What the square keeps, as it will be saved.
    @ViewBuilder private var preview: some View {
        if let face = form.cropped() {
            Image(decorative: face, scale: 1).resizable().scaledToFill()
        } else {
            Color.clear
        }
    }

    private func slider(_ label: String, _ range: ClosedRange<Double>, _ path: WritableKeyPath<PhotoCrop, Double>)
        -> some View
    {
        VStack(alignment: .leading, spacing: 2) {
            Text(label).font(.caption).foregroundStyle(.secondary)
            Slider(
                value: Binding(
                    get: { form.crop?[keyPath: path] ?? range.lowerBound },
                    set: { form.crop?[keyPath: path] = $0 }),
                in: range
            )
            .accessibilityLabel(label)
        }
    }
}
