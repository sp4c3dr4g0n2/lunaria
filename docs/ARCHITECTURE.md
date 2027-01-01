# Architecture

```
React interface (src)  ──call {cmd,args}──▶  api::dispatch  ──▶  core modules  ──▶  SQLite, keyring, files
        ▲                                                            │
        └──────────────── one event stream "core" ◀──────────────────┘
```

The Rust core does not know about Tauri. `lib.rs` connects it to the window, tray and notifications;
`examples/bridge.rs` connects the same core to a browser for interface tests and is not part of the package.

| Module | Job |
|---|---|
| `core`, `schema.sql`, `secrets` | Database, settings, events, audit log, system keyring |
| `agent` | The loop: plan, call tools, repair, retry, compress context, checkpoint, resume |
| `policy`, `sandbox` | Decides allow, ask or deny; runs commands in bubblewrap |
| `providers` | Ollama, Gemini, Anthropic, NVIDIA NIM, OpenRouter, OpenAI-compatible; discovery and routing |
| `tools` | Catalogue of built-in tools with schema and risk; `find_tools` loads more on demand |
| `rag`, `files`, `web` | Memory and file index, file work with undo history, search and page reading |
| `work`, `automations` | Tasks, calendar, contacts; schedules and event triggers |
| `telegram`, `remote` | The paired owner's private line, and the same interface inside Telegram |
| `keys`, `apps`, `audio` | Key finder, installer for ArtCraft, Blood and Baku, microphone and speakers |
| `browser` | The user's Firefox through agent-browser (WebDriver BiDi), and a separate Chromium for businesses: starting them, allowed tools, what approvals show |
| `comms`, `whatsapp` | Email, Telegram, Discord; WhatsApp as a linked device |
| `phone`, `line` | SIP account and calls; the sound of a call (RTP, SRTP, G.711), which `live` listens and speaks to |
| `business`, `dashboards` | Evidence, plans, KPIs, financial model; validated widgets |
| `blackbox`, `live` | Audio ring buffer, voice detection, wake phrase, transcription; Gemini Live |
| `mcp`, `plugins`, `artcraft`, `desktop`, `selfdev` | MCP client, sandboxed scripts, ArtCraft, screen and input, improving its own code |

## How a request runs

1. `agent::run` stores the message and a run record. Every message and tool result is saved as it happens, so an
   interrupted run can continue from its last completed step.
2. The router picks a model by difficulty, privacy, price, measured speed and detected abilities, and moves on if one fails.
   Abilities that were not detected are shown as "Not known", never assumed.
3. The model sees about 15 core tools. `find_tools` adds others, which keeps the context small.
4. Each call gets a risk (read, write, exec, external, destructive, financial). `policy::decide` combines it with the
   autonomy level, your permissions, and whether the run has read outside content. Everything is written to the audit log.
5. When the context fills up, older messages are summarised. The same call repeated without progress stops the run.

## Trust

- Mail, web pages, shared files and MCP results are marked as outside content. A run that has read any asks before
  programs, sending and deleting, even at the "Independent" level or with a standing "Always allow".
- Spending money or credits always asks. Only the "Full" level gives up these questions, all of them. A few destructive commands are refused in every mode.
- Commands and plugins run without your home folder, session, keyring or network. Asking for more needs approval.
- A plugin changed outside the app no longer matches its recorded hash and is switched off.
- MCP servers are ordinary programs with your user's rights. They are not sandboxed.
- Self-improvement works in a separate Git worktree. Tests must pass before a merge, each merge can be rolled back, and
  a change to the safety code itself asks for approval.

- The app in Telegram starts only after the owner asks for it. Every request carries Telegram's signed proof of who opened it;
  the server checks the signature, the age and the account. The owner can do there all that the desktop interface can.
- The key finder returns names and places, never values, and the agent has no tool for it.

## Interface language
Views are written in English. A small JSX runtime in `src/t` replaces texts from `src/t/it.ts` while rendering. A test fails when a
text has no Italian entry.

## Black Box

`parec` (cpal on Windows) delivers sound to a ring of segments in memory. When a sixth segment starts, the first is dropped. Nothing is
written to disk. Clearing or turning off empties the buffer at once. Speech detection, Whisper and the wake phrase run
locally. A red dot shows in the sidebar and tray whenever the microphone is open.

## What was learned from other projects

Studied for design, no code copied: OpenClaw, Hermes Agent, [OpenBot (CopilotKit)](https://github.com/CopilotKit/OpenBot)
and [OpenBot (openbot-hub)](https://github.com/openbot-hub/openbot). Taken over as ideas: tools loaded on demand, skills
as plain files, run records written before work starts, and asking before delete, send, share and pay.
