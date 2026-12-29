# Campaigns, mission select and autosave (P6-44, P6-51, P6-52)

The owner's idea, 2026-12-22, in place of a plain autosave. The owner's decisions are at the end.

## What the owner asked for

* The one-player menu offers **new campaign** and **continue campaign** instead of new game and load game.
* Several campaigns side by side, each with its own name; a campaign can be deleted.
* **Mission select**: a mission already passed can be played again without hunting for the right saved game. Research can differ between runs.
* **Continue** loads the latest save of the campaign, autosaves included, with a marker that says what is being loaded.
* **Autosave** belongs to the campaign: every 5 minutes by default, the player picks from off to 30 minutes (F10).

## What the game carries from one mission to the next (verified in P6-44, see its Result)

The mission number, the clans' research records, the attitudes between the clans (they also pick the map of missions 10, 12 and 17), and the rivals counted for the map of
mission 9. So "play mission N again" needs more than the number N: it needs the state at the start of N in that campaign.

## Design

* **A campaign is a folder** in the user directory: `campaigns/<id>/` with a small text file (name, created, last played, rules profile, format version) and its saves. The game's own ten
  slots point into the folder of the campaign being played (`vfs.rs`), so the original save code and format stay.
* **Mission checkpoints**: when a mission starts, a save in the original's format is kept as that mission's checkpoint. Mission select loads it. It holds everything carried over
  without a list of fields that could miss one.
* **Autosaves**: the last three, beside the slots, written to a new file and renamed; the game that goes on is not changed by saving. Custom games have the same in `skirmishes/` (P6-74), apart from the campaigns'.
* **Continue** takes the newest of slots, autosaves and the checkpoint, and says which: kind, mission, date and time.
* **As built (P6-44):** folder `campaigns/0/` is the campaign made by itself; ids of others are free. Files and rules of use: `docs/FIXES.md` F30, `batches/P6-44.md`.
* **As built (P6-51):** the menu's two entries are the game's own list (`rl-game/src/campaign_menu.rs`), the screens behind them are host panels like F10's (`rising-lands/src/campaign_screens.rs`). New campaigns are `campaigns/1/` and up; a
  number is never used twice, not even a deleted one's. The game loads any file as slot 0 through `Vfs::stand_in`. A run opens no campaign until the player chooses one; going back to the main menu closes it, and
  the rules are then those for new campaigns. A deleted folder comes back by moving it from `campaigns/.deleted/` to `campaigns/`.
* **As built (P6-52):** `Page::Missions` in the campaign screens and `Campaign::starts`/`again` in `rl-host`. The new campaign is put together in `campaigns/.new/` and renamed when whole. Missions 9, 10, 12 and 17 keep the
  map they had, for the checkpoint holds it; the pause menu's restart reads the map anew, and in mission 9 the load sets the number of rivals back for that (`batches/P6-64.md`).
* **Existing saves** (`save0..9.sav` in the user directory) are never moved or deleted: they show up as one campaign, "saves from before".
* Recordings, replays, network games and the launch flags (`--mission`, `--new-game`) know no campaigns and stay as they are.
* Deleting asks for confirmation and names the campaign; the folder goes to `campaigns/.deleted/` rather than away at once.

## Batches

| id | what | after |
|---|---|---|
| P6-44 | The base without a new menu: campaign folders, slots per campaign, checkpoints, autosave, the newest save. Proof that a mission started from a checkpoint is the same as one reached by playing | P6-40 |
| P6-51 | The screens: new (with a name), continue, list of campaigns, delete, marker of what is loaded | P6-44 |
| P6-52 | Mission select: a mission played again starts a new campaign (`batches/P6-52.md`) | P6-51 |
| P6-53 | Study: what changing the rules midway does to a game under way | P6-06 |

## Decisions (owner, 2026-12-22)

1. **Playing a passed mission again keeps both paths.** The replay becomes a new campaign that goes on from there with its own research; the old campaign stays where it was. The new
   campaign gets the checkpoints up to the replayed mission.
2. **Each campaign has its own rules** (`original` or `fixed`), and the player can **change them midway**. F10 sets the rules for new campaigns; for a change midway see below.
3. **The last three autosaves are kept.**
4. **A change of rules counts from the next load of a save or the next start of a mission**, in both directions (2026-12-23, after P6-53); the texts are in `batches/P6-59.md`.

## Changing the rules midway (P6-53, agreed by the owner on 2026-12-23)

* A change takes effect at the **next load of a save or the next start of a mission**, before the map is read; never in the mission on the screen. F10 says so.
* `original` to `fixed` is safe at any moment. `fixed` to `original` is safe at a load or a mission's start, but the original's own freezes (C26, C38, C39, C41) are back, and the player is told.
* A save does not say which rules it was made under: the campaign's file keeps that for each save. If they differ from the campaign's rules at a load: load with the `fixed` loading, then change over; when C40 goes off, also set the
  count of monsters right and restart the overdue wave points. If they are the same, repair nothing. Details, the table per fix and the texts: `batches/P6-53.md`.
* C40's own switch follows the same way.
* **As built (P6-59):** `rl-game/src/rules_change.rs` (load, repair), `rl-hybrid/src/rules_ahead.rs` (which rules), `campaign.txt` (`save=`, `rules-of-unlisted-saves=`). F10 changes the campaign that has
  begun, else `options.txt`, the rules for new campaigns: `batches/P6-59.md`.
