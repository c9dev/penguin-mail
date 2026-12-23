import AppKit
import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Waiting for the person to finish in the browser: the numbered steps,
/// the time left, and the ways to go on.
struct BrowserPage: View {
    @Bindable var setup: AccountSetup
    let page: BrowserPageData
    let again: () -> Void
    @Environment(\.openURL) private var openURL

    var body: some View {
        ScrollView {
            VStack(spacing: 14) {
                StampView(stamp: page.stamp, size: 48)
                Text(page.title).font(.title2.weight(.semibold)).multilineTextAlignment(.center)
                Text(page.lede).foregroundStyle(.secondary).multilineTextAlignment(.center)
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(Array(page.steps.enumerated()), id: \.offset) { index, step in
                        HStack(alignment: .firstTextBaseline, spacing: 10) {
                            Text("\(index + 1)")
                                .font(.callout.monospacedDigit().weight(.semibold))
                                .frame(width: 22, height: 22)
                                .background(.quaternary, in: Circle())
                                .accessibilityHidden(true)
                            Text(step)
                        }
                        .accessibilityElement(children: .combine)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                if let problem = setup.projectProblem {
                    ProjectProblemCard(setup: setup, problem: problem)
                } else if let failure = setup.failure {
                    FailureCardView(card: failure)
                } else if setup.isWorking {
                    waiting
                }
                if setup.projectProblem == nil {
                    HStack {
                        // Nothing waits for the page while a cancel ends.
                        if setup.pageURL != nil && !setup.canceling {
                            Button(tr("Open Page Again")) { setup.openPageAgain() }
                            Button(tr("Copy Link")) {
                                guard let link = setup.pageURL else { return }
                                NSPasteboard.general.clearContents()
                                NSPasteboard.general.setString(link, forType: .string)
                                setup.copiedLink()
                            }
                        }
                        if setup.failure != nil && !setup.isWorking {
                            Button(tr("Try Again")) { again() }
                                .buttonStyle(.borderedProminent)
                        }
                        Button(setup.canceling ? tr("Canceling…") : tr("Cancel")) {
                            setup.cancelBrowser()
                        }
                        .disabled(setup.canceling)
                    }
                    if setup.linkWasCopied {
                        Text(tr("Link copied")).font(.caption).foregroundStyle(.secondary)
                            .accessibilityAddTraits(.updatesFrequently)
                    }
                }
                Text(page.note).font(.caption).foregroundStyle(.secondary)
            }
            .padding(24)
        }
    }

    private var waiting: some View {
        VStack(spacing: 6) {
            ProgressView().controlSize(.small)
            Text(tr("Waiting for your browser")).font(.headline)
            if let left = setup.timeLeft {
                Text(left).font(.callout.monospacedDigit()).foregroundStyle(.secondary)
            }
        }
        .accessibilityElement(children: .combine)
    }
}

/// The own project's failure, in Rust's words, with the page that helps and
/// the button back into the setup.
struct ProjectProblemCard: View {
    let setup: AccountSetup
    let problem: AccountSetup.ProjectProblem
    @Environment(\.openURL) private var openURL

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(problem.words)
            ForEach(problem.links, id: \.url) { link in
                if let url = URL(string: link.url) {
                    Button(link.label) { openURL(url) }.buttonStyle(.link)
                }
            }
            if let back = problem.back {
                Button(back.label) { Task { await setup.ownBack(back) } }
                    .buttonStyle(.borderedProminent)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(10)
        .background(.orange.opacity(0.12), in: RoundedRectangle(cornerRadius: 8))
    }
}

/// Offers an account its calendar and contacts.
struct ConsentPage: View {
    let setup: AccountSetup
    let account: Int64
    let warns: Bool

    var body: some View {
        VStack(spacing: 14) {
            Spacer()
            Text(tr("Add your Google Calendar and contacts?"))
                .font(.title2.weight(.semibold))
                .multilineTextAlignment(.center)
            Text(
                tr(
                    "Penguin Mail asks Google for your calendar, your contacts and the files it adds to Drive. Google will show its own screen. Your mail is already set up."
                )
            )
            .foregroundStyle(.secondary)
            .multilineTextAlignment(.center)
            if warns {
                Text(
                    tr(
                        "Google may say \"Google hasn't verified this app\". Click Advanced, then Go to Penguin Mail (unsafe)."
                    )
                )
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
            }
            Spacer()
            HStack {
                Button(tr("Not Now")) { setup.finished() }
                Button(tr("Continue to Google")) { Task { await setup.continueConsent(account: account) } }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
            }
        }
        .padding(24)
    }
}
