import AppKit
import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Which Penguin Mail this is, who made it, and where to read about it,
/// as the GTK About window has it. The Mac app has no update button: it is
/// updated where it came from.
public struct AboutView: View {
    let model: AboutModel
    @Environment(\.openURL) private var openURL

    public init(model: AboutModel) { self.model = model }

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
                    Text(tr("Penguin Mail")).font(.largeTitle.weight(.semibold))
                    if let url = URL(string: about.developerUrl) {
                        Link(about.developer, destination: url)
                    }
                    Text(about.version).foregroundStyle(.secondary).padding(.top, 4)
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
    }
}
