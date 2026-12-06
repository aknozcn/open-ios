import SwiftData
import SwiftUI

@Model
final class Note {
    var title: String
    init(title: String) { self.title = title }
}

@main
struct AdaptApp: App {
    var body: some Scene {
        WindowGroup { Root() }
            .modelContainer(for: Note.self, inMemory: true)
    }
}

struct Root: View {
    @Environment(\.modelContext) private var context
    @State private var shown: Note?
    @State private var flag = false

    var body: some View {
        VStack(spacing: 8) {
            ForEach(legacyReport(), id: \.self) { Text($0) }
            // Identifiable comes from @Model.
            Text("identifiable: \(Note(title: "a").id.entityName)")
            Text("context: \(context.hasChanges)")
            Button("Edit", systemImage: "pencil", role: .destructive) { flag = true }
                .alert("Sure?", isPresented: $flag, presenting: shown) { _ in
                    Button("OK") {}
                } message: { _ in
                    Text("details")
                }
                .onSubmit { flag = false }
                .accessibilityValue(Text(verbatim: "1"))
                .accessibilityAdjustableAction { _ in }
        }
    }
}
