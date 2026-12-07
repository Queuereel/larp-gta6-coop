# GTA VI — `larp` 2-Player Free-Roam Co-op Mod & Single-EXE Launcher

> ## Ветка `coop-fix` — исправленный мод для двоих
>
> **Первый раз (GitHub Desktop):** File → Clone repository → вкладка URL → `https://github.com/Queuereel/larp-gta6-coop` → Clone.
> Потом закрой игру и запусти **`УСТАНОВИТЬ-МОД.bat`** в папке репозитория. Он один раз спросит папку Larp и поставит мод в `mods`.
>
> **Обновление:** в GitHub Desktop нажми **Fetch origin → Pull origin**, затем снова **`УСТАНОВИТЬ-МОД.bat`** (игра должна быть закрыта).
> Что нового — в [`prebuilt/VERSION.txt`](prebuilt/VERSION.txt). Мод должен быть одной версии у обоих игроков.
>
> - Меню co-op: **F4** (меняется в `mods\coop.ini`, ключ `menu_key`). Пока меню открыто, игра не получает клавиатуру и мышь.
> - Чтобы и геймпад не дёргал игру в меню, добавь в свой `.bat`-лаунчер строку `set "LARP_TRAINER=1"` (перед запуском `larp.exe`).
> - Трафик и прохожие: пока вы ближе ~200 м, гость видит машины и людей хоста (меню F4 → «Traffic & NPC Sync»).
> - Не нажимай в лаунчере пака **Update Mod (Google Drive)** и не включай авто-установку мода: они вернут старую версию.
> - Откатиться: в `Larp\mods` удали `coop_mod.dll` и переименуй `coop_mod.dll.original` в `coop_mod.dll`.


A 2-player online free-roam co-op mod (`coop_mod.dll`), live Player 2 companion bot (`coop-bot.exe`), and standalone single-file launcher (`GTA6-Coop-Launcher.exe`) for **GTA VI Xbox Series `v1.0.2.1`** running on `larp` (NVIDIA & AMD).

## Features (v4.0.0)
- **Single-EXE Auto-Launcher (`GTA6-Coop-Launcher.exe`):** Auto-detects NVIDIA vs AMD GPU, downloads the matching official `larp` build from GitHub, downloads the Co-op Mod Pack automatically, and auto-locates + verifies `game_scarlett_master.exe` (`v1.0.2.1`).
- **60 Hz Low-Latency Sync & Real RAGE 9 Animations:** Adaptive jitter buffers (~26 ms on low-jitter connections) for both on-foot peds and vehicles, true `dt` velocity, smooth heading interpolation, steering angles, and verified RAGE 9 `TASK_GO_STRAIGHT_TO_COORD` locomotion (walk / jog / sprint / idle).
- **Custom Clothes & Host Story Save Sync:** Bundles the Host's default Co-op Story Save (`data-coop\` isolated — never touches Singleplayer `data\`) so joining friends share the Host's story progression (Lucia unlocked at the house + matching wardrobe), with reliable periodic `OutfitSync` replication.
- **Player Names, Live HUD Badge & Launcher Companion:** Custom player names synced live (`Packet::NameUpdate`), toggleable top-left HUD badge, in-game `F5` Co-op Menu, Host-authoritative P2 saves, UPnP port forwarding, and real-time two-way Launcher ↔ Mod telemetry & controls.

## Quick Start
1. Download **`GTA6-Coop-Launcher.exe`** from the [Releases](../../releases/latest) page and drop it into a clean folder.
2. Double-click `GTA6-Coop-Launcher.exe` — it auto-installs `larp` + `coop_mod.dll` + default Host Story Save and finds `game_scarlett_master.exe`.
3. Set your **Player Name**, pick **Host** (click **Allow Host Firewall** once + **Copy Invite**) or **Join** (click **Paste Invite & Join**), and click **PLAY GAME**.

## Building from Source
Requires Rust (`cargo`) and Visual Studio C++ Build Tools:
```powershell
.\bin\build-coop-mod.ps1
.\bin\build-release-packs.ps1
```
