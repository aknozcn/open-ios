import SwiftUI

struct ContentView: View {
    var body: some View {
        List {
            Text("Inbox")
            Text("Drafts")
            Text("Sent")
            Text("Archive")
            Text("Trash")
        }
        .listStyle(.plain)
    }
}
