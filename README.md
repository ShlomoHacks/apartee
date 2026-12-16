# Apartee

**A free, open-source copilot for your calls, on your Mac.**

Apartee listens to the call playing on your Mac (Zoom, Meet, Teams, Slack, any app) without joining it as a bot. It transcribes on the Mac, and when the other side asks a question, it shows the answer from your own documents, with its source, in a small window that stays out of your screen share. After the call it writes the recap, the follow-up email and the next steps.

- **Free.** No account, no sign-up, no subscription.
- **On your Mac.** Speech becomes text on the Mac. Audio is never saved or sent.
- **Your AI.** A local model (Ollama, LM Studio…), or your own Anthropic or OpenAI-compatible key.

## What it does

| During the call | After the call |
|---|---|
| Live transcript, you and the other side, voices told apart | Recap: summary, pains, next steps, risks, what you owe |
| Answer cards from your documents, with the source | Follow-up email draft that answers their open questions |
| "Help me now" (⌃⇧Space) answers the last question | Written answers to their questions, ready to paste |
| Battlecards when a competitor or objection comes up | A profile per prospect, built from every call |
| A checklist that ticks itself | Questions your documents couldn't answer, to answer once |
| Coaching nudges (talk ratio, next step) | Search and ask across all your calls |

Your calls can also be read by Claude Desktop through a local connector (Settings → Connections).

## Install

1. Download the latest `.dmg` from [Releases](../../releases) and drag Apartee to Applications.
2. Open Apartee. The app isn't signed with an Apple developer account, so macOS stops the first launch: open **System Settings → Privacy & Security**, scroll down to the message about Apartee, and press **Open Anyway**. Or, in Terminal: `xattr -dr com.apple.quarantine /Applications/Apartee.app`
3. Allow the microphone and system audio, and choose your AI.

Requires macOS 14.4 or later on Apple Silicon. The speech model (about 1.2 GB) downloads on first launch.

## Choose your AI

**On this Mac (free, nothing leaves the Mac)**

```bash
brew install ollama        # or download it from ollama.com
ollama pull llama3.1:8b    # any instruct model; bigger is better, smaller is faster
```

Apartee finds Ollama at `http://localhost:11434/v1` by itself. LM Studio (`http://localhost:1234/v1`) and any other server that speaks the OpenAI API work too.

**Your own key**

- *Anthropic*: paste your key; Claude Haiku is the default and the prompts are tuned for it.
- *OpenAI-compatible*: OpenAI, OpenRouter, Groq, Together… an address, a key and a model.

Keys stay in the macOS Keychain. Requests go straight from your Mac to the AI you choose.

## Privacy

| What | Where it goes |
|---|---|
| Audio | Nowhere. Turned into text on the Mac, never saved. |
| Transcript lines, matching passages of your documents | Your AI, while the copilot is on (a local model: nowhere) |
| Your calls, documents, notes | Stay on the Mac, encrypted (AES-256-GCM, key in the Keychain) |
| Usage data, crash reports | None. Apartee has no server. |

## Build from source

Needs Rust (rustup), CMake, Bun and the full Xcode app.

```bash
bun install
bun run tauri dev           # run
bun run tauri build         # build the app
```

Tests:

```bash
bun scripts/i18n-check.ts   # every string in English, French and Spanish
cd src-tauri && cargo test --lib
```

A build made from the source never looks for updates. Release builds set `APARTEE_GITHUB_REPO` (see `scripts/release-mac.sh`).

## How it works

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
| `src-tauri/src/copilot/` | The copilot: search, request, answer parsing; `openai.rs` and `anthropic.rs` talk to the AI |
| `src-tauri/src/prompts.rs` | The instructions for each task |
| `src-tauri/src/settings.rs` | The AI choice and the keys |
| `src-tauri/src/knowledge.rs`, `convert.rs`, `gitbook.rs`, `semantic.rs` | Your documents: PDF/Word/HTML conversion, docs-site import, meaning search |
| `src-tauri/src/recap.rs`, `closer.rs`, `profile.rs`, `prepare.rs`, `followups.rs` | After the call |
| `src-tauri/src/mcp.rs` | The local connector for Claude Desktop |
| `src/` | The interface (React); translations in `src/locales/` |

## License

MIT, see [LICENSE](LICENSE). Parts of the system audio capture are adapted from [Meetily](https://github.com/Zackriya-Solutions/meeting-minutes). Nemotron 3.5 ASR Streaming is licensed OpenMDW by NVIDIA.
