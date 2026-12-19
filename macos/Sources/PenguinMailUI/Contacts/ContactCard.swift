import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// One of the two contacts a merge or a link page sets side by side: the
/// face, the name, the accounts and the lines Rust chose.
struct ContactCard: View {
    let card: ContactCardData
    let model: ContactsModel
    let palette: [String]

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(card.title)
                .font(.subheadline.weight(.semibold)).foregroundStyle(.secondary)
                .accessibilityAddTraits(.isHeader)
            HStack(spacing: 10) {
                ContactAvatar(face: card.face, palette: palette, size: 40)
                VStack(alignment: .leading, spacing: 2) {
                    Text(card.name).font(.headline)
                    if let sub = card.sub {
                        Text(sub).font(.caption).foregroundStyle(.secondary)
                    }
                    HStack(spacing: 4) {
                        ForEach(card.accounts, id: \.account) { AccountChip(chip: $0, palette: palette) }
                    }
                }
            }
            ForEach(Array(card.lines.enumerated()), id: \.offset) { _, line in
                PageLine(line: line, model: model, writeFrom: 0)
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 8))
        .accessibilityElement(children: .contain)
    }
}

/// A radio group of two or more choices Rust worded.
struct ChoicePicker: View {
    let title: String
    let choices: [ContactChoiceData]
    let choose: (UInt32) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title)
                .font(.subheadline.weight(.semibold)).foregroundStyle(.secondary)
                .accessibilityAddTraits(.isHeader)
            Picker(
                title,
                selection: Binding(
                    get: { choices.first { $0.on }?.index ?? 0 },
                    set: { choose($0) })
            ) {
                ForEach(choices, id: \.index) { choice in
                    VStack(alignment: .leading) {
                        Text(choice.name)
                        if !choice.sub.isEmpty {
                            Text(choice.sub).font(.caption).foregroundStyle(.secondary)
                        }
                    }
                    .tag(choice.index)
                }
            }
            .pickerStyle(.radioGroup)
            .labelsHidden()
        }
    }
}
