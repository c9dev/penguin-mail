import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Mail's Security button: Sign and Encrypt where the computer has an
/// engine for them, and Request Read Receipt. While the message goes out
/// signed or encrypted the button wears the shield that says so.
struct SecurityMenu: View {
    @Bindable var model: ComposeModel

    var body: some View {
        let offered = model.protection?.offered == true
        let shield = model.protection?.shield
        Menu {
            if offered {
                Toggle(
                    tr("Sign"),
                    isOn: Binding(
                        get: { model.sign },
                        set: { on in Task { await model.chooseSign(on) } }))
                Toggle(
                    tr("Encrypt"),
                    isOn: Binding(
                        get: { model.encrypt },
                        set: { on in Task { await model.chooseEncrypt(on) } })
                )
                .disabled(model.protection?.canEncrypt != true && !model.encrypt)
                // A menu item says nothing past its label, so the reason
                // Encrypt cannot be chosen stands under it.
                if let note = model.protection?.note, !note.isEmpty {
                    Text(note)
                }
                Divider()
            }
            Toggle(
                tr("Request Read Receipt"),
                isOn: Binding(get: { model.receipt }, set: { model.setReceipt($0) }))
        } label: {
            Label(shield?.said ?? tr("Security"), systemImage: Self.symbol(for: shield))
        }
        .disabled(model.phase != .editing)
        .help(shield?.said ?? tr("Security"))
        .accessibilityLabel(shield?.said ?? tr("Security"))
    }

    /// The symbol for a shield: Rust names the GTK icon, and a Mac draws its own.
    static func symbol(for shield: ProtectionShield?) -> String {
        switch shield?.icon {
        case "security-high-symbolic": "checkmark.seal.fill"
        case "channel-secure-symbolic": "lock.fill"
        default: "lock"
        }
    }
}
