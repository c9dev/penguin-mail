import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Mail's categories above the inbox as rounded chips, each with its icon,
/// its name and its unread count, the chosen one in the accent, as the GTK
/// app draws them. Rust lists the tabs, their badges and spoken names, and chooses
/// the one shown; the bar is hidden where Rust gives none.
struct CategoryBar: View {
    let model: MainModel
    let bar: CategoryBarData

    var body: some View {
        // One row with every icon if it fits; else one row with the icon on
        // the chosen chip only; else that row shrunk to the width there is,
        // so every name stays and the bar stays on one line.
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 3) { chips(icons: .all) }
            HStack(spacing: 3) { chips(icons: .chosen) }
            ShrinkToFit(floor: 0.6) { HStack(spacing: 3) { chips(icons: .chosen) } }
        }
        .frame(maxWidth: .infinity)
        .padding(.horizontal, 6)
        .padding(.vertical, 6)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(tr("Categories"))
    }

    private func chips(icons: CategoryChip.Icons) -> some View {
        ForEach(bar.chips, id: \.category) { chip in
            CategoryChip(chip: chip, chosen: chip.category == bar.selected, icons: icons) {
                model.showCategory(chip.category)
            }
        }
    }

    /// The icon of a category; Focused and Other are worded tabs with none.
    static func symbol(_ category: CategoryKind) -> String? {
        switch category {
        case .all: "tray"
        case .primary: "person"
        case .updates: "bell"
        case .promotions: "tag"
        case .social: "person.2"
        case .focused, .other: nil
        }
    }
}

/// One chip of the bar.
private struct CategoryChip: View {
    @Environment(\.accent) private var accent
    let chip: CategoryChipData
    let chosen: Bool
    let icons: Icons
    let choose: () -> Void

    /// Which chips show their icon.
    enum Icons { case all, chosen }

    var body: some View {
        Button(action: choose) {
            HStack(spacing: 3) {
                if icons == .all || chosen, let symbol = CategoryBar.symbol(chip.category) {
                    Image(systemName: symbol)
                }
                Text(chip.title).lineLimit(1).fixedSize()
                if !chip.badge.isEmpty {
                    Text(chip.badge).font(.caption2.weight(.semibold))
                        .opacity(chosen ? 1 : 0.7)
                }
            }
            .font(.caption.weight(.medium))
            .foregroundStyle(chosen ? Color.white : Color.primary)
            .padding(.horizontal, 7).padding(.vertical, 4)
            .background(chosen ? accent : Color.primary.opacity(0.1), in: Capsule())
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .help(chip.spoken)
        .accessibilityLabel(chip.spoken)
        .accessibilityAddTraits(chosen ? [.isButton, .isSelected] : .isButton)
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

/// Shows its content in one line at its own size, or shrunk to the width it
/// is given when it would not fit, down to `floor` of its size.
private struct ShrinkToFit<Content: View>: View {
    let floor: CGFloat
    @ViewBuilder let content: Content
    @State private var natural = CGSize(width: 0, height: 26)
    @State private var available: CGFloat = 0

    private var scale: CGFloat {
        guard natural.width > 0, available > 0 else { return 1 }
        return max(floor, min(1, available / natural.width))
    }

    var body: some View {
        Color.clear
            .frame(maxWidth: .infinity)
            .frame(height: natural.height * scale)
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { available = $0 }
            .overlay {
                content
                    .fixedSize()
                    .onGeometryChange(for: CGSize.self) { $0.size } action: { natural = $0 }
                    .scaleEffect(scale)
            }
    }
}
