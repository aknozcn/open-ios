@_exported import AVFoundation
import SwiftUI

/// SwiftUI video player. The simulator does not decode video, so this draws a
/// labelled placeholder instead of the picture and transport controls.
public struct VideoPlayer: View {
    public static let isOpenIOSSimulatorStub = true

    public let player: AVPlayer?

    public init(player: AVPlayer?) {
        self.player = player
        OpenIOSStub.note("AVKit", "VideoPlayer shows a placeholder, not video.")
    }

    public var body: some View {
        Text("Video is not available in the OpenIOS simulator")
    }
}
