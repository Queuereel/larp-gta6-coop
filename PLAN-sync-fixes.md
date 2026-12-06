# Co-op sync fix plan (handoff for the next agent)

Written 2026-12-07 after a real 2-player session (joiner = this PC, host = friend "Showid").
Status: **Steps A, B and the clock part of C are built (uncommitted on `sync-smoothness`), not yet tested in-game.
See section 6 "Progress" at the bottom for what was done and what is still open.**

The player reported: positions not synced, entities not synced, time/weather not synced,
avatar not synced, cars bugged — "like two saves overlapping each other".
They want: two-way sync, the **host authoritative** for time, weather and entities, and the
**host saving all of the joiner's attributes**.

---

## 1. Ground rules (read first)

- **Repo:** `C:\Users\melke\Downloads\coop-src`, branch `sync-smoothness` (on top of the author's v4.0.0, commit 937a0f1).
  `origin` is the original author's repo — **never push**. Commit locally only when the user asks.
- **Cargo workspace:** `tools\coop-src` — crates `coop-proto`, `coop-mod` (cdylib loaded into the game), `coop-bot` (headless test peer), `coop-launcher`.
- **Build:** `cargo build --release -j 2 -p coop-mod -p coop-bot -p coop-launcher` (keep `-j 2`: the user does not want loud fans).
- **Test:** `cargo test --workspace -j 2` (29 tests passed at the time of writing).
- **Never run `cargo fmt` on the whole crate.** Format only lines you touch.
- **Line endings:** git stores LF, the working copy is CRLF (autocrlf). Keep edited files CRLF.
- **Do not run the game between 02:00 and 03:00**, and don't run heavy jobs when the user is asleep. Running the game = loud fans; ask first.
- Don't approve UAC prompts; ask before installing into or replacing files in the user's live game folder.
- The live game folder for this PC is `C:\Users\melke\Downloads\Yes` (logs in `Yes\logs\coop-mod.log`, status in `coop-status.json`).
- Every protocol change needs **both** players to update → build a new friend package afterwards
  (previous one: `Downloads\GTA6-Coop-Update-for-Host-2026-12-06.zip`, layout: `INSTALL.cmd`, `README.txt`,
  `update-files\{GTA6-Coop-Launcher.exe, install-update.ps1, mods\coop_mod.dll, tools\coop-bot.exe}`).
- Missing evidence: we only have the **joiner's** log. Ask the user for Showid's `logs\coop-mod.log` to confirm the host side.

## 2. How the mod works today (short)

- Protocol v3 over UDP 27960 (`coop-proto/src/packet.rs`, `PROTOCOL_VERSION` in `coop-proto/src/lib.rs:12`).
  Note: `savesync.rs` also checks `PROTOCOL_VERSION`, so bumping it also affects launcher save sync — bump deliberately and test both.
- `coop-mod/src/lib.rs`: worker thread (16 ms tick) — networking, jitter buffers, host-side save of the joiner (`host_save: PeerSaveRestore`).
- `coop-mod/src/engine.rs`: game script thread, `on_elected_frame` (~line 456) — reads the local player, applies
  restore, clock sync, and `sync_player2` (~line 1478) which drives the **puppet ped + one puppet vehicle** of the other player.
- Both PCs run their **own full single-player world**. Only the other player's ped/vehicle, outfit, cash/profile
  and (before launch) the host's story save are shared. No traffic/NPC/weather sync exists.

## 3. Problems found and their causes

| # | Symptom | Root cause (evidence) | Code |
|---|---------|----------------------|------|
| P1 | Avatar wrong / "two Jasons" | Shared host save ⇒ both worlds contain the same Jason & Lucia. Nothing prevents both players picking the same protagonist. When both are the same, the puppet is spawned as a generic ped from `rp.model_key` and looks like a random NPC. Log: both ended as Jason. | `engine.rs` `sync_player2` 1496–1586 |
| P2 | Puppet keeps changing body | Every reconnect re-applies `PeerSaveRestore`, which calls `start_switch_story` and switches the **local** character; the puppet then claims the other perschar → ping-pong ("Switched to Jason / Claiming Lucia / Switched to Lucia / Claiming Jason"). Puppet respawned with 4 different models within 5 s (log 690–695 s). | `engine.rs` 667–700, 1155, 1236–1300; `lib.rs` 1241–1249, 1436+ |
| P3 | Clothes never sync | Wardrobe capture reports `matched 0/0 worn items` every time → worn-item scan returns nothing for these peds. | `wardrobe.rs` `capture_outfit` 215, `scan_wardrobe` 70 |
| P4 | "Positions don't sync" | (a) Script thread elected only after **445 s** — no puppet at all for ~7 min although the network was fine (RTT ~16 ms, 30–40 pkt/s). (b) P1/P2 churn deletes/respawns the puppet repeatedly. The movement code itself looks OK. | `engine.rs` ~475 (election), `sync_player2` |
| P5 | Cars bugged / duplicated | `VehicleState.net_id` is hard-coded to `1` — no shared vehicle identity or owner. Partner takes a traffic car ⇒ your game spawns a copy while the original stays. Entering the partner's car ⇒ the other game spawns yet another copy. Unoccupied cars are sent only every 20th tick and snapped only if > 12 m off. Model change ⇒ delete + respawn. | `engine.rs` 600–640 (net_id), 1785–1927; `lib.rs` 780–790 |
| P6 | Time drifts | Host → joiner only, sent every 2 s, joiner corrects only when > 2 min off and checks every 300 frames (~11 s). | `lib.rs` 844–851; `engine.rs` ~800–810 |
| P7 | Weather never synced | `weather_hash` is always sent as `0`; no weather natives are mapped (only ~70 wrappers of 6820 natives exist in `natives.rs`). | `lib.rs` 849; `natives.rs` |
| P8 | NPCs/traffic not synced | Not implemented at all; natives for population density / entity enumeration are not mapped. | — |
| P9 | Host save incomplete | Host saves char, model, last pos/heading, wallet/bank/stash, personal vehicle, weapon loadout index, storage summary, outfit. **Not** saved: health, armour, full weapons + ammo, current vehicle. | `lib.rs` 1352–1430 |

## 4. Decision: host saves all of the joiner's attributes

Agreed with the user. Caveats to respect:
- Story/mission progress is **not per player** — both play the host's shared save.
- Apply the host's saved data **once per session** (first join), never on every reconnect (that caused P2).
- Keep a **local backup** of the joiner's attributes on the joiner's PC so a host crash can't wipe them.

## 5. The plan (in this order)

### Step A — stop the body-swapping (biggest win, low risk, no game research needed)
1. **Character lock.** Host's protagonist always wins. Joiner automatically gets the other one; the F5 menu blocks
   picking the protagonist the partner uses (show a toast). If the other protagonist isn't unlocked, the joiner
   uses ONE fixed NPC model (stable, never random). Send the claimed character explicitly (new field or packet).
2. **Restore once.** Track "restore applied for this session" (per host session id) and ignore repeats on reconnect.
   Never switch the local character from a restore if it conflicts with the host's current character.
3. **Debounce puppet rebuilds.** Only delete/respawn the puppet when the partner's model/char has been stable
   for ~1 s (≈25–30 frames). Log one line per rebuild with the reason.
4. **Host saves everything (P9).** Extend `PeerSaveRestore` + host_save with health, armour, weapons + ammo,
   current vehicle; joiner keeps a local backup file (e.g. `logs\..\coop-joiner-backup.ini` — pick a sane path).
5. **Investigate the 445 s election delay** (`engine.rs` around line 475 and the election logic). Goal: active shortly after the player is in the world.
6. **Debug counter:** add "P2 updates applied/s" and "puppet rebuilds" to the F9 network panel (`overlay.rs` `NetDebug`) and to `coop-status.json`.
7. Fix wardrobe capture (P3) if the cause is findable from code; otherwise note it for the in-game research step.

Done when: tests pass, `coop-bot` loopback shows no rebuild churn when the bot switches characters,
and a real session shows each player as the right protagonist without swapping.

### Step B — cars
8. Real vehicle ids: `net_id` = owner-assigned unique id + owner flag. Map remote ids to local entities.
9. Entering the partner's car seats you in **their** puppet car (no new copy); the local original traffic car the partner took is deleted/hidden.
10. Passenger seats synced both ways; parked cars keep sending position (lower rate is fine, but every update applied).

### Step C — host controls clock & weather
11. Host clock applied continuously: send every 1 s, correct when > 30 s off (and include the day if available).
12. **In-game research (needs the game running — ask the user, never 02–03):** find natives for weather get/set,
    ambient ped/vehicle density, and enumerating nearby entities. Add wrappers in `natives.rs`, then fill `weather_hash`.

### Step D — host's traffic & NPCs (only if Step C finds the natives)
13. Joiner disables ambient population near the players; host sends its ~20 closest vehicles/peds
    (id, model, pos, vel, heading) at a low rate; joiner mirrors them as puppets. Bounded area only —
    full-city sync is not realistic for a single-player game.

### After each step
- Bump `PROTOCOL_VERSION` if packets changed (check save sync still works), run all tests, build,
  build a new friend package, tell the user both players must update. Ask before installing into `Downloads\Yes`.

---

## 6. Progress (2026-12-07, built + unit-tested, NOT tested in a real session yet)

No `PROTOCOL_VERSION` bump was needed: the only packet change is an **optional tail** on `PeerSaveRestore`
(old decoders ignore trailing bytes; new decoders read it only if present). Old and new mods can still play together,
but both players should update to get the fixes. 36 tests pass (`cargo test --workspace -j 2`).

New shared rules live in `coop-proto/src/sync.rs` (unit-tested): story-char conflict rules, signed clock difference
(wraps at midnight), vehicle-id constants and the "receiver-owned" flag, and a `Debounce<T>` helper.

### Step A — done
1. **Character lock** (`engine.rs` step 7b): joiner only. When the host's character is stable (~1 s) and is the same
   protagonist as ours, we switch to the other one, or to NPC preset 0 if the other isn't unlocked (`is_persistent_character_valid`).
   Retries every 300 frames. F5 menu blocks Jason/Lucia/"restore story char" when the host is playing it (toast).
   No new packet: `PlayerState.char_hash` already carries the claimed character.
2. **Restore once**: `pending_restore` is kept in the engine until our player exists, no character job runs and the
   host's char is known (or 150 frames passed). Applied once per game session per host name (`restore_applied_for`);
   repeats are logged and ignored. A restore never switches us onto the protagonist the host is playing.
   Position is saved by the host but intentionally **not** auto-restored (could drop the joiner in an unloaded area).
   The joiner's cash/outfit are only sent to the host after the restore settled (`restore_settled`), so the host no
   longer saves its own money as the joiner's.
3. **Debounced puppet rebuilds**: `p2_ident` debounce (25 frames). Rebuild only when the wanted body
   (`PuppetBody::Perschar | Model`) differs from the current one; one log line per rebuild with the reason.
   Fixed loops: spawner fallback model, "perschar not unlocked" re-check (cached 300 frames).
   `release_p2_ped` re-parks our own story ped if the puppet was wearing it; claimed peds are unfrozen + collision on.
4. **Host saves more**: `weapon_hash` + `last_vehicle_key` added (optional tail), position re-saved every 25 m.
   Joiner keeps a local backup `data-<slot>\host-backups\<host>.ini` every 10 s; used if the host sends nothing within 8 s.
   **Not done:** health, armour, ammo — no verified natives for them in `natives.rs` (needs in-game research).
5. **Slow start**: log line "Game scripts started (game frame N)" marks when the game first runs a script calling
   PLAYER_PED_ID. If that line itself appears ~445 s after launch, the delay is the game loading, not the mod.
   Check this in the next log before changing the election logic.
6. **Debug counters**: F9 panel rows "P2 moves" (/s) and "Rebuilds"; also in `coop-status.json` `net` and the STATUS log line.
7. **Wardrobe (P3)**: root cause not findable from code. Added `wardrobe::diagnose`, logged once per character as
   "Clothes sync check (...): ..." when nothing is captured. Read that line in the next log to see where the read stops.

### Step B — done
8. `VehicleState.net_id` = our own id per vehicle (2.., `my_veh_ids`), or `0x8000_0000 | their id` when we sit in our copy of
   THEIR car. Old mods send 1; ids < 2 never trigger a "different car" respawn.
9. When the partner sits in our car (flagged id) their puppet is seated in our real car — no extra copy; if they drive it and
   we don't, it follows their path. Seat picking never pulls anyone out (`pick_seat`). Cars the local player sits in are never deleted.
10. Copy respawns on model change or (new mods) car-id change. Unoccupied-car send rate unchanged.
   **Not done:** deleting the original traffic car the partner took in the other world (no entity enumeration natives).

### Step C — clock done, weather not
11. Host sends WorldState every 1 s while its game is live; joiner applies each one once and snaps when > 20 game-seconds off.
12. **Weather and Step D (traffic/NPC mirroring) still need in-game native research** — nothing guessed, because a wrong native id can crash the game.

### Next for whoever continues
- Get both players' `logs\coop-mod.log` from the first session with this build; check: "Game scripts started", "Clothes sync check",
  "Rebuilding Player 2", "World clock set", "switching you to", and the STATUS lines (`rebuilds=`, `save_applied=`).
- Then in-game research for weather / health / armour / population natives (Step C.12, Step D).
