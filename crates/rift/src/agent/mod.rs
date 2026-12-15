pub mod adaptive;
pub mod auth;
pub mod codex;
mod environment;
pub mod observer;
pub mod proof;

pub use environment::Environment;

/// Drop lines containing common credential markers from shared research logs.
fn public_text(text: &str) -> String {
    text.lines()
        .filter(|l| {
            let s = l.to_ascii_lowercase();
            ![
                "authorization",
                "bearer ",
                "token",
                "api_key",
                "password",
                "sk-",
                "cookie",
                "secret",
            ]
            .iter()
            .any(|k| s.contains(k))
        })
        .collect::<Vec<_>>()
        .join("\n")
}
