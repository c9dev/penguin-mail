import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Other AI Apps: whether Claude Desktop, Claude Code and other MCP apps
/// on this computer may use the mail tools, and the settings to paste into
/// one. Where it cannot work the switch is off and says why.
struct OutsideAppsGroup: View {
    let model: AIOutsideModel

    var body: some View {
        if let outside = model.outside {
            Section {
                LabeledRow(title: outside.switchTitle, line: outside.switchLine) {
                    Toggle(
                        outside.switchTitle,
                        isOn: Binding(
                            get: { outside.on },
                            set: { on in Task { await model.setOutside(on) } })
                    )
                    .labelsHidden()
                    .toggleStyle(.switch)
                }
                .disabled(!outside.available)
                if model.showsSettings {
                    VStack(alignment: .leading, spacing: 6) {
                        Text(outside.settingsTitle)
                        Text(outside.settingsJson)
                            .font(.system(.callout, design: .monospaced))
                            .textSelection(.enabled)
                            .frame(maxWidth: .infinity, alignment: .leading)
                        Button(outside.copyLabel) { model.copySettings() }
                    }
                }
            } header: {
                Text(outside.title)
            } footer: {
                Text(outside.description)
            }
            .onAppear {
                model.announce = { AccessibilityNotification.Announcement($0).post() }
            }
        }
    }
}
