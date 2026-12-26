import AppKit
import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Which Penguin Mail this is, who made it, and where to read about it,
/// as the GTK About window has it, and whether a newer one is out.
public struct AboutView: View {
    let model: AboutModel
    let update: UpdateModel?
    @Environment(\.openURL) private var openURL

    public init(model: AboutModel, update: UpdateModel? = nil) {
        self.model = model
        self.update = update
    }

    /// What the bundle calls itself, so a preview says that it is one.
    private var name: String {
        Bundle.main.object(forInfoDictionaryKey: "CFBundleDisplayName") as? String ?? tr("Penguin Mail")
    }

    public var body: some View {
        ScrollView {
            if let about = model.about {
                VStack(spacing: 6) {
                    if let holiday = about.season {
                        SeasonMark(holiday: holiday, width: 128)
                    } else {
                        Image(nsImage: NSApp.applicationIconImage)
                            .resizable()
                            .frame(width: 128, height: 128)
                            .accessibilityHidden(true)
                    }
                    Text(name).font(.largeTitle.weight(.semibold))
                    if let url = URL(string: about.developerUrl) {
                        Link(about.developer, destination: url)
                    }
                    Text(about.version).foregroundStyle(.secondary).padding(.top, 4)
                    if let update { UpdateLine(update: update) }
                    Text(about.summary)
                        .multilineTextAlignment(.center)
                        .padding(.top, 10)
                    if let store = about.store {
                        // A path to copy, broken only after a "/".
                        Text(store.replacingOccurrences(of: "/", with: "/\u{200b}"))
                            .font(.caption.monospaced())
                            .textSelection(.enabled)
                            .multilineTextAlignment(.center)
                            .padding(.top, 10)
                        ForEach(about.keptHere, id: \.self) { line in
                            Text(line).font(.caption).foregroundStyle(.secondary)
                                .multilineTextAlignment(.center)
                        }
                    }
                    VStack(spacing: 0) {
                        ForEach(Array(about.links.enumerated()), id: \.offset) { index, link in
                            if index > 0 { Divider() }
                            Button {
                                if let url = URL(string: link.url) { openURL(url) }
                            } label: {
                                HStack {
                                    Text(link.title)
                                    Spacer()
                                    if let subtitle = link.subtitle {
                                        Text(subtitle).foregroundStyle(.secondary)
                                    }
                                    Image(systemName: "arrow.up.right.square")
                                        .foregroundStyle(.secondary)
                                        .accessibilityHidden(true)
                                }
                                .padding(.vertical, 8).padding(.horizontal, 12)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 8))
                    .padding(.top, 20)
                }
                .padding(24)
                .frame(maxWidth: .infinity)
            }
        }
        .frame(width: 380)
        .frame(minHeight: 420)
        .task { await model.load() }
        .task { await update?.refresh() }
    }
}

/// Whether a newer release is out, with the button for the next step: check,
/// install, restart.
private struct UpdateLine: View {
    let update: UpdateModel
    @Environment(\.openURL) private var openURL

    var body: some View {
        VStack(spacing: 6) {
            if let line = update.status?.line { words(line) }
            if let detail = update.status?.detail { words(detail).foregroundStyle(.secondary) }
            HStack {
                if let button = update.status?.button {
                    if button.suggested {
                        press(button).buttonStyle(.borderedProminent)
                    } else {
                        press(button)
                    }
                }
                if update.status?.busy == true { ProgressView().controlSize(.small) }
            }
            if let waiting = update.waiting { words(waiting).foregroundStyle(.secondary) }
            if update.status?.page != nil {
                Button(tr("Open Release Page")) { openURL(update.page) }.buttonStyle(.link)
            }
        }
        .controlSize(.small)
    }

    private func words(_ text: String) -> some View {
        Text(text).font(.callout).multilineTextAlignment(.center)
            .fixedSize(horizontal: false, vertical: true)
    }

    private func press(_ button: UpdateButtonData) -> some View {
        Button(button.title) {
            guard let step = button.step else { return }
            Task { await update.take(step) }
        }
        .disabled(button.step == nil)
    }
}
