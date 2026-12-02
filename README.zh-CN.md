<div align="center">
  <img src="./public/logo.png" alt="EcoPaste" width="96" height="96" />

# EcoPaste

  **适用于 macOS 与 Windows 的本地优先剪贴板管理器。**<br>
  **本仓库是 [EcoPaste](https://github.com/EcoPasteHub/EcoPaste) 原 Tauri 版本的社区维护延续版**

  [English](./README.md) | 简体中文

  <br />

  <img alt="Tauri v2" src="https://img.shields.io/badge/Tauri-v2-24c8db?style=flat-square" />
  <img alt="Rust first" src="https://img.shields.io/badge/Rust-first-b7410e?style=flat-square" />
  <img alt="React 19" src="https://img.shields.io/badge/React-19-61dafb?style=flat-square" />
  <img alt="macOS" src="https://img.shields.io/badge/macOS-supported-000000?style=flat-square&logo=apple&logoColor=white" />
  <img alt="Windows" src="https://img.shields.io/badge/Windows-supported-0078d4?style=flat-square&logo=windows&logoColor=white" />
</div>

## 关于

EcoPaste-Next 是 [EcoPaste](https://github.com/EcoPasteHub/EcoPaste) 原 Tauri 代码库的非官方社区维护延续版本，并非 EcoPaste 官方版本，也未获上游维护者背书。原作者目前正在使用 Nsgo 框架推进独立的重构工作；本仓库不承接该重构项目。

它适用于 macOS 与 Windows，将剪贴板历史保存在本机，并提供搜索、快捷键和备份功能。

## 功能

- 采集纯文本、HTML、RTF、图片、文件和文件夹等剪贴板内容。
- 使用 SQLite FTS5 搜索剪贴板正文与备注。
- 按来源应用和内容类型过滤历史记录。
- 识别并跳过高置信敏感内容，例如私钥、服务 Token、AWS Key 和 JWT。
- 在独立预览窗口中查看文本、图片和文件记录。
- 支持粘贴、复制、复制为纯文本、定位文件、打开链接、添加备注、置顶、收藏、删除，以及将记录拖出到其它应用。
- 通过收藏、置顶、备注、自定义分组和可配置快捷动作组织历史记录。
- 可调整采集顺序、大小限制、保留策略、展示密度、列表排序和窗口行为。
- 支持导出和导入 `.ecopastebak` 备份，包括加密备份包。
- 剪贴板数据、资源缓存和设置均保存在本机。

## 快速开始

请仅从 [EcoPaste-Next Releases](https://github.com/ZhonFortune/EcoPaste-Next/releases) 下载安装包。应用内的「检查更新」只查询本仓库的最新发行版；发现新版本后，请在发行页面手动下载并安装。本项目不使用上游更新服务器或签名密钥。

- **Windows：** 安装包没有 Authenticode 签名。Microsoft Defender SmartScreen 可能提示风险或阻止安装，系统和组织的安全策略仍然有效。
- **macOS：** 安装包未使用 Developer ID 签名，也未通过 Apple 公证。Gatekeeper 可能阻止打开应用。

EcoPaste-Next 是项目名，安装后的应用仍叫 EcoPaste。保留原应用标识后，应用会使用原 EcoPaste 数据目录，无需手动迁移。请将本版作为替换版本安装，不要与上游版本并行安装。切换版本前建议先备份剪贴板历史。

从源码运行所需的环境和命令请参阅[贡献指南](./CONTRIBUTING.zh-CN.md)。

## 开源协议

本分叉按 [Apache License 2.0](./LICENSE) 分发。原 EcoPaste 代码保留上游版权及归属声明，包括 `Copyright 2026 ayangweb`。本 README 由 EcoPaste-Next 维护者为本分叉修改。
