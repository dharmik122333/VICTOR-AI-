# VICTOR AI — by Dharmik

**Talk to your Windows PC. Victor sees your screen, draws guides, clicks buttons, opens apps, and replies by voice.**

<p align="left">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT License"></a>
  <img src="https://img.shields.io/badge/Windows-10%20%2F%2011-0078D6?logo=windows" alt="Windows 10 / 11">
  <img src="https://img.shields.io/badge/Voice-Live%20%2B%20Local%20STT-2ea44f" alt="Live Voice + Offline STT">
  <img src="https://img.shields.io/badge/Overlay-Direct2D-purple" alt="Direct2D Guide Overlay">
</p>

**Victor AI** is a Windows desktop AI assistant by **Dharmik** — giving Windows 10 and Windows 11 a native tray app, global hotkey, floating command bar, live voice, Direct2D on-screen annotations, WASAPI audio, Microsoft Store app launching, and DPI-accurate input.

> **Emergency Stop:** Hit **`Esc` twice** anywhere to stop Victor at once and release every held key or mouse button.  
> **Global Hotkey:** Press **`Ctrl + Shift + Space`** anytime to pop open or focus the Victor bar.

---

## What Victor Does on Windows

- **Live Voice & Spoken Replies (`Live` mode):** Streams your mic (`24 kHz` WASAPI) and screen to Gemini Live (`gemini-live`), listens for your voice, runs tools while you talk, and replies back through your speakers.
- **Offline Push-to-Talk (`PTT Mic`):** Uses `onnx-asr` (`parakeet:v3` on ONNX Runtime) right on your CPU — no cloud speech service needed.
- **Guide Overlay (`guide` mode):** Transparent, click-through **Direct2D + DirectWrite** window over your desktop drawing arrows, boxes, numbered step badges, labels, and answer cards without touching your mouse. Automatically hides drawings if a password box is focused.
- **Full Desktop & Store App Control (`drive` & `background` modes):**
  - Launches classic `.exe` tools **and** Microsoft Store / UWP apps (`WhatsApp`, `Instagram`, `Notepad`, `Chrome`, `Edge`, etc.) directly through Windows `AppsFolder`.
  - Per-Monitor V2 DPI aware from process start so clicks land cleanly even on `125%` / `150%` laptop display scaling.
  - Background mode drives a single chosen app through Windows UI Automation (`IUIAutomation`) without stealing your cursor.
- **Confirmation Pill + Safety Gate:** Risky shortcuts (closing apps/windows with `Alt+F4`, `Ctrl+W`, `Shift+Delete`, etc.) show a non-activating confirmation popup with a `0.5 s` accidental-click lock before enabling **Approve**.
- **Workspace Scenes, Voice Preview & Context Reminders:**
  - **Workspace Scenes** (`~/.freefall/scenes.json`): `create scene coding: code, chrome, mute`, `edit scene coding: code, terminal`, `restore scene coding`, `delete scene coding`, `list scenes`. Restores best-effort without closing unrelated windows or modifying unlisted settings.
  - **Voice Preview (opt-in)**: `enable voice preview` / `disable voice preview` (or orb menu → *Quick Actions → Voice Preview Before Run*) opens an editable transcript dialog with explicit **Confirm (Run)** / **Cancel** before running final Live voice transcripts. Defaults to `false` to preserve the existing voice flow.
  - **Context Reminders** (`~/.freefall/context_reminders.json`): `remind when opening notepad / notes.md: check tasks`, `enable reminder 1`, `disable reminder 1`, `edit reminder 1: updated`, `delete reminder 1`, `list reminders`. Fires once per focus activation. *Limitation*: document detection matches the active window title; apps that omit document names from their title bar fall back to app-level matching only.
  - **Elemental Orb FX**: Right-click/click the orb → *Elements (Orb FX)* (`doom`, `fire`, `water`, `lightning`, `wind`, `earth`).
- **Works With Almost Any Model:** Google Gemini, OpenRouter, OpenAI, Anthropic, DeepSeek, ChatGPT/Codex CLI (`chatgpt:`), Ollama, LM Studio, or vLLM.

---

## Architecture (Two Small Pieces Talking Over Localhost)

```
+-----------------------------------+        WebSocket (127.0.0.1:8765)        +-------------------------------------+
|   Victor Brain (Python .venv)     | <======================================> |   Victor Desktop (Rust / Win32)     |
|                                   |                                          |                                     |
|  - Planner & Live voice loop      |  screen frames + UIA tree + mic PCM ---> |  - Windows.Graphics.Capture (WGC)   |
|  - Element resolver / grounder    |                                          |  - Direct2D click-through overlay   |
|  - Local or hosted safety decider |  <--- actions / draw ink / voice_out     |  - WASAPI mic + speaker audio       |
|  - Offline ONNX STT (parakeet:v3) |                                          |  - SendInput + UIA + AppsFolder     |
+-----------------------------------+                                          +-------------------------------------+
```

---

## Windows Installation (Step-by-Step)

### Fastest Way (No Git, Python, or Rust Needed)
Download the portable Windows x64 zip directly (`37.6 MB`, bundled with signed Python `3.13.17` + static-CRT `Victor AI.exe`):
- Build/package locally anytime with:
  ```powershell
  powershell -ExecutionPolicy Bypass -File .\scripts\build-victor-dist.ps1
  ```
- Or deploy [`website/`](website/index.html) straight to **Vercel** ([vercel.json](vercel.json)) or **Render** ([render.yaml](render.yaml)) so anyone can download **`Victor-AI-Windows-x64.zip`** in one click, unzip, double-click **`Victor AI.exe`** (custom transparent logo + floating top-center speaking orb that vanishes the main bar when Live starts and pops back open when clicked). Includes **Get Free Key** & **Test Key**, preset model dropdowns, automatic Gemini quota fallback, instant 0-LLM Windows media/window shortcuts, and **Check Updates**.

### Developer Build From Source
Follow these exact steps if you want to develop or compile from source on Windows 10 or Windows 11 (~2–3 minutes).

### Step 1: Install the Required Tools

Open **PowerShell** (or install from each link) and make sure you have these four tools:

1. **Git**:
   ```powershell
   winget install --id Git.Git -e
   ```
2. **Python 3.13** *(or 3.12 — required for `onnxruntime` / `local-stt` wheels; Python 3.14+ doesn't have prebuilt `onnxruntime 1.23.2` wheels yet)*:
   ```powershell
   winget install --id Python.Python.3.13 -e
   ```
3. **Rust (MSVC toolchain)**:
   Download and run [rustup-init.exe](https://rustup.rs/), or:
   ```powershell
   winget install --id Rustlang.Rustup -e
   ```
   Make sure the default toolchain is `stable` (`rustup default stable`).
4. **Visual Studio 2022 Build Tools (C++ & Windows 11 SDK)**:
   ```powershell
   winget install --id Microsoft.VisualStudio.2022.BuildTools -e
   ```
   Open **Visual Studio Installer** -> **Modify** -> check **Desktop development with C++** (make sure the **Windows 10/11 SDK** and **MSVC v143 build tools** boxes are ticked) -> **Install**.

> **Windows Smart App Control note:** When building Rust crates (`cargo`) from source for the first time, Windows Smart App Control (if set to *Evaluation* or *On*) can block unsigned `build_script_build.exe` binaries during compilation. If Cargo fails with an Application Control error, build from a signed environment or adjust **Windows Security -> App & browser control -> Smart App Control**.

After installing all four, **open a new PowerShell window** so `git`, `py`, `cargo`, and VS build tools are on `PATH`.

---

### Step 2: Clone & Run the Setup Script

Pick a short folder path (like `C:\victor`) — Windows still has a 260-character path limit for some MSVC linker files.

```powershell
cd C:\
git clone https://github.com/dharmik122333/VICTOR-AI-.git Victor
cd C:\Victor
powershell -ExecutionPolicy Bypass -File .\scripts\setup-windows.ps1
```

What `setup-windows.ps1` does automatically:
- Creates `.venv` with Python 3.12/3.13
- Installs `victor` (`freefall` Python brain + `pywin32` + `onnx-asr` / `onnxruntime` + pytest)
- Compiles the Rust Windows client (`--release`) using `%TEMP%\victor-cargo-target` (avoids MSVC `LNK1104` path-length issues)
- Places the built executable at `.\bin\freefall-windows.exe`

*(Optional: pass `-WithOfflineVoice` if you also want to download the `parakeet:v3` offline speech model (~600 MB) right away for `PTT Mic`.)*

<details>
<summary>Manual Setup Commands (if you prefer doing each command yourself)</summary>

```powershell
git clone https://github.com/dharmik122333/VICTOR-AI-.git Victor
cd Victor

py -3.13 -m venv .venv
.\.venv\Scripts\python.exe -m pip install --upgrade pip
.\.venv\Scripts\python.exe -m pip install -e ".[dev,local-stt]"

# Build from a VS Developer prompt or with MSVC on PATH:
$env:CARGO_TARGET_DIR = "C:\vt"
cargo build --release --manifest-path .\clients\Cargo.toml --package freefall-windows --locked

mkdir bin -Force
Copy-Item "C:\vt\release\freefall-windows.exe" ".\bin\freefall-windows.exe"
```

</details>

---

### Step 3: Get a Model Key (or Run 100% Local)

Victor needs an AI brain to see your screen and act. Pick **any one**:

#### Option A — Google Gemini (Recommended for Live Voice, Free Tier Available)
1. Go to [Google AI Studio API Keys](https://aistudio.google.com/apikey) and click **Create API key**.
2. Save it in Windows so every terminal can see it:
   ```powershell
   setx GEMINI_API_KEY "your-gemini-key-here"
   ```
3. **Close and reopen PowerShell** so the new environment variable loads.

#### Option B — Local AI with Ollama (Free, 100% Offline, No Key)
1. Install [Ollama](https://ollama.com/) and pull a vision model (for example `qwen2.5vl` or `llama3.2-vision`).
2. Leave `ollama serve` running and set **Planner Provider** inside Victor's Settings to `ollama:<your-model>`.

#### Option C — OpenRouter / OpenAI / Anthropic / Codex CLI
- OpenRouter: `setx OPENROUTER_API_KEY "sk-or-..."` -> `openrouter:anthropic/claude-haiku-5.5`
- OpenAI: `setx OPENAI_API_KEY "sk-..."` -> `openai:gpt-6-luna`
- Anthropic: `setx ANTHROPIC_API_KEY "sk-ant-..."` -> `anthropic:<model>`
- ChatGPT subscription (via Codex CLI): sign in with `codex login` -> set provider to `chatgpt:`

---

### Step 4: Configure & Launch Victor

#### One-Click Launch
From the repo folder (`C:\Victor`), double-click **`victor.cmd`** in File Explorer, or run:

```powershell
.\victor.cmd
```

*(Or start both halves yourself in two terminals so you can see every log line:)*
- **Terminal 1 (Brain):**
  ```powershell
  cd C:\Victor
  .\.venv\Scripts\python.exe -m freefall serve --provider gemini:gemini-2.5-flash --stt off
  ```
- **Terminal 2 (Desktop GUI):**
  ```powershell
  C:\Victor\bin\freefall-windows.exe --gui
  ```

#### First-Time Settings Setup (Do Once)
When **Victor Setup & History** opens on first run:

1. **Planner Provider:** `gemini:gemini-2.5-flash` *(or your OpenRouter / OpenAI / Ollama spec)*
2. **Safety Decider:** `local` *(fast offline rule checker — no second key needed)*
3. **Speech STT:**
   - Keep `off` if you want **Live** hands-free voice (`[ Live ]` button)
   - Or set `parakeet:v3` if you want offline **`[ PTT Mic ]`** *(download once with `.\.venv\Scripts\python.exe -m freefall speech-model install parakeet:v3`)*
4. **Checkboxes:**
   - Check **Allow Drive mode** if you want Victor to click and type on your screen
   - Uncheck **Ask before risky actions** if you don't want the Approve popup on everyday clicks/Enter *(quit/close shortcuts like `Alt+F4` still ask for safety)*
5. Click **Save Settings** -> restart `Victor Brain` (`freefall serve`) once so it picks up your saved `config.toml`.

---

## Quick Controls Cheat Sheet

| Control / Mode | What it does |
|---|---|
| **`Ctrl + Shift + Space`** | Show / focus the floating **Victor** bar |
| **`Esc` twice** | Hard stop — cancels any running task & releases held keys |
| **`dry-run`** | Plans & logs what Victor *would* do without clicking anything |
| **`guide`** | Draws Direct2D highlights, arrows, step numbers & cards on screen |
| **`drive`** | Real mouse (`SendInput`) + keyboard + app launcher (`open`) |
| **`background`** | Targets a single selected app quietly via Windows UIA (`IUIAutomation`) |
| **`[ PTT Mic ]`** | Click once to record, speak, click **`[ Stop Mic ]`** to run |
| **`[ Live ]`** | Always-on voice + screen conversation with spoken replies |
| **Target dropdown** | Leave on **`Full Screen`**, or pick one app (e.g. `WhatsApp`, `chrome`) for faster local UIA element matching |

### Pro Tips for Speed & Accuracy
- **Recommended `C:\Users\<you>\.config\freefall\config.toml` settings for Gemini Live:**
  ```toml
  provider = "gemini:gemini-2.5-flash"
  decider = "local"
  stt = "off"
  drive_allowed = true
  confirmations = false
  grounder = "gemini-computer-use:gemini-3.5-flash-lite"
  live_silence_ms = 180
  ```
- **Target a specific open app** in the second dropdown once it's open (for example `WhatsApp` or `chrome`): Victor resolves buttons like *"Voice call"* or *"Search"* directly through Windows UI Automation (`~3 ms`) instead of waiting on a vision grounder call.
- **Hands off the mouse in `drive` mode:** Any physical mouse movement while Victor is clicking immediately pauses execution (`Paused`) as a safety takeover.

---

## Running Tests & Checking Parity

Everything implemented for Windows is covered by automated Python and Rust tests:

```powershell
# Rust protocol + shared client core + Windows client unit & e2e tests
$env:CARGO_TARGET_DIR = "C:\vt"
cargo test --manifest-path .\clients\Cargo.toml --package freefall-protocol --package freefall-client-core --package freefall-windows --all-targets --locked

# Clippy lint gate (warnings denied)
cargo clippy --manifest-path .\clients\Cargo.toml --package freefall-protocol --package freefall-client-core --package freefall-windows --all-targets --locked -- -D warnings

# Windows brain, ACL, Live, Draw, Guide, Speech & MSI tests
.\.venv\Scripts\python.exe -m pytest tests/test_live.py tests/test_draw.py tests/test_guide.py tests/test_data_dir.py tests/test_chatgpt_provider.py tests/test_windows_input.py tests/test_windows_control.py tests/test_doctor_data_folder.py
```

---

## Windows Code Signing (Smart App Control Ready)

Self-signed certificates do **not** satisfy Windows 11 Smart App Control. To ship CA-signed binaries that Windows trusts out of the box:

- **Option 1 (Free for Open Source): [SignPath Foundation](https://signpath.io/)** — apply with this public MIT repo and connect it to [`.github/workflows/release-windows-signed.yml`](.github/workflows/release-windows-signed.yml).
- **Option 2 (Paid): Microsoft Trusted Signing / OV / EV cert** — add `SIGN_PFX_BASE64` and `SIGN_PFX_PASSWORD` GitHub Actions secrets, or sign locally via:
  ```powershell
  .\scripts\sign-victor.ps1 -PfxPath C:\certs\victor.pfx -PfxPassword $env:PFX_PASS `
    .\dist\Victor-AI-Windows-x64\Victor AI.exe .\dist\Victor-AI-Windows-x64\bin\freefall-windows.exe
  ```
- Tag any release (`git tag v0.3.1 && git push origin v0.3.1`) to build, sign (when configured), checksum, and publish `Victor-AI-Windows-x64.zip` automatically.

---

## License & Shoutout

- Built for Windows as **Victor AI** by **Dharmik** (`dharmik122333`).
- Licensed under the MIT License — see [LICENSE](LICENSE).
- Technical client & protocol docs live in [clients/windows/README.md](clients/windows/README.md) and [protocol/freefall-protocol.v1.json](protocol/freefall-protocol.v1.json).

**Special thanks to [@walidboulanouar](https://github.com/walidboulanouar)** — creator of the original macOS [Freefall](https://github.com/walidboulanouar/freefall) project that inspired Victor AI!
