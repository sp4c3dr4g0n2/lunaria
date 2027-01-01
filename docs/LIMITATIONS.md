# Known limitations

**Not tried with a real account.** These follow the official documentation but nobody has connected them yet:
Anthropic, OpenRouter, OpenAI, Discord, WhatsApp, Gmail itself, Brave Search, SearXNG and ArtCraft's online
generation. See the [testing report](TESTING.md) for what each was tested against.

**Intelligence depends on the model.** Small local models skip steps, repeat themselves and word things loosely. Business
research and self-improvement need a strong model and a reliable search engine (Brave or SearXNG). DuckDuckGo blocks
automated searches after a few requests; Lunaria then pauses searching for ten minutes and marks more as estimates.

**Channels**
- WhatsApp uses an unofficial library that acts as a linked device. WhatsApp may block the account or change its service, and
  then the link stops until the library is updated. Older chats are not imported.
- Phone calls handle one call at a time, in telephone quality (G.711), without video. Who calls is known only from the address
  their SIP service reports, so "your own address" is as trustworthy as that service.
- Telegram and Discord work through bots, so your personal chats are not visible.
- The app inside Telegram reaches your computer through a free Cloudflare quick tunnel. Its address changes at every start and
  Cloudflare gives no guarantee for it. Cloudflare carries the traffic and could technically read it,
  including a key you type on the phone. Everything can be changed from there, so whoever controls your Telegram account
  controls Lunaria. Microphone, speakers and opened programs are those of the computer. After a restart, send `/app` again.
- The first email sync takes at most 100 messages from the last 14 days. Only the inbox is read. Mail is deleted nowhere.
- The calendar is local. There is no Google Calendar or CalDAV sync.

**Voice and Black Box**
- Without a Gemini key there is no spoken reply. A spoken request is written into the conversation instead.
- The wake phrase uses transcription, so it reacts one or two seconds late and can mishear.
- Anyone near the microphone can address the assistant. Approvals can only be given on screen.

**Desktop control** takes screenshots with Spectacle or grim and moves the mouse through the desktop portal; the system asks
you to allow it the first time. Clicking and typing were not tried.

**Browser.** In conversations it works with Firefox only, and for businesses with a separate Chromium or Chrome, through [agent-browser](https://github.com/vercel-labs/agent-browser). The assistant acts with your
sign-ins, and a misleading web page can try to steer it. Firefox can only be controlled if Lunaria opened it. While it is open that
way, other programs on this computer could control it too, and websites can see that it is automated. Uploads and downloads are not available.

**ArtCraft** offers its programming interface to enabled accounts only. Unsupported functions are reported, not imitated.

**Platforms.** Used and tested on Kubuntu 26.10, x86-64. The Windows version is compiled and unit-tested by GitHub, but its
microphone, speakers, screenshots and input control were not tried on a real machine. Windows has no sandbox, so commands and
plugins ask first and run with your rights, and Lunaria cannot change its own code there. macOS was never built.

**ArtCraft suite, Blood and Baku** are young projects; some offer only preview releases. Lunaria checks each download against
the checksum published by GitHub, which proves that it arrived intact, not that the program is good.

**Self-improvement** runs on real source code. With access set to "Full" Lunaria may also change its own permissions and safety
settings. Tests, a rollback and an automatic return to the previous version limit the damage of a bad change but do not
prevent every mistake.

**Other**
- The interface is in English and Italian. Error messages from the core stay in English. The assistant answers in your language.
- Nothing runs while the app is closed. Closing the window keeps it in the tray.
- MCP servers run with your user's rights and are not sandboxed. Add only ones you trust.
- File search compares every stored part, which is fine up to roughly 100,000 parts.
- Only the per-user installation on Linux can replace itself. The others need a new package.
- A dependency of the mail library (`imap-proto` 0.10) uses code that a future Rust version will reject.
