import SwiftData
import SwiftUI

@Model
final class Project {
    var name: String = ""
    var createdAt: Date = Date()
    @Relationship(deleteRule: .cascade, inverse: \Todo.project)
    var tasks: [Todo]? = []

    init(name: String) {
        self.name = name
    }
}

@Model
final class Todo {
    var title: String = ""
    var done: Bool = false
    var priority: Int = 0
    var project: Project?

    init(title: String, priority: Int, project: Project? = nil) {
        self.title = title
        self.priority = priority
        self.project = project
    }
}

struct TodoList: View {
    @Query(filter: #Predicate<Todo> { !$0.done }, sort: \Todo.priority, order: .reverse)
    private var open: [Todo]

    var body: some View {
        VStack(spacing: 6) {
            ForEach(open, id: \.persistentModelID) { task in
                Text("\(task.title) (\(task.priority))")
            }
        }
    }
}

@main
struct TasksApp: App {
    let container: ModelContainer

    init() {
        let made = try? ModelContainer(
            for: Project.self, Todo.self,
            configurations: ModelConfiguration(isStoredInMemoryOnly: true))
        guard let made else { fatalError("container") }
        let context = made.mainContext
        let home = Project(name: "Home")
        context.insert(home)
        context.insert(Todo(title: "Dishes", priority: 1, project: home))
        context.insert(Todo(title: "Taxes", priority: 3, project: home))
        context.insert(Todo(title: "Gym", priority: 2))
        try? context.save()
        container = made
    }

    /// Counts come from the relationship the inverse keeps up to date.
    func summary() -> String {
        let projects = (try? container.mainContext.fetch(FetchDescriptor<Project>())) ?? []
        let linked = projects.first?.tasks?.count ?? 0
        return "Projects: \(projects.count), linked: \(linked)"
    }

    var body: some Scene {
        WindowGroup {
            VStack(spacing: 10) {
                Text(summary())
                TodoList()
                Button("Add") {
                    let context = container.mainContext
                    context.insert(Todo(title: "Extra", priority: 9))
                    try? context.save()
                }
                Button("Finish first") {
                    let context = container.mainContext
                    var descriptor = FetchDescriptor<Todo>(
                        predicate: #Predicate<Todo> { !$0.done },
                        sortBy: [SortDescriptor(\.priority, order: .reverse)])
                    descriptor.fetchLimit = 1
                    if let first = try? context.fetch(descriptor).first { first.done = true }
                    try? context.save()
                }
                Button("Delete project") {
                    let context = container.mainContext
                    let projects = (try? context.fetch(FetchDescriptor<Project>())) ?? []
                    for project in projects { context.delete(project) }
                    try? context.save()
                }
            }
        }
        .modelContainer(container)
    }
}
