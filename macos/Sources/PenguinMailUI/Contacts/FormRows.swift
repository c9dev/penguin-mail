import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// One list of rows of the form: its heading, a row for each value with a
/// button that takes it away, and the line that adds another. The words are
/// Rust's; the first row of a list may be worded differently from the rest.
struct FormRows: View {
    let form: ContactFormModel
    let section: FormSectionData

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let title = section.title {
                Text(title)
                    .font(.subheadline.weight(.semibold)).foregroundStyle(.secondary)
                    .accessibilityAddTraits(.isHeader)
            }
            ForEach(0..<form.count(section.kind), id: \.self) { row in
                HStack(alignment: .top, spacing: 8) {
                    fields(row)
                    Button {
                        form.remove(section.kind, row: row)
                    } label: {
                        Image(systemName: "minus.circle.fill").foregroundStyle(.secondary)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(tr("Remove Field"))
                    .help(tr("Remove Field"))
                }
            }
            Button {
                form.add(section.kind)
            } label: {
                Label(section.add, systemImage: "plus.circle.fill")
            }
            .buttonStyle(.link)
            .accessibilityLabel(section.add)
        }
    }

    @ViewBuilder private func fields(_ row: Int) -> some View {
        switch section.shape {
        case .address:
            AddressRow(form: form, section: section, row: row)
        case .labeled:
            HStack(spacing: 6) {
                cell(row, part: 0)
                cell(row, part: 1)
            }
        case .plain:
            cell(row, part: 0)
        }
    }

    /// One text field. A plain row is worded "Email" first and "Other
    /// email" after; a labeled row has a label and a value.
    private func cell(_ row: Int, part: Int) -> some View {
        let label: String =
            section.shape == .labeled
            ? section.labels[min(part, section.labels.count - 1)]
            : (row == 0 ? section.first ?? section.labels[0] : section.labels[0])
        return TextField(
            label,
            text: Binding(
                get: { form.text(section.kind, row: row, part: part) },
                set: { form.set($0, section.kind, row: row, part: part) })
        )
        .textFieldStyle(.roundedBorder)
        .accessibilityLabel(label)
    }
}
