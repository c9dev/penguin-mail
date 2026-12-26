import CoreGraphics
import Foundation
import ImageIO
import Observation
import PenguinMailFFI
import UniformTypeIdentifiers

/// What a save does to the photo: leave it, take it away, or put the
/// square picture in its place.
public enum PhotoState: Equatable {
    case keep
    case remove
    case replace(Data)
}

/// A picked photo while its crop sheet is up: the picture, shrunk to at
/// most 1024 pixels a side, and where the square sits. Rust says which
/// square that is; the sheet cuts and scales it.
public struct PhotoCrop {
    public let image: CGImage
    public var zoom = 1.0
    public var x = 0.5
    public var y = 0.5
}

/// The contact form: what Rust opened it with, what the person typed, and
/// whether Save is on. Rust words and shapes everything (the sections, the
/// labels, the errors); this keeps the typing and hands it back.
@MainActor @Observable
public final class ContactFormModel {
    /// What Rust opened the form with.
    public let data: ContactFormData
    /// The values as typed.
    public var values: ContactValuesData {
        didSet { if values != oldValue { touched() } }
    }
    /// The account a new contact is saved to, an index into `data.targets`.
    public var target: Int
    /// What a save does to the photo.
    public private(set) var photo = PhotoState.keep
    /// Why the last save was refused, in Rust's words.
    public var error: String?
    /// A save is on its way.
    public private(set) var saving = false
    /// The picked photo's crop sheet, while it is up.
    public var crop: PhotoCrop?
    /// Rust's words for a photo that could not be opened, while they show.
    public var refusal: PhotoRefusalData?

    let mail: PenguinMail
    private let initial: ContactValuesData
    /// Tells the space whether typing would be lost. The space sets it.
    @ObservationIgnored var dirtyChanged: (Bool) -> Void = { _ in }
    @ObservationIgnored private var lastDirty = false

    init(data: ContactFormData, mail: PenguinMail) {
        self.data = data
        self.mail = mail
        target = min(Int(data.chosen), max(data.targets.count - 1, 0))
        // A new contact opens with the blank rows each section asks for.
        var values = data.values
        for section in data.sections where section.rows.count < Int(section.atLeast) {
            for _ in section.rows.count..<Int(section.atLeast) {
                Self.append(&values, section.kind)
            }
        }
        self.values = values
        initial = values
    }

    /// Whether this form makes a contact.
    public var isNew: Bool { data.new }

    /// Whether anything was typed or the photo changed.
    public var dirty: Bool { values != initial || photo != .keep }

    /// Whether Save is on: a new contact needs a name or an address and an
    /// account, as Rust says; a saved one needs a first change.
    public var canSave: Bool {
        guard !saving else { return false }
        if data.new { return mail.contactCanSaveNew(values: values, hasTarget: !data.targets.isEmpty) }
        return dirty
    }

    /// The account Save writes to: the one chosen for a new contact, the
    /// contact's own for a saved one.
    public var account: Int64? {
        if let editing = data.editing { return editing.account }
        return data.targets.indices.contains(target) ? data.targets[target].account : nil
    }

    private func touched() {
        error = nil
        let now = dirty
        if now != lastDirty {
            lastDirty = now
            dirtyChanged(now)
        }
    }

    // MARK: Rows

    /// How many rows the section has.
    public func count(_ kind: FormSectionKind) -> Int {
        switch kind {
        case .emails: values.emails.count
        case .phones: values.phones.count
        case .addresses: values.addresses.count
        case .urls: values.urls.count
        case .groups: values.groups.count
        case .dates: values.dates.count
        case .custom: values.custom.count
        }
    }

    /// The text in one cell: a plain row has one, a labeled row a label and
    /// a value, an address seven parts. Empty for a row that is gone:
    /// SwiftUI may read a removed row's field once more.
    public func text(_ kind: FormSectionKind, row: Int, part: Int = 0) -> String {
        guard has(kind, row: row, part: part) else { return "" }
        return switch kind {
        case .emails: values.emails[row]
        case .phones: values.phones[row]
        case .urls: values.urls[row]
        case .groups: values.groups[row]
        case .addresses: values.addresses[row][part]
        case .dates: part == 0 ? values.dates[row].label : values.dates[row].value
        case .custom: part == 0 ? values.custom[row].label : values.custom[row].value
        }
    }

    /// Whether the form holds that cell now.
    private func has(_ kind: FormSectionKind, row: Int, part: Int = 0) -> Bool {
        guard row >= 0, row < count(kind) else { return false }
        return kind != .addresses || values.addresses[row].indices.contains(part)
    }

    /// Puts what was typed in one cell. A row that is gone takes nothing.
    public func set(_ text: String, _ kind: FormSectionKind, row: Int, part: Int = 0) {
        guard has(kind, row: row, part: part) else { return }
        switch kind {
        case .emails: values.emails[row] = text
        case .phones: values.phones[row] = text
        case .urls: values.urls[row] = text
        case .groups: values.groups[row] = text
        case .addresses: values.addresses[row][part] = text
        case .dates:
            if part == 0 { values.dates[row].label = text } else { values.dates[row].value = text }
        case .custom:
            if part == 0 { values.custom[row].label = text } else { values.custom[row].value = text }
        }
    }

