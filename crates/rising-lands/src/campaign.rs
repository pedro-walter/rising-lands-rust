//! The campaign being played (P6-44): keeps a checkpoint at the start of each mission and the
//! autosaves, between two frames of the game. The files are `rl_hybrid::campaign`'s; what goes into
//! them is taken by `rl_hybrid::snapshot`, which the game does not notice.
//!
//! A campaign has its own rules, and `campaign.txt` says under which each save was made (P6-59). A change counts from
//! the next load or mission: [`Keeper::tell`] gives the core what it needs for that (`rl_hybrid::rules_ahead`).
//!
//! A skirmish (P6-48) has slots of its own, [`Campaign::skirmishes`], from the moment it begins or is loaded, wherever
//! it was saved. It is played to its end by the rules it began with, and has autosaves there (P6-74) but no checkpoint.

use rl_game::campaign_menu;
use rl_game::layout::misc::SELECTION_BYTE;
use rl_game::layout::objectives::{OBJECTIVES_MET, RIVALS_IN_ZONE};
use rl_game::layout::{CAMPAIGN_MISSION, SCREEN_ID};
use rl_game::port::Began;
use rl_game::rules::{Profile, Rules};
use rl_hybrid::campaign::{Campaign, NO_MISSION, SKIRMISH, Writer, seconds, write_whole};
use rl_hybrid::rules_ahead::CampaignRules;
use rl_hybrid::{core::Core, lockstep, netsync, snapshot, vfs::Slots};
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

/// The screen of the game itself (0x10 is its pause menu).
const GAME: u8 = 0x12;
/// The original's credits.
const CREDITS: u8 = 0xa;
/// The lobby of the player who hosts a network game.
const HOST_LOBBY: u8 = 6;
/// Told to the player when a save could not be written.
pub const FAILED: &str = "Não foi possível gravar a partida";
/// Told after a load and at the start of a mission: the rules the game goes on by. Texts of the owner, 2026-12-23.
pub const NOTICE: &str = "Regras desta campanha: ";
/// The same in a skirmish.
pub const NOTICE_SKIRMISH: &str = "Regras deste jogo: ";
/// The most a frame counts for: the time of a game that stood still is not time played.
const LONGEST_FRAME: Duration = Duration::from_secs(1);

/// What is played, as far as its saves go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Playing {
    /// Nothing: the player is in the menus.
    Nothing,
    /// A campaign: opened from the campaign screens, or from the start in a run without them.
    Campaign,
    Skirmish,
}

pub struct Keeper {
    /// The campaign being played, or the skirmishes' folder; with nothing played the one the game makes by itself.
    campaign: Campaign,
    playing: Playing,
    writer: Writer,
    /// The time played since the last autosave, or since the game began.
    played: Duration,
    /// The time of the last frame.
    last: Duration,
    /// A mission has started, and its checkpoint is still to be taken.
    started: bool,
    /// The number of the last autosave: the thread may still be writing it.
    last_autosave: u32,
    /// `RL_RULES` set the rules of this run, whatever the campaign's are.
    fixed: Option<Rules>,
}

impl Keeper {
    /// The campaign the game made by itself, with its slots in place.
    pub fn new(core: &mut Core, userdir: &Path) -> Keeper {
        let mut k = Keeper {
            last_autosave: 0,
            campaign: Campaign::automatic(userdir),
            playing: Playing::Campaign,
            writer: Writer::default(),
            played: Duration::ZERO,
            last: Duration::ZERO,
            started: false,
            fixed: None,
        };
        k.settle_in(core);
        k
    }

    /// Goes over to `campaign`, which the game is about to begin or load, or to the skirmishes' folder.
    pub fn open(&mut self, core: &mut Core, campaign: Campaign) {
        self.playing = if campaign.is_skirmishes() { Playing::Skirmish } else { Playing::Campaign };
        self.campaign = campaign;
        self.settle_in(core);
    }

    /// The player has left the campaign or the skirmish for the menus.
    pub fn close(&mut self, core: &mut Core) {
        self.wait(core);
        self.campaign = Campaign::automatic(&core.vfs.overlay);
        self.playing = Playing::Nothing;
        core.vfs.stand_in = None;
        self.settle_in(core);
    }

    /// The same in a run without the campaign screens, where the automatic campaign is always open.
    pub fn close_skirmish(&mut self, core: &mut Core) {
        self.close(core);
        self.playing = Playing::Campaign;
    }

    /// Whether a campaign is open.
    pub fn is_open(&self) -> bool {
        self.playing == Playing::Campaign
    }

    pub fn is_skirmish(&self) -> bool {
        self.playing == Playing::Skirmish
    }

