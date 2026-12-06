import SwiftUI

struct ContentView: View {
    @State private var selection = 1

    var body: some View {
        TabView(selection: $selection) {
            NavigationStack {
                Text("Feed")
                    .navigationTitle("Home")
            }
            .tabItem { Label("Home", systemImage: "house") }
            .tag(0)
            NavigationStack {
                VStack {
                    NavigationLink("Open item") { Text("Item") }
                }
                .navigationTitle("Library")
            }
            .tabItem { Label("Library", systemImage: "books.vertical") }
            .tag(1)
            Text("Account")
                .tabItem { Label("Account", systemImage: "person") }
                .tag(2)
        }
    }
}
