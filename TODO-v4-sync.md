# Co-op v4 World Sync - Remaining Work

## ✅ COMPLETED (this commit)
- [x] `engine.rs` - Wire in `WorldSyncRuntime`, send health/death, spawn Player 2 immediately, visibility watchdog, seat P2 into synced cars
- [x] `lib.rs` - Add `mod world_sync;`, use `peek_latest()`, route packets 7 + 19-24, send outbound world packets, send full WorldState
- [x] `coop-bot` - Update for new v4 `PlayerState` / `VehicleState` / `WorldState`
- [x] Build - `cargo test --workspace` passes with 0 errors (38 tests)

## 🔄 NEXT STEPS (require in-game testing)

### 1. In-Game Testing with BOTH Players
- [ ] Test with both players on the new build
- [ ] Verify: character lock (no "two Jasons"), puppet stability, clothes sync
- [ ] Verify: vehicle claim/ack/lease flow, shared rides, no duplicate cars
- [ ] Verify: world clock sync (host authoritative), wanted stars sync
- [ ] Verify: weather sync (needs native research - see below)
- [ ] Verify: ambient traffic/ped mirroring (needs native research - see below)
- [ ] Check logs for: "Game scripts started", "Clothes sync check", "Rebuilding Player 2", "World clock set", "Vehicle claim confirmed", STATUS lines (`rebuilds=`, `save_applied=`)

### 2. Native Research (requires running the game - NOT 02:00-03:00)
- [ ] **Weather**: Find/verify `GET_WEATHER_TYPE_TRANSITION` / `SET_WEATHER_TYPE_TRANSITION` (already in natives.rs but needs in-game validation)
- [ ] **Health/Armour/Ammo**: Find natives for `GET_PED_HEALTH`, `GET_PED_MAX_HEALTH`, `GET_PED_ARMOUR`, `GET_AMMO_IN_CLIP` for host save completeness
- [ ] **Ambient Population**: Find natives for `SET_PED_DENSITY_MULTIPLIER_THIS_FRAME`, `SET_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME`, `SET_RANDOM_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME`, `SET_PARKED_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME`, `SET_CREATE_RANDOM_COPS` (already in natives.rs - needs testing)
- [ ] **Entity Enumeration**: Find natives for enumerating nearby entities for traffic/NPC mirroring

### 3. Weather Sync (Step C.12)
- [ ] Once weather natives verified, enable weather sync in `world_sync.rs::sync_wanted_weather_clock()`
- [ ] Test weather transitions between host/joiner

### 4. Traffic/NPC Mirroring (Step D - only if natives found)
- [ ] Implement `host_scan_aoi()` to discover nearby traffic/peds/cops
- [ ] Implement `joiner_cull_stray_ambient()` to suppress local ambient
- [ ] Test 15 Hz batch streaming of world peds/vehicles

### 5. Release (after successful in-game test)
- [ ] Bump launcher to v4.2.0
- [ ] Build mod + launcher + packs (`build-release-packs.ps1`)
- [ ] Push to GitHub
- [ ] Create GitHub release
- [ ] Update Google Drive pack

## ⚠️ BLOCKERS
- **Weather sync**: Needs in-game native verification
- **Traffic/NPC mirroring**: Needs entity enumeration natives
- **Health/armour/ammo in host save**: Needs native research
- **Full in-game test**: Requires both players online simultaneously

## 📝 NOTES
- Protocol bumped v3 → v4: **both players must update together**
- Old and new mods can still connect (backward compatible tail), but fixes only work with both on v4
- Commit: `dadf6d2` on branch `main` (pushed to origin)
- Run `cargo build --release -j 2 -p coop-mod -p coop-bot -p coop-launcher` for release builds