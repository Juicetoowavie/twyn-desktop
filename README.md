# Twyn

Twyn is an AI assistant that runs on your own computer, in your terminal. It picks a model that fits your hardware, downloads it, and can check your computer, work with your files and search the web for you, asking before it changes anything.

**Status: early alpha (0.0.1-alpha).** Expect rough edges and keep backups of anything important.

## What it does

- **Runs on the computer you have.** Twyn scans your memory, processor and graphics card and suggests models that will run at a usable speed, from 4 GB laptops to workstations.
- **Gets things done.** Ask it to check disk space, find files, update software or look something up. Commands and file writes need your approval first.
- **Works through longer jobs** step by step, and tells you where it stopped if it can't finish.
- **Remembers long conversations.** It keeps as much of the chat as your hardware can hold, up to 262k tokens, and sums up older parts so earlier details aren't lost.
- **Gets to know you.** Your twyn has a name you choose and a Me page of what it knows about you: plain text files you can read and edit.
- **Uses models you already run** in Ollama, LM Studio or TabbyAPI, without downloading them again.

## Platforms

| Platform | Status |
| --- | --- |
| Linux x86_64 | Developed and tested here |
| Linux ARM64 | Tested on a DGX Spark |
| Windows x64 | Experimental, not yet tested on real machines |
| macOS Apple Silicon | Experimental, not yet tested |
| macOS Intel | Not supported yet |

Twyn picks the fastest engine your computer can run: CUDA on NVIDIA graphics cards, Vulkan on other graphics cards, Metal on Macs, and the processor otherwise, falling back automatically if one doesn't start.

## Install

Prebuilt builds are on the [releases page](https://github.com/realvitali/twyn-desktop/releases), with SHA-256 checksums in `SHA256SUMS`:

| Platform | Download |
| --- | --- |
| Linux x86_64 | `twyn-0.0.1-alpha-linux-x86_64` |
| Linux ARM64 | `twyn-0.0.1-alpha-linux-aarch64` |
| Windows x64 | `twyn-0.0.1-alpha-windows-x86_64.exe` |

Download the file for your computer, make it executable (`chmod +x`) and run it. To build from source you need a recent stable [Rust](https://rustup.rs):

```sh
git clone https://github.com/realvitali/twyn-desktop
cd twyn-desktop
cargo build --release --locked
./target/release/twyn
```

The first run walks you through choosing and naming your twyn. It then downloads the AI engine (llama.cpp) and the model you picked, roughly 1 GB for small models and more for large ones. Every download is checked against a fixed SHA-256 checksum before use.

## Using it

Type a message and press Enter. **F1** shows the keyboard shortcuts. In a chat, `/home`, `/settings`, `/me`, `/models` and `/new` jump around, and Esc goes back.

`twyn --version` prints the version. Settings → What's new lists the changes in each release.

## Privacy

Twyn keeps your chats, your Me page and your models on your computer. Some things do go out:

- **Downloads** of the AI engine come from GitHub, and models from Hugging Face.
- **Web searches** send your search words to Exa, or to DuckDuckGo and Wikipedia if Exa is unavailable. Pages Twyn opens are fetched from the internet.
- **Models served by another app** (Ollama, LM Studio, TabbyAPI) receive your messages and Me page wherever that app runs.

Twyn reads files and lists folders without asking, except private places such as hidden folders and key files. After it has read your files during a task, it asks before sending anything to the internet. Commands and file writes always ask first.

## Where Twyn keeps things

| System | Folder |
| --- | --- |
| Linux | `~/.local/share/twyn` |
| macOS | `~/Library/Application Support/twyn` |
| Windows | `%LOCALAPPDATA%\twyn` |

Set `TWYN_HOME` to keep everything somewhere else, such as a larger drive. If Twyn runs short of memory, `TWYN_CONTEXT=8192` (or another number) limits how much conversation it holds at once. `NO_COLOR=1` turns off colors and animation, and `TWYN_REDUCED_MOTION=1` calms the animated background.

## Problems

If Twyn crashes, it saves a problem report to your Desktop and copies it to the clipboard. You can also create one any time from Settings → Send a problem report, or with `twyn report`. Reports include versions, hardware and recent logs, never your chats or Me page.

Settings → Send feedback opens a new GitHub issue with the version filled in. Bug reports and ideas are welcome at https://github.com/realvitali/twyn-desktop/issues.

## Uninstall

Settings → Factory reset erases everything Twyn stored. Then delete the program itself. You can also delete the folder listed above.

## Models and licenses

Twyn's own code is under the MIT license (see `LICENSE`). Each model has its own license, shown on its Hugging Face page. Most are Apache-2.0, and some, like Liquid's LFM models, have their own terms.

The model catalog lives in `models.json`. `scripts/catalog.py` adds and checks entries: it only accepts GGUF files from trusted publishers, pins each one to an exact version and checksum, and refuses anything Hugging Face's scan flags.

## Contributing

Issues and pull requests are welcome. Before sending a change, run:

```sh
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```
