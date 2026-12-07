import SwiftUI

@main
struct NavPathApp: App {
    var body: some Scene {
        WindowGroup { PathRoot() }
    }
}

struct PathRoot: View {
    @State private var path = NavigationPath()

    var body: some View {
        NavigationStack(path: $path) {
            VStack(spacing: 16) {
                Text("Depth \(path.count)")
                Button("Push 7") { path.append(7) }
                NavigationLink("Link 9", value: 9)
            }
            .navigationTitle("Root")
            .navigationDestination(for: Int.self) { number in
                VStack(spacing: 16) {
                    Text("Value \(number)")
                    Button("Pop to root") { path.removeLast(path.count) }
                }
                .navigationTitle("Item \(number)")
                .navigationBarTitleDisplayMode(.inline)
            }
        }
    }
}
