import AppKit
import PenguinMailFFI

/// A picture in the body: an image drawn in the line, which is called by
/// its alt text to VoiceOver and to Rust.
enum PictureAttachment {
    /// The widest a picture is drawn in the body, in points. The message
    /// goes out at its own size; this is how it is shown while it is written.
    static let widest: CGFloat = 320

    static func drawn(
        _ image: NSImage, source: String, alt: String,
        attributes: [NSAttributedString.Key: Any]
    ) -> NSAttributedString {
        let attachment = NSTextAttachment()
        let shown = image.copy() as? NSImage ?? image
        shown.accessibilityDescription = alt
        attachment.image = shown
        let size = shown.size
        if size.width > widest, size.width > 0 {
            attachment.bounds = CGRect(
                x: 0, y: 0, width: widest, height: (size.height * widest / size.width).rounded())
        }
        var attributes = attributes
        attributes[BodyKey.alt] = alt
        let drawn = NSMutableAttributedString(attachment: attachment)
        drawn.addAttributes(attributes, range: NSRange(location: 0, length: drawn.length))
        return drawn
    }

    /// The image a run stands for, if it is one drawn as an image.
    static func isDrawn(_ attributes: [NSAttributedString.Key: Any]) -> Bool {
        attributes[.attachment] is NSTextAttachment && attributes[BodyKey.picture] != nil
    }
}

extension NSImage {
    /// A picture someone sent, or nil when it is none or too large to draw.
    convenience init?(sent data: Data) {
        guard pictureSmallEnough(bytes: data) else { return nil }
        self.init(data: data)
        guard fitsInMemory else { return nil }
    }

    /// Whether it can be drawn at its own size, up to the 8192 by
    /// 8192 pixels Rust allows. An SVG says its size only once it is open.
    private var fitsInMemory: Bool {
        representations.allSatisfy { rep in
            let wide = rep.pixelsWide > 0 ? Double(rep.pixelsWide) : rep.size.width
            let high = rep.pixelsHigh > 0 ? Double(rep.pixelsHigh) : rep.size.height
            return wide * high <= 8192 * 8192
        }
    }

    /// The picture as PNG data, or nil when it is too large to draw.
    var pngData: Data? {
        guard fitsInMemory, let tiff = tiffRepresentation, let bitmap = NSBitmapImageRep(data: tiff) else { return nil }
        return bitmap.representation(using: .png, properties: [:])
    }
}
