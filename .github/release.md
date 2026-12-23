| Computer | File ending in |
| --- | --- |
| Mac with Apple Silicon | `mac-apple-silicon.dmg` |
| Mac with Intel | `mac-intel.dmg` |
| Windows 10 or 11 | `windows-setup.exe` |
| Ubuntu 22.04, Debian 12 or later | `linux.deb` |
| Other Linux, 64-bit Intel or AMD | `linux.AppImage` |

The installers are not signed with a paid developer certificate, so the first start needs one extra step:

- Mac: open the app once, then System Settings, Privacy & Security, Open Anyway.
- Windows: More info, then Run anyway.
- Linux AppImage: allow it to run as a program first (`chmod +x`).

New in this version:

- Linux.
- Taking songs apart into vocals and instruments, with HTDemucs, HTDemucs FT or Mel-Band RoFormer. Optional: a model is downloaded only when it is first used.
- "Hear the difference" makes a short sample with each model, to switch between while it plays.
