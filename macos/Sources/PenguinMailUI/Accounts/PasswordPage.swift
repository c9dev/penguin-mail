import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Step two: the servers found and the password for them. Sign In waits
/// until Rust says the form is ready. A JMAP server that takes a sign-in
/// on its own page leads with Sign In With Browser, the token one step
/// deeper.
struct PasswordPage: View {
    @Bindable var setup: AccountSetup
    let page: PasswordPageData
    @Environment(\.openURL) private var openURL

    var body: some View {
        ScrollView {
            VStack(spacing: 14) {
                StampView(stamp: page.stamp, size: 48)
                // A server that did not answer names itself over the page,
                // and says when the password stayed here.
                Text(setup.failure?.pageTitle ?? page.title).font(.title2.weight(.semibold))
                Text(setup.failure?.pageLede ?? page.lede)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                if let offer = setup.browserOffer { browser(offer) }
                if let hint = page.hint, setup.tokenOpen { AdviceCard(advice: hint) }
                if rows > 0 {
                    Form {
                        if page.asksName {
                            TextField(tr("Your Name"), text: $setup.name)
                        }
                        if setup.tokenOpen {
                            SecureField(page.fieldTitle, text: $setup.password)
                                .onSubmit { Task { await setup.signIn() } }
                            if page.offersToken {
                                Toggle(
                                    tr("Sign In With a Token"),
                                    isOn: Binding(
                                        get: { page.token },
                                        set: { on in Task { await setup.useToken(on) } }))
                            }
                        }
                        if page.asksDavPassword {
                            SecureField(tr("App Password for Calendar"), text: $setup.davPassword)
                                .help(
                                    tr(
                                        "Optional. Make an app password with calendar access in the provider's settings."
                                    ))
                        }
                    }
                    .formStyle(.grouped)
                    .scrollDisabled(true)
                    .frame(height: CGFloat(40 + 38 * rows))
                }
                servers
                if let pop3 = page.pop3Line {
                    OfferRow(
                        title: pop3, line: tr("Keep this account's mail on this computer alone"),
                        systemImage: "desktopcomputer"
                    ) { Task { await setup.usePop3() } }
                }
                if let imap = page.imapInstead {
                    OfferRow(title: imap.title, line: imap.line, systemImage: "tray.2") {
                        Task { await setup.useImapInstead() }
                    }
                }
                if let agree = page.agree {
                    Toggle(isOn: $setup.confirmed) {
                        VStack(alignment: .leading) {
                            Text(agree.title)
                            Text(agree.line).font(.caption).foregroundStyle(.secondary)
                        }
                    }
                    .toggleStyle(.checkbox)
                }
                if let failure = setup.failure { FailureCardView(card: failure) }
                Button(tr("Server Settings")) { Task { await setup.editServers() } }
                    .buttonStyle(.link)
                if setup.tokenOpen {
                    HStack {
                        if setup.isWorking { ProgressView().controlSize(.small) }
                        Button(tr("Sign In")) { Task { await setup.signIn() } }
                            .buttonStyle(.borderedProminent)
                            .controlSize(.large)
                            .keyboardShortcut(.defaultAction)
                            .disabled(!setup.canSignIn)
                    }
                }
            }
            .padding(24)
        }
    }

    /// The rows the form holds: the name, the secret with its switch, and
    /// the calendar's app password.
    private var rows: Int {
        var rows = page.asksName ? 1 : 0
        if setup.tokenOpen { rows += page.offersToken ? 2 : 1 }
        if page.asksDavPassword { rows += 1 }
        return rows
    }

    /// Sign In With Browser and the line under it. It leads the page while
    /// the token field is folded away behind "Use an API Token Instead".
    @ViewBuilder private func browser(_ offer: String) -> some View {
        VStack(spacing: 6) {
            Button { Task { await setup.signInWithBrowser() } } label: {
                Label(tr("Sign In With Browser"), systemImage: "globe")
                    .frame(maxWidth: 280)
            }
            .buttonStyle(BrowserButtonStyle(leads: !setup.tokenOpen))
            .controlSize(.large)
            .disabled(!setup.canSignInWithBrowser)
            .accessibilityHint(offer)
            Text(offer)
                .font(.callout)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
                .accessibilityHidden(true)
            if !setup.tokenOpen {
                Button { setup.openToken() } label: {
                    Label(tr("Use an API Token Instead"), systemImage: "key")
                }
                .buttonStyle(.link)
            }
        }
    }

    private var servers: some View {
        VStack(alignment: .leading, spacing: 6) {
            ForEach(page.servers, id: \.title) { row in
                HStack(alignment: .firstTextBaseline) {
                    Image(systemName: "lock").foregroundStyle(.secondary)
                    Text(row.title)
                    Spacer()
                    Text(row.line).foregroundStyle(.secondary).font(.callout)
                }
                .accessibilityElement(children: .combine)
            }
        }
        .padding(.horizontal, 12)
    }
}

/// The prominent style while Sign In With Browser leads the page, the
/// plain bordered one once the token field is open beside it.
private struct BrowserButtonStyle: PrimitiveButtonStyle {
    let leads: Bool

    func makeBody(configuration: Configuration) -> some View {
        if leads {
            Button(configuration).buttonStyle(.borderedProminent).keyboardShortcut(.defaultAction)
        } else {
            Button(configuration).buttonStyle(.bordered)
        }
    }
}

/// Another way in, one step deeper: Use IMAP Instead, or the POP3 server
/// the provider offers beside IMAP.
struct OfferRow: View {
    let title: String
    let line: String
    let systemImage: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 10) {
                Image(systemName: systemImage).foregroundStyle(.secondary).frame(width: 20)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                    Text(line).font(.caption).foregroundStyle(.secondary)
                }
                Spacer()
                Image(systemName: "chevron.right").foregroundStyle(.tertiary)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .padding(.horizontal, 12)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isButton)
    }
}

/// A line of advice with the page it points to.
struct AdviceCard: View {
    let advice: AdviceData
    @Environment(\.openURL) private var openURL

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(advice.title).font(.headline)
            Text(advice.body).font(.callout).foregroundStyle(.secondary)
            if let link = advice.link, let url = URL(string: link.url) {
                Button(link.label) { openURL(url) }.buttonStyle(.link)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(10)
        .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 8))
    }
}

/// Why a sign-in failed, in the server's words and Rust's, with the pages
/// that can help and the command that fixes it.
struct FailureCardView: View {
    let card: FailureCard
    @Environment(\.openURL) private var openURL

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Label(card.title, systemImage: "exclamationmark.triangle.fill")
                .font(.headline)
                .foregroundStyle(.orange)
            Text(card.body).font(.callout)
            if let said = card.said {
                Text(said)
                    .font(.system(.caption, design: .monospaced))
                    .foregroundStyle(.secondary)
                    .textSelection(.enabled)
            }
            ForEach(card.links, id: \.url) { link in
                if let url = URL(string: link.url) {
                    Button(link.label) { openURL(url) }.buttonStyle(.link)
                }
            }
            if let copy = card.copy {
                HStack {
                    Text(copy)
                        .font(.system(.caption, design: .monospaced))
                        .textSelection(.enabled)
                    Spacer()
                    Button(tr("Copy")) {
                        NSPasteboard.general.clearContents()
                        NSPasteboard.general.setString(copy, forType: .string)
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(10)
        .background(.orange.opacity(0.12), in: RoundedRectangle(cornerRadius: 8))
        .accessibilityElement(children: .contain)
        .accessibilityLabel(card.line)
    }
}
