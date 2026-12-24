//! The campaign being played (P6-44): keeps a checkpoint at the start of each mission and the
//! autosaves, between two frames of the game. The files are `rl_hybrid::campaign`'s; what goes into
//! them is taken by `rl_hybrid::snapshot`, which the game does not notice.
//!
//! A campaign has its own rules, and `campaign.txt` says under which each save was made (P6-59). A change counts from
//! the next load or mission: [`Keeper::tell`] gives the core what it needs for that (`rl_hybrid::rules_ahead`).

use rl_game::layout::misc::SELECTION_BYTE;
use rl_game::layout::objectives::OBJECTIVES_MET;
use rl_game::layout::{CAMPAIGN_MISSION, SCREEN_ID};
use rl_game::port::Began;
use rl_game::rules::{Profile, Rules};
use rl_hybrid::campaign::{Campaign, Writer, seconds, write_whole};
use rl_hybrid::rules_ahead::CampaignRules;
use rl_hybrid::{core::Core, lockstep, netsync, snapshot, vfs::Slots};
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

/// The screen of the game itself (0x10 is its pause menu).
const GAME: u8 = 0x12;
/// What the original calls a map that is no mission of the campaign.
const NO_MISSION: u8 = 0x32;
/// Told to the player when a save could not be written.
pub const FAILED: &str = "NAO FOI POSSIVEL GRAVAR A PARTIDA";
/// Told after a load and at the start of a mission: the rules the game goes on by. Texts of the owner, 2026-12-23.
const NOTICE: &str = "REGRAS DESTA CAMPANHA: ";
/// The most a frame counts for: the time of a game that stood still is not time played.
const LONGEST_FRAME: Duration = Duration::from_secs(1);

pub struct Keeper {
    campaign: Campaign,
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
    /// The campaign the game made by itself (until P6-51 there is no other), with its slots in place.
    pub fn new(core: &mut Core, userdir: &Path) -> Keeper {
        let mut campaign = Campaign::automatic(userdir);
        // A build without the list made its saves under the campaign's rules.
        campaign.unlisted = campaign.unlisted.or_else(|| campaign.rules.clone());
        core.vfs.slots = Some(Slots { dir: campaign.dir.clone(), older_saves: campaign.older_saves });
        let k = Keeper {
            last_autosave: campaign.last_autosave(),
            campaign,
            writer: Writer::default(),
            played: Duration::ZERO,
            last: Duration::ZERO,
            started: false,
            fixed: None,
        };
        k.tell(core);
        k
    }

    /// Whether the campaign has begun: until then its rules are those for new campaigns (`options.txt`).
    pub fn begun(&self) -> bool {
        self.campaign.created != 0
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
            others: self.campaign.unlisted.as_ref().and_then(parse),
        });
    }

    /// The rules it is played by, once they are settled.
    pub fn rules(&self) -> Option<Rules> {
        self.campaign.rules.as_deref().and_then(Rules::parse)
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
            self.started = how == Began::Mission;
            self.played = Duration::ZERO;
            self.campaign.played = seconds(SystemTime::now());
            if self.campaign.created == 0 {
                self.campaign.created = self.campaign.played;
            }
            self.store();
            if self.fixed.is_none() && CAMPAIGN_MISSION.get(core) < NO_MISSION {
                let rules = if core.rules.profile == Profile::Fixed { "CORRIGIDAS" } else { "ORIGINAIS" };
                core.ui.toast(format!("{NOTICE}{rules}"));
            }
        }
        for slot in std::mem::take(&mut core.vfs.saved) {
            if let (Some(file), Ok(data)) = (slot.file_name(), std::fs::read(&slot)) {
                self.campaign.note(&file.to_string_lossy(), &data, core.rules.name());
                self.store();
                self.tell(core);
            }
        }
        if std::mem::take(&mut core.vfs.save_failed) {
            core.ui.toast(FAILED);
        }
        if let Err(e) = self.writer.poll() {
            eprintln!("campaign: cannot write: {e}");
            core.ui.toast(FAILED);
        }
        let Some(mission) = mission_played(core) else { return };
        self.played += frame;
        if std::mem::take(&mut self.started) {
            let path = self.campaign.checkpoint(mission);
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            self.write(core, "checkpoint", &name, move |data| write_whole(&path, data));
        } else if minutes > 0 && self.played >= Duration::from_secs(60 * u64::from(minutes)) {
            self.played = Duration::ZERO;
            self.last_autosave = self.last_autosave.saturating_add(1);
            let (campaign, n) = (self.campaign.clone(), self.last_autosave);
            self.write(core, "autosave", &Campaign::autosave_name(n), move |data| campaign.autosave(n, data));
        }
    }

    /// Saves the game into the file `name` of the campaign, which `to` writes, and notes its rules.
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
        self.campaign.note(name, &data, core.rules.name());
        self.tell(core);
        let campaign = self.campaign.clone();
        self.writer.start(move || to(&data).and_then(|()| campaign.store()));
        eprintln!("campaign: {what} of {n} bytes, the game waited {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    }
}

/// The mission under way, if this is a moment to save: the player is in the game, in no menu, movie or
/// network game, and has not won yet (the game goes on for a few seconds then).
fn mission_played(core: &mut Core) -> Option<u8> {
    if core.lockstep.is_some() || lockstep::replaying(core) || core.objects.movies.playing.is_some() {
        return None;
    }
    core.with_memory(|c| {
        let mission = CAMPAIGN_MISSION.get(c);
        let alone = SELECTION_BYTE.get(c) == 0 && !netsync::network_game(c);
        let playing = SCREEN_ID.get(c) == GAME && OBJECTIVES_MET.get(c) == 0;
        (alone && playing && (1..NO_MISSION).contains(&mission)).then_some(mission)
    })
}

/// Whether a mission is on the screen, or a screen over it: the pause menu, the lists of saved games, the mission's text.
pub fn on_screen(core: &mut Core) -> bool {
    core.with_memory(|c| matches!(SCREEN_ID.get(c), GAME | 0x10 | 0xc | 0xe | 0x17))
}

#[cfg(test)]
#[path = "campaign_tests.rs"]
mod tests;
