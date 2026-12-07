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

---

## 7. Progress, night of 2026-12-07 (tested on ONE PC with a stand-in player; NOT in a real two-PC session)

Friend package: `Downloads\GTA6-Coop-Update-2026-12-07-night.zip` (not installed into `Downloads\Yes`).
Still protocol v3: every packet change is an optional tail (older mods ignore extra bytes; newer mods
read a tail only if it is there). 38 tests pass (1 ignored).

### Step C — now done: clock, date, season, weather
- **Date**: `GET_CLOCK_DAY_OF_MONTH/MONTH/YEAR`, `SET_CLOCK_DATE(day, month, year)` (verified by read-back).
  WorldState tail `day, month, year`. Joiner sets it when different, not 23:55–00:05, at most every ~10 s.
  This story save's own date is 4/0/1970; that is what a host sends, and the joiner copies it.
- **Season**: game has 4 seasons (joaat `winter/spring/summer/autumn`), each with sub-variants.
  `GET_SEASON` 0xA8DEA12430B4DBDA, `GET_SEASON_SUB` 0x3F3ACBCC0677FAF4, `SET_SEASON(season, sub)`
  0xA1AFF1EBFAAD1345. Verified: getters = the pair the game's own script passed to the setter; set summer → read
  back summer, held 42 s; set winter back. WorldState tail `season, season_sub`.
- **Weather**: type table of 168 entries (pointer img+0xAB45EB8, 0x38 bytes each, hash first; entry 8 = joaat
  `rain`), alias table of 15 (`rain` → variant 0x2F55E2BE ...). Base names: HIGHPRESSURE SUNNY MISTY FOG CLOUDS
  OVERCAST OVERCASTDARK DRIZZLE RAIN THUNDER THUNDERSTORM HURRICANE SHOWER HAIL SANDSTORM (+ alias CLEAR).
  `GET_PREV_WEATHER_TYPE` 0x4358CD16B414BD51, `GET_NEXT_WEATHER_TYPE` 0x09D5557CAEFDE2C9,
  `GET_WEATHER_TRANSITION(&prev, &next, &blend)` 0xCBD0EB0DF539864D (blend verified),
  `SET_WEATHER_TRANSITION(prev, next, blend, false)` 0x5E2192A205C1C357 (set 50/52/0.5 → read back exactly).
  The game keeps cycling its own weather afterwards, so the joiner compares with every WorldState
  (`weather_looks_same`: same single weather, or same pair < 5% apart) and sets the host's state when not.
  A pair the game refuses 3 times (a type this build lacks) is skipped until the host's weather changes;
  unknown hashes are ignored by the game itself (bounds check, seen in-game: no crash).
  WorldState: `weather_hash` = host prev, tail `weather_next`, `weather_blend` (0..10000).
- Tests: joiner with `coop-bot --host-sim --season A:B --weather PREV:NEXT --date D/M/Y` → clock, date, season,
  weather all applied once, then quiet; real game as host → `coop-bot --bot` printed the host's weather/season
  every 10 s (`[WORLD]` lines).
- Soak: 20 min joiner vs `--host-sim --weather-cycle` (a new weather pair every 90 s): 12 changes followed, P2 rebuilds=0,
  no errors. `--weather-step 20`: 19 changes in 7 min; the unknown hail variant 0x796AD3D7 was skipped and sync carried on.
- Host soak: real game as host 20 min with `coop-bot --bot`: no errors, WorldState every second, clean disconnect.

### Health (new)
`GET_ENTITY_HEALTH` / `GET_ENTITY_MAX_HEALTH` / `SET_ENTITY_HEALTH(ped, h, 0)` (verified; max 170).
ProfileSync tail `health, max_health`; host saves `health` in the joiner's save (PeerSaveRestore tail).
On restore the joiner gets it back (clamped to max/4..max). Tested with `--restore-health 60`: "Restored health:
60 of 170"; the game itself regenerates to half (85).
Host side tested too: real game as host + `coop-bot --bot --health 120` → host wrote `health = 120` to
`data/peers/BotP2.ini` and sent the save back on reconnect.

### Research tools (test install only; off unless `COOP_NATIVE_TRACE=1`)
`bench\coop-research-run.ps1 -Tag X -Trace -TraceRanges a-b -InputScript bench\input\press-a.txt [-Role join]`.
Probe verbs appended to `larp-amd\logs\coop-probe.txt`: `call`, `watch`, `scandump <rva> <len>`,
`scanderef <rva> <len> [off]`, `scanhashes <rva> <count> <stride>`. Offline: the decrypted image
`larp-amd\cache\images\larp-image-b99f876b74d4a77f.dll` + `tools\native-research\natives-b99f876b.tsv`
(data/impl refs per native) found the weather natives without guessing.

