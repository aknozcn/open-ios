import SwiftUI

@main
struct TabTintApp: App {
    @State private var tab = 0

    var body: some Scene {
        WindowGroup {
            TabView(selection: $tab) {
                NavigationStack {
                    NavigationLink("Open") { Text("Detail") }
                }
                .tabItem { Label("One", systemImage: "house") }
                .tag(0)
                Text("Second screen")
                    .tabItem { Label("Two", systemImage: "gear") }
                    .tag(1)
            }
            .tint(.green)
        }
    }
}
