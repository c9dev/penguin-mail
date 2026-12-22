import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Step two: the servers found and the password for them. Sign In waits
/// until Rust says the form is ready.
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
                if let hint = page.hint { AdviceCard(advice: hint) }
                Form {
                    if page.asksName {
                        TextField(tr("Your Name"), text: $setup.name)
                    }
                    SecureField(page.fieldTitle, text: $setup.password)
                        .onSubmit { Task { await setup.signIn() } }
                }
                .formStyle(.grouped)
                .scrollDisabled(true)
                .frame(height: page.asksName ? 130 : 80)
                servers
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
                HStack {
                    if setup.isWorking { ProgressView().controlSize(.small) }
                    Button(tr("Sign In")) { Task { await setup.signIn() } }
                        .buttonStyle(.borderedProminent)
                        .controlSize(.large)
                        .keyboardShortcut(.defaultAction)
                        .disabled(!setup.canSignIn)
                }
            }
            .padding(24)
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
