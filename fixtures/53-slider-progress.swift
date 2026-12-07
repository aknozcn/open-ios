import SwiftUI

struct ContentView: View {
    @State private var volume = 0.4
    @State private var brightness = 0.9
    @State private var level = 30.0

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            HStack(spacing: 10) {
                Image(systemName: "speaker.fill")
                Slider(value: $volume)
                Image(systemName: "speaker.wave.3.fill")
            }
            HStack(spacing: 10) {
                Image(systemName: "sun.min.fill")
                Slider(value: $brightness)
                    .tint(.orange)
                Image(systemName: "sun.max.fill")
            }
            Slider(value: $level, in: 0...120, step: 5)
            Divider()
            ProgressView(value: 0.65)
            ProgressView("Downloading", value: 30, total: 120)
            ProgressView(value: 1.0)
                .tint(.green)
            HStack(spacing: 24) {
                ProgressView()
                ProgressView("Loading")
            }
            .frame(maxWidth: .infinity)
        }
        .padding()
    }
}
