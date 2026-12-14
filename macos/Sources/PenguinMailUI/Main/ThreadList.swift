import PenguinMailFFI
import SwiftUI

/// The conversations of the mailbox on screen.
struct ThreadList: View {
    let model: MainModel

    var body: some View {
        List(selection: Binding(get: { model.selection }, set: { model.select(thread: $0) })) {
            ForEach(model.rows, id: \.key) { row in
                ThreadRowView(row: row)
                    .tag(row.key)
                    .onAppear {
                        if row.key == model.rows.last?.key { model.loadMore() }
                    }
            }
        }
        .overlay {
            switch model.listState {
            case .loading where model.rows.isEmpty:
                ProgressView(tr("Loading…"))
            case .failed(let reason):
                VStack {
                    Text(reason)
                    Button(tr("Try Again")) { model.reload() }
                }
            default:
                EmptyView()
            }
        }
        .navigationTitle(model.listTitle)
    }
}

/// One row. Text is shown as the core sent it, in whatever script, with
/// the writing direction left to the text itself.
private struct ThreadRowView: View {
    let row: ThreadRow

    var body: some View {
        HStack(alignment: .top, spacing: 6) {
            Circle()
                .fill(row.unread ? Color.accentColor : .clear)
                .frame(width: 8, height: 8)
                .padding(.top, 5)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                HStack {
                    Text(row.from)
                        .fontWeight(row.unread ? .semibold : .regular)
                        .lineLimit(1)
                    if row.count > 1 {
                        Text(row.count, format: .number)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                    Spacer()
                    Text(date, format: .dateTime.month(.abbreviated).day())
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                HStack {
                    Text(row.subject).lineLimit(1)
                    if row.flagged {
                        Image(systemName: "flag.fill").foregroundStyle(.orange)
                            .accessibilityLabel(tr("Flag"))
                    }
                    if row.attachments {
                        Image(systemName: "paperclip").foregroundStyle(.secondary)
                            .accessibilityLabel(tr("Attachments"))
                    }
                }
                Text(row.snippet)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .lineLimit(2)
            }
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .combine)
        .accessibilityLabel(spoken)
    }

    /// What VoiceOver reads: the unread dot is only a picture.
    private var spoken: String {
        fill(
            row.unread ? tr("Unread, {sender}, {subject}, {snippet}") : tr("{sender}, {subject}, {snippet}"),
            ["sender": row.from, "subject": row.subject, "snippet": row.snippet])
    }

    private var date: Date {
        Date(timeIntervalSince1970: TimeInterval(row.date) / 1000)
    }
}
