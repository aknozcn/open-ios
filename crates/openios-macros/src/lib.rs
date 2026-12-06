//! The engine of `openios-macros`: a Swift compiler plugin that expands the SwiftData macros
//! (`@Model`, `@Query` …), which Apple ships only as a macOS library.
//! Run it with `swiftc -load-plugin-executable <this exe>#SwiftDataMacros`.

pub mod expand;
pub mod lex;
pub mod protocol;
pub mod syntax;

use std::io::Write;

fn log(file: &Option<std::fs::File>, line: &str) {
    if let Some(mut f) = file.as_ref() {
        // A failing log must not stop the build.
        let _ = writeln!(f, "{line}");
    }
}

/// Serves one compiler session on stdin/stdout. Exits the process on a broken
/// connection, like a plugin should.
pub fn run() {
    let log_file = std::env::var_os("OPENIOS_MACRO_LOG").and_then(|path| {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok()
    });
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    loop {
        let body = match protocol::read_frame(&mut input) {
            Ok(Some(body)) => body,
            Ok(None) => return,
            Err(e) => {
                eprintln!("openios-macros: cannot read a message: {e}");
                std::process::exit(1);
            }
        };
        if body.is_empty() {
            // The compiler ends a session with an empty frame.
            return;
        }
        log(&log_file, &format!("-> {}", String::from_utf8_lossy(&body)));
        match protocol::handle(&body) {
            Ok(reply) => {
                log(&log_file, &format!("<- {reply}"));
                if let Err(e) = protocol::write_frame(&mut output, reply.as_bytes()) {
                    eprintln!("openios-macros: cannot answer: {e}");
                    std::process::exit(1);
                }
            }
            Err(e) => {
                eprintln!("openios-macros: {e}");
                std::process::exit(1);
            }
        }
    }
}
