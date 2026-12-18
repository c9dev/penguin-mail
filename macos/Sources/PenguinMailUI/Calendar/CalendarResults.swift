import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// What a search found, as the agenda draws days, or Rust's empty line. A
/// pick ends the search and opens the day it falls on.
struct CalendarResults: View {
    let model: CalendarModel

    var body: some View {
        Group {
            if let none = model.noResults {
                Text(none)
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .accessibilityLabel(none)
            } else {
                ScrollView {
                    DayList(days: model.results) { model.pick($0) }
                }
            }
        }
    }
}
