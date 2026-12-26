import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The band above a message from a mailing list: the words, Unsubscribe
/// and a close button that hides the band for this sender.
struct ListBand: View {
    let unsubscribe: () -> Void
    let hide: () -> Void

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "envelope.badge")
                .foregroundStyle(.secondary)
                .accessibilityHidden(true)
            Text(tr("This message is from a mailing list"))
            Button(tr("Unsubscribe"), action: unsubscribe)
            Spacer()
            Button(action: hide) { Image(systemName: "xmark") }
                .buttonStyle(.borderless)
                .help(tr("Hide for This Sender"))
                .accessibilityLabel(tr("Hide the Mailing List Notice for This Sender"))
        }
        .padding(8)
        .background(.bar)
        .accessibilityElement(children: .contain)
    }
}

/// Rust's question before a list is left: each list and what leaving it
/// will do, and for a request mail the mail word for word. The address a
/// request goes to is shown whole, since it is the one thing to check.
struct UnsubscribeSheet: View {
    let question: UnsubscribeQuestion
    var working = false
    let answer: (Bool) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(question.heading).font(.headline)
            if let body = question.body {
                Text(body).foregroundStyle(.secondary)
            }
            VStack(alignment: .leading, spacing: 12) {
                ForEach(Array(question.lines.enumerated()), id: \.offset) { _, line in
                    VStack(alignment: .leading, spacing: 4) {
                        Text(line.name).font(.body.weight(.medium))
                        Text(line.text).foregroundStyle(.secondary)
                        if let request = line.request {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(request.to)
                                Text(request.subject)
                                if !request.body.isEmpty { Text(request.body).font(.callout) }
                            }
                            .textSelection(.enabled)
                            .padding(8)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(.quaternary, in: RoundedRectangle(cornerRadius: 6))
                        }
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .scrolls(past: 400)
            HStack {
                if working {
                    ProgressView().controlSize(.small)
                    if question.reads { Text(tr("Reading the page…")).foregroundStyle(.secondary) }
                }
                Spacer()
                Button(tr("Cancel")) { answer(false) }.keyboardShortcut(.cancelAction)
                    .disabled(working)
                Button(question.verb) { answer(true) }.keyboardShortcut(.defaultAction).seasonFilled()
                    .disabled(working)
            }
        }
        .padding(20)
        .frame(minWidth: 360, idealWidth: 420)
    }
}
