import SwiftUI

@main
struct NavStackApp: App {
    var body: some Scene {
        WindowGroup {
            NavigationStack {
                VStack(spacing: 16) {
                    Text("Home body")
                    NavigationLink("Open details") {
                        DetailPage()
                    }
                }
                .navigationTitle("Home")
            }
        }
    }
}

struct DetailPage: View {
    var body: some View {
        VStack(spacing: 16) {
            Text("Detail body")
            NavigationLink("Go deeper") {
                Text("Deep body")
                    .navigationTitle("Deep")
            }
        }
        .navigationTitle("Details")
        .navigationBarTitleDisplayMode(.inline)
    }
}
