import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Mail's categories above the inbox as a segmented control. Rust lists the
/// tabs, their badges and spoken names, and chooses the one shown; the bar
/// is hidden where Rust gives none.
struct CategoryBar: View {
    let model: MainModel
    let bar: CategoryBarData

    var body: some View {
        Picker(
            tr("Categories"),
            selection: Binding(get: { bar.selected }, set: { model.showCategory($0) })
        ) {
            ForEach(bar.chips, id: \.category) { chip in
                Text(chip.badge.isEmpty ? chip.title : "\(chip.title) \(chip.badge)")
                    .accessibilityLabel(chip.spoken)
                    .tag(chip.category)
            }
        }
        .pickerStyle(.segmented)
        .labelsHidden()
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
    }
}

/// Categorize Sender, in the toolbar: Rust's slices for the open message's
/// account, and its toast once the sender's mail moved.
struct CategorizeSenderMenu: View {
    let model: MainModel
    @State private var choices: [CategoryChipData] = []

    var body: some View {
        Menu {
            ForEach(choices, id: \.category) { choice in
                Button(choice.title) { Task { await model.categorizeSender(choice.category) } }
            }
        } label: {
            Label(tr("Categorize Sender"), systemImage: "tray.2")
        }
        .disabled(model.selected.count != 1 || choices.isEmpty)
        .help(tr("Categorize Sender"))
        .accessibilityLabel(tr("Categorize Sender"))
        .task(id: model.conversation.key) { choices = await model.conversation.categorizeChoices() }
    }
}
