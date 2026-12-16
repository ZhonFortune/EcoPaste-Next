<div align="center">
  <img src="./public/logo.png" alt="EcoPaste" width="96" height="96" />

# EcoPaste

**A local-first clipboard manager for Windows.**<br>
**A community-maintained continuation of the original Tauri version of [EcoPaste](https://github.com/EcoPasteHub/EcoPaste).**

English | [简体中文](./README.zh-CN.md)

  <br />

  <img alt="Tauri v2" src="https://img.shields.io/badge/Tauri-v2-24c8db?style=flat-square" />
  <img alt="Rust first" src="https://img.shields.io/badge/Rust-first-b7410e?style=flat-square" />
  <img alt="React 19" src="https://img.shields.io/badge/React-19-61dafb?style=flat-square" />
  <img alt="Windows" src="https://img.shields.io/badge/Windows-supported-0078d4?style=flat-square&logo=windows&logoColor=white" />
</div>

## About

EcoPaste-Next is an unofficial, community-maintained continuation of the original Tauri-based EcoPaste. [Upstream EcoPaste](https://github.com/EcoPasteHub/EcoPaste) has completed its NSGo rewrite and now releases for macOS only. EcoPaste-Next continues to provide Windows installers.

It keeps clipboard history on your device and provides search, shortcuts, and backups.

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

Download the Windows installer for your architecture (`x64` or `arm64`) from [EcoPaste-Next Releases](https://github.com/ZhonFortune/EcoPaste-Next/releases).

The installers are unsigned. Microsoft Defender SmartScreen may warn or block installation.

EcoPaste-Next is the project name; the installed app is still named EcoPaste. Keeping the original app identifier lets the app use the existing EcoPaste data directory without a manual transfer. Install it as a replacement, not alongside the upstream app. Back up your clipboard history before switching versions.

See the [contribution guide](./CONTRIBUTING.md) to run from source.

## License

This fork is distributed under the [Apache License 2.0](./LICENSE). The original EcoPaste code retains its upstream copyright and attribution notices, including `Copyright 2026 ayangweb`. The EcoPaste-Next maintainers modified this README for the fork.
