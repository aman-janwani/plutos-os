<p><img src="brand/png/plutos-lockup-on-light.png" alt="Plutos" width="320"></p>

# Plutos OS

[![CI](https://github.com/plutos-operating-system/plutos-os/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/plutos-operating-system/plutos-os/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/plutos-operating-system/plutos-os?label=release&color=7c3aed)](https://github.com/plutos-operating-system/plutos-os/releases/latest)
[![License: Apache 2.0](https://img.shields.io/github/license/plutos-operating-system/plutos-os?color=blue)](LICENSE)
[![Pull requests welcome](https://img.shields.io/badge/PRs-welcome-brightgreen)](CONTRIBUTING.md)
[![Last commit](https://img.shields.io/github/last-commit/plutos-operating-system/plutos-os)](https://github.com/plutos-operating-system/plutos-os/commits/main)

[![Ubuntu 26.04](https://img.shields.io/badge/Ubuntu-26.04-E95420?logo=ubuntu&logoColor=white)](#install-on-ubuntu-early-preview)
[![Mac: Homebrew](https://img.shields.io/badge/Mac-Homebrew-FBB040?logo=homebrew&logoColor=white)](#install-on-mac-assistant-only)
[![Built with Rust](https://img.shields.io/badge/Rust-000000?logo=rust&logoColor=white)](core/)
[![Built with TypeScript](https://img.shields.io/badge/TypeScript-3178C6?logo=typescript&logoColor=white)](desktop/ui/)
[![Website](https://img.shields.io/badge/website-try_the_demo-7c3aed)](https://plutos-operating-system.github.io)

**A free, open-source, Linux-based desktop where you ask and the computer does it.**

**Website: [plutos-operating-system.github.io](https://plutos-operating-system.github.io)**. Try the interactive desktop mock-up, watch the real `pikko` command, and see how it compares with Windows.

Windows makes everyday people fight settings, installers, updates and file formats. Plutos OS puts an AI in the dock. You say what you need:

- "My Wi-Fi keeps dropping." It finds the cause and fixes it after you say OK.
- "Free up space." It shows exactly what it will delete, takes a snapshot first, and can undo.
- "Make 3 slides about my bakery." Slides appear, ready to export to PowerPoint or PDF.
- "I need to track my monthly expenses." A small working app is made for you on the spot.

It still feels like a real operating system: wallpaper, windows, a dock, a control centre, desktop icons, a Bin and a lock screen. Built-in apps, web apps and Flatpak apps are all there when you want them.

## Principles

1. **Ask first, undo anything.** Risky actions need your OK, and every system change is snapshotted.
2. **You keep the keys.** The AI never types passwords, approves payments or sends messages on its own.
3. **Private by default.** System control runs on a local model that works offline. Cloud AI is visible, opt-in and can be switched off.
4. **Free for everyday use.** No ads, and no selling your data.
5. **Easy to switch.** Install on top of Ubuntu, or move from Windows with your files carried over.

## Status

**Early preview, being tested on real laptops.** Plutos OS now boots from a USB stick as a whole desktop: the dock with the ask bar, menu bar, control centre, lock screen, Settings, built-in apps (Files, Notes, Terminal, Calculator, Camera, Photos, Music, Docs, Sheets, Slides, a text and PDF viewer, the Store), and an installer that puts Plutos beside Windows or on the whole disk.

- **Try it without installing.** "Try Plutos OS" runs from the USB stick and never touches the computer's own disks; a hardware check says what works on that computer.
- **Install.** Beside Windows (Windows is shrunk only after a dry run says it is safe) or on the whole disk; a power cut during install can be resumed.
- **What it needs.** A 64-bit Intel or AMD PC, 8 GB of memory and about 41 GB of free disk; UEFI (Secure Boot works) or older BIOS.

The first public USB image will be linked here once it is signed and published. Until then you can build it yourself (see [`os/image/`](os/image/)) or use the AI core on Ubuntu below.

- AI core: [`core/`](core/) · desktop: [`desktop/`](desktop/) · the OS image and installer: [`os/`](os/)
- Design: [`docs/design/2026-11-27-pikko-os-design.md`](docs/design/2026-11-27-pikko-os-design.md)
- Website: [plutos-operating-system.github.io](https://plutos-operating-system.github.io), from [plutos-operating-system/plutos-operating-system.github.io](https://github.com/plutos-operating-system/plutos-operating-system.github.io)

## Install on Ubuntu (early preview)

The AI core (`agentd`) and the `pikko` command install on top of Ubuntu 26.04 LTS. Your files, apps and settings stay as they are.

```sh
sudo install -d -m 0755 /etc/apt/keyrings
curl -fsSL https://plutos-operating-system.github.io/plutos-os/pikko-archive-keyring.gpg | sudo tee /etc/apt/keyrings/pikko.gpg >/dev/null
printf 'Types: deb\nURIs: https://plutos-operating-system.github.io/plutos-os\nSuites: stable\nComponents: main\nSigned-By: /etc/apt/keyrings/pikko.gpg\n' | sudo tee /etc/apt/sources.list.d/pikko.sources
sudo apt update && sudo apt install pikko
```

Then log out and in again (or run `systemctl --user start pikko-agentd`) and try:

```sh
pikko ask "free up space"     # shows exactly what it would move and waits for: pikko approve <id>
pikko undo                    # after approving: puts it all back
```

Removing Plutos (`sudo apt purge pikko`) never touches your files or settings.

## Install on Mac (assistant only)

On a Mac, Plutos runs as an assistant beside macOS: volume, brightness, "free up space" with approval and undo, your own OpenRouter key kept in the Keychain. It does not replace macOS.

```sh
brew install plutos-operating-system/plutos/pikko
brew services start pikko        # starts now and at every login
brew install brightness          # optional: lets Plutos change screen brightness
pikko ask "free up space"
```

## Automatic updates

Plutos keeps itself up to date, so fixes reach you within hours to a day. It is on by default.

- **Ubuntu:** Ubuntu's own `unattended-upgrades` installs Plutos updates along with its security fixes. Turn it off with `sudo pikko updates off` (and back on with `sudo pikko updates on`); you can still update by hand with `sudo apt upgrade`.
- **Mac:** the assistant checks for a new release about every six hours and runs `brew upgrade plutos-operating-system/plutos/pikko`. The check sends nothing about you or your computer. Turn it off with `pikko updates off`; update by hand with `brew upgrade pikko`.

`pikko updates` shows whether it is on, the version you have and the last check. After an update the assistant restarts itself once it is idle, never in the middle of a request.

If you installed Plutos 0.2.x, update once by hand (`sudo apt update && sudo apt upgrade`, or `brew update && brew upgrade pikko`); from then on it updates itself.

For maintainers: the release workflow's tap bump runs in the `homebrew-tap` GitHub environment, which is meant to hold the `HOMEBREW_TAP_DEPLOY_KEY` secret limited to `v*` tags.

## Roadmap

| Phase | What | Where it is |
|---|---|---|
| 1 | AI core: system control with permission tiers and snapshots, local model, basic shell with dock and ask bar | Released for Ubuntu (`apt install pikko`) |
| 2 | Make, don't install: AI-made documents, slides, sheets and apps, with Office export | In the preview |
| 3 | Full OS feel: built-in apps, control centre, Overview, Bin, lock screen | In the preview |
| 4 | Own OS: branded installer, plus a Windows migration assistant | In the preview, being tested on real laptops |

## Contributing

We'd love help, especially from people who know Wayland, Ubuntu packaging, local LLMs, accessibility and installers. Start with [CONTRIBUTING.md](CONTRIBUTING.md).

## License

Plutos OS is [Apache-2.0](LICENSE). It includes other open-source projects under their own licences: see [NOTICE](NOTICE), and the full list with every licence text in [`core/packaging/THIRD-PARTY-NOTICES.txt`](core/packaging/THIRD-PARTY-NOTICES.txt), which every package also installs in `/usr/share/doc/<package>/`.

"Windows" is a trademark of Microsoft and "Ubuntu" of Canonical; Plutos OS is not affiliated with or endorsed by either.
