# Check reference IDs in a browser

Build from the repository root with `cargo build --release --locked --target wasm32-unknown-unknown --manifest-path wasm/Cargo.toml`. This module reuses the native ID validators. It has no access to the database and cannot confirm that an ID exists.

Call `clear()`, then `push(byte)` for each UTF-8 byte (up to 4096). `run()` returns the output byte count. Read those bytes with `get(index)`. Input is a list of IDs separated by whitespace or commas. Example `D-003 SAFE-001 Q-012 M2`.
