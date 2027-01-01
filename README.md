# Velatura

A personal secretary and business manager for your desktop. You talk to one assistant; it plans, uses tools, works in the
background, and asks you before anything that reaches other people, cannot be undone or costs money.

Open source (MIT). Built with Tauri 2, Rust, React and SQLite. In English and Italian. Developed and tested on Kubuntu 26.10;
the Windows version is built and unit-tested automatically, but nobody has used it at length yet.

What it does: conversation by text and voice, mail and chats, calendar, tasks, files, research, business plans, dashboards,
automations, a Telegram assistant with the whole app on your phone, the ArtCraft creative suite, the
[Blood](https://github.com/anomalyco/blood) language, and careful improvement of its own code.

![The dashboard of a generated business plan, in the Italian interface](docs/screenshot.png)

## Install

Download the package from the [releases page](https://github.com/sp4c3dr4g0n2/velatura/releases).

**Debian, Ubuntu, Kubuntu**

```bash
sudo apt install ./Velatura_0.1.0_amd64.deb
```

Use the path of the downloaded package. `apt` also installs the
recommended packages: `bubblewrap` (the sandbox for commands and plugins) and `nodejs` (for MCP servers).
Then open **Velatura** from the application menu. A short setup asks for a model provider and how independent it may be.

**Windows 10 and 11**: run `Velatura_0.1.0_x64-setup.exe`. It is not signed, so Windows shows a warning first.

**For your user only, able to update itself (Linux)**: see [Build from source](#build-from-source).

Optional: `ollama` for free local models, `linphone-cli` to answer and end calls from the app.

## Remove

```bash
sudo apt remove velatura
```

After a per-user installation use `scripts/install-user.sh remove`. On Windows use **Installed apps**.

Your data stays. To delete it too, look at these folders first, then remove them yourself:

| What | Where |
|---|---|
| Database, plugins, speech model, attachment and file history | `~/.local/share/app.velatura.desktop` |
| Files Velatura made for you | `Velatura` inside your Documents folder |
| Passwords and keys | the system keyring (KWallet or GNOME Keyring), entries named `velatura` |

## Build from source

Needs Rust, Node 24 and the [Tauri Linux packages](https://v2.tauri.app/start/prerequisites/).

```bash
npm ci
```

```bash
npx tauri build
```

Or build and install for your user only, without administrator rights. Only this kind of installation can replace itself
after a self-made improvement:

```bash
scripts/install-user.sh
```

## Documents

- [User manual](docs/MANUAL.md)
- [Architecture](docs/ARCHITECTURE.md)
- [Testing report](docs/TESTING.md): what was really checked, and what was not
- [Known limitations](docs/LIMITATIONS.md)
- [Skills inventory](docs/SKILLS.md)

## License

[MIT](LICENSE). The ArtCraft apps, Blood, Baku (GPL) and cloudflared are separate programs under their own licenses. Velatura
downloads them from their official releases only when you install them.
