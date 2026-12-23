# Campaigns, mission select and autosave (P6-44, P6-51, P6-52)

The owner's idea, 2026-12-22, in place of a plain autosave. The owner's decisions are at the end.

## What the owner asked for

* The one-player menu offers **new campaign** and **continue campaign** instead of new game and load game.
* Several campaigns side by side, each with its own name; a campaign can be deleted.
* **Mission select**: a mission already passed can be played again without hunting for the right saved game. Research can differ between runs.
* **Continue** loads the latest save of the campaign, autosaves included, with a marker that says what is being loaded.
* **Autosave** belongs to the campaign: every 5 minutes by default, the player picks from off to 30 minutes (F10).

## What the game carries from one mission to the next (read in the code, to be verified in P6-44)

The mission number, the clans' research records, the attitudes between the clans (they also pick the map of missions 10, 12 and 17), and the rivals counted for the map of
mission 9. So "play mission N again" needs more than the number N: it needs the state at the start of N in that campaign.

## Design

* **A campaign is a folder** in the user directory: `campaigns/<id>/` with a small text file (name, created, last played, rules profile, format version) and its saves. The game's own ten
  slots point into the folder of the campaign being played (`vfs.rs`), so the original save code and format stay.
* **Mission checkpoints**: when a mission starts, a save in the original's format is kept as that mission's checkpoint. Mission select loads it. It holds everything carried over
  without a list of fields that could miss one.
* **Autosaves**: the last three, beside the slots, written to a new file and renamed; the game that goes on is not changed by saving.
* **Continue** takes the newest of slots, autosaves and the checkpoint, and says which: kind, mission, date and time.
* **Existing saves** (`save0..9.sav` in the user directory) are never moved or deleted: they show up as one campaign, "saves from before".
* Recordings, replays, network games and the launch flags (`--mission`, `--new-game`) know no campaigns and stay as they are.
* Deleting asks for confirmation and names the campaign; the folder goes to `campaigns/.deleted/` rather than away at once.

## Batches

| id | what | after |
|---|---|---|
| P6-44 | The base without a new menu: campaign folders, slots per campaign, checkpoints, autosave, the newest save. Proof that a mission started from a checkpoint is the same as one reached by playing | P6-40 |
| P6-51 | The screens: new (with a name), continue, list of campaigns, delete, marker of what is loaded | P6-44 |
| P6-52 | Mission select: a mission played again starts a new campaign | P6-51 |
| P6-53 | Study: what changing the rules midway does to a game under way | P6-06 |

## Decisions (owner, 2026-12-22)

1. **Playing a passed mission again keeps both paths.** The replay becomes a new campaign that goes on from there with its own research; the old campaign stays where it was. The new
   campaign gets the checkpoints up to the replayed mission.
2. **Each campaign has its own rules** (`original` or `fixed`), and the player can **change them midway**. What a change does to a game under way is to be studied first (P6-53); F10 sets the
   rules for new campaigns.
3. **The last three autosaves are kept.**
4. **A change of rules counts from the next load of a save or the next start of a mission**, in both directions (2026-12-23, after P6-53); the texts are in `batches/P6-59.md`.
