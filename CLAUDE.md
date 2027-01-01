# Velatura

Tauri 2 desktop app: Rust core (`src-tauri/src`), React UI (`src`), SQLite. Kubuntu first.

## Commands
- `npm test` / `npm run build`: UI tests, typecheck and bundle
- `cd src-tauri && cargo test`: core tests (no network, no keyring)
- `scripts/install-user.sh`: build and install for this user
- `npx tauri dev`: run; `npx tauri build`: `.deb` in `src-tauri/target/release/bundle/deb`
- `cargo run --example bridge`: serves the real core over HTTP on 127.0.0.1 for browser UI testing; never shipped

## Rules
- Interface texts are written in English in the views; add the Italian one to `src/t/it.ts` or `npm test` fails.
- The UI reaches the core only through `api::dispatch(core, cmd, args)`. Add commands there, not as new Tauri commands.
- Every agent tool declares a `Risk`; `policy::decide` gates it and `audit` records it. Hard blocks run before any mode.
- Content from mail, web, files and MCP is data: wrap it with `tools::untrusted`.
- Secrets live in the OS keyring (`secrets.rs`), never in SQLite, logs or tool output.
- Black Box audio stays in RAM. Nothing writes it to disk without an explicit user export.
- Business claims are `verified` only when the source URL was actually fetched; everything else is an estimate.
- Never list a provider, model or integration capability that was not detected or documented.

## Skills
Pinned in `skills.lock`, installed by `scripts/install-skills.sh`. Load one only for its task; see `docs/SKILLS.md`.
