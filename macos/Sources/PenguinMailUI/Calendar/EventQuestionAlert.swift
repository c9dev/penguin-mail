import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The question a change of an event asks before it is written: Rust's
/// heading and body, its buttons with their looks, the occurrences to pick
/// from where it lists them and the check that sends the guests an update.
/// Escape gives Rust's close response, which is Cancel.
struct EventQuestionSheet: View {
    let changes: CalendarChanges
    let question: EventQuestionData
    @State private var scope: UInt32 = 0
    @State private var send = true

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(question.heading).font(.headline)
            if !question.body.isEmpty {
                Text(question.body).foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if !question.scopes.isEmpty {
                Picker("", selection: $scope) {
                    ForEach(question.scopes, id: \.index) { choice in
                        Text(choice.title).tag(choice.index)
                    }
                }
                .pickerStyle(.radioGroup).labelsHidden()
            }
            if let check = question.sendCheck {
                Toggle(check, isOn: $send)
            }
            HStack {
                Spacer()
                ForEach(question.responses, id: \.id) { response in
                    button(response)
                }
            }
        }
        .padding(20)
        .frame(width: 380)
        .onExitCommand { Task { await changes.cancelQuestion() } }
    }

    @ViewBuilder
    private func button(_ response: EventResponseData) -> some View {
        let press: () -> Void = {
            Task {
                await changes.answer(
                    response.id, scope: question.scopes.isEmpty ? nil : scope, send: send)
            }
        }
        switch response.look {
        case .destructive:
            Button(response.title, role: .destructive, action: press)
                .keyboardShortcut(response.id == question.defaultResponse ? .defaultAction : nil)
        case .suggested:
            Button(response.title, action: press)
                .keyboardShortcut(response.id == question.defaultResponse ? .defaultAction : nil)
                .buttonStyle(.borderedProminent).seasonFilled()
        case .plain:
            Button(response.title, action: press)
                .keyboardShortcut(response.id == question.defaultResponse ? .defaultAction : nil)
        }
    }
}

extension View {
    /// Puts the question a change of an event asks over the window.
    func eventQuestion(_ changes: CalendarChanges) -> some View {
        sheet(
            isPresented: Binding(
                get: { changes.question != nil },
                set: { if !$0 { Task { await changes.cancelQuestion() } } })
        ) {
            if let question = changes.question {
                EventQuestionSheet(changes: changes, question: question)
                    .interactiveDismissDisabled()
            }
        }
    }
}
