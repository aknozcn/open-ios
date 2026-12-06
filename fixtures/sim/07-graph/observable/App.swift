import SwiftUI
import Observation

@Observable
final class Model {
    var count = 0
}

struct Panel: View {
    @State private var model = Model()
    var body: some View {
        VStack {
            Text("Model: \(model.count)")
            Button("Bump") { model.count += 1 }
        }
    }
}

@main
struct ObservableApp: App {
    var body: some Scene {
        WindowGroup { Panel() }
    }
}
