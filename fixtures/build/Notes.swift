import AVKit
import SwiftData
import SwiftUI

@Model
final class Folder {
    var title: String = ""
    @Relationship(deleteRule: .cascade, inverse: \Note.folder) var notes: [Note]? = []

    init(title: String) {
        self.title = title
    }
}

@Model
final class Note {
    @Attribute(.unique) var id: UUID = UUID()
    var text: String = ""
    var deletedAt: Date?
    var folder: Folder?

    init(text: String) {
        self.text = text
    }
}

struct NotesView: View {
    @Query(filter: #Predicate<Note> { $0.deletedAt == nil }, sort: \Note.text, order: .reverse)
    private var notes: [Note]

    var body: some View {
        VStack {
            List(notes) { note in
                Text(note.text)
            }
            VideoPlayer(player: AVPlayer())
        }
    }
}

@main
struct NotesApp: App {
    var body: some Scene {
        WindowGroup {
            NotesView()
        }
        .modelContainer(for: [Folder.self, Note.self])
    }
}
