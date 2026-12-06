import SwiftUI

struct ContentView: View {
    var body: some View {
        TabView {
            VStack {
                Text("Home")
                    .font(.largeTitle)
            }
            .tabItem { Label("Home", systemImage: "house") }
            Text("Search")
                .tabItem { Label("Search", systemImage: "magnifyingglass") }
            Text("Settings")
                .tabItem { Label("Settings", systemImage: "gear") }
        }
    }
}
