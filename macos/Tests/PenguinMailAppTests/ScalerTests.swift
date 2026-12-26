import CoreGraphics
import Foundation
import ImageIO
import Testing

@testable import PenguinMailApp

/// The shrinker that gives the attachment rows their pictures.
struct ScalerTests {
    /// A solid picture, PNG unless `type` says otherwise, `width` by `height` pixels.
    func picture(width: Int, height: Int, type: String = "public.png") throws -> Data {
        let space = CGColorSpaceCreateDeviceRGB()
        let context = try #require(
            CGContext(
                data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0, space: space,
                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
        context.setFillColor(CGColor(red: 0.2, green: 0.4, blue: 0.8, alpha: 1))
        context.fill(CGRect(x: 0, y: 0, width: width, height: height))
        let image = try #require(context.makeImage())
        let out = NSMutableData()
        let target = try #require(CGImageDestinationCreateWithData(out, type as CFString, 1, nil))
        CGImageDestinationAddImage(target, image, nil)
        #expect(CGImageDestinationFinalize(target))
        return out as Data
    }

    func size(of png: Data) throws -> (Int, Int) {
        let source = try #require(CGImageSourceCreateWithData(png as CFData, nil))
        let image = try #require(CGImageSourceCreateImageAtIndex(source, 0, nil))
        return (image.width, image.height)
    }

    @Test func theScalerKeepsTheLongEdge() throws {
        let scaler = ImageScaler()
        let small = try #require(scaler.shrink(bytes: try picture(width: 400, height: 200), edge: 64))
        #expect(try size(of: small) == (64, 32))
        let tall = try #require(scaler.shrink(bytes: try picture(width: 100, height: 300), edge: 64))
        #expect(try size(of: tall) == (21, 64))
    }

    @Test func onlyTheUsualFormatsAreDecoded() throws {
        for type in ["public.jpeg", "com.compuserve.gif", "public.tiff"] {
            #expect(ImageScaler().shrink(bytes: try picture(width: 80, height: 40, type: type), edge: 64) != nil)
        }
        let rare = try picture(width: 80, height: 40, type: "com.adobe.photoshop-image")
        #expect(ImageScaler().shrink(bytes: rare, edge: 64) == nil)
    }

    @Test func bytesThatAreNoPictureGiveNothing() {
        #expect(ImageScaler().shrink(bytes: Data("not a picture".utf8), edge: 64) == nil)
        #expect(ImageScaler().shrink(bytes: Data(), edge: 64) == nil)
    }
}
