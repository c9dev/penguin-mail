import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// A holiday's scene. It plays when it comes into view and when its window
/// comes forward, for as long as Rust owes it frames, then keeps the last
/// one, so an idle window draws nothing. Still art, and art on a Mac that
/// asks for less motion, shows Rust's frame at rest.
struct SeasonSceneView: View {
    let holiday: HolidayKind
    var moves = false
    /// Leaves out what only falls: the tiles in Settings.
    var still = false
    /// Counts the bursts, and takes the one owed.
    var bursts = 0
    var takeBurst: () -> Bool = { false }

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.displayScale) private var displayScale
    @Environment(\.controlActiveState) private var active
    @State private var art: SeasonArt?
    @State private var width: CGFloat = 0
    @State private var began: Date?
    @State private var burstBegan: Date?
    @State private var playing = false

    var body: some View {
        TimelineView(.animation(paused: !playing)) { time in
            if let art {
                let frame = frame(of: art, at: time.date)
                Canvas { context, room in art.draw(frame, in: context, room: room) }
                    .onChange(of: frame.playing) { _, still in if !still { rest() } }
            } else {
                Color.clear
            }
        }
        .aspectRatio(520.0 / 300.0, contentMode: .fit)
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
        .task(id: want) {
            guard let want else { return }
            let had = art?.scene != nil && began != nil
            guard let made = await SeasonArt.make(want), !Task.isCancelled else { return }
            art = made
            // A new size or style keeps the motion going.
            if !had { play() }
        }
        .onChange(of: holiday) { began = nil }
        .onChange(of: moves) { play() }
        .onChange(of: active) { _, now in if now == .key { play() } }
        .onChange(of: bursts) { burst() }
        .onDisappear { playing = false; began = nil; burstBegan = nil }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    private var want: SeasonArt.Want? {
        guard width >= 1 else { return nil }
        // In eighths, so a column dragged wider does not draw the art anew
        // at every point.
        let scale = (Double(width) / 520 * displayScale * 8).rounded(.up) / 8
        return SeasonArt.Want(holiday: holiday, dark: colorScheme == .dark, scale: scale, still: still)
    }

    private func frame(of art: SeasonArt, at now: Date) -> SeasonFrame {
        guard moves, !still, let began else { return art.scene.frame(seconds: nil, burst: nil) }
        // The timeline's first date can be a moment before the start.
        let since = { (then: Date) in max(0, now.timeIntervalSince(then)) }
        return art.scene.frame(seconds: since(began), burst: burstBegan.map(since))
    }

    private func play() {
        guard art != nil, moves, !still else {
            _ = takeBurst()
            began = nil
            playing = false
            return
        }
        began = .now
        playing = true
        burst()
    }

    private func burst() {
        // Without the art yet, the burst waits for it.
        guard art != nil, takeBurst(), moves, !still else { return }
        burstBegan = .now
        playing = true
    }

    private func rest() {
        playing = false
        burstBegan = nil
    }
}

/// The scene with Rust's greeting and line under it, in place of an empty
/// pane's symbol.
struct SeasonPage: View {
    let dress: SeasonData
    let words: SeasonWordsData
    var title: Font = .title.weight(.heavy)
    var bursts = 0
    var takeBurst: () -> Bool = { false }

    var body: some View {
        VStack(spacing: 6) {
            SeasonSceneView(
                holiday: dress.holiday, moves: dress.moves, bursts: bursts, takeBurst: takeBurst)
                .frame(maxWidth: 300)
                .padding(.bottom, 2)
            Text(words.heading).font(title).multilineTextAlignment(.center)
            Text(words.line).foregroundStyle(.secondary).multilineTextAlignment(.center)
        }
        .padding(.horizontal, 20)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .accessibilityElement(children: .combine)
    }
}

/// The hatted mark.
struct SeasonMark: View {
    let holiday: HolidayKind
    let width: CGFloat
    @Environment(\.displayScale) private var displayScale

    var body: some View {
        let corner = seasonCorner()
        let height = width * corner.height / corner.width
        Group {
            if let picture = Self.picture(holiday, width: width * displayScale, height: height * displayScale) {
                Image(decorative: picture, scale: displayScale).resizable()
            }
        }
        .frame(width: width, height: height)
        .accessibilityHidden(true)
    }

    private static func picture(_ holiday: HolidayKind, width: CGFloat, height: CGFloat) -> CGImage? {
        bitmap(svg: seasonIcon(holiday: holiday), width: Int(width.rounded()), height: Int(height.rounded()))
    }
}

