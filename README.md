# Gitlane

Gitlane is a personal macOS (Apple Silicon) Git GUI, a GitKraken replacement, built with Tauri 2, React/TypeScript and Vite, with Git logic in a Rust core crate (`crates/gitlane-core`). Prerequisites: Rust via Homebrew `rustup`, Node 22, and pnpm 9. Run `pnpm install` once, then `pnpm tauri dev` to launch the app, and `cargo test --workspace` (plus `pnpm test`) to run the tests.
