import SwiftUI

@main
struct TabsApp: App {
    @State private var tab = 0

    var body: some Scene {
        WindowGroup {
            TabView(selection: $tab) {
                Text("First screen")
                    .tabItem { Label("One", systemImage: "house") }
                    .tag(0)
                Text("Second screen")
                    .tabItem { Label("Two", systemImage: "gear") }
                    .tag(1)
            }
        }
    }
}