    /// Puts the slots of [`Keeper::campaign`] in place, and takes up its saves where they are.
    fn settle_in(&mut self, core: &mut Core) {
        // The thread may still be writing one of its files.
        self.wait(core);
        let c = &mut self.campaign;
        // A build without the list made its saves under the campaign's rules.
        c.unlisted = c.unlisted.take().or_else(|| c.rules.clone());
        core.vfs.slots = Some(Slots { dir: c.dir.clone(), older_saves: c.older_saves });
        self.last_autosave = c.last_autosave();
        (self.started, self.played) = (false, Duration::ZERO);
        self.tell(core);
    }

    /// Waits until everything is on the disk; a failure is told.
    pub fn wait(&mut self, core: &mut Core) {
        let done = self.writer.wait();
        told(core, done);
    }

    /// `RL_RULES` has set the core's rules: every load and mission of this run goes on by them.
    pub fn keep_rules(&mut self, core: &mut Core) {
        self.fixed = Some(core.rules);
        self.tell(core);
    }

    /// Tells the core what the next load or mission has to know.
    fn tell(&self, core: &mut Core) {
        let parse = |s: &String| Rules::parse(s);
        core.campaign_rules = Some(CampaignRules {
            chosen: self.fixed.or(self.rules()).unwrap_or(core.rules),
            saves: self.campaign.made.iter().filter_map(|m| Some((m.print, Rules::parse(&m.rules)?))).collect(),
            rivals: self.campaign.made.iter().filter_map(|m| Some((m.print, m.rivals?))).collect(),
            others: self.campaign.unlisted.as_ref().and_then(parse),
            keep: self.is_skirmish() && self.fixed.is_none(),
        });
    }

    /// The rules it is played by, once they are settled.
    pub fn rules(&self) -> Option<Rules> {
        self.campaign.rules.as_deref().and_then(Rules::parse)
    }

    /// The rules with no campaign open: `chosen`, those for new ones, unless `RL_RULES` has set them.
    pub fn rules_without(&self, chosen: Option<Rules>) -> Option<Rules> {
        chosen.filter(|_| self.fixed.is_none())
    }

    /// The player's saved choice in F10 is this campaign's, from its next load or mission on.
    pub fn choose(&mut self, core: &mut Core, rules: Option<Rules>) {
        let Some(name) = rules.map(Rules::name).filter(|&n| self.campaign.rules.as_deref() != Some(n)) else { return };
        self.campaign.rules = Some(name.into());
        // The older saves of a campaign that begins now: the choice there was at the start is the best guess.
        self.campaign.unlisted.get_or_insert_with(|| name.into());
        self.tell(core);
        // A campaign nobody has played yet is not on the disk: it takes them along when it is.
        if self.campaign.created != 0 {
            self.store();
        }
    }

    fn store(&mut self) {
        let c = self.campaign.clone();
        self.writer.start(move || c.store());
    }

    /// After a frame of the game, `now` on a clock that only has to go on. An autosave every `minutes`
    /// of play (0: none).
    pub fn frame(&mut self, core: &mut Core, now: Duration, minutes: u8) {
        let frame = now.saturating_sub(self.last).min(LONGEST_FRAME);
        self.last = now;
        if let Some(how) = core.began.take() {
            // The game has read it. From now on the slot is the campaign's own again.
            core.vfs.stand_in = None;
            self.go_with_the_game(core);
            // A skirmish has no checkpoint.
            self.started = how == Began::Mission && !self.is_skirmish();
            self.played = Duration::ZERO;
            // The skirmishes' folder is only made for a save.
            if !self.is_skirmish() {
                self.campaign.played = seconds(SystemTime::now());
                if self.campaign.created == 0 {
                    self.campaign.created = self.campaign.played;
                }
                self.store();
            }
            if self.fixed.is_none() && (self.is_skirmish() || CAMPAIGN_MISSION.get(core) < NO_MISSION) {
                let rules = if core.rules.profile == Profile::Fixed { "corrigidas" } else { "originais" };
                let notice = if self.is_skirmish() { NOTICE_SKIRMISH } else { NOTICE };
                core.ui.toast(format!("{notice}{rules}"));
            }
        }
        for slot in std::mem::take(&mut core.vfs.saved) {
            if let (Some(file), Ok(data)) = (slot.file_name(), std::fs::read(&slot)) {
                let rivals = Some(RIVALS_IN_ZONE.get(core));
                self.campaign.note(&file.to_string_lossy(), &data, core.rules.name(), rivals);
                self.store();
                self.tell(core);
            }
        }
        if std::mem::take(&mut core.vfs.save_failed) {
            core.ui.toast(FAILED);
        }
        let done = self.writer.poll();
        told(core, done);
        let Some(mission) = mission_played(core).filter(|&m| (m == SKIRMISH) == self.is_skirmish()) else { return };
        self.played += frame;
        if std::mem::take(&mut self.started) {
            let path = self.campaign.checkpoint(mission);
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            self.write(core, "checkpoint", &name, move |data| write_whole(&path, data));
        } else if minutes > 0 && self.played >= Duration::from_secs(60 * u64::from(minutes)) {
            self.played = Duration::ZERO;
            self.last_autosave = self.last_autosave.saturating_add(1);
            let (campaign, n) = (self.campaign.clone(), self.last_autosave);
            // The skirmishes' folder may not be there yet.
            self.write(core, "autosave", &Campaign::autosave_name(n), move |data| {
                std::fs::create_dir_all(&campaign.dir)?;
                campaign.autosave(n, data)
            });
        }
    }

