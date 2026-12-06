import SwiftUI

@main
struct AsyncApp: App {
    @State private var status = "idle"
    var body: some Scene {
        WindowGroup {
            Text(status)
                .task {
                    status = "task"
                    DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) { status = "later" }
                }
        }
    }
}
