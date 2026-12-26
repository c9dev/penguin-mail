import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The two switches that apply to the next question: the MCP servers and
/// the skills the assistant may use, and Rust's footer saying where they
/// are set up.
struct ToolsPopover: View {
    let model: AssistantModel
    let words: AssistantWords

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ForEach(Array(words.tools.enumerated()), id: \.offset) { index, tool in
                Toggle(isOn: binding(index)) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(tool.title)
                        Text(tool.description).font(.caption).foregroundStyle(.secondary)
                    }
                }
            }
            Divider()
            Text(words.toolsFooter).font(.caption).foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(12)
        .frame(width: 300)
    }

    /// MCP Servers is the first switch, Skills the second.
    private func binding(_ index: Int) -> Binding<Bool> {
        Binding(
            get: { index == 0 ? model.mcp : model.skills },
            set: { now in
                if index == 0 {
                    model.setTools(mcp: now, skills: model.skills)
                } else {
                    model.setTools(mcp: model.mcp, skills: now)
                }
            })
    }
}
