# User manual

## First start
Give a name, turn on a model provider, press **Test**, and choose how independent Lunaria may be. With Ollama nothing
leaves your computer. **Find keys on this computer** looks for API keys that other programs saved in their settings; you choose
which ones to use, and they are copied to the system keyring. With small local models, choose a model you know rather than "Automatic".

| Level | What happens without asking |
|---|---|
| Ask first | Only reading |
| Balanced | Reading, and changes that can be undone |
| Independent | Also programs and desktop control, unless the task has read outside content |
| Full | Everything, also sending, buying and deleting, even after reading outside content |

Set exceptions for single tools in **Tools, Permissions**.

## Sections
- **Assistant**: type, paste or drop images, or talk. A message sent during work is handled next. The square button stops
  the work. "Steps" shows every action with its input and result.
- **Workspace**: what is running, what is due, and the full history. An interrupted task has a **Continue** button.
- **Communications**: all channels in one list. *Summarise and draft* prepares a reply; you send it.
- **Calendar, Tasks**: double-click a day for a new event. Tasks include promises found in messages.
- **Files**: the workspace and folders you share. *Index* makes them searchable. Deleted files go to Lunaria's trash.
- **Business**: *Random generate business* researches an idea and prepares plan, brand, website, financial model, roadmap
  and tasks. "Verified quote" means the quoted sentence was found on the page that was opened; it does not prove the
  page is right. Everything else is an estimate.
  Each business has its own conversation on its page; nothing of it appears in the Assistant. *Next step* finishes the plan,
  then does one useful thing at a time. *Fully automatic* does that without pause while the computer is on: it prepares
  everything, launches, sells and improves. It starts without money. Paid tools, and browser buttons that pay, work only with
  money the business earned: Lunaria reports a payment, you confirm that it arrived, then it can be spent. Work on a
  business has no access to Firefox as a tool. It may use mouse and keyboard; there only its instructions keep it away from
  Firefox and from cards it did not save itself, and payments are not checked. All businesses share a separate Chromium (or Chrome) with an
  empty profile; *Open its browser* shows it, so that you can sign in to accounts made for a business. Do not save your own
  card there. What needs your identity or an account
  becomes a task that starts with "You:". *Stop* also switches it off; errors only slow it down.
- **Dashboards**: describe a change, or add, drag and resize widgets. Each chart can be shown as a table. Estimates are dashed.
- **Black Box**: off until you turn it on. Keeps the last segments in memory. *Clip* turns the last seconds into text,
  decisions and tasks. The sound is never saved.
- **Memory**: what it remembers. Delete anything you do not want kept.
- **Automations**: times, events, and random moments. Four examples are included and switched off, among them a daily briefing.
- **Tools**: permissions, apps (the ArtCraft suite, Blood, Baku, the browser), MCP servers, plugins and skills.
  *Browser* lets the assistant use your Firefox with your sign-ins, in its own tabs. Lunaria opens Firefox itself when it is
  needed. If Firefox is already open and was not opened by Lunaria, close it once. Just ask: "open this site and tell me…".
- **Settings**: models, safety, channels, voice, and the activity log.

## Connect channels (Settings, Channels)
- **Gmail**: turn on 2-step verification, create an app password, and use it here. Other mail needs its IMAP and SMTP servers.
- **Telegram**: create a bot with @BotFather and paste its token. Then open the pairing link and press Start: from now on that
  account gives orders by text, voice and photo, and gets notifications and approval buttons. Messages from anyone else only
  arrive under Communications. Send `/app` for the whole interface on your phone.
  The bot's menu also has `/call` (Lunaria calls you), `/hangup`, `/screens`, `/status`, `/continue` and `/stop`.
- **Discord**: create a bot, allow *Message Content Intent*, invite it, and give the channel IDs.
- **WhatsApp**: turn it on and scan the code with your phone (WhatsApp, Settings, Linked devices), or enter your number and type
  the code you get on the phone. It is your normal account: Lunaria reads new messages and can write and send files. The
  connection is unofficial, and WhatsApp may block accounts that use one, above all for bulk messages.
- **Phone**: give Lunaria a SIP account of its own, for example a free one from subscribe.linphone.org, with its address and
  password. Lunaria answers every call by voice while it is running (this needs a Google Gemini key). Enter your own address
  too: calls from it can ask for anything Lunaria can do. Everyone else can talk and leave a message, and reaches no data and no
  tools. What was said is saved under Communications, Calls.
  Your own calls last until you hang up, also when nobody speaks; a stranger's silent call ends after 90 seconds. The activity
  log shows who ended each call and how much sound arrived. Lunaria can also call someone for you and say what you ask.

## Voice
Add a Google Gemini key in **Settings, Voice**, then press the microphone beside the message box. For the wake phrase, turn
on Black Box, download the speech model there and switch on *Wake phrase*. When it is heard, the chosen number of seconds
before it goes to Google with your request. Without a Gemini key your spoken sentence is written into the conversation.

## Which model does what
**Settings, Models** has one model for conversation and calls and another for business work. Gemini Live models answer written
messages too. Choosing "Any local model" keeps that kind of work on this computer.

## Let it improve itself
Set **Settings, Advanced, Source folder** to a copy of the source code, then ask for a change. It edits a separate copy,
runs the tests and merges only if they pass. "Undo the last change to yourself" rolls it back. With the
per-user installation it then builds the new version, which starts at the next restart; if that fails to start, the previous
one comes back. The automation *Self-improvement* does this at random moments once you switch it on.

## If something goes wrong
- *No model that can use tools*: check the address or key in Settings, Models, and press Refresh.
- *Slow first answer*: a large local model must load first. The timer beside "Working" shows it is still going.
- *Plugins and commands ask every time*: install `bubblewrap`.
- *Web search refused*: DuckDuckGo limits frequent searches. Use a Brave key or your own SearXNG.
