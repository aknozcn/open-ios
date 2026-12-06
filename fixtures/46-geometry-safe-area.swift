import SwiftUI

// A reader that ignores the safe area sees the device's insets.
struct ContentView: View {
    var body: some View {
        GeometryReader { geo in
            VStack(spacing: 0) {
                Color.blue.frame(height: geo.safeAreaInsets.top)
                Color.yellow
                Color.green.frame(height: geo.safeAreaInsets.bottom)
            }
        }
        .ignoresSafeArea()
    }
}
