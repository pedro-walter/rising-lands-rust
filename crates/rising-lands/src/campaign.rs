//! The campaign being played (P6-44): keeps a checkpoint at the start of each mission and the
//! autosaves, between two frames of the game. The files are `rl_hybrid::campaign`'s; what goes into
//! them is taken by `rl_hybrid::snapshot`, which the game does not notice.

use rl_game::layout::misc::SELECTION_BYTE;
use rl_game::layout::objectives::OBJECTIVES_MET;
use rl_game::layout::{CAMPAIGN_MISSION, SCREEN_ID};
use rl_game::port::Began;
use rl_game::rules::Rules;
use rl_hybrid::campaign::{Campaign, Writer, seconds, write_whole};
use rl_hybrid::{core::Core, lockstep, netsync, snapshot, vfs::Slots};
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

/// The screen of the game itself (0x10 is its pause menu).
const GAME: u8 = 0x12;
/// What the original calls a map that is no mission of the campaign.
const NO_MISSION: u8 = 0x32;
/// Told to the player when a save could not be written.
pub const FAILED: &str = "NAO FOI POSSIVEL GRAVAR A PARTIDA";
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
}

impl Keeper {
    /// The campaign the game made by itself (until P6-51 there is no other), with its slots in place.
    pub fn new(core: &mut Core, userdir: &Path) -> Keeper {
        let campaign = Campaign::automatic(userdir);
        core.vfs.slots = Some(Slots { dir: campaign.dir.clone(), older_saves: campaign.older_saves });
        Keeper { campaign, writer: Writer::default(), played: Duration::ZERO, last: Duration::ZERO, started: false }
    }

    /// The rules it is played by, once they are settled.
    pub fn rules(&self) -> Option<Rules> {
        self.campaign.rules.as_deref().and_then(Rules::parse)
    }

    /// The player's saved choice in F10: until P6-51 it is this campaign's, from the next start on.
    pub fn choose(&mut self, core: &mut Core, rules: Option<Rules>) {
        let Some(name) = rules.map(Rules::name).filter(|&n| self.campaign.rules.as_deref() != Some(n)) else { return };
        self.campaign.rules = Some(name.into());
        // A campaign nobody has played yet is not on the disk: it takes them along when it is.
        if self.campaign.created != 0 {
            self.store(core);
        }
    }

    fn store(&mut self, core: &mut Core) {
        let c = self.campaign.clone();
        let done = self.writer.start(move || c.store());
        report(core, done);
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
            self.store(core);
        }
        if std::mem::take(&mut core.vfs.save_failed) {
            core.ui.toast(FAILED);
        }
        let done = self.writer.poll();
        report(core, done);
        let Some(mission) = mission_played(core) else { return };
        self.played += frame;
        if std::mem::take(&mut self.started) {
            let path = self.campaign.checkpoint(mission);
            self.write(core, "checkpoint", move |data| write_whole(&path, data));
        } else if minutes > 0 && self.played >= Duration::from_secs(60 * u64::from(minutes)) {
            self.played = Duration::ZERO;
            let campaign = self.campaign.clone();
            self.write(core, "autosave", move |data| campaign.autosave(data));
        }
    }

    fn write(&mut self, core: &mut Core, what: &str, to: impl FnOnce(&[u8]) -> std::io::Result<()> + Send + 'static) {
        let t = Instant::now();
        let data = snapshot::take(core);
        eprintln!(
            "campaign: {what} of {} bytes, the game waited {:.1} ms",
            data.len(),
            t.elapsed().as_secs_f64() * 1e3
        );
        let done = self.writer.start(move || to(&data));
        report(core, done);
    }
}

fn report(core: &mut Core, done: std::io::Result<()>) {
    if let Err(e) = done {
        eprintln!("campaign: cannot write: {e}");
        core.ui.toast(FAILED);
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

#[cfg(test)]
#[path = "campaign_tests.rs"]
mod tests;
