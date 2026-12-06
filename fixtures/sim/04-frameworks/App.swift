import AVFoundation
import AVKit
import CoreGraphics
import CoreVideo
import NaturalLanguage
import Photos
import QuartzCore
import Speech
import StoreKit
import SwiftUI
import UIKit
import UniformTypeIdentifiers

/// Every line is `name: value`. Real computations are checked by value; stubs
/// report that they are stubs, so the test also proves nothing pretends to work.
func report() -> [String] {
    var lines: [String] = []

    // CoreGraphics: real math.
    let t = CGAffineTransform(translationX: 10, y: 20).scaledBy(x: 2, y: 3)
    let p = CGPoint(x: 1, y: 1).applying(t)
    lines.append("cg: \(Int(p.x)),\(Int(p.y))")

    // CoreMedia: real time arithmetic.
    let time = CMTimeSubtract(CMTime(seconds: 2, preferredTimescale: 600), CMTime(value: 300, timescale: 600))
    lines.append("cmtime: \(CMTimeGetSeconds(time))")

    // UniformTypeIdentifiers: real hierarchy.
    let md = UTType(filenameExtension: "md")
    lines.append("uttype: \(md?.conforms(to: .plainText) == true) \(UTType.png.conforms(to: .image))")

    // CoreVideo: real pixel memory.
    let pool = CVPixelBufferPool(width: 4, height: 2)
    var buffer: CVPixelBuffer?
    let status = CVPixelBufferPoolCreatePixelBuffer(kCFAllocatorDefault, pool, &buffer)
    lines.append("cv: \(status == kCVReturnSuccess) \(buffer.map { CVPixelBufferGetBytesPerRow($0) } ?? -1)")

    // AVFoundation: no hardware.
    lines.append("av-camera: \(AVCaptureDevice.default(for: .video) == nil ? "none" : "device")")
    lines.append("av-auth: \(AVCaptureDevice.authorizationStatus(for: .video) == .denied ? "denied" : "other")")
    var writerError = "no error"
    do { _ = try AVAssetWriter(outputURL: URL(fileURLWithPath: "x.mov"), fileType: .mov) } catch {
        writerError = error.localizedDescription
    }
    lines.append("av-writer: \(writerError.contains("stub") ? "fails as stub" : "other")")
    lines.append("av-stub: \(AVCaptureSession.isOpenIOSSimulatorStub)")

    // Speech, StoreKit, Photos, NaturalLanguage: inert.
    lines.append("speech: \(SFSpeechRecognizer(locale: Locale(identifier: "en_US")) == nil ? "none" : "recognizer")")
    lines.append("store: \(Product.isOpenIOSSimulatorStub) photos: \(PHPhotoLibrary.isOpenIOSSimulatorStub)")
    let recognizer = NLLanguageRecognizer()
    recognizer.processString("hello there world")
    lines.append("nl: \(recognizer.dominantLanguage == nil ? "unknown" : "known")")

    // UIKit: values and view tree.
    let color = UIColor(red: 1, green: 0, blue: 0, alpha: 1).withAlphaComponent(0.5)
    let font = UIFontMetrics(forTextStyle: .body).scaledFont(for: .systemFont(ofSize: 17, weight: .semibold))
    let view = UIView(frame: CGRect(x: 0, y: 0, width: 10, height: 20))
    view.addSubview(UIView())
    lines.append("uikit: \(color.alpha) \(font.pointSize) \(view.subviews.count) \(view.bounds.height)")
    lines.append("localized: \(String(localized: "Count \(3)"))")
    return lines
}

@main
struct FrameworksApp: App {
    var body: some Scene {
        WindowGroup {
            VStack {
                ForEach(0..<report().count) { Text(report()[$0]) }
            }
        }
    }
}
