import SwiftUI

struct Item: Identifiable {
    let id: Int
}

struct Row: View {
    let id: Int
    @State private var n = 0
    var body: some View {
        Button("Row \(id) taps \(n)") { n += 1 }
    }
}

@main
struct ForEachApp: App {
    @State private var items = [Item(id: 1), Item(id: 2), Item(id: 3)]
    var body: some Scene {
        WindowGroup {
            VStack {
                ForEach(items) { item in Row(id: item.id) }
                Button("Reverse") { items.reverse() }
                Button("Drop first") { items.removeFirst() }
            }
        }
    }
}
