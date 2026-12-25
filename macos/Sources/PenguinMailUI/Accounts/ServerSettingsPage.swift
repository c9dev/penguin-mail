import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Server Settings: the incoming and outgoing servers typed by hand. Rust
/// moves the ports as the protocol and the security change.
struct ServerSettingsPage: View {
    @Bindable var setup: AccountSetup

    var body: some View {
        VStack(spacing: 0) {
            Form {
                if let note = setup.serverNote {
                    Section { Text(note).foregroundStyle(.secondary) }
                }
                Section(tr("Incoming")) {
                    Picker(
                        tr("Protocol"),
                        selection: Binding(
                            get: { setup.server.protocol },
                            set: { kind in Task { await setup.choose(protocol: kind) } })
                    ) {
                        Text("IMAP").tag(ProtocolKind.imap)
                        Text("POP3").tag(ProtocolKind.pop3)
                        Text("JMAP").tag(ProtocolKind.jmap)
                    }
                    fields(
                        $setup.server.incoming, outgoing: false,
                        host: setup.server.protocol == .jmap ? tr("Session URL") : tr("Server"))
                    if setup.server.protocol == .pop3 { removal }
                }
                if setup.server.protocol != .jmap {
                    Section(tr("Outgoing")) {
                        fields($setup.server.outgoing, outgoing: true, host: tr("Server"))
                        SecureField(tr("Password"), text: $setup.server.smtpSecret)
                    }
                }
            }
            .formStyle(.grouped)
            if let problem = setup.serverProblem {
                Text(problem).foregroundStyle(.red).padding(.horizontal)
            }
            HStack {
                if setup.isWorking { ProgressView().controlSize(.small) }
                Button(setup.isWorking ? tr("Looking Up…") : tr("Use These Settings")) {
                    Task { await setup.useServers() }
                }
                .buttonStyle(.borderedProminent)
                .controlSize(.large)
                .keyboardShortcut(.defaultAction)
                .disabled(setup.isWorking)
            }
            .padding(14)
        }
    }

    @ViewBuilder
    private func fields(_ server: Binding<ServerFields>, outgoing: Bool, host: String) -> some View {
        TextField(host, text: server.host)
        if setup.server.protocol != .jmap {
            TextField(
                tr("Port"),
                value: Binding(
                    get: { Int(server.wrappedValue.port) },
                    set: { server.wrappedValue.port = UInt16(clamping: $0) }), format: .number.grouping(.never))
            Picker(
                tr("Security"),
                selection: Binding(
                    get: { server.wrappedValue.security },
                    set: { kind in Task { await setup.choose(security: kind, outgoing: outgoing) } })
            ) {
                Text("TLS").tag(SecurityKind.tls)
                Text("STARTTLS").tag(SecurityKind.startTls)
            }
        }
        TextField(tr("User Name"), text: server.user)
    }

    private var removal: some View {
        VStack(alignment: .leading) {
            Picker(tr("Mail on the Server"), selection: $setup.server.removal) {
                ForEach(Array(zip(RemovalKind.all, setup.removalTitles)), id: \.0) { kind, title in
                    Text(title).tag(kind)
                }
            }
            .pickerStyle(.radioGroup)
            if setup.server.removal == .afterDays {
                Stepper(
                    value: Binding(
                        get: { Int(setup.server.days) },
                        set: {
                            setup.server.days = UInt32(max(1, $0))
                            Task { await setup.refreshRemovalTitles() }
                        }), in: 1...3650
                ) {
                    Text(setup.removalTitles.last ?? "")
                }
            }
        }
    }
}

extension RemovalKind {
    /// In the order Rust lists them.
    static let all: [RemovalKind] = [.leave, .afterDownloading, .afterDays]
}