    /// A game has begun: a skirmish goes on in the slots of the skirmishes, also one loaded from those of a campaign,
    /// which has it from before they had their own; a mission loaded from a skirmish's pause menu, whose slots can
    /// only have it from somewhere else, is one of the automatic campaign.
    fn go_with_the_game(&mut self, core: &mut Core) {
        let mission = CAMPAIGN_MISSION.get(core);
        let userdir = core.vfs.overlay.clone();
        match self.playing {
            Playing::Skirmish if mission < NO_MISSION => self.open(core, Campaign::automatic(&userdir)),
            Playing::Nothing | Playing::Campaign if mission == SKIRMISH => {
                self.open(core, Campaign::skirmishes(&userdir));
            }
            Playing::Nothing if mission < NO_MISSION => self.playing = Playing::Campaign,
            _ => {}
        }
    }

    /// Saves the game into the file `name` of the campaign, which `to` writes, and notes its rules and rivals.
    fn write(
        &mut self,
        core: &mut Core,
        what: &str,
        name: &str,
        to: impl FnOnce(&[u8]) -> std::io::Result<()> + Send + 'static,
    ) {
        let t = Instant::now();
        let data = snapshot::take(core);
        let n = data.len();
        self.campaign.note(name, &data, core.rules.name(), Some(RIVALS_IN_ZONE.get(core)));
        self.tell(core);
        let campaign = self.campaign.clone();
        self.writer.start(move || to(&data).and_then(|()| campaign.store()));
        eprintln!("campaign: {what} of {n} bytes, the game waited {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    }
}

/// Tells the player that a file could not be written.
fn told(core: &mut Core, done: std::io::Result<()>) {
    if let Err(e) = done {
        eprintln!("campaign: cannot write: {e}");
        core.ui.toast(FAILED);
    }
}

/// The mission or skirmish under way, if this is a moment to save: the player is in the game, in no menu, movie or
/// network game, and has not won yet (the game goes on for a few seconds then).
fn mission_played(core: &mut Core) -> Option<u8> {
    if core.lockstep.is_some() || lockstep::replaying(core) || core.objects.movies.playing.is_some() {
        return None;
    }
    // Every frame, so without `with_memory`, which copies the tables: none of this has moved into a struct.
    let mission = CAMPAIGN_MISSION.get(core);
    let alone = SELECTION_BYTE.get(core) == 0 && !netsync::network_game(core);
    let playing = SCREEN_ID.get(core) == GAME && OBJECTIVES_MET.get(core) == 0;
    (alone && playing && (mission == SKIRMISH || (1..NO_MISSION).contains(&mission))).then_some(mission)
}

/// Whether the player has left the campaign: back in the main menu, or, when a saved game could not be loaded, still in
/// the one for one player.
pub fn left(core: &mut Core) -> bool {
    in_menus(core) && !core.campaign_starts()
}

/// Whether the main menu or the one for one player shows.
pub fn in_menus(core: &mut Core) -> bool {
    matches!(SCREEN_ID.get(core), 2 | campaign_menu::SCREEN) && SELECTION_BYTE.get(core) == 0
}

/// Whether the credits show in a player's run: not in a recording or a replay, nor without the player features.
pub fn in_credits(core: &mut Core) -> bool {
    core.vfs.own_texts && SCREEN_ID.get(core) == CREDITS
}

/// The code others join our network game by (P6-50), while we wait for them in its lobby.
pub fn room_code(core: &mut Core) -> Option<String> {
    let code = core.com.dplay.net.relay_code()?;
    (SCREEN_ID.get(core) == HOST_LOBBY).then_some(code)
}

/// Whether a mission is on the screen, or a screen over it: the pause menu, the lists of saved games, the mission's text.
pub fn on_screen(core: &mut Core) -> bool {
    matches!(SCREEN_ID.get(core), GAME | 0x10 | 0xc | 0xe | 0x17)
}

/// [`on_screen`], or the end of the mission shows.
pub fn mission_or_its_end(core: &mut Core) -> bool {
    on_screen(core) || SCREEN_ID.get(core) == 0x13
}

/// Whether what is played is a skirmish.
pub fn in_skirmish(core: &mut Core) -> bool {
    CAMPAIGN_MISSION.get(core) == SKIRMISH
}

#[cfg(test)]
#[path = "campaign_tests.rs"]
mod tests;
