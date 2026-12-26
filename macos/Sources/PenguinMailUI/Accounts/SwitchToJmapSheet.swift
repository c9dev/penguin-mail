import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Switch to JMAP: what the switch changes and keeps, the secret the JMAP
/// sign-in needs, and the sign-in on the server's own page.
public struct SwitchToJmapSheet: View {
    @Bindable var sheet: SwitchToJmap
    let dismiss: () -> Void
    @Environment(\.openURL) private var openURL

    public init(sheet: SwitchToJmap, dismiss: @escaping () -> Void) {
        self.sheet = sheet
        self.dismiss = dismiss
    }

    public var body: some View {
        VStack(spacing: 0) {
            Text(tr("Switch to JMAP")).font(.headline).padding(.top, 16)
            if let offer = sheet.offer {
                Form {
                    infoSection(tr("What changes"), offer.changes)
                    infoSection(tr("What stays"), offer.stays)
                    if sheet.phase == .waitingForBrowser {
                        waiting(offer)
                    } else {
                        secretSection(offer)
                        if sheet.browserAvailable { browserSection(offer) }
                        if let help = offer.help { helpSection(help) }
                    }
                    if sheet.phase == .running { running }
                    if let failure = sheet.failure { failureRow(failure) }
                }
                .formStyle(.grouped)
            } else {
                ProgressView().frame(maxHeight: .infinity)
            }
            HStack {
                Button(tr("Cancel")) { dismiss() }
                    .disabled(sheet.phase != .offer)
                    .keyboardShortcut(.cancelAction)
                Spacer()
                Button(tr("Switch")) { Task { await sheet.switchNow() } }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
                    .disabled(!sheet.canSwitch)
            }
            .padding(16)
        }
        .frame(width: 480, height: 640)
    }

    private func infoSection(_ title: String, _ rows: [SwitchRowData]) -> some View {
        Section(title) {
            ForEach(rows, id: \.title) { row in
                Label {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(row.title)
                        Text(row.subtitle).font(.caption).foregroundStyle(.secondary)
                    }
                } icon: {
                    Image(systemName: Self.symbol(row.icon)).foregroundStyle(.secondary)
                }
                .accessibilityElement(children: .combine)
            }
        }
    }

    private func secretSection(_ offer: SwitchOffer) -> some View {
        Section {
            SecureField(offer.secretTitle, text: $sheet.secret)
                .onSubmit { if sheet.canSwitch { Task { await sheet.switchNow() } } }
                .disabled(sheet.phase != .offer)
        } footer: {
            Text(offer.sentTo)
        }
    }

    private func browserSection(_ offer: SwitchOffer) -> some View {
        Section {
            Button {
                Task { await sheet.signInWithBrowser() }
            } label: {
                Label(tr("Sign In With Browser"), systemImage: "globe")
            }
            .disabled(sheet.phase != .offer)
            .accessibilityHint(offer.browserLine)
        } footer: {
            Text(offer.browserLine)
        }
    }

    private func helpSection(_ help: SwitchHelp) -> some View {
        Section {
            VStack(alignment: .leading, spacing: 6) {
                Text(help.heading).font(.headline)
                Text(help.body).font(.callout).foregroundStyle(.secondary)
                if let link = help.link, let url = URL(string: link.url) {
                    Button(link.label) { openURL(url) }.buttonStyle(.link)
                }
            }
        }
    }

    private func waiting(_ offer: SwitchOffer) -> some View {
        Section {
            VStack(spacing: 12) {
                HStack {
                    ProgressView().controlSize(.small)
                    Text(offer.waitingLine)
                }
                .accessibilityElement(children: .combine)
                HStack {
                    Button(tr("Open Page Again")) { sheet.openPageAgain() }
                        .disabled(sheet.pageURL == nil)
                    Button(tr("Cancel")) { sheet.cancelBrowser() }
                }
            }
            .frame(maxWidth: .infinity)
        }
    }

    private var running: some View {
        Section {
            HStack {
                ProgressView().controlSize(.small)
                Text(tr("Matching your mail…"))
            }
            .accessibilityElement(children: .combine)
        }
    }

    private func failureRow(_ failure: SwitchToJmap.Failure) -> some View {
        Section {
            VStack(alignment: .leading, spacing: 8) {
                Label(failure.line, systemImage: "exclamationmark.triangle")
                    .foregroundStyle(.red)
                if failure.again {
                    Button(tr("Try Again")) { Task { await sheet.switchNow() } }
                }
            }
        }
    }

    /// The symbol that stands for one of the app's own icon names.
    static func symbol(_ icon: String) -> String {
        switch icon {
        case "penguin-mail-inbox-symbolic": "tray"
        case "weather-overcast-symbolic": "cloud"
        case "penguin-mail-person-symbolic": "person.crop.circle"
        case "penguin-mail-flag-outline-symbolic": "flag"
        case "penguin-mail-calendar-symbolic": "calendar"
        default: "circle"
        }
    }
}
