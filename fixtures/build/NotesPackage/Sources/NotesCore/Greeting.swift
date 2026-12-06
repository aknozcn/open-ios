import Foundation
import SwiftUI

public struct Greeting: View {
    @State private var name = ""

    public init() {}

    public var body: some View {
        VStack {
            Text(greeting())
            TextField("Your name", text: $name)
        }
    }
}

func greeting() -> String {
    guard let url = Bundle.module.url(forResource: "greeting", withExtension: "txt"),
        let text = try? String(contentsOf: url, encoding: .utf8)
    else { return "?" }
    return text
}
