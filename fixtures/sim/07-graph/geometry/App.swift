import SwiftUI

// A GeometryReader whose content shows its own size. The first update builds
// it for the zero proxy, the engine reports the real size, the second update
// settles. Tapping the button changes the frame around the reader: two more
// updates.
@main
struct GeometryApp: App {
    @State private var wide = false
    var body: some Scene {
        WindowGroup {
            VStack(spacing: 0) {
                GeometryReader { proxy in
                    VStack(alignment: .leading, spacing: 0) {
                        Text("W \(Int(proxy.size.width)) H \(Int(proxy.size.height))")
                        Text("G \(Int(proxy.frame(in: .global).minX)) \(Int(proxy.frame(in: .local).maxY))")
                        Text("S \(Int(proxy.safeAreaInsets.top)) \(Int(proxy.safeAreaInsets.bottom))")
                    }
                }
                .frame(width: wide ? 300 : 200, height: 100)
                Button("Toggle") { wide.toggle() }
            }
        }
    }
}
