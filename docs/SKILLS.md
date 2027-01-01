# Skills inventory

22 skills used for development, not part of this repository. `scripts/install-skills.sh` fetches them into `.claude/skills`, pinned by commit in `skills.lock`. Claude Code keeps only each
description in context and loads the body on use, so idle skills cost little.

| Area | Skill | Source |
|---|---|---|
| Rust, Tauri | `tauri-v2`, `rust-review` | nodnarbnitram, Trail of Bits |
| React, TypeScript | `react-best-practices` | Vercel |
| UI/UX, Liquid Glass | `ui-ux-pro-max`, `frontend-design` | nextlevelbuilder, Anthropic |
| Architecture | `codebase-design` | mattpocock |
| Agents, tokens | `context-engineering` (+ built-in `claude-api`) | addyosmani |
| MCP and tools | `mcp-builder` | Anthropic |
| Voice | `gemini-live-api-dev` | Google |
| Memory, RAG | `gemini-embeddings-rag` | Google |
| Browser automation | `webapp-testing` (+ built-in browser skills) | Anthropic |
| Testing, debugging | `tdd`, `systematic-debugging`, `verification-before-completion` | mattpocock, superpowers |
| Security | `security-and-hardening`, `sharp-edges` | addyosmani, Trail of Bits |
| Business | `customer-research`, `competitor-profiling`, `pricing` | coreyhaines31 |
| Marketing, SEO | `seo-audit`, `launch` | coreyhaines31 |
| Performance | `performance-optimization` | addyosmani |

## How they were vetted
Each folder was scanned for pipe-to-shell installs, encoded payloads, prompt-injection phrases, hidden Unicode,
symlinks, scripts and network calls. The hits were all benign: "do not use eval" examples, an emoji joiner in a
Swift sample, an API-key placeholder in `mcp-builder`. Test folders are not vendored. A scan is not a full audit.

## Left out
- Duplicates: superpowers and addyosmani TDD (kept `tdd`), Anthropic `claude-api` (already built in).
- Whole-repo plugins (superpowers, 53 marketing, 100 Trail of Bits skills): always-on hooks or irrelevant domains.
- MCP servers and marketplace plugins (Context7, Playwright, GitHub): not needed for the build, extra context cost.
- Database: no strong SQLite skill found, so none was installed.
