import SwiftUI

@main
struct LongListApp: App {
    var body: some Scene {
        WindowGroup {
            List {
                ForEach(0..<40, id: \.self) { i in
                    Text("Row \(i)")
                }
            }
        }
    }
}
