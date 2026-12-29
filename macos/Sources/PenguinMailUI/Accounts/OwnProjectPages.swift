import AppKit
import PenguinMailFFI
import PenguinMailModel
import SwiftUI
import UniformTypeIdentifiers

/// One page of the setup for a Google project of the person's own: the
/// intro, six steps with their links, the key, and the warning Google
/// shows before it signs in.
struct OwnProjectPage: View {
    @Bindable var setup: AccountSetup
    let page: OwnStepPage
    let chooseFile: () async -> URL?
    @Environment(\.openURL) private var openURL

    var body: some View {
        ScrollView {
            VStack(spacing: 14) {
                if let caption = page.caption {
                    Text(caption).font(.caption).foregroundStyle(.secondary)
                }
                Text(page.heading).font(.title2.weight(.semibold)).multilineTextAlignment(.center)
                if let lede = page.lede {
                    Text(lede).foregroundStyle(.secondary).multilineTextAlignment(.center)
                }
                switch page.step {
                case .intro: intro
                case .file: file
                case .warning: warning
                default: steps
                }
                if !page.notes.isEmpty {
                    ForEach(page.notes, id: \.self) { note in
                        Text(note).font(.callout).foregroundStyle(.secondary)
                            .multilineTextAlignment(.center)
                    }
                }
                if page.number != nil, let url = URL(string: page.helpUrl) {
                    Button(tr("Steps look different?")) { openURL(url) }.buttonStyle(.link)
                }
                // The mail works already when the project is for the calendar.
                if setup.consenting == nil {
                    Button(tr("Use an app password instead")) {
                        Task { await setup.ownUseAppPassword() }
                    }
                    .buttonStyle(.link)
                }
            }
            .padding(24)
        }
    }

    // MARK: Intro and the six steps

    private var intro: some View {
        VStack(spacing: 12) {
            ForEach(Array(page.checklist.enumerated()), id: \.offset) { _, item in
                runs(item).multilineTextAlignment(.center)
            }
            HStack {
                Button(tr("I Already Have a Key")) { Task { await setup.ownGo(.file) } }
                Button(tr("Start")) { Task { await setup.ownGo(.project) } }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
            }
        }
    }

    private var steps: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let console = page.consoleUrl, let url = URL(string: console) {
                Button(tr("Open Google Cloud")) { openURL(url) }
                    .buttonStyle(.borderedProminent)
            }
            VStack(alignment: .leading, spacing: 8) {
                ForEach(Array(page.checklist.enumerated()), id: \.offset) { index, item in
                    HStack(alignment: .firstTextBaseline, spacing: 10) {
                        Text("\(index + 1)")
                            .font(.callout.monospacedDigit().weight(.semibold))
                            .frame(width: 22, height: 22)
                            .background(.quaternary, in: Circle())
                            .accessibilityHidden(true)
                        runs(item)
                    }
                    .accessibilityElement(children: .combine)
                }
            }
            ForEach(page.apiLinks, id: \.url) { link in
                if let url = URL(string: link.url) {
                    Button(link.label) { openURL(url) }.buttonStyle(.link)
                }
            }
            HStack {
                if setup.ownResumed {
                    Button(tr("Start over")) { Task { await setup.ownStartOver() } }
                }
                Spacer()
                Button(tr("Next")) { Task { await setup.ownNext(from: page.step) } }
                    .keyboardShortcut(.defaultAction)
            }
        }
    }

    // MARK: The key

    private var file: some View {
        VStack(spacing: 12) {
            VStack(spacing: 8) {
                Text(tr("Drop the file you downloaded here")).foregroundStyle(.secondary)
                Button(tr("Choose File…")) {
                    Task {
                        if let file = await chooseFile() { await setup.ownChoose(file: file) }
                    }
                }
            }
            .frame(maxWidth: .infinity, minHeight: 90)
            .background(
                RoundedRectangle(cornerRadius: 10)
                    .strokeBorder(style: StrokeStyle(lineWidth: 1, dash: [5]))
                    .foregroundStyle(.secondary)
            )
            .dropDestination(for: URL.self) { urls, _ in
                guard let file = urls.first else { return false }
                Task { await setup.ownChoose(file: file) }
                return true
            }
            DisclosureGroup(tr("Copy and paste instead")) {
                Form {
                    TextField(tr("Client ID"), text: $setup.ownId)
                    SecureField(tr("Client secret"), text: $setup.ownSecret)
                }
                .formStyle(.grouped)
                .scrollDisabled(true)
                .frame(height: 100)
                .onChange(of: setup.ownId) { Task { await setup.ownPasted() } }
                .onChange(of: setup.ownSecret) { Task { await setup.ownPasted() } }
            }
            if setup.ownReady {
                Label(tr("Ready: Penguin Mail project"), systemImage: "checkmark.circle.fill")
                    .foregroundStyle(.green)
            }
            if let problem = setup.ownProblem {
                Text(problem).foregroundStyle(.red).multilineTextAlignment(.center)
            }
            HStack {
                if setup.ownResumed {
                    Button(tr("Start over")) { Task { await setup.ownStartOver() } }
                }
                Button(tr("Sign in with Google")) { Task { await setup.ownSignInPressed() } }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
                    .disabled(!setup.ownReady && setup.ownId.isEmpty && setup.ownSecret.isEmpty)
            }
        }
    }

    // MARK: The warning

    private var warning: some View {
        VStack(spacing: 12) {
            ForEach(Array(page.checklist.enumerated()), id: \.offset) { _, item in
                runs(item).multilineTextAlignment(.center)
            }
            Button(tr("Sign in with Google")) { Task { await setup.ownSignIn() } }
                .buttonStyle(.borderedProminent)
                .keyboardShortcut(.defaultAction)
        }
    }

    /// Google's own words in bold, what to type in monospace.
    private func runs(_ runs: [TextRun]) -> Text {
        runs.reduce(Text("")) { text, run in
            switch run.style {
            case .plain: text + Text(run.text)
            case .bold: text + Text(run.text).bold()
            case .mono: text + Text(run.text).font(.system(.body, design: .monospaced))
            }
        }
    }
}
