import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Settings > AI: how the assistant behaves. Each group is as Rust built
/// it, and a change goes back by its key; the groups that need servers
/// and keys come in the pages that follow.
struct AIPane: View {
    let model: SettingsModel

    var body: some View {
        Form {
            ConnectionsGroup(model: model.ai.connections)
            UsedForGroup(model: model.ai.connections)
            WebSearchGroup(model: model.ai.tools)
            McpGroup(model: model.ai.tools)
            SkillsGroup(model: model.ai.outside)
            OutsideAppsGroup(model: model.ai.outside)
            if let page = model.ai.page {
                PaneForm(
                    groups: [page.safety],
                    setSwitch: { key, on in Task { await model.ai.change(key, .on(on: on)) } },
                    choose: { _, _ in })
                AllowedGroup(model: model.ai, allowed: page.allowed)
                LanguageGroup(model: model.ai, language: page.language)
                PaneForm(
                    groups: [page.reasoning],
                    setSwitch: { _, _ in },
                    choose: { key, index in Task { await model.ai.change(key, .index(index: index)) } })
                ConversationGroup(model: model.ai, conversation: page.conversation)
            } else {
                ProgressView().frame(maxWidth: .infinity)
            }
        }
        .formStyle(.grouped)
        .task {
            await model.load(.ai)
            // Status lines move while the page is open: a server starts or
            // fails after the page was drawn.
            model.ai.tools.startRefreshing()
        }
        .onDisappear { model.ai.tools.stopRefreshing() }
    }
}

/// The tools the person answered Always Allow, each with a way back.
struct AllowedGroup: View {
    let model: AIPageModel
    let allowed: AllowedData

    var body: some View {
        if !allowed.tools.isEmpty {
            Section {
                ForEach(allowed.tools, id: \.key) { tool in
                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(tool.tool)
                            Text(tool.source).font(.callout).foregroundStyle(.secondary)
                        }
                        Spacer()
                        Button(tool.askAgain) { Task { await model.askAgain(tool) } }
                            .accessibilityLabel(tool.askAgainName)
                    }
                }
            } header: {
                Text(allowed.title)
            } footer: {
                Text(allowed.description)
            }
        }
    }
}

/// The language the answers come in: a picker, and for Other a field for
/// the name, which says why a name is refused.
struct LanguageGroup: View {
    let model: AIPageModel
    let language: AiLanguageData
    @State private var name = ""

    var body: some View {
        Section {
            LabeledRow(title: language.title, line: nil) {
                Picker(
                    language.title,
                    selection: Binding(
                        get: { Int(language.selected) },
                        set: { index in Task { await model.change("language", .index(index: UInt32(index))) } })
                ) {
                    ForEach(Array(language.labels.enumerated()), id: \.offset) { index, label in
                        Text(label).tag(index)
                    }
                }
                .labelsHidden()
                .fixedSize()
            }
            if language.showsName {
                TextField(language.nameTitle, text: $name)
                    .onSubmit { Task { await model.change(AIPageModel.languageName, .text(text: name)) } }
                    .onAppear { name = language.name }
                    .onChange(of: language.name) { _, now in name = now }
                if let error = model.languageError {
                    Text(error).font(.callout).foregroundStyle(.red)
                        .accessibilityLabel(error)
                }
            }
        } header: {
            Text(language.title)
        } footer: {
            Text(language.description)
        }
    }
}

/// What the conversation shows of the model's work, and how many steps it
/// may take on one question.
struct ConversationGroup: View {
    let model: AIPageModel
    let conversation: AiConversationData

    var body: some View {
        Section {
            ForEach(Array(conversation.details.rows.enumerated()), id: \.offset) { _, row in
                RowView(
                    row: row,
                    setSwitch: { key, on in Task { await model.change(key, .on(on: on)) } },
                    choose: { _, _ in })
            }
            let rounds = conversation.rounds
            LabeledRow(title: rounds.title, line: rounds.line) {
                HStack(spacing: 6) {
                    Text("\(rounds.value)").monospacedDigit()
                    Stepper(
                        rounds.title,
                        value: Binding(
                            get: { Int(rounds.value) },
                            set: { count in
                                Task { await model.change(rounds.key, .count(count: UInt32(count))) }
                            }),
                        in: Int(rounds.min)...Int(rounds.max)
                    )
                    .labelsHidden()
                }
            }
        } header: {
            Text(conversation.title)
        }
    }
}
