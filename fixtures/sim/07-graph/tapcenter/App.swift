import SwiftUI

@main
struct TapCenterApp: App {
    @State private var tall = false
    var body: some Scene {
        WindowGroup {
            VStack {
                Text(tall ? "Tall" : "Short")
                if tall { Text("Extra line") }
                Button("Toggle") { tall.toggle() }
            }
        }
    }
}
