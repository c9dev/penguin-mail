import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Two contacts with the same address: which one stays, what Rust keeps of
/// it, and the button that deletes the other.
struct MergePage: View {
    let page: MergePageData
    let model: ContactsModel
    let palette: [String]

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                Text(page.heading).font(.title2.weight(.semibold))
                Text(page.intro).foregroundStyle(.secondary)
                ChoicePicker(title: page.whichTitle, choices: page.which) { index in
                    Task { await model.keepContact(index) }
                }
                ContactCard(card: page.keeps, model: model, palette: palette)
                ForEach([page.added, page.leftOut].compactMap(\.self), id: \.title) { moved in
                    MovedLines(moved: moved)
                }
                Button(page.delete, role: .destructive) { Task { await model.merge() } }
                    .controlSize(.large)
            }
            .padding(24)
            .frame(maxWidth: 560, alignment: .leading)
            .frame(maxWidth: .infinity)
        }
    }
}

/// What a merge takes along or leaves behind, said before the button.
private struct MovedLines: View {
    let moved: ContactMovedData

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(moved.title)
                .font(.subheadline.weight(.semibold)).foregroundStyle(.secondary)
                .accessibilityAddTraits(.isHeader)
            ForEach(Array(moved.lines.enumerated()), id: \.offset) { _, line in
                VStack(alignment: .leading, spacing: 1) {
                    Text(line.value).textSelection(.enabled)
                    Text(line.label).font(.caption).foregroundStyle(.secondary)
                }
                .accessibilityElement(children: .combine)
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 8))
        .accessibilityElement(children: .contain)
    }
}
