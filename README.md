<div align="center">
# EcoPaste-Next

**A local-first clipboard manager for macOS and Windows.**

English | [简体中文](./README.zh-CN.md)

  <br />

  <img alt="Tauri v2" src="https://img.shields.io/badge/Tauri-v2-24c8db?style=flat-square" />
  <img alt="Rust first" src="https://img.shields.io/badge/Rust-first-b7410e?style=flat-square" />
  <img alt="React 19" src="https://img.shields.io/badge/React-19-61dafb?style=flat-square" />
  <img alt="macOS" src="https://img.shields.io/badge/macOS-supported-000000?style=flat-square&logo=apple&logoColor=white" />
  <img alt="Windows" src="https://img.shields.io/badge/Windows-supported-0078d4?style=flat-square&logo=windows&logoColor=white" />
</div>

## About

EcoPaste-Next is an unofficial, independently maintained fork of [EcoPaste](https://github.com/EcoPasteHub/EcoPaste). It is not an official EcoPaste release and is not endorsed by the upstream maintainers.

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

See the [contribution guide](./CONTRIBUTING.md) for prerequisites and how to run the app from source. Installers from the upstream project are not EcoPaste-Next releases.

## License

This fork is distributed under the [Apache License 2.0](./LICENSE). The original EcoPaste code retains its upstream copyright and attribution notices, including `Copyright 2026 ayangweb`. The EcoPaste-Next maintainers modified this README for the fork.