/// The dressed-up penguin peeking over the top edge of the Next event
/// card. It hops in from behind the card when it appears or the season
/// changes, along Rust's curve, then stays.
struct SeasonCorner: View {
    let dress: SeasonData
    @State private var progress = 1.0

    var body: some View {
        let corner = seasonCorner()
        SeasonMark(holiday: dress.holiday, width: corner.width)
            .modifier(Hop(progress: progress))
            // Its feet reach a little below the card's edge, where the row
            // ends and cuts it.
            .frame(height: corner.height - corner.lower, alignment: .top)
            .frame(maxWidth: .infinity, alignment: .trailing)
            .padding(.trailing, 16)
            .clipped()
            .allowsHitTesting(false)
            .onChange(of: dress.holiday, initial: true) { hop(corner.hopSeconds) }
    }

    private func hop(_ seconds: Double) {
        guard dress.moves else {
            progress = 1
            return
        }
        progress = 0
        withAnimation(.linear(duration: seconds)) { progress = 1 }
    }

    private struct Hop: ViewModifier, Animatable {
        nonisolated(unsafe) var progress: Double
        nonisolated var animatableData: Double {
            get { progress }
            set { progress = newValue }
        }

        func body(content: Content) -> some View {
            content.offset(y: seasonCornerSunk(progress: progress))
        }
    }
}

/// The Holidays group of Settings > Appearance: a tile for each holiday
/// with its scene, this year's dates and a switch.
struct HolidaysSection: View {
    let holidays: HolidaysData
    let set: (String, Bool) -> Void

    var body: some View {
        Section {
            LazyVGrid(
                columns: Array(repeating: GridItem(.flexible(), spacing: 10), count: 3), spacing: 10
            ) {
                ForEach(holidays.tiles, id: \.key) { tile in
                    HolidayTile(tile: tile, set: { set(tile.key, $0) })
                }
            }
            .padding(.vertical, 4)
            .disabled(!holidays.enabled)
            .opacity(holidays.enabled ? 1 : 0.5)
        } header: {
            Text(holidays.title)
        } footer: {
            Text(holidays.description)
        }
    }
}

struct HolidayTile: View {
    let tile: HolidayTileData
    let set: (Bool) -> Void

    var body: some View {
        VStack(spacing: 0) {
            SeasonSceneView(holiday: tile.holiday, still: true)
                .grayscale(tile.on ? 0 : 1)
                .opacity(tile.on ? 1 : 0.4)
            HStack(spacing: 6) {
                VStack(alignment: .leading, spacing: 1) {
                    Text(tile.name).font(.callout.weight(.semibold))
                    Text(tile.dates).font(.caption).foregroundStyle(.secondary)
                }
                .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
                Toggle(tile.name, isOn: Binding(get: { tile.on }, set: set))
                    .labelsHidden().toggleStyle(.switch).controlSize(.mini)
            }
            .padding(.horizontal, 10).padding(.vertical, 8)
        }
        .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 8))
        .clipShape(RoundedRectangle(cornerRadius: 8))
    }
}

extension EnvironmentValues {
    /// The season's color for fills under white text and as an icon or text
    /// on the window, while one dresses the main window.
    @Entry var seasonFill: Color?
    @Entry var seasonText: Color?

    /// The color of a chosen chip, an unread dot and other fills: the
    /// season's, else the system's.
    var accent: Color { seasonFill ?? .accentColor }
    /// The same color as an icon or as text.
    var accentText: Color { seasonText ?? .accentColor }
}

/// Dresses the main window in the season's color, or leaves it the
/// system's. It sets no tint for the whole window: a tint colors plain
/// buttons too, which stay neutral, as in the GTK app. The selected row
/// stays the system's own, which AppKit draws.
struct SeasonColor: ViewModifier {
    let accent: SeasonAccentData?
    @Environment(\.colorScheme) private var colorScheme

    func body(content: Content) -> some View {
        content
            .environment(\.seasonFill, accent.map { Color(hex: $0.fill) })
            .environment(\.seasonText, accent.map { Color(hex: colorScheme == .dark ? $0.darkText : $0.text) })
    }
}

extension View {
    /// The season's color on a filled button, such as a sheet's default
    /// one. Out of season the button keeps the system's.
    func seasonFilled() -> some View { modifier(SeasonFilled()) }
}

private struct SeasonFilled: ViewModifier {
    @Environment(\.seasonFill) private var fill

    func body(content: Content) -> some View { content.tint(fill) }
}
