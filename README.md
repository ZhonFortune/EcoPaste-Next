<div align="center">
  <img src="./public/logo.png" alt="EcoPaste" width="96" height="96" />

# EcoPaste

**A local-first clipboard manager for macOS and Windows.**<br>
**A community-maintained continuation of the original Tauri version of [EcoPaste](https://github.com/EcoPasteHub/EcoPaste).**

English | [简体中文](./README.zh-CN.md)

  <br />

  <img alt="Tauri v2" src="https://img.shields.io/badge/Tauri-v2-24c8db?style=flat-square" />
  <img alt="Rust first" src="https://img.shields.io/badge/Rust-first-b7410e?style=flat-square" />
  <img alt="React 19" src="https://img.shields.io/badge/React-19-61dafb?style=flat-square" />
  <img alt="macOS" src="https://img.shields.io/badge/macOS-supported-000000?style=flat-square&logo=apple&logoColor=white" />
  <img alt="Windows" src="https://img.shields.io/badge/Windows-supported-0078d4?style=flat-square&logo=windows&logoColor=white" />
</div>

## About

EcoPaste-Next is an unofficial, community-maintained continuation of the original Tauri-based EcoPaste codebase. It is not an official EcoPaste release, is not endorsed by the upstream maintainers, and does not continue the separate Nsgo-based rewrite that the original author is working on.

It keeps clipboard history on your device and provides search, shortcuts, and backups on macOS and Windows.

## Features

- Capture clipboard history for plain text, HTML, RTF, images, files, and folders.
- Search clipboard content and notes with SQLite FTS5.
- Filter history by source application and content type.
- Protect sensitive content by skipping high-confidence secrets such as private keys, service tokens, AWS keys, and JWTs.
- Preview text, images, and files in a dedicated preview window.
- Paste, copy, copy as plain text, reveal files, open links, add notes, pin, favorite, delete, and drag items out to other apps.
- Organize history with favorites, pinned items, notes, custom groups, and configurable item actions.
- Tune capture order, size limits, retention, display density, list sorting, and window behavior.
- Export and import `.ecopastebak` backups, including encrypted backup containers.
- Keep clipboard data, resources, and settings local to your machine.

## Getting Started

Download installers only from [EcoPaste-Next Releases](https://github.com/ZhonFortune/EcoPaste-Next/releases). **Check for Updates** looks for the latest release from this repository. If a newer version is available, open its release page to download and install it manually. EcoPaste-Next does not use upstream update servers or signing keys.

- **Windows:** Installers do not have an Authenticode signature. Microsoft Defender SmartScreen may warn or block installation; your security settings and organization policies still apply.
- **macOS:** Builds do not have a Developer ID signature or Apple notarization. Gatekeeper may prevent them from opening.

EcoPaste-Next is the project name; the installed app is still named EcoPaste. Keeping the original app identifier lets the app use the existing EcoPaste data directory without a manual transfer. Install it as a replacement, not alongside the upstream app. Back up your clipboard history before switching versions.

See the [contribution guide](./CONTRIBUTING.md) to run from source.

## License

This fork is distributed under the [Apache License 2.0](./LICENSE). The original EcoPaste code retains its upstream copyright and attribution notices, including `Copyright 2026 ayangweb`. The EcoPaste-Next maintainers modified this README for the fork.
