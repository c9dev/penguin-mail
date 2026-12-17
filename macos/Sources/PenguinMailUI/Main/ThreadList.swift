import PenguinMailFFI
import PenguinMailModel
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
        // A double-click or Return opens the conversation in a window of
        // its own, and so does the row's menu. The menu acts on the row
        // clicked, which a right-click does not select, as in Mail.
        .contextMenu(forSelectionType: ThreadKey.self) { keys in
            if let key = keys.first {
                RowMenuItems(model: model, key: key)
            }
        } primaryAction: { keys in
            if let key = keys.first { model.openInWindow(key) }
        }
        .listStyle(.inset)
        .alternatingRowBackgrounds(.disabled)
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
        .safeAreaInset(edge: .top, spacing: 0) {
            // One line per account that needs the person, and the button
            // that acts on it. Rust words both.
            if !model.banners.isEmpty {
                VStack(spacing: 0) {
                    ForEach(model.banners, id: \.account) { banner in
                        HStack {
                            Label(banner.title, systemImage: "exclamationmark.triangle")
                                .foregroundStyle(.secondary)
                            Spacer()
                            Button(banner.button) { model.press(banner) }
                        }
                        .padding(8)
                        .background(.bar)
                    }
                }
            }
        }
        .navigationTitle(model.listTitle)
    }
}

/// The entries of one row's menu.
private struct RowMenuItems: View {
    let model: MainModel
    let key: ThreadKey

    var body: some View {
        let row = model.row(key)
        ForEach(Array(RowMenu.entries.enumerated()), id: \.offset) { _, entry in
            if let title = entry.title(flagged: row?.flagged == true, unread: row?.unread == true) {
                Button(title) { Task { await RowMenu.run(entry, on: key, in: model) } }
            } else {
                Divider()
            }
        }
    }
}

/// One row, as Mail draws it: the unread dot in a leading column, the
/// sender with the date trailing, the subject, and two lines of preview.
/// Text is shown as the core sent it, in whatever script, with the
/// writing direction left to the text itself.
private struct ThreadRowView: View {
    let row: ThreadRow

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 4) {
            Circle()
                .fill(row.unread ? Color.accentColor : .clear)
                .frame(width: 9, height: 9)
                .frame(width: 14)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 1) {
                HStack(alignment: .firstTextBaseline, spacing: 4) {
                    Text(row.from)
                        .font(.headline)
                        .fontWeight(row.unread ? .bold : .regular)
                        .lineLimit(1)
                    if row.count > 1 {
                        Text(row.count, format: .number)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .monospacedDigit()
                    }
                    Spacer(minLength: 6)
                    if row.attachments {
                        Image(systemName: "paperclip")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .accessibilityLabel(tr("Attachments"))
                    }
                    Text(dateText)
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
                HStack(alignment: .firstTextBaseline, spacing: 4) {
                    Text(row.subject)
                        .font(.subheadline)
                        .lineLimit(1)
                    Spacer(minLength: 6)
                    if row.flagged {
                        Image(systemName: "flag.fill")
                            .font(.caption)
                            .foregroundStyle(.orange)
                            .accessibilityLabel(tr("Flag"))
                    }
                }
                Text(row.snippet)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .lineLimit(2, reservesSpace: true)
            }
            .alignmentGuide(.listRowSeparatorLeading) { $0[.leading] }
        }
        .padding(.vertical, 5)
        .accessibilityElement(children: .combine)
        .accessibilityLabel(spoken)
    }

    /// The date as Mail's list gives it: the time today, "Yesterday", the
    /// weekday within the week, and the short date before that.
    private var dateText: String {
        let calendar = Calendar.current
        let now = Date()
        if calendar.isDateInToday(date) {
            return date.formatted(date: .omitted, time: .shortened)
        }
        if calendar.isDateInYesterday(date) {
            return tr("Yesterday")
        }
        if let week = calendar.date(byAdding: .day, value: -6, to: calendar.startOfDay(for: now)), date >= week,
            date <= now
        {
            return date.formatted(.dateTime.weekday(.wide))
        }
        return date.formatted(date: .numeric, time: .omitted)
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
