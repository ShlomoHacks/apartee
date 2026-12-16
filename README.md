<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="brand/apartee/png/apartee-horizontal-reversed.png">
  <img src="brand/apartee/png/apartee-horizontal-colour.png" alt="Apartee" width="360">
</picture>

### The right answer, mid-call.

**A free, open-source copilot for your sales calls, on your Mac.**<br>
It hears the prospect's question and shows the answer from *your* documents, with the source, in seconds.<br>
No bot joins the call. No audio is saved. No account. Your AI: a local model or your own key.

[![Release](https://img.shields.io/github/v/release/ShlomoHacks/apartee?style=flat-square&color=2b2bd9&label=release)](https://github.com/ShlomoHacks/apartee/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/ShlomoHacks/apartee/total?style=flat-square&color=ff4d2e)](https://github.com/ShlomoHacks/apartee/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-14142b?style=flat-square)](LICENSE)
[![macOS 14.4+](https://img.shields.io/badge/macOS-14.4%2B%20·%20Apple%20silicon-14142b?style=flat-square&logo=apple)](#install)
[![Stars](https://img.shields.io/github/stars/ShlomoHacks/apartee?style=flat-square&color=8a8aea)](https://github.com/ShlomoHacks/apartee/stargazers)

[**Download for Mac**](https://github.com/ShlomoHacks/apartee/releases/latest) · [Website](https://apartee.app) · [Watch the film](https://apartee.app/film/knight-and-dragon.mp4) · [Accuracy test](https://apartee.app/accuracy)

<br>

<img src="docs/media/on-a-call.gif" alt="A prospect asks a question on a call, and Apartee answers beside the call with the source" width="860">

</div>

<br>

## 🎬 Sir Gary and the Dragon

Every rep has met the dragon: the question you can't answer, in front of the buyer. Ninety seconds, with sound.

<div align="center">
<a href="https://apartee.app/film/knight-and-dragon.mp4"><img src="docs/media/film-poster.jpg" alt="Watch the film: Sir Gary and the Dragon" width="760"></a>
</div>

<br>

## ✨ What it does

<table>
<tr>
<td width="50%" valign="top">

**🎯 Answers from your documents, live**<br>
The prospect asks; a card appears with one or two sentences to say, the facts and the source. Not in your docs? It says *“Not in your knowledge”*, never a guess.

</td>
<td width="50%" valign="top">

**🫥 No bot, nothing on screen**<br>
It listens on your Mac to Zoom, Meet, Teams, Webex, Slack or any call. The copilot is left out of your screen share by default.

</td>
</tr>
<tr>
<td valign="top">

**🔒 Private by design**<br>
Speech becomes text on the Mac. Audio is never saved. Calls, documents and notes stay on your Mac, encrypted. Apartee has no server.

</td>
<td valign="top">

**🧠 Your AI, your choice**<br>
A local model with Ollama or LM Studio (nothing leaves the Mac), your Anthropic key, or any OpenAI-compatible service.

</td>
</tr>
<tr>
<td valign="top">

**⚔️ Battlecards and checklists**<br>
Name a competitor and its card opens. MEDDICC, BANT, SPICED or your own plan ticks itself as you talk.

</td>
<td valign="top">

**📝 After the call, done**<br>
Recap, follow-up email draft, next steps and a profile per prospect, about 15 seconds after you stop.

</td>
</tr>
</table>

<br>

<div align="center">
<img src="docs/media/live.png" alt="A live call: transcript, the answer card with its source, and the checklist" width="900">
<br><sub>A live call: the transcript, the answer from your docs with its source, the checklist ticking itself.</sub>
</div>

<br>

<table>
<tr>
<td width="50%"><img src="docs/media/home.png" alt="Home: next call, coming up, questions to answer, recent calls"><br><sub><b>Home</b>: your next call, what's coming up, questions to answer.</sub></td>
<td width="50%"><img src="docs/media/knowledge.png" alt="Knowledge: files, docs sites and battlecards"><br><sub><b>Knowledge</b>: PDF, Word, Markdown, whole docs sites, battlecards.</sub></td>
</tr>
<tr>
<td width="50%"><img src="docs/media/settings-ai.png" alt="Settings: choose the AI, local or your own key"><br><sub><b>Your AI</b>: on this Mac, Anthropic, or OpenAI-compatible.</sub></td>
<td width="50%"><img src="docs/media/setup.png" alt="Welcome: free, on your Mac, open source"><br><sub><b>Welcome</b>: no account, no sign-up.</sub></td>
</tr>
</table>

<div align="center">
<img src="docs/media/call-card.png" alt="The call card a minute before the meeting" width="520">
<br><sub>A minute before the meeting: one click to record. No bot joins.</sub>
</div>

<br>

## 📦 Install

1. **[Download the latest `.dmg`](https://github.com/ShlomoHacks/apartee/releases/latest)** and drag Apartee to Applications.
2. Open Apartee. The app isn't signed with an Apple developer account, so macOS stops the first launch: open **System Settings → Privacy & Security**, scroll to the message about Apartee and press **Open Anyway**.
   <details><summary>Or in Terminal</summary>

   ```bash
   xattr -dr com.apple.quarantine /Applications/Apartee.app
   ```
   </details>
3. Allow the microphone and system audio, choose your AI, add your documents. That's it.

> Needs a Mac with an Apple chip (M1 or newer) on macOS 14.4 or later. The speech model (about 1.2 GB) downloads on first launch. Calls in English, French and Spanish.

## 🧠 Choose your AI

| | Setup | What leaves your Mac | Cost |
|---|---|---|---|
| **On this Mac** | `brew install ollama` then `ollama pull llama3.1:8b`. Apartee finds it at `localhost:11434`. LM Studio works too. | Nothing | Free |
| **Anthropic** | Paste your key. Claude Haiku by default: the prompts are tuned for it. | Short text excerpts, never audio | Your key's usage |
| **OpenAI-compatible** | OpenAI, OpenRouter, Groq, Together… an address, a key, a model. | Short text excerpts, never audio | Your key's usage |

Keys stay in the macOS Keychain. Requests go straight from your Mac to the AI you chose.

## 🔐 Privacy

| What | Where it goes |
|---|---|
| Call audio | **Nowhere.** Turned into text on the Mac as it's heard, never saved. |
| Transcripts, recaps, documents, notes | Your Mac only, encrypted (AES-256-GCM, key in the Keychain). |
| Recent transcript lines and matching passages | Your AI, while the copilot is on. With a local model: nowhere. |
| Usage data, crash reports | **None.** Apartee has no server and no account. |

## 📊 Measured in public

On a public test of 57 buyer questions about a fictional product, each run three times: **163 of 171 answers right, 0 made up**, and every answer is published, misses included. [Read every question and every answer →](https://apartee.app/accuracy)

## 🛠 Build from source

Needs Rust (rustup), CMake, [Bun](https://bun.sh) and the full Xcode app.

```bash
git clone https://github.com/ShlomoHacks/apartee && cd apartee
bun install
bun run tauri dev        # run it
bun run tauri build      # build Apartee.app
```

```bash
cd src-tauri && cargo test --lib     # unit tests
bun scripts/i18n-check.ts            # every string in English, French and Spanish
```

<details>
<summary><b>How it works</b></summary>

```
Microphone ──► 16 kHz ──► Silero VAD ──┐
                                       ├─► Nemotron 3.5 ASR (on the Mac) ──► transcript
System audio ──► 16 kHz ──► VAD ───────┘                                         │
                              search your documents on the Mac (words + meaning) ▼
                                          your AI (local server, or your own key) ──► answer card
```

| Path | What it does |
|---|---|
| `src-tauri/src/audio/`, `vad.rs`, `asr.rs`, `listen.rs` | Microphone, system audio tap, pause detection, live transcription |
| `src-tauri/src/speakers.rs`, `voiceprint.rs` | Telling voices apart, recognising your own |
| `src-tauri/src/copilot/` | Search, request, answer parsing; `openai.rs` and `anthropic.rs` talk to the AI |
| `src-tauri/src/prompts.rs` | The instructions for each task |
| `src-tauri/src/knowledge.rs`, `convert.rs`, `gitbook.rs`, `semantic.rs` | Your documents: PDF/Word/HTML conversion, docs-site import, meaning search |
| `src-tauri/src/recap.rs`, `closer.rs`, `profile.rs`, `prepare.rs` | After the call |
| `src-tauri/src/mcp.rs` | A local connector so Claude Desktop can read your calls |
| `src/` | The interface (React + Tauri); translations in `src/locales/` |

A build made from the source never looks for updates; release builds set `APARTEE_GITHUB_REPO` (see `scripts/release-mac.sh`).
</details>

## 🤝 Contributing

Issues and pull requests are welcome. Found a bug? [Open an issue](https://github.com/ShlomoHacks/apartee/issues/new): the app's **Help → Report a problem** copies everything useful (never a word of your calls).

If Apartee helps you on a call, a ⭐ helps others find it.

## 📄 License

[MIT](LICENSE). Parts of the system audio capture are adapted from [Meetily](https://github.com/Zackriya-Solutions/meeting-minutes). Nemotron 3.5 ASR Streaming is licensed OpenMDW by NVIDIA. Product screens show made-up companies and people.
