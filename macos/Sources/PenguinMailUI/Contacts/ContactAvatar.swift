import ImageIO
import PenguinMailFFI
import SwiftUI

/// A face: the photo Rust names, read through ImageIO at the size it is
/// drawn, else Rust's initials on the hue Rust picked.
struct ContactAvatar: View {
    let face: ContactFaceData
    let palette: [String]
    var size: CGFloat = 32
    @State private var photo: CGImage?

    var body: some View {
        Group {
            if let photo {
                Image(decorative: photo, scale: 1).resizable().scaledToFill()
            } else {
                ZStack {
                    Color(hex: Int(face.hue) < palette.count ? palette[Int(face.hue)] : "#6f8396")
                    Text(face.initials)
                        .font(.system(size: size * 0.38, weight: .semibold))
                        .foregroundStyle(.white)
                }
            }
        }
        .frame(width: size, height: size)
        .clipShape(Circle())
        .accessibilityHidden(true)
        .task(id: face.file) { photo = await Self.read(face.file, size: size) }
    }

    /// The photo at `path` shrunk to twice `size` pixels, off the main
    /// thread. Nothing when there is no file or it will not decode.
    static func read(_ path: String?, size: CGFloat) async -> CGImage? {
        guard let path else { return nil }
        return await Task.detached(priority: .utility) {
            guard let data = try? Data(contentsOf: URL(fileURLWithPath: path)),
                pictureSmallEnough(bytes: data),
                let source = CGImageSourceCreateWithData(data as CFData, nil)
            else { return nil }
            let options: [CFString: Any] = [
                kCGImageSourceCreateThumbnailFromImageAlways: true,
                kCGImageSourceCreateThumbnailWithTransform: true,
                kCGImageSourceThumbnailMaxPixelSize: Int(size * 2),
            ]
            return CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary)
        }.value
    }
}

/// An account's chip: a dot in the account's color and its short name.
struct AccountChip: View {
    let chip: AccountChipData
    let palette: [String]

    var body: some View {
        HStack(spacing: 4) {
            Circle()
                .fill(Color(hex: Int(chip.color) < palette.count ? palette[Int(chip.color)] : "#6f8396"))
                .frame(width: 7, height: 7)
            Text(chip.short).font(.caption2).lineLimit(1)
        }
        .padding(.horizontal, 6).padding(.vertical, 2)
        .background(.quaternary, in: Capsule())
        .help(chip.full)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(chip.full)
    }
}
