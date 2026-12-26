import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The starting suggestions, under the intro of an empty chat, grouped as
/// Rust groups them. A suggestion asks its question as if it were typed.
struct Starters: View {
    let model: AssistantModel
    let words: AssistantWords

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 10) {
                Text(words.intro).foregroundStyle(.secondary)
                ForEach(Array(groups.enumerated()), id: \.offset) { _, group in
                    Text(group.heading).font(.headline).padding(.top, 6)
                    ForEach(Array(group.items.enumerated()), id: \.offset) { _, starter in
                        Button(starter.text) { model.pick(starter) }
                            .buttonStyle(.bordered)
                            .controlSize(.large)
                    }
                }
            }
            .padding(12)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    /// The suggestions in runs that share a heading.
    var groups: [(heading: String, items: [StarterData])] {
        var out: [(heading: String, items: [StarterData])] = []
        for starter in words.starters {
            if let last = out.last, last.heading == starter.group {
                out[out.count - 1].items.append(starter)
            } else {
                out.append((starter.group, [starter]))
            }
        }
        return out
    }
}
