# Rtype

> macOS 選單列語音輸入工具：按 Fn 口述、翻譯選取文字，或對選取內容提問。語音交給 Gemini 處理，再貼回你正在使用的 App。這是 Yihwei Lian（GitHub: [Lianyihwei](https://github.com/Lianyihwei)）日常使用的個人專案，開發過程由他規劃需求並指揮 AI 程式代理實作與迭代。

A menu-bar voice input tool for macOS. Press **Fn** to dictate, **Fn+Left Shift** to translate selected text (or spoken audio), or **Fn+Space** to ask a question. Audio and text are sent to the Gemini API; the result is pasted back into the app you are using.

Rtype is a personal utility that Yihwei Lian ([Lianyihwei](https://github.com/Lianyihwei)) uses day to day. He specified the product behavior and directed AI coding agents to implement, test, and iterate on the codebase. It is not a company project.

## Features

- **Dictate (Fn).** Press and release Fn to start recording; press Fn again to stop. The transcript is pasted into the focused field. The original clipboard is restored afterwards.
- **Translate selection (Fn+Left Shift, tap).** If you release the combination within about 350 ms and there is a text selection, Rtype translates that selection without sending audio. A result panel appears. **Enter** pastes the translation over the selection; **Esc** dismisses the panel.
- **Translate by voice (Fn+Left Shift).**
  - Tap with **no** selection: recording continues; press Fn again to translate what you said.
  - Hold (about 350 ms or longer) **with** a selection: your speech is treated as an instruction applied to that selection.
  - Hold with **no** selection: the spoken audio is translated.
- **Ask (Fn+Space).** Record a question. If text is selected, it is sent as context. The answer appears in a panel; Esc dismisses it.
- **Cancel (Esc).** Drops the current recording (nothing is sent) or closes a result panel.
- **Jarvis mode** (on by default, toggle in Preferences). During dictation, Gemini may treat a clear spoken command as an action instead of text:
  - `search_web` — open a Google search
  - `open_app` — open a macOS app by name
  - `open_url` — open an `http://` or `https://` URL
  Ambiguous speech is treated as text to paste. You can also start a phrase with an explicit “type this in” cue so it stays text.
- **Live HUD and live transcription.** A floating HUD shows recording and processing state (volume-reactive trail while recording; transcript chunks while processing). On-device speech recognition is used only for the live preview.
- **Preferences.** Right-click the menu bar icon →「偏好設定…」to edit the API key, model name, custom vocabulary, and the Jarvis switch. Shortcuts are fixed to the Fn family and shown as read-only.
- **Single-instance lock.** A second launch is blocked so two copies do not compete for the microphone or clipboard.
- **Custom vocabulary.** Optional word list in the config file, to bias proper nouns in transcripts.

## Requirements

- **macOS only.** Tested on macOS 15 and macOS 26.
- A **Gemini API key** (Google AI Studio or equivalent). The example config uses the model name `gemini-3.5-flash`.
- **Rust / Cargo** (edition 2021) to build from source.
- macOS permissions (the app prompts or notifies when they are missing):
  - **Accessibility** (輔助使用) — paste into other apps and read the current selection
  - **Input Monitoring** (輸入監控) — global Fn shortcuts via `CGEventTap`
  - **Microphone** — voice recording
  - **Speech Recognition** — live transcription preview in the HUD
- To build the `.app` bundle, the [`cargo-bundle`](https://crates.io/crates/cargo-bundle) subcommand (`cargo install cargo-bundle`).

## Build and run

From the repository root:

```bash
# Unit tests (config, hotkeys, intent parsing, and other pure logic)
cargo test

# Build the release binary
cargo build --release
```

The binary is `target/release/rtype`. For a menu-bar `.app` with usage-description strings and ad-hoc signing, use the repo script (requires `cargo-bundle` on your `PATH`; the script itself calls `cargo bundle --release`):

```bash
chmod +x scripts/bundle.sh   # once, if needed
./scripts/bundle.sh
open target/release/bundle/osx/Rtype.app
```

`scripts/bundle.sh` also patches the generated `Info.plist` (`LSUIElement`, `NSMicrophoneUsageDescription`, `NSSpeechRecognitionUsageDescription`) and runs `codesign -s - --force --deep` on the app bundle.

On first launch, grant the permissions listed above in System Settings, then grant them again if you rebuild with a new ad-hoc signature.

## Configuration

1. Copy the example file to the user config path (this path is **outside** the git repo):

   ```bash
   mkdir -p ~/.config/rtype
   cp config.toml.example ~/.config/rtype/config.toml
   chmod 600 ~/.config/rtype/config.toml
   ```

2. Put your Gemini API key in `api_key`. Optionally set `model`, `translate_language` (default `繁體中文`), `vocabulary`, and the `[prompt]` system text.

3. **Do not commit a real API key.** `config.toml` is in `.gitignore`. Keep the key only in `~/.config/rtype/config.toml` (mode `600`). If the file is group- or world-readable, Rtype prints a warning and tells you to run `chmod 600`. You can also paste the key in Preferences; saving writes the same file and sets mode `600` on Unix.

4. `jarvis_mode` defaults to `true` if omitted. It is not currently listed in `config.toml.example`; the Preferences checkbox is the usual way to change it. A legacy `hotkey` key in an old config file is ignored and is dropped on the next save.

## Project layout

```
.
├── Cargo.toml
├── Cargo.lock
├── CHANGELOG.md
├── LICENSE
├── README.md
├── config.toml.example
├── assets/                 # app and HUD icons
├── designs/                # HUD design references
├── projects/               # internal plans used while building features
├── scripts/bundle.sh       # cargo bundle, Info.plist patch, ad-hoc sign
└── src/
    ├── main.rs             # app loop, tray, session wiring
    ├── audio.rs            # recording
    ├── config.rs           # load/save ~/.config/rtype/config.toml
    ├── hotkey.rs           # Fn family via CGEventTap
    ├── gemini.rs           # dictate / translate / ask API calls
    ├── intent.rs           # Jarvis intent parsing
    ├── executor.rs         # search_web / open_app / open_url
    ├── inject.rs           # paste and clipboard restore
    ├── selection.rs        # read selected text
    ├── prefs.rs            # Preferences window
    ├── hud.rs              # floating HUD and result panels
    └── live_stt.rs         # on-device live transcription preview
```

Current crate version in `Cargo.toml` is `0.1.0`. Feature history through 2026-10-25 is in `CHANGELOG.md`.

## How this project was built

Yihwei defined the workflow (shortcuts, translation panel, Ask, Jarvis) and used AI coding agents to write and revise the Rust implementation, add unit tests, and debug macOS-specific behavior (global shortcuts, clipboard paste, permissions). He reviewed the result and uses the app himself. This README describes the code as it exists in the repo; it does not claim a particular agent “authored” every line.

## License

[MIT](./LICENSE)
