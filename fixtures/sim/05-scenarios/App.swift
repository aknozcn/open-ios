import AVFoundation
import Photos
import Speech
import StoreKit
import SwiftUI
import UserNotifications

// Camera, speech, purchase, photo and notification screens driven by an
// `openios.scenario.json`. Each button runs one screen's logic and appends what
// the app saw. Headless runs have no run loop for async work, so the buttons
// wait for it (a windowed app would use `Task` and `@State` instead).

final class Box<T>: @unchecked Sendable { var value: T? }

func waitFor<T: Sendable>(_ work: @escaping @Sendable () async -> T) -> T {
    let box = Box<T>()
    let done = DispatchSemaphore(value: 0)
    Task.detached {
        box.value = await work()
        done.signal()
    }
    done.wait()
    return box.value!
}

final class FrameCounter: AVCaptureVideoDataOutputSampleBufferDelegate {
    var count = 0
    var size = "0x0"
    var firstPixel = "none"
    var labelPixel = "none"

    func captureOutput(_ output: AVCaptureOutput, didOutput sampleBuffer: CMSampleBuffer, from connection: AVCaptureConnection) {
        count += 1
        guard count == 1, let buffer = CMSampleBufferGetImageBuffer(sampleBuffer),
              let base = CVPixelBufferGetBaseAddress(buffer) else { return }
        size = "\(CVPixelBufferGetWidth(buffer))x\(CVPixelBufferGetHeight(buffer))"
        let bytes = base.assumingMemoryBound(to: UInt8.self)
        firstPixel = "\(bytes[2]),\(bytes[1]),\(bytes[0])"  // BGRA to r,g,b
        // The corner of the burnt-in SIMULATED box: black over the white first bar.
        let row = CVPixelBufferGetHeight(buffer) - 19
        if row >= 0 {
            let o = row * CVPixelBufferGetBytesPerRow(buffer) + 4
            labelPixel = "\(bytes[o + 2]),\(bytes[o + 1]),\(bytes[o])"
        }
    }
}

func authName(_ status: AVAuthorizationStatus) -> String {
    switch status {
    case .notDetermined: "notDetermined"
    case .restricted: "restricted"
    case .denied: "denied"
    case .authorized: "authorized"
    @unknown default: "unknown"
    }
}

func cameraScreen() -> [String] {
    var lines = ["camera permission: \(authName(AVCaptureDevice.authorizationStatus(for: .video)))"]
    let granted = waitFor { await AVCaptureDevice.requestAccess(for: .video) }
    lines.append("camera access: \(granted ? "granted" : "refused")")
    guard let device = AVCaptureDevice.default(for: .video) else {
        lines.append("camera: no device")
        return lines
    }
    let session = AVCaptureSession()
    do {
        session.addInput(try AVCaptureDeviceInput(device: device))
    } catch {
        lines.append("camera input: refused")
        return lines
    }
    let counter = FrameCounter()
    let output = AVCaptureVideoDataOutput()
    output.setSampleBufferDelegate(counter, queue: DispatchQueue(label: "frames"))
    session.addOutput(output)
    session.startRunning()
    lines.append("camera frames: \(counter.count) of \(counter.size)")
    lines.append("camera pixel: \(counter.firstPixel)")
    lines.append("camera label pixel: \(counter.labelPixel)")
    session.stopRunning()
    return lines
}

final class Transcript: @unchecked Sendable {
    var texts: [String] = []
    var final: String?
    var failed = false
}

func speechScreen() -> [String] {
    var lines: [String] = []
    let status = SFSpeechRecognizer.authorizationStatus()
    lines.append("speech permission: \(status == .authorized ? "authorized" : status == .denied ? "denied" : "other")")
    guard let recognizer = SFSpeechRecognizer(locale: Locale(identifier: "en-US")) else {
        lines.append("speech: no recognizer")
        return lines
    }
    let transcript = Transcript()
    _ = recognizer.recognitionTask(with: SFSpeechAudioBufferRecognitionRequest()) { result, error in
        if error != nil { transcript.failed = true }
        guard let result else { return }
        transcript.texts.append(result.bestTranscription.formattedString)
        if result.isFinal { transcript.final = result.bestTranscription.formattedString }
    }
    if transcript.failed { lines.append("speech: refused") }
    lines.append("speech results: \(transcript.texts.count)")
    lines.append("speech final: \(transcript.final ?? "none")")
    return lines
}

func storeScreen() -> [String] {
    let ids = ["pro.monthly", "pro.yearly", "pro.unknown"]
    let products = waitFor { (try? await Product.products(for: ids)) ?? [] }
    var lines = ["store products: \(products.map { "\($0.id) \($0.displayPrice)" }.joined(separator: ", "))"]
    guard let product = products.first else { return lines }
    let outcome = waitFor { () async -> String in
        do {
            switch try await product.purchase() {
            case .success: return "success"
            case .userCancelled: return "cancelled"
            case .pending: return "pending"
            @unknown default: return "unknown"
            }
        } catch {
            return "failed"
        }
    }
    lines.append("store purchase: \(outcome)")
    let owned = waitFor { () async -> [String] in
        var ids: [String] = []
        for await entitlement in Transaction.currentEntitlements { ids.append(entitlement.unsafePayloadValue.productID) }
        return ids
    }
    lines.append("store entitled: \(owned.joined(separator: ", "))")
    return lines
}

func photosScreen() -> [String] {
    let status = waitFor { await PHPhotoLibrary.requestAuthorization(for: .readWrite) }
    var lines = ["photos permission: \(status == .authorized ? "authorized" : status == .denied ? "denied" : "other")"]
    let images = PHAsset.fetchAssets(with: .image, options: nil)
    let videos = PHAsset.fetchAssets(with: .video, options: nil)
    lines.append("photos: \(images.count) images, \(videos.count) videos")
    return lines
}

func notificationScreen() -> [String] {
    let granted = waitFor { (try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert])) ?? false }
    return ["notifications: \(granted ? "allowed" : "refused")"]
}

@main
struct ScenariosApp: App {
    // The state lives in the App: this runtime rebuilds child views every frame.
    @State private var lines: [String] = []

    var body: some Scene {
        WindowGroup {
            VStack(spacing: 2) {
                Button("Camera") { lines = cameraScreen() }
                Button("Speech") { lines += speechScreen() }
                Button("Buy") { lines += storeScreen() }
                Button("Photos") { lines += photosScreen() }
                Button("Notify") { lines += notificationScreen() }
                ForEach(0..<lines.count) { Text(lines[$0]).font(.caption) }
            }
        }
    }
}
