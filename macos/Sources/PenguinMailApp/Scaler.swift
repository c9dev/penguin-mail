import Foundation
import ImageIO
import PenguinMailFFI
import UniformTypeIdentifiers

/// Shrinks the pictures on the attachment rows for the core, with ImageIO,
/// which decodes a large photo at the size asked for without reading all
/// of it. Called on a worker thread.
final class ImageScaler: Scaler, @unchecked Sendable {
    func shrink(bytes: Data, edge: UInt32) -> Data? {
        let options = [kCGImageSourceShouldCache: false] as CFDictionary
        guard let source = CGImageSourceCreateWithData(bytes as CFData, options) else { return nil }
        let thumbnail: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: Int(edge),
        ]
        guard let image = CGImageSourceCreateThumbnailAtIndex(source, 0, thumbnail as CFDictionary) else {
            return nil
        }
        let out = NSMutableData()
        guard
            let target = CGImageDestinationCreateWithData(
                out, UTType.png.identifier as CFString, 1, nil)
        else { return nil }
        CGImageDestinationAddImage(target, image, nil)
        return CGImageDestinationFinalize(target) ? out as Data : nil
    }
}
