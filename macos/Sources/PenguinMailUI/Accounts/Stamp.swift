import AppKit
import PenguinMailFFI
import SwiftUI

/// A provider's mark: its logo on white when the bundle carries one, else
/// its letter on its color, as Rust names them.
struct StampView: View {
    let stamp: StampData
    var size: CGFloat = 40

    var body: some View {
        ZStack {
            RoundedRectangle(cornerRadius: size * 0.22, style: .continuous)
                .fill(logo == nil ? Color(hex: stamp.colour) : Color.white)
            if let logo {
                Image(nsImage: logo)
                    .resizable()
                    .scaledToFit()
                    .padding(size * 0.16)
            } else {
                Text(stamp.letter)
                    .font(.system(size: size * 0.5, weight: .semibold, design: .rounded))
                    .foregroundStyle(.white)
            }
        }
        .frame(width: size, height: size)
        .overlay(
            RoundedRectangle(cornerRadius: size * 0.22, style: .continuous)
                .strokeBorder(.separator, lineWidth: 0.5)
        )
        // The title beside it says the same.
        .accessibilityHidden(true)
    }

    private var logo: NSImage? {
        guard let name = stamp.logo,
            let url = Bundle.main.url(forResource: name, withExtension: "png", subdirectory: "logos")
        else { return nil }
        return NSImage(contentsOf: url)
    }
}

extension Color {
    /// `#rrggbb`, as Rust writes a stamp's color. Anything else is gray.
    init(hex: String) {
        let digits = hex.trimmingCharacters(in: CharacterSet(charactersIn: "#"))
        guard digits.count == 6, let value = UInt32(digits, radix: 16) else {
            self = .gray
            return
        }
        self.init(
            red: Double((value >> 16) & 0xFF) / 255,
            green: Double((value >> 8) & 0xFF) / 255,
            blue: Double(value & 0xFF) / 255)
    }
}
