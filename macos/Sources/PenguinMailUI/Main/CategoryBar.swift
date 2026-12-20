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
        // the chosen chip only; else the chips wrap onto more lines rather
        // than lose their names, as in the GTK app.
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 3) { chips(icons: .all) }
            HStack(spacing: 3) { chips(icons: .chosen) }
            ChipFlow(spacing: 3) { chips(icons: .all) }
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
            .background(chosen ? Color.accentColor : Color.primary.opacity(0.1), in: Capsule())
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

/// Lays its children out in rows, left to right, and starts a new row when
/// the next one does not fit; each row is centered.
private struct ChipFlow: Layout {
    let spacing: CGFloat

    private func rows(_ subviews: Subviews, width: CGFloat) -> [[Int]] {
        var rows: [[Int]] = [[]]
        var used: CGFloat = 0
        for (index, subview) in subviews.enumerated() {
            let size = subview.sizeThatFits(.unspecified)
            let next = rows[rows.count - 1].isEmpty ? size.width : used + spacing + size.width
            if next > width, !rows[rows.count - 1].isEmpty {
                rows.append([index])
                used = size.width
            } else {
                rows[rows.count - 1].append(index)
                used = next
            }
        }
        return rows
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width ?? .infinity
        var height: CGFloat = 0
        var widest: CGFloat = 0
        let lines = rows(subviews, width: width)
        for line in lines {
            var lineWidth: CGFloat = 0
            var lineHeight: CGFloat = 0
            for index in line {
                let size = subviews[index].sizeThatFits(.unspecified)
                lineWidth += size.width
                lineHeight = max(lineHeight, size.height)
            }
            lineWidth += spacing * CGFloat(max(line.count - 1, 0))
            widest = max(widest, lineWidth)
            height += lineHeight
        }
        height += spacing * CGFloat(max(lines.count - 1, 0))
        return CGSize(width: proposal.width ?? widest, height: height)
    }

    func placeSubviews(
        in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()
    ) {
        var y = bounds.minY
        for line in rows(subviews, width: bounds.width) {
            var total: CGFloat = 0
            var lineHeight: CGFloat = 0
            for index in line {
                let size = subviews[index].sizeThatFits(.unspecified)
                total += size.width
                lineHeight = max(lineHeight, size.height)
            }
            total += spacing * CGFloat(max(line.count - 1, 0))
            var x = bounds.minX + (bounds.width - total) / 2
            for index in line {
                let size = subviews[index].sizeThatFits(.unspecified)
                subviews[index].place(at: CGPoint(x: x, y: y), proposal: .unspecified)
                x += size.width + spacing
            }
            y += lineHeight + spacing
        }
    }
}
