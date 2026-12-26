import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// One person of the list: a face, the name with the letters a search
/// matched marked, the address or Rust's second line, and a chip for each
/// account that holds them.
struct ContactRow: View {
    let row: ContactRowData
    let palette: [String]

    var body: some View {
        HStack(spacing: 10) {
            ContactAvatar(face: row.face, palette: palette)
            VStack(alignment: .leading, spacing: 1) {
                Text(ContactMarks.attributed(row.name, row.spans)).lineLimit(1)
                if !row.sub.isEmpty {
                    Text(ContactMarks.attributed(row.sub, row.subSpans))
                        .font(.caption).foregroundStyle(.secondary).lineLimit(1)
                }
            }
            Spacer(minLength: 4)
            if !row.accounts.isEmpty {
                HStack(spacing: 3) {
                    ForEach(row.accounts.prefix(2), id: \.account) { chip in
                        AccountChip(chip: chip, palette: palette)
                    }
                    if row.accounts.count > 2 {
                        Text("+\(row.accounts.count - 2)")
                            .font(.caption2).foregroundStyle(.secondary)
                            .help(row.accounts.dropFirst(2).map(\.short).joined(separator: ", "))
                    }
                }
            }
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .combine)
        .accessibilityLabel(row.sub.isEmpty ? row.name : "\(row.name), \(row.sub)")
    }
}