    /// Adds a blank row at the end.
    public func add(_ kind: FormSectionKind) {
        Self.append(&values, kind)
    }

    /// Takes one row away and leaves the others as they were.
    public func remove(_ kind: FormSectionKind, row: Int) {
        guard row >= 0, row < count(kind) else { return }
        switch kind {
        case .emails: values.emails.remove(at: row)
        case .phones: values.phones.remove(at: row)
        case .urls: values.urls.remove(at: row)
        case .groups: values.groups.remove(at: row)
        case .addresses: values.addresses.remove(at: row)
        case .dates: values.dates.remove(at: row)
        case .custom: values.custom.remove(at: row)
        }
    }

    private static func append(_ values: inout ContactValuesData, _ kind: FormSectionKind) {
        switch kind {
        case .emails: values.emails.append("")
        case .phones: values.phones.append("")
        case .urls: values.urls.append("")
        case .groups: values.groups.append("")
        case .addresses: values.addresses.append(Array(repeating: "", count: 7))
        case .dates: values.dates.append(ContactFieldData(label: "", value: ""))
        case .custom: values.custom.append(ContactFieldData(label: "", value: ""))
        }
    }

    // MARK: Photo

    /// What a save sends for the photo.
    var photoChange: PhotoChangeData {
        switch photo {
        case .keep: .keep
        case .remove: .remove
        case .replace(let png): .replace(png: png)
        }
    }

    /// Whether the contact has a photo now, with this form's changes.
    public var hasPhoto: Bool {
        switch photo {
        case .keep: data.hasPhoto
        case .remove: false
        case .replace: true
        }
    }

    /// Whether the photo is the one the contact has now.
    public var photoKept: Bool { photo == .keep }

    /// The photo the form puts in place of the old one, once it is cropped.
    public var newPhoto: CGImage? {
        guard case .replace(let png) = photo,
            let source = CGImageSourceCreateWithData(png as CFData, nil)
        else { return nil }
        return CGImageSourceCreateImageAtIndex(source, 0, nil)
    }

    /// Opens a picked file: its size is read before it is decoded, Rust says
    /// whether that is small enough, and a picture that fits goes to the
    /// crop sheet at most 1024 pixels a side. Anything else shows Rust's
    /// words.
    public func pick(_ url: URL) async {
        let mail = mail
        let image = await Task.detached(priority: .userInitiated) { () -> CGImage? in
            guard let size = (try? url.resourceValues(forKeys: [.fileSizeKey]))?.fileSize,
                let source = CGImageSourceCreateWithURL(url as CFURL, nil),
                let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
                let width = properties[kCGImagePropertyPixelWidth] as? Int,
                let height = properties[kCGImagePropertyPixelHeight] as? Int,
                mail.photoReadable(width: UInt32(width), height: UInt32(height), bytes: UInt64(size))
            else { return nil }
            return CGImageSourceCreateThumbnailAtIndex(
                source, 0,
                [
                    kCGImageSourceCreateThumbnailFromImageAlways: true,
                    kCGImageSourceCreateThumbnailWithTransform: true,
                    kCGImageSourceThumbnailMaxPixelSize: 1024,
                ] as CFDictionary)
        }.value
        if let image {
            crop = PhotoCrop(image: image)
        } else {
            refusal = mail.photoRefusal()
        }
    }

    /// The square of the picture being cropped, as Rust places it.
    public func square() -> SquareData? {
        guard let crop else { return nil }
        return mail.photoSquare(
            width: UInt32(crop.image.width), height: UInt32(crop.image.height), zoom: crop.zoom,
            x: crop.x, y: crop.y)
    }

    /// The face the crop keeps, at the size Rust names, drawn from Rust's
    /// square.
    public func cropped() -> CGImage? {
        guard let crop, let square = square() else { return nil }
        let rect = CGRect(x: square.left, y: square.top, width: square.side, height: square.side)
            .integral
            .intersection(CGRect(x: 0, y: 0, width: crop.image.width, height: crop.image.height))
        guard let piece = crop.image.cropping(to: rect) else { return nil }
        let side = Int(square.face)
        guard
            let context = CGContext(
                data: nil, width: side, height: side, bitsPerComponent: 8, bytesPerRow: 0,
                space: CGColorSpace(name: CGColorSpace.sRGB)!,
                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
        else { return nil }
        context.interpolationQuality = .high
        context.draw(piece, in: CGRect(x: 0, y: 0, width: side, height: side))
        return context.makeImage()
    }

    /// Use Photo: the cropped face, as PNG, becomes the photo a save sends.
    public func usePhoto() {
        defer { crop = nil }
        guard let face = cropped() else { return }
        let png = NSMutableData()
        guard
            let out = CGImageDestinationCreateWithData(png, UTType.png.identifier as CFString, 1, nil)
        else { return }
        CGImageDestinationAddImage(out, face, nil)
        guard CGImageDestinationFinalize(out) else { return }
        photo = .replace(png as Data)
        touched()
    }

    public func cancelCrop() { crop = nil }

    /// Remove Photo.
    public func removePhoto() {
        photo = .remove
        touched()
    }

    func saveStarted() { saving = true; error = nil }
    func saveEnded(_ words: String?) {
        saving = false
        if let words { error = words }
    }
}
