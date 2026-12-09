# Lumien

**Lumien** is an independent, open-source Windows 11 desktop application for controlling the **TRYX Panorama SE ARGB 360 LCD display**.

Designed as a modern, lightweight, and clean alternative to the proprietary TRYX KANALI software stack, Lumien is built entirely in Rust:
- **Core / Protocol / Device Layer**: Rust, communicating natively with the display via Windows in-box USB printing driver (`usbprint.sys`).
- **Desktop Application**: Native Windows GPUI (`gpui-kit` v0.13.0) with system tray integration and zero WebView/JS runtime.

---


<img width="1923" height="1342" alt="image" src="https://github.com/user-attachments/assets/91f1d089-58b7-45b4-9cf5-38d7cb6626b7" />

## Current Status: Reverse Engineering & Protocol Recovery

Lumien is currently in the protocol discovery and reverse engineering phase. No speculative code or unstable dependencies are included.

Detailed research documentation:
- [Environment Baseline & Device Inventory](research/environment.md)
- [Tool Capabilities Matrix](research/tool-capabilities.md)
- [Application Architecture](research/application-architecture.md)
- [Progress Log](research/progress.md)
- [Confirmed Findings](research/evidence/confirmed-findings.md)
- [Hypotheses](research/evidence/hypotheses.md)
- [Unresolved Questions](research/evidence/unresolved-questions.md)
