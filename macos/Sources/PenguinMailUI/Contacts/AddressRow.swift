import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// One postal address: seven parts, in the order and the words Rust gives.
struct AddressRow: View {
    let form: ContactFormModel
    let section: FormSectionData
    let row: Int

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            ForEach(Array(section.labels.enumerated()), id: \.offset) { part, label in
                TextField(
                    label,
                    text: Binding(
                        get: { form.text(.addresses, row: row, part: part) },
                        set: { form.set($0, .addresses, row: row, part: part) }))
                    .textFieldStyle(.roundedBorder)
                    .accessibilityLabel(label)
            }
        }
    }
}
