import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// What shows instead of the chat while no connection can answer: what
/// the assistant needs, and the way to Settings > AI to choose one.
struct SetupView: View {
    let model: AssistantModel
    let words: AssistantWords

    var body: some View {
        ContentUnavailableView {
            Label(words.setupTitle, systemImage: "sparkles")
        } description: {
            Text(words.setupBody)
        } actions: {
            Button(words.setupButton) { model.openSettings?() }
                .buttonStyle(.borderedProminent).seasonFilled()
        }
    }
}