### Still not synced
- Traffic / NPCs: needs a way to list nearby cars/peds. A trace of the whole PED range (idx 5400-6100, 8 min of play,
  `bench/coop-runs/pedtrace1` on the test install) saw no (ped, array) native being called; next try the game's entity pools
  (offline: find the pool globals the entity natives use) or trace other modules during busier play.
  Offline: img+0x7BA630 (used by almost every entity native) = 0x4372D0 handle→object (a lock-free table of
  entities that already have a script handle; ambient traffic usually has none) + a vtable type check
  (0x291DD2F1). So listing traffic needs the real vehicle/ped pools - not found yet.
  Each game still has its own cars and people.
- Armour, ammo.
  Offline lead (08:10): GET_ENTITY_HEALTH (impl 0x5DAB190) and GET_ENTITY_MAX_HEALTH (impl 0x3C2FDF0) both call
  0x2BA4E0 (entity, &health, &max) after a type-flag test on [ent+0x30] bit 0x1C. No other native in the table
  calls 0x2BA4E0, so armour is read some other way: needs a disassembler (llvm-objdump, a download) or in-game
  probes on the test install.
  With llvm-objdump (rustup component llvm-tools, installed 2026-12-07 with the user's OK) + scratchpad xref tool:
  ped health lives in a component (lookup 0x4DB7B80 by [ent+0x9c]) -> [comp+0x20] = obj, [obj+0x68] = D;
  D+0x40 health, D+0x38 max health, D+0x34 unknown. Native 0xD02624B2F79FC723 (idx 5552) returns int(D+0x34).
  In-game read (run armour1): health 85, max 170, 0xD026... = 100, 0x17CDB10CB8FF5BE9 = 170 (max health again),
  0x49EC11AA34BD501D = 40.8 (another component, +0x38). 0x9B2B5774602469A3 (ped, 0..5) = -1 for all six
  (per-ped "slots" set by 0xD4074D363491668F - not armour as far as can be told). D+0x34 = 100 might be armour
  or max armour; no setter found, and nothing in the game changed it, so it is NOT verified. Armour still not synced.
  Traffic lead (09:00): entity -> script handle is 0x2A6520(entity, &handle, 2) (PLAYER_PED_ID impl 0x5172940).
  91 natives call it; none of them fills an array of handles (all single-entity getters; 0x101C480 is a hash-map
  lookup of named entities, not a list). Listing nearby cars/peds needs the ECS tables directly (entity ids:
  type in bits 17-21, index in the low 17 bits; per-type tables at img+0xABBEEC8..EE8, see 0x50DBE50/0x4DA6540).

### Traffic / NPC workaround (2026-12-07 morning, research only - nothing in the mod yet)
- 0x58807E9B3CC54789 (idx 5465) = closest ped to a point. Args: vec packed in 2 cells (x|y, z), radius f32,
  bool, bool, Ped* out (16-byte handle), bool x4; returns bool. Queries the ped grid (img+0xAB72E08).
  VERIFIED in-game (run traffic1): (vec, f:100, 1, 1, out, 0,0,0,0) returned a real ambient ped 22 m away
  (coords + model read back). With (0,0) as the two bools: nothing. A 3x3 grid of queries (300 m apart, r=300)
  found 3 different peds, incl. our own Player 2 puppet (filter by model / handle).
- 0x0655B748BDA840CC (idx 4568) = random vehicle in an area: args x, y, z, radius (separate f32 cells),
  model key (0 = any); returns a vehicle handle. Queries the vehicle grid (img+0xA9EC940), picks a random hit,
  filter flags 0x104 (probably skips mission/script cars). NOT verified: returned 0 every time at the test spot
  (a porch by the sea, no traffic; the Player 2 car nearby is a script car).
- Plan ("host bubble"): host samples peds/cars within ~80 m (grid of closest-ped queries + repeated random-vehicle
  queries), sends model/pos/heading/vel of up to ~16 each; joiner spawns copies with VI_CREATE_*_ASYNC and moves
  them like the P2 puppet, and deletes its own ambient ones found by the same queries. Next: verify 4568 at a road.
