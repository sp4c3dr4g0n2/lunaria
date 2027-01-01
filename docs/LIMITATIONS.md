# Known limitations

**Not tried with a real account.** These follow the official documentation but nobody has connected them yet:
Anthropic, OpenRouter, OpenAI, Discord, WhatsApp, Linphone calls, Gmail itself, Brave Search, SearXNG and ArtCraft's online
generation. See the [testing report](TESTING.md) for what each was tested against.

**Intelligence depends on the model.** Small local models skip steps, repeat themselves and word things loosely. Business
research and self-improvement need a strong model and a reliable search engine (Brave or SearXNG). DuckDuckGo blocks
automated searches after a few requests; Velatura then pauses searching for ten minutes and marks more as estimates.

**Channels**
- WhatsApp can receive only through a tunnel you set up. Free text works only within 24 hours of the person's last
  message (a rule of Meta); message templates are not built in.
- Telegram and Discord work through bots, so your personal chats are not visible.
- The app inside Telegram reaches your computer through a free Cloudflare quick tunnel. Its address changes at every start and
  Cloudflare gives no guarantee for it. Cloudflare carries the traffic and could technically read it. Keys, the microphone and
  safety settings cannot be changed from the phone.
- The first email sync takes at most 100 messages from the last 14 days. Only the inbox is read. Mail is deleted nowhere.
- The calendar is local. There is no Google Calendar or CalDAV sync.

**Voice and Black Box**
- Without a Gemini key there is no spoken reply. A spoken request is written into the conversation instead.
- The wake phrase uses transcription, so it reacts one or two seconds late and can mishear.
- Anyone near the microphone can address the assistant. Approvals can only be given on screen.

**Desktop control** takes screenshots with Spectacle or grim and moves the mouse through the desktop portal; the system asks
you to allow it the first time. Clicking and typing were not tried.

**ArtCraft** offers its programming interface to enabled accounts only. Unsupported functions are reported, not imitated.

**Platforms.** Used and tested on Kubuntu 26.10, x86-64. The Windows version is compiled and unit-tested by GitHub, but its
microphone, speakers, screenshots and input control were not tried on a real machine. Windows has no sandbox, so commands and
plugins ask first and run with your rights, and Velatura cannot change its own code there. macOS was never built.

**ArtCraft suite, Blood and Baku** are young projects; some offer only preview releases. Velatura checks each download against
the checksum published by GitHub, which proves that it arrived intact, not that the program is good.

**Self-improvement** runs on real source code. With access set to "Full" Velatura may also change its own permissions and safety
settings. Tests, a rollback and an automatic return to the previous version limit the damage of a bad change but do not
prevent every mistake.

**Other**
- The interface is in English and Italian. Error messages from the core stay in English. The assistant answers in your language.
- Nothing runs while the app is closed. Closing the window keeps it in the tray.
- MCP servers run with your user's rights and are not sandboxed. Add only ones you trust.
- File search compares every stored part, which is fine up to roughly 100,000 parts.
- Only the per-user installation on Linux can replace itself. The others need a new package.
- A dependency of the mail library (`imap-proto` 0.10) uses code that a future Rust version will reject.
