import SwiftUI

@main
struct SheetApp: App {
    @State private var shown = false

    var body: some Scene {
        WindowGroup {
            VStack(spacing: 16) {
                Text(shown ? "Sheet open" : "Sheet closed")
                Button("Show") { shown = true }
            }
            .sheet(isPresented: $shown) {
                VStack(spacing: 16) {
                    Text("Sheet body")
                    Button("Close") { shown = false }
                }
            }
        }
    }
}
