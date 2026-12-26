import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// A calendar file in a window of its own: the event card with its
/// calendar picker and Add, or the reason the file gave nothing.
public struct CalendarFileView: View {
    let model: CalendarFileModel
    @Environment(\.openURL) private var openURL

    public init(model: CalendarFileModel) {
        self.model = model
    }

    public var body: some View {
        Group {
            if let problem = model.problem {
                ContentUnavailableView {
                    Label(problem.title, systemImage: "calendar.badge.exclamationmark")
                } description: {
                    Text(problem.why)
                }
            } else if let card = model.card {
                ScrollView {
                    VStack(alignment: .leading, spacing: 12) {
                        EventCard(
                            card: card,
                            model: EventCardActions(
                                answer: { _, _, _ in },
                                propose: { _, _ in },
                                add: { target, picked in
                                    Task { await model.add(to: target, picked: picked) }
                                },
                                openInCalendar: {},
                                open: { link in
                                    if let url = URL(string: link) { openURL(url) }
                                },
                                showInCalendar: { Task { await model.showInCalendar() } },
                                grantAccess: {},
                                canAdd: model.canAdd))
                        if let note = model.note {
                            Text(note).font(.callout).foregroundStyle(.secondary)
                        }
                    }
                    .padding(12)
                }
            } else {
                ProgressView().controlSize(.small)
            }
        }
        .frame(minWidth: 420, minHeight: 200)
        .overlay(alignment: .bottom) {
            ToastBar(
                text: model.toast, turn: model.toastTurn, canUndo: false, undo: {},
                dismiss: { model.dismissToast() })
        }
        .navigationTitle(model.title)
    }
}
