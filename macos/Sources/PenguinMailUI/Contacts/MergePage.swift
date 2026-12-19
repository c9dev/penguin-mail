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
                Button(page.delete, role: .destructive) { Task { await model.merge() } }
                    .controlSize(.large)
            }
            .padding(24)
            .frame(maxWidth: 560, alignment: .leading)
            .frame(maxWidth: .infinity)
        }
    }
}
