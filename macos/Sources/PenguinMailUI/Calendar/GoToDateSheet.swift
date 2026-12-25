import PenguinMailModel
import SwiftUI

/// Go to Date: a graphical calendar to pick a day from, and Go. Rust takes
/// the day as `2026-09-24`, so that is what this hands over.
struct GoToDateSheet: View {
    let model: CalendarModel
    @State private var day = Date()

    var body: some View {
        VStack(spacing: 12) {
            Text(tr("Go to date")).font(.headline)
            DatePicker("", selection: $day, displayedComponents: .date)
                .datePickerStyle(.graphical)
                .labelsHidden()
                .accessibilityLabel(tr("Go to date"))
            HStack {
                Spacer()
                Button(tr("Cancel")) { model.dateAsked = false }
                    .keyboardShortcut(.cancelAction)
                Button(tr("Go")) { model.goToDate(Self.text(of: day)) }
                    .keyboardShortcut(.defaultAction).seasonFilled()
            }
        }
        .padding(16)
        .frame(width: 280)
    }

    /// `day` as Rust reads it, in the person's own calendar day.
    static func text(of day: Date, in calendar: Calendar = .current) -> String {
        let parts = calendar.dateComponents([.year, .month, .day], from: day)
        return String(format: "%04d-%02d-%02d", parts.year ?? 1970, parts.month ?? 1, parts.day ?? 1)
    }
}
