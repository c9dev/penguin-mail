import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The mailing lists a card asks to leave, each with a box to tick. A list
/// whose page is still being read cannot be ticked yet; one that leaves by
/// mail shows the whole message it would send, address first, so nothing
/// is sent that was not seen.
struct UnsubscribeLines: View {
    let card: CardData
    let model: AssistantModel

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(Array(card.lines.enumerated()), id: \.offset) { index, line in
                Toggle(
                    isOn: Binding(
                        get: { line.ticked },
                        set: { model.tick(card: card.id, line: index, $0) })
                ) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(line.name).bold()
                        Text(line.text).font(.callout).foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                        if let request = line.request {
                            Text(Self.text(of: request))
                                .font(.system(.caption, design: .monospaced))
                                .foregroundStyle(.secondary)
                                .textSelection(.enabled)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }
                .disabled(!line.ready || card.answer != nil)
            }
        }
    }

    /// The message a line would send, every part of it whole.
    static func text(of request: RequestData) -> String {
        [request.to, request.subject, request.body].joined(separator: "\n")
    }
}
