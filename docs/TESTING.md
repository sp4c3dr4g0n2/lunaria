# Testing report

State of 1 January 2027, version 0.1.0. Everything was tried on Kubuntu 26.10 (KDE, Wayland, x86-64) unless stated otherwise.

## Automatic tests

| What | Command | Result |
|---|---|---|
| Core | `cargo test --lib` in `src-tauri` | 56 passed; 6 need real services and run only on request |
| Interface | `npm test` | 7 passed, including "every text has an Italian version" |
| Types | `npx tsc --noEmit` | clean |
| Ubuntu 24.04 and Windows Server 2025 | [GitHub Actions](https://github.com/sp4c3dr4g0n2/lunaria/actions) | builds and core tests on every change |

## Tried with the real service or device

| Part | What was done |
|---|---|
| Gemini 3.8 Live, text | Conversation with tools: saved an appointment, listed tasks, answered in Italian |
| Gemini 3.8 Live, voice | A recorded sentence played into a virtual microphone; it was understood, written down and answered aloud |
| NVIDIA NIM | Discovery, tool calls, and a complete business plan in eight steps |
| Ollama | Discovery, tool calls, and a complete business plan with `mimo-v2.6` in about 20 minutes. With web search refused it found no checked source and said so; its roadmap was three tasks short |
| Telegram | The bot logs in and receives. Writing with a person was **not** tried |
| The app inside Telegram | Through a real Cloudflare tunnel with a signed identity: owner accepted, others refused, live updates arrive, tunnel closes. It was **not** opened on a real phone |
| ArtCraft suite, Blood, Baku, cloudflared | All 24 installed from their releases, checksums compared. The assistant made, saved and checked a spreadsheet in GridCraft. The other apps were installed but not operated |
| Browser | On a throwaway Firefox profile: started Firefox, left the existing tab alone, read a page and filled in a form. It was **not** tried with a signed-in account |
| Blood | The sample program ran in the sandbox |
| Black Box | Recording from a virtual microphone, exact transcript, buffer empty after clearing |
| Improving itself | On a copy of the source: a broken change was refused by the checks, a good one was merged and rolled back |
| Email | IMAP and SMTP against a GreenMail server on the same computer, not against Gmail |
| Keys | The key finder imported real keys into KWallet |
| Installation | Per-user installation started, interface loaded in Italian, bot connected |

## Not tried

- Discord and WhatsApp with real accounts; Anthropic, OpenRouter, OpenAI, Brave Search and SearXNG.
- Mouse and keyboard control on a real desktop.
- The Windows version in the hands of a person: only its build and unit tests ran. macOS was never built.
- Long use over days, and many users' different systems.

## Repeat the tests that need something real

Mail, with [GreenMail](https://greenmail-mail-test.github.io/greenmail/) and a self-signed certificate `gm.p12` (password `changeit`), whose
public part is `c.pem`:

```bash
docker run -d --rm --name gm -v $PWD/gm.p12:/home/greenmail/greenmail.p12:ro -p 127.0.0.1:465:3465 -p 127.0.0.1:993:3993 -e GREENMAIL_OPTS='-Dgreenmail.setup.test.all -Dgreenmail.hostname=0.0.0.0 -Dgreenmail.users=me:pw1@example.test,anna:pw2@example.test -Dgreenmail.users.login=email -Dgreenmail.tls.keystore.file=/home/greenmail/greenmail.p12 -Dgreenmail.tls.keystore.password=changeit' greenmail/standalone:2.1.9
```

```bash
SSL_CERT_FILE=$PWD/c.pem cargo test --lib real_mail -- --ignored
```

The browser, with an empty folder as its Firefox profile (for the snap version, inside `~/snap/firefox/common`):

```bash
MOZ_HEADLESS=1 LUNARIA_FIREFOX_PROFILE=~/snap/firefox/common/lunaria-test cargo test --lib real_browser -- --ignored
```

The tunnel, after `npm run build` and with cloudflared installed in the app:

```bash
CLOUDFLARED=~/.local/share/app.velatura.desktop/apps/cloudflared cargo test --lib real_tunnel -- --ignored
```

Improving itself, on a clone that has `node_modules` and `src-tauri/target/sherpa-onnx-prebuilt`:

```bash
LUNARIA_CLONE=/path/to/clone cargo test --lib real_checks_on_a_clone -- --ignored --nocapture
```
