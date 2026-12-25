import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Skills: folders of instructions the assistant may use, each off until
/// turned on. Where scripts cannot run, the group says why, and no skill
/// offers Allow Network.
struct SkillsGroup: View {
    let model: AIOutsideModel

    var body: some View {
        if let skills = model.skills {
            Section {
                if let off = skills.off { note(off) }
                if let warning = skills.warning { note(warning) }
                if let empty = skills.empty { note(empty) }
                ForEach(skills.rows, id: \.id) { row in
                    VStack(alignment: .leading, spacing: 4) {
                        HStack(alignment: .firstTextBaseline) {
                            Toggle(
                                row.useName,
                                isOn: Binding(
                                    get: { row.enabled },
                                    set: { on in Task { await model.enable(row.id, on) } })
                            )
                            .labelsHidden()
                            VStack(alignment: .leading, spacing: 2) {
                                Text(row.name)
                                Text(row.line).font(.callout).foregroundStyle(.secondary)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }
                        if let network = row.network {
                            Toggle(
                                isOn: Binding(
                                    get: { network.allowed },
                                    set: { on in Task { await model.allowNetwork(row.id, on) } })
                            ) {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(network.title)
                                    Text(network.line).font(.callout).foregroundStyle(.secondary)
                                }
                            }
                            .padding(.leading, 28)
                        }
                    }
                }
                Button(skills.openLabel) { Task { await model.openFolder() } }
                    .help(skills.openTooltip)
                    .disabled(skills.off != nil)
                if let problem = model.folderProblem {
                    Text(problem).font(.callout).foregroundStyle(.red)
                }
            } header: {
                HStack {
                    Text(skills.title)
                    Spacer()
                    Text(skills.countLine)
                }
            } footer: {
                VStack(alignment: .leading, spacing: 2) {
                    Text(skills.aboutTitle).bold()
                    Text(skills.aboutLine)
                }
            }
        }
    }

    private func note(_ note: AiNoteData) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(note.title)
            Text(note.line).font(.callout).foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}
