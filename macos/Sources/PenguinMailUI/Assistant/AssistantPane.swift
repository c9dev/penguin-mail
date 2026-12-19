import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The assistant: the chat, or what to do first when there is no
/// connection to ask. The question box, the header and the windows that
/// hold it come with the tasks after this one.
public struct AssistantPane: View {
    let model: AssistantModel

    public init(model: AssistantModel) {
        self.model = model
    }

    public var body: some View {
        Group {
            if model.setup, let words = model.words {
                ContentUnavailableView {
                    Text(words.setupTitle)
                } description: {
                    Text(words.setupBody)
                }
            } else if model.entries.isEmpty, let words = model.words {
                Text(words.intro)
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .padding()
            } else {
                TranscriptView(model: model)
            }
        }
        .onAppear {
            model.announce = { text in
                AccessibilityNotification.Announcement(text).post()
            }
        }
        .task { await model.start() }
    }
}
