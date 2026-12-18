import PenguinMailModel
import SwiftUI

/// The find bar over a conversation: the entry, the count Rust words, and
/// the two arrows. Return goes to the next match, Escape closes the bar.
struct FindBar: View {
    let find: FindModel
    @FocusState private var focused: Bool

    var body: some View {
        @Bindable var find = find
        HStack(spacing: 8) {
            TextField(tr("Find in the conversation"), text: $find.query)
                .textFieldStyle(.roundedBorder)
                .focused($focused)
                .onSubmit { Task { await find.step(forward: true) } }
                .onChange(of: find.query) { Task { await find.search() } }
                .accessibilityLabel(tr("Find in the conversation"))
            Text(find.label)
                .foregroundStyle(.secondary)
                .monospacedDigit()
                .frame(minWidth: 90, alignment: .leading)
                .accessibilityLabel(find.label)
            Button { Task { await find.step(forward: false) } } label: {
                Image(systemName: "chevron.up")
            }
            .accessibilityLabel(tr("Previous Match"))
            .help(tr("Previous Match"))
            Button { Task { await find.step(forward: true) } } label: {
                Image(systemName: "chevron.down")
            }
            .accessibilityLabel(tr("Next Match"))
            .help(tr("Next Match"))
            Button { find.close() } label: { Image(systemName: "xmark") }
                .accessibilityLabel(tr("Cancel"))
        }
        .buttonStyle(.borderless)
        .padding(8)
        .background(.bar)
        .onAppear { focused = true }
        .onExitCommand { find.close() }
    }
}
