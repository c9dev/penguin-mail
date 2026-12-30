import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// A titled group of lines, as Rust ordered them.
struct PageSection: View {
    let section: ContactSectionData
    let model: ContactsModel
    let writeFrom: Int64

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(section.title)
                .font(.subheadline.weight(.semibold)).foregroundStyle(.secondary)
                .accessibilityAddTraits(.isHeader)
            ForEach(Array(section.lines.enumerated()), id: \.offset) { _, line in
                PageLine(line: line, model: model, writeFrom: writeFrom, showsPhoneButtons: true)
            }
        }
    }
}
