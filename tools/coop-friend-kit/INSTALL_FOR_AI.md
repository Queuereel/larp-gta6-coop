# GTA VI — `larp` + 2-Player Co-op Auto-Launcher (NVIDIA & AMD)

> **For both humans and AI assistants:** This lightweight package auto-downloads the official **`larp`** build for your exact GPU (**NVIDIA** or **AMD**) directly from GitHub (`gamingwithhomie/larp`) and the **Co-op Mod Pack** (`coop_mod.dll` + `coop-bot.exe` + scripts) directly from **Google Drive**!

---

## 1-Minute Setup (NVIDIA or AMD)

1. Extract this zip into a clean folder (e.g., `C:\GTA6-Coop\`) — **OR** drop `Play-GTA6.cmd`, `mod-source.ini`, and `bin\` into your existing `larp` folder (preserves your existing shader `cache\` and `data\` save!).
2. Double-click **`Play-GTA6.cmd`**.
3. Click **`FIX & INSTALL EVERYTHING (1-Click)`**:
   - Picks your local folder containing `game_scarlett_master.exe` (Xbox Series master v1.0.2.1, SHA-256 `B99F876B74D4A77F03AF5F878223B27BD647B5C35A79D5DECD9F716504239E93`).
   - Detects your GPU (**NVIDIA** or **AMD**) and auto-downloads the matching official `larp` release from GitHub (`gamingwithhomie/larp`).
   - Auto-downloads the Co-op Mod (`mods\coop_mod.dll` + tools) from the Google Drive link in `mod-source.ini`.
   - Clones your Singleplayer save (`data\`) into an isolated Co-op profile (`data-coop\`) without touching Singleplayer!
4. Choose **`Online Co-op`** or **`Singleplayer`** and click **`PLAY GAME`**.

---

## Connecting to Your Host (In-Game `F5` Menu)

1. Copy the invite line your Host sends you (looks like `IP:27960 | token`).
2. Once loaded into Vice City, press **`F5`** to open the **LARP CO-OP Menu**:
   - **`Connection`** → **`Paste Host Invite from Clipboard`** → **`Connect to Host`**!
   - *(Tip: set your `Name` in the launcher first so the Host saves your money, car, clothes, and gear under your name and restores them automatically every time you rejoin!)*
3. **Controls:**
   - **`F5`** — Open / Hide Co-op Menu (`Up`/`Down` move, `Left`/`Right` change value, `Enter` select, `Backspace` back)
   - **`F6`** — Send `$1,000` to Player 2
   - **`F7`** — Save current car / Summon personal car
   - **`F8`** — Write live status snapshot to `logs\coop-mod.log`
