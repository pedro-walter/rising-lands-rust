//! The campaign screens (P6-51), behind NOVA CAMPANHA and CONTINUAR CAMPANHA of the one-player menu: a new
//! campaign with its name and rules, the list of campaigns, what to load in one, playing one of its missions again
//! (P6-52: in a new campaign, which begins there), and deleting it. And the screens of a skirmish (P6-48), behind JOGO
//! PERSONALIZADO: what to play (`skirmish_screen`), and the skirmishes saved.
//! And the recordings of the player's games (P6-46), behind GRAVAÇÕES: which there are, and what to do with one
//! (`recordings_screen`). Drawn over the
//! game's menu as the options are; what the player chooses is an [`Action`] for the driver, which has the files and
//! the game. Nothing here writes.

use crate::look::{self, Face, Ink, Pen, Rect, ink};
use crate::recordings_screen::{self as recorded, Item};
use crate::skirmish_screen::{Choice, ROWS, TITLE};
use crate::{clock, options, overlay};
use rl_game::rules::{Profile, Rules};
use rl_game::{campaign_menu, skirmish};
use rl_hybrid::campaign::{Campaign, Kind, Save};
use rl_platform::Key;
use std::borrow::Cow;
use std::path::{Path, PathBuf};

/// The longest name the player can give, in letters.
const NAME_MAX: usize = 24;
/// The same for a mission played again, whose campaign is first called after the old one: as long as a name shows whole
/// on every screen.
const AGAIN_NAME_MAX: usize = 33;

const NEW: &str = "NOVA CAMPANHA";
const CONTINUE: &str = "CONTINUAR CAMPANHA";
const SAVES: &str = "JOGOS SALVOS";
const DELETE: &str = "APAGAR CAMPANHA";
const NAME: &str = "Nome";
const RULES: &str = "Regras";
const START: &str = "COMEÇAR";
const BACK: &str = "VOLTAR";
/// The campaign of the saves from before there were campaigns: it has no name of its own.
const OLDER: &str = "Jogos salvos de antes";
const NO_NAME: &str = "Campanha sem nome";
const NONE_YET: [&str; 2] = ["Ainda não há campanhas", "Volte e escolha NOVA CAMPANHA"];
const GO_ON: &str = "CONTINUAR";
const NOT_SAVED: &str = "Ainda sem jogo salvo - começa na missão 1";
const NO_SAVES: &str = "Nenhum jogo salvo";
const LOAD: &str = "CARREGAR JOGO SALVO";
const ANOTHER: &str = "CARREGAR OUTRO JOGO SALVO";
const AGAIN: &str = "JOGAR DE NOVO UMA MISSÃO";
/// Between the old campaign's name and the mission's number, in the name of the new one.
const AGAIN_NAME: &str = " - missão ";
/// The same in the names given before the game's fonts were used.
const AGAIN_NAME_PLAIN: &str = " - missao ";
const NO_MISSIONS: &str = "Nenhuma missão para jogar de novo";
const NOT_BEGUN: &str = "Esta campanha ainda não começou";
const NOT_KEPT: [&str; 2] =
    ["O início das missões jogadas antes não foi guardado", "As próximas que começarem vão aparecer aqui"];
const NOT_DELETABLE: &str = "Os jogos salvos de antes não podem ser apagados aqui";
const ASK: &str = "Quer mesmo apagar esta campanha?";
const NO: &str = "NÃO";
const YES: &str = "SIM, APAGAR";
const KEPT: &str = "A pasta da campanha vai para campaigns/.deleted - nenhum arquivo é destruído";
const RULES_LATER: &str = "Podem ser mudadas depois nas opções (F10)";

const HELP_NEW: &str = "Digite o nome - Cima/Baixo escolhem - Esq/Dir mudam as regras - Enter começa - Esc volta";
const HELP_SKIRMISH: &str = "Cima/Baixo escolhem - Esq/Dir mudam - Enter começa - Esc volta";
const HELP_LIST: &str = "Cima/Baixo escolhem - Enter abre - Del apaga - Esc volta";
const HELP_SAVES: &str = "Cima/Baixo escolhem - Enter carrega - Esc volta";
const HELP_DELETE: &str = "Esq/Dir escolhem - Enter confirma - Esc volta";
const HELP: &str = "Cima/Baixo escolhem - Enter confirma - Esc volta";

const EMPTY_NAME: &str = "Digite um nome para a campanha";
const NAME_TAKEN: &str = "Já existe uma campanha com esse nome";
/// What the driver tells when an [`Action`] could not be done.
pub const CREATE_FAILED: &str = "Não foi possível criar a campanha";
pub const LOAD_FAILED: &str = "Não foi possível abrir o jogo salvo";
pub const DELETE_FAILED: &str = "Não foi possível apagar a campanha";

/// The column of the screens, in the middle of the frame. All heights below are from the title's top
/// ([`look::wall_top`]), in a frame of 480 rows too.
const COLUMN: i32 = 440;
/// The rows of a list: how many show at once, the first one's top, and their height, for a list that has room and for
/// a longer one.
const LIST_SHOWN: usize = 7;
const LIST_Y: [i32; 2] = [62, 50];
const LIST_ROW: [i32; 2] = [54, 42];
/// The way back: under a list, and on the other pages.
const BACK_Y: [i32; 2] = [346, 318];
/// The page of a new skirmish: its lines, where they start and the middle of their values (from the middle of the
/// frame), what is said about them, and the buttons.
const ROW_Y: i32 = 46;
const ROW_STEP: i32 = 28;
const LABEL_X: i32 = -190;
const VALUE_X: i32 = 85;
const NOTES_Y: i32 = 220;
const START_Y: i32 = 276;
const LOAD_Y: i32 = 305;
const SKIRMISH_BACK_Y: i32 = 331;
/// Its choices after the lines, the last of which is the rules.
const SKIRMISH_START: usize = ROWS.len() + 1;
const SKIRMISH_LOAD: usize = SKIRMISH_START + 1;
/// The line that tells an error, below the way back.
const ERROR_BELOW: i32 = 18;

/// What the player chose, for the driver to do. The screens stay until it says that it is done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// A new campaign, from its first mission.
    Create {
        name: String,
        rules: Rules,
    },
    /// A new campaign that goes on from the start of a mission of this one, which stays as it is.
    Again {
        of: Campaign,
        mission: u8,
        name: String,
        rules: Rules,
    },
    /// Goes on with this campaign: from this save, or without one from its first mission.
    Play(Campaign, Option<Save>),
    /// A new skirmish by these rules.
    Skirmish(skirmish::Setup, Rules),
    Delete(Campaign),
    /// A recording, by its file: played, kept for good, deleted.
    Watch(PathBuf),
    Keep(PathBuf),
    DeleteRecording(PathBuf),
}

/// A campaign of the list, with its saved games, the newest first.
struct Entry {
    campaign: Campaign,
    saves: Vec<Save>,
}

impl Entry {
    /// What "continue" loads.
    fn newest(&self) -> Option<&Save> {
        self.saves.iter().find(|s| s.in_campaign())
    }

    /// The missions that can be played again, by their numbers: those whose start is kept.
    fn missions(&self) -> Vec<&Save> {
        let mut v: Vec<_> =
            self.saves.iter().filter(|s| s.in_campaign() && s.kind == Kind::Checkpoint(s.mission)).collect();
        v.sort_by_key(|s| s.mission);
        v.dedup_by_key(|s| s.mission);
        v
    }

    /// When it was played last, in seconds: when it was begun or loaded, or its newest save was made.
    fn played(&self) -> u64 {
        let saved = self.newest().map_or(0, |s| rl_hybrid::campaign::seconds(s.modified));
        saved.max(self.campaign.played)
    }

    fn name(&self) -> String {
        match shown(&self.campaign.name) {
            n if !n.trim().is_empty() => n,
            _ if self.campaign.older_saves => OLDER.into(),
            _ => {
                let folder = self.campaign.dir.file_name().unwrap_or_default().to_string_lossy();
                format!("{NO_NAME} ({})", shown(&folder))
            }
        }
    }
}

/// The name of `old` without what playing a mission again has added to it.
fn first_name(old: &str) -> &str {
    let split = old.rsplit_once(AGAIN_NAME).or_else(|| old.rsplit_once(AGAIN_NAME_PLAIN));
    let Some((name, rest)) = split else { return old };
    let number = rest.split_once(" (").map_or(rest, |r| r.0);
    if number.parse::<u8>().is_ok() { name } else { old }
}

/// The screen that shows. An `of` is an index of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    /// A new campaign: from its first mission, or from this one of another.
    New {
        again: Option<(usize, u8)>,
    },
    List,
    Campaign {
        of: usize,
    },
    Saves {
        of: usize,
    },
    Missions {
        of: usize,
    },
    Delete {
        of: usize,
    },
    /// A new skirmish.
    Skirmish,
    /// The saved ones.
    Skirmishes,
    /// The recordings, one of them, and the question before it is deleted.
    Recordings,
    Recording {
        of: usize,
    },
    DeleteRecording {
        of: usize,
    },
}

/// What can be done with a recording, on its page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Button {
    Watch,
    Keep,
    Delete,
}

impl Page {
    /// Whether it is a list, whose rows may be more than show at once.
    fn is_list(self) -> bool {
        matches!(self, Page::List | Page::Saves { .. } | Page::Missions { .. } | Page::Skirmishes | Page::Recordings)
    }

    /// Whether it asks before something is deleted.
    fn asks(self) -> bool {
        matches!(self, Page::Delete { .. } | Page::DeleteRecording { .. })
    }
}

/// What a screen answers to a key or a click.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Stay,
    /// Back to the game's menu.
    Close,
    Do(Box<Action>),
}

pub struct Screens {
    page: Page,
    list: Vec<Entry>,
    /// The chosen thing of the page: a row of the list, else a button.
    sel: usize,
    /// The first row of a list that shows.
    top: usize,
    name: String,
    /// What a new skirmish is to be.
    choice: Choice,
    /// The saved skirmishes, the newest first, with what has each.
    skirmishes: Vec<(Campaign, Save)>,
    /// The recordings, the newest first, and whether the next games are recorded.
    recordings: Vec<Item>,
    recording: bool,
    /// The rules of a new campaign or skirmish, first those of F10, or for a mission played again those of its campaign.
    rules: Rules,
    /// Those of F10.
    new_rules: Rules,
    /// `RL_RULES` set those of this run: these, whatever a campaign has.
    locked: Option<Rules>,
    /// What went wrong with the last thing asked for.
    error: Option<Cow<'static, str>>,
}

/// `text` with a question mark for what the game's fonts have no letter for.
fn shown(text: &str) -> String {
    text.chars().map(|c| if crate::cp1252(c).is_some_and(|b| b >= 0x20) { c } else { '?' }).collect()
}

/// `text` in capitals without accents: names that differ in no more are one.
fn plain(text: &str) -> String {
    text.chars().map(|c| overlay::letter(c).unwrap_or('?')).collect()
}

fn kind(s: &Save) -> String {
    match s.kind {
        _ if !s.in_campaign() => format!("Jogo personalizado - {}", place(s)),
        Kind::Checkpoint(_) => "início da missão".into(),
        Kind::Autosave(_) => "salvamento automático".into(),
        Kind::Slot(_) | Kind::Older(_) => place(s),
    }
}

/// Where a save of the player's own is, by its place in the game's list.
fn place(s: &Save) -> String {
    match s.kind {
        Kind::Slot(n) => format!("jogo salvo {}", n + 1),
        Kind::Older(n) => format!("jogo salvo {} de antes", n + 1),
        _ => String::new(),
    }
}

/// What a save is: the mission and the kind.
fn what(s: &Save) -> String {
    if s.in_campaign() { format!("Missão {} - {}", s.mission, kind(s)) } else { kind(s) }
}

/// The two lines that say what a save is: [`what`], then when it was made and what the game calls it.
fn marker(s: &Save) -> (String, String) {
    let mut second = clock::local(s.modified);
    if matches!(s.kind, Kind::Slot(_) | Kind::Older(_)) && s.in_campaign() && !s.name.trim().is_empty() {
        second += &format!(" - {}", shown(&s.name));
    }
    (what(s), second)
}

fn rules_text(rules: Option<Profile>) -> &'static str {
    match rules {
        Some(Profile::Fixed) => "Corrigidas",
        Some(Profile::Original) => "Originais",
        None => "",
    }
}

impl Screens {
    /// The screen behind this entry of the one-player menu ([`campaign_menu`]). `rules` are those F10 has for new
    /// campaigns, or with `locked` those `RL_RULES` has set.
    pub fn open(entry: u8, userdir: &Path, rules: Rules, locked: bool) -> Screens {
        let mut s = Screens {
            page: match entry {
                campaign_menu::NEW => Page::New { again: None },
                campaign_menu::SKIRMISH => Page::Skirmish,
                campaign_menu::RECORDINGS => Page::Recordings,
                _ => Page::List,
            },
            list: Vec::new(),
            sel: 0,
            top: 0,
            name: String::new(),
            choice: Choice::default(),
            skirmishes: Vec::new(),
            recordings: Vec::new(),
            recording: false,
            rules,
            new_rules: rules,
            locked: locked.then_some(rules),
            error: None,
        };
        if s.page == Page::Skirmish {
            s.choice = Choice::remembered(userdir);
            s.skirmishes = Campaign::saved_skirmishes(userdir);
            return s;
        }
        // The driver knows which there are ([`Screens::show_recordings`]).
        if s.page == Page::Recordings {
            return s;
        }
        s.read(userdir);
        // One that is free, so that Enter alone is enough.
        s.name = (1..).map(|n| format!("Campanha {n}")).find(|n| !s.taken(n)).unwrap_or_default();
        s
    }

    /// Reads the list anew: the campaign played last comes first.
    fn read(&mut self, userdir: &Path) {
        let all = Campaign::all(userdir);
        // The one of the older saves has no folder before it is played.
        let older = Some(Campaign::automatic(userdir)).filter(|a| all.iter().all(|c| c.dir != a.dir));
        let entries = all.into_iter().chain(older).map(|c| Entry { saves: c.saves(userdir), campaign: c });
        self.list = entries.filter(|e| e.campaign.deletable() || !e.saves.is_empty()).collect();
        self.list.sort_by_key(|e| std::cmp::Reverse(e.played()));
    }

    /// The campaign was deleted: the list without it.
    pub fn deleted(&mut self, userdir: &Path) {
        self.read(userdir);
        self.go(Page::List, 0);
    }

    /// The recordings there are now, and whether the next games are recorded. The page stays with its recording, or
    /// goes back to the list if that is gone.
    pub fn show_recordings(&mut self, items: Vec<Item>, recording: bool) {
        let old = match self.page {
            Page::Recording { of } | Page::DeleteRecording { of } => of,
            _ => self.sel,
        };
        let date = self.recordings.get(old).map(|r| r.info.head.date);
        let there = date.and_then(|d| items.iter().position(|r| r.info.head.date == d));
        (self.recordings, self.recording) = (items, recording);
        match (self.page, there) {
            (Page::Recording { .. }, Some(of)) => self.go(Page::Recording { of }, 0),
            _ => self.go(Page::Recordings, old.min(self.recordings.len())),
        }
    }

    /// What was asked for could not be done.
    pub fn fail(&mut self, why: impl Into<Cow<'static, str>>) {
        self.error = Some(why.into());
    }

    /// What went wrong, as it is shown.
    #[cfg(test)]
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Whether a campaign shows under this name.
    fn taken(&self, name: &str) -> bool {
        let name = plain(name.trim());
        self.list.iter().any(|e| plain(e.name().trim()) == name) || name == plain(OLDER)
    }

    fn go(&mut self, page: Page, sel: usize) {
        (self.page, self.sel, self.top) = (page, sel, 0);
        self.error = None;
        self.show_selected();
    }

    /// The screen of a new campaign for `mission` of campaign `of`, called after both, with its rules.
    fn play_again(&mut self, of: usize, mission: u8) {
        let e = &self.list[of];
        self.rules = e.campaign.rules.as_deref().and_then(Rules::parse).unwrap_or(self.new_rules);
        let own = e.campaign.name.trim();
        let old = if shown(own).trim().is_empty() { e.name() } else { first_name(own).to_string() };
        let name = |n: u32| {
            let end = if n == 1 { format!("{AGAIN_NAME}{mission}") } else { format!("{AGAIN_NAME}{mission} ({n})") };
            let start: String = old.chars().take(AGAIN_NAME_MAX - end.chars().count()).collect();
            start.trim_end().to_string() + &end
        };
        self.name = (1..).map(name).find(|n| !self.taken(n)).unwrap_or_default();
        self.go(Page::New { again: Some((of, mission)) }, 0);
    }

    fn naming(&self) -> bool {
        matches!(self.page, Page::New { .. })
    }

    fn name_max(&self) -> usize {
        if matches!(self.page, Page::New { again: Some(_) }) { AGAIN_NAME_MAX } else { NAME_MAX }
    }

    /// The rows of the page's list; 0 for a page of buttons.
    fn rows(&self) -> usize {
        match self.page {
            Page::List => self.list.len(),
            Page::Saves { of } => self.list[of].saves.len(),
            Page::Missions { of } => self.list[of].missions().len(),
            Page::Skirmishes => self.skirmishes.len(),
            Page::Recordings => self.recordings.len(),
            _ => 0,
        }
    }

    /// The first row's top and the height of a row of the page's list.
    fn list(&self) -> (i32, i32) {
        let long = usize::from(self.rows() > 5);
        (LIST_Y[long], LIST_ROW[long])
    }

    fn back_y(&self) -> i32 {
        match self.page {
            Page::Skirmish => SKIRMISH_BACK_Y,
            p => BACK_Y[usize::from(!p.is_list())],
        }
    }

    /// What can be chosen on the page, by its place: what shows of a list, then the way back. The places are from the
    /// middle of the frame and the title's top.
    fn areas(&self) -> Vec<(usize, Rect)> {
        let wide = |y: i32, h: i32| Rect::new(-COLUMN / 2, y, COLUMN, h);
        let back = Rect::new(-80, self.back_y() - 5, 160, 25);
        let mut v: Vec<Rect> = match self.page {
            p if p.is_list() => {
                let shown = (self.top..self.rows()).take(LIST_SHOWN).enumerate();
                let (y, row) = self.list();
                let mut v: Vec<_> = shown.map(|(i, n)| (n, wide(y - 3 + i as i32 * row, row - 1))).collect();
                v.push((self.rows(), back));
                return v;
            }
            Page::New { .. } => vec![wide(64, 60), wide(146, 50), Rect::new(-120, 274, 240, 30)],
            Page::Campaign { of } => {
                let mut v = vec![wide(56, 70), wide(136, 28), wide(166, 28)];
                if self.list[of].campaign.deletable() {
                    v.push(wide(196, 28));
                }
                v
            }
            Page::Skirmish => {
                let rows = (0..=ROWS.len() as i32).map(|i| wide(ROW_Y - 5 + i * ROW_STEP, ROW_STEP));
                rows.chain([Rect::new(-120, START_Y - 5, 240, 28), Rect::new(-120, LOAD_Y - 5, 240, 25)]).collect()
            }
            Page::Recording { of } => {
                let place = |b| match b {
                    Button::Watch => wide(56, 68),
                    Button::Keep => wide(166, 40),
                    Button::Delete => wide(216, 28),
                };
                self.buttons(of).into_iter().map(place).collect()
            }
            // A question; the lists are above.
            _ => {
                return vec![(0, Rect::new(-200, 216, 180, 36)), (1, Rect::new(20, 216, 180, 36))];
            }
        };
        v.push(back);
        v.into_iter().enumerate().collect()
    }

    /// What can be done with recording `of`.
    fn buttons(&self, of: usize) -> Vec<Button> {
        let kept = self.recordings[of].info.kept();
        let all = [Button::Watch, Button::Keep, Button::Delete];
        all.into_iter().filter(|b| *b != Button::Keep || !kept).collect()
    }

    /// How many things can be chosen.
    fn choices(&self) -> usize {
        if self.page.is_list() { self.rows() + 1 } else { self.areas().len() }
    }

    fn show_selected(&mut self) {
        if self.sel < self.rows() {
            self.top = self.top.clamp((self.sel + 1).saturating_sub(LIST_SHOWN), self.sel);
        }
    }

    /// Moves the choice by `d`, wrapping.
    fn step(&mut self, d: i32) {
        self.sel = (self.sel as i32 + d).rem_euclid(self.choices() as i32) as usize;
        self.show_selected();
    }

    /// Moves it by a whole screen of the list, without wrapping.
    fn page_step(&mut self, d: i32) {
        if self.rows() > 0 {
            self.sel = (self.sel as i32 + d * LIST_SHOWN as i32).clamp(0, self.rows() as i32 - 1) as usize;
            self.show_selected();
        }
    }

    /// Text typed on the keyboard: the name of a new campaign.
    pub fn text(&mut self, text: &str) {
        if !self.naming() {
            return;
        }
        for c in text.chars().filter(|&c| overlay::letter(c).is_some()) {
            if self.name.chars().count() < self.name_max() {
                self.name.push(c);
                self.error = None;
            }
        }
    }

    /// A key went down.
    pub fn key(&mut self, key: Key) -> Answer {
        match key {
            Key::Up => self.step(-1),
            Key::Down | Key::Tab => self.step(1),
            Key::PageUp => self.page_step(-1),
            Key::PageDown => self.page_step(1),
            Key::Left | Key::Right if self.naming() => self.switch_rules(),
            Key::Left if self.page == Page::Skirmish => self.change(-1),
            Key::Right if self.page == Page::Skirmish => self.change(1),
            Key::Left | Key::Right if self.page.asks() => self.step(1),
            Key::Backspace if self.naming() => {
                self.name.pop();
                self.error = None;
            }
            Key::Delete if self.page == Page::Recordings => {
                if self.sel < self.rows() {
                    self.go(Page::DeleteRecording { of: self.sel }, 0);
                }
            }
            Key::Delete => {
                if let (Page::List, Some(e)) = (self.page, self.list.get(self.sel)) {
                    if e.campaign.deletable() {
                        self.go(Page::Delete { of: self.sel }, 0);
                    } else {
                        self.fail(NOT_DELETABLE);
                    }
                }
            }
            Key::Escape => return self.back(),
            // On a line of the new campaign too: the name is all that one needs.
            Key::Enter | Key::NumpadEnter if self.naming() && self.sel < 2 => return self.create(),
            // The same for a skirmish: all of it is chosen already.
            Key::Enter | Key::NumpadEnter if self.page == Page::Skirmish && self.sel < SKIRMISH_START => {
                return self.start_skirmish();
            }
            Key::Enter | Key::NumpadEnter => return self.choose(),
            _ => {}
        }
        Answer::Stay
    }

    fn switch_rules(&mut self) {
        if self.locked.is_none() {
            let other = if self.rules.profile == Profile::Fixed { Profile::Original } else { Profile::Fixed };
            self.rules.profile = other;
        }
    }

    /// Changes the chosen line of a new skirmish; its last is the rules.
    fn change(&mut self, d: i32) {
        match ROWS.get(self.sel) {
            Some(&row) => self.choice.step(row, d),
            None if self.sel == ROWS.len() => self.switch_rules(),
            None => {}
        }
    }

    fn start_skirmish(&self) -> Answer {
        Answer::Do(Box::new(Action::Skirmish(self.choice.setup(), self.locked.unwrap_or(self.rules))))
    }

    /// The page before this one.
    fn back(&mut self) -> Answer {
        match self.page {
            Page::New { again: Some((of, mission)) } => {
                let row = self.list[of].missions().iter().position(|s| s.mission == mission);
                self.go(Page::Missions { of }, row.unwrap_or(0));
            }
            Page::New { again: None } | Page::List | Page::Skirmish | Page::Recordings => return Answer::Close,
            Page::Recording { of } | Page::DeleteRecording { of } => self.go(Page::Recordings, of),
            Page::Campaign { of } => self.go(Page::List, of),
            Page::Saves { of } => self.go(Page::Campaign { of }, 1),
            Page::Missions { of } => self.go(Page::Campaign { of }, 2),
            Page::Delete { of } => self.go(Page::Campaign { of }, 3),
            Page::Skirmishes => self.go(Page::Skirmish, SKIRMISH_START + 1),
        }
        Answer::Stay
    }

    fn create(&mut self) -> Answer {
        let name = self.name.trim();
        if name.is_empty() {
            self.fail(EMPTY_NAME);
        } else if self.taken(name) {
            self.fail(NAME_TAKEN);
        } else {
            let (name, rules) = (name.into(), self.rules);
            return Answer::Do(Box::new(match self.page {
                Page::New { again: Some((of, mission)) } => {
                    Action::Again { of: self.list[of].campaign.clone(), mission, name, rules }
                }
                _ => Action::Create { name, rules },
            }));
        }
        Answer::Stay
    }

    /// Does what is chosen.
    fn choose(&mut self) -> Answer {
        self.error = None;
        let play = |e: &Entry, s: Option<&Save>| Answer::Do(Box::new(Action::Play(e.campaign.clone(), s.cloned())));
        match (self.page, self.sel) {
            (Page::New { .. }, 0) => {}
            (Page::New { .. }, 1) => self.switch_rules(),
            (Page::New { .. }, 2) => return self.create(),
            (Page::List, of) if of < self.list.len() => self.go(Page::Campaign { of }, 0),
            (Page::Campaign { of }, 0) => return play(&self.list[of], self.list[of].newest()),
            (Page::Campaign { of }, 1) => self.go(Page::Saves { of }, 0),
            (Page::Campaign { of }, 2) => self.go(Page::Missions { of }, 0),
            (Page::Missions { of }, m) if m < self.rows() => self.play_again(of, self.list[of].missions()[m].mission),
            (Page::Campaign { of }, 3) if self.list[of].campaign.deletable() => self.go(Page::Delete { of }, 0),
            (Page::Saves { of }, s) if s < self.list[of].saves.len() => {
                return play(&self.list[of], self.list[of].saves.get(s));
            }
            (Page::Skirmish, SKIRMISH_START) => return self.start_skirmish(),
            (Page::Skirmish, SKIRMISH_LOAD) => self.go(Page::Skirmishes, 0),
            (Page::Skirmishes, s) if s < self.skirmishes.len() => {
                let (from, save) = self.skirmishes[s].clone();
                return Answer::Do(Box::new(Action::Play(from, Some(save))));
            }
            (Page::Recordings, of) if of < self.recordings.len() => self.go(Page::Recording { of }, 0),
            (Page::Recording { of }, i) if i < self.buttons(of).len() => {
                let Item { info, refused } = &self.recordings[of];
                let path = info.path.clone();
                match self.buttons(of)[i] {
                    Button::Watch => match refused.clone() {
                        Some(why) => self.fail(why),
                        None => return Answer::Do(Box::new(Action::Watch(path))),
                    },
                    Button::Keep => return Answer::Do(Box::new(Action::Keep(path))),
                    Button::Delete => self.go(Page::DeleteRecording { of }, 0),
                }
            }
            (Page::DeleteRecording { of }, 1) => {
                return Answer::Do(Box::new(Action::DeleteRecording(self.recordings[of].info.path.clone())));
            }
            (Page::Delete { of }, 1) => return Answer::Do(Box::new(Action::Delete(self.list[of].campaign.clone()))),
            _ => return self.back(),
        }
        Answer::Stay
    }

    fn at(&self, w: usize, h: usize, x: i32, y: i32) -> Option<usize> {
        let (x, y) = (x - w as i32 / 2, y - look::wall_top(h));
        self.areas().iter().find(|(_, a)| a.has(x, y)).map(|(i, _)| *i)
    }

    /// The pointer moved to (x, y) of a `w` x `h` frame.
    pub fn hover(&mut self, w: usize, h: usize, x: i32, y: i32) {
        self.sel = self.at(w, h, x, y).unwrap_or(self.sel);
    }

    pub fn click(&mut self, w: usize, h: usize, x: i32, y: i32) -> Answer {
        let Some(i) = self.at(w, h, x, y) else { return Answer::Stay };
        self.sel = i;
        if self.page == Page::Skirmish && i < SKIRMISH_START {
            // On the arrow at the left of the value it goes back, anywhere else on.
            let left = (VALUE_X - 115..VALUE_X - 60).contains(&(x - w as i32 / 2));
            self.change(if left { -1 } else { 1 });
            return Answer::Stay;
        }
        self.choose()
    }

    /// The wheel turned, up by `d` notches: the list moves under the pointer.
    pub fn wheel(&mut self, d: f32) {
        let last = self.rows().saturating_sub(LIST_SHOWN);
        self.top = (self.top as f32 - d.round()).clamp(0.0, last as f32) as usize;
        if self.sel < self.rows() {
            self.sel = self.sel.clamp(self.top, self.top + LIST_SHOWN - 1);
        }
    }

    pub fn draw(&self, pen: &mut Pen) {
        pen.wall(true);
        let mut c = Canvas { cx: pen.w as i32 / 2, top: look::wall_top(pen.h), pen };
        match self.page {
            Page::New { again } => self.draw_new(&mut c, again.map(|a| a.1)),
            Page::List => self.draw_list(&mut c),
            Page::Campaign { of } => self.draw_campaign(&mut c, &self.list[of]),
            Page::Saves { of } => self.draw_saves(&mut c, &self.list[of]),
            Page::Missions { of } => self.draw_missions(&mut c, &self.list[of]),
            Page::Delete { of } => self.draw_delete(&mut c, &self.list[of]),
            Page::Skirmish => self.draw_skirmish(&mut c),
            Page::Skirmishes => self.draw_skirmishes(&mut c),
            Page::Recordings => self.draw_recordings(&mut c),
            Page::Recording { of } => self.draw_recording(&mut c, of),
            Page::DeleteRecording { of } => self.draw_delete_recording(&mut c, &self.recordings[of]),
        }
        if !self.page.asks() {
            c.centred(self.back_y(), BACK, Face::Entry, self.ink(self.choices() - 1));
        }
        if let Some(e) = &self.error {
            c.centred(self.back_y() + ERROR_BELOW, e, Face::Head, Ink::Plain);
        }
        c.pen.help(match self.page {
            Page::New { .. } => HELP_NEW,
            Page::List | Page::Recordings => HELP_LIST,
            Page::Saves { .. } | Page::Skirmishes => HELP_SAVES,
            Page::Skirmish => HELP_SKIRMISH,
            Page::Delete { .. } | Page::DeleteRecording { .. } => HELP_DELETE,
            Page::Campaign { .. } | Page::Missions { .. } | Page::Recording { .. } => HELP,
        });
    }

    /// The ink of choice `i`.
    fn ink(&self, i: usize) -> Ink {
        ink(i == self.sel)
    }

    fn draw_new(&self, c: &mut Canvas, again: Option<u8>) {
        let rules = self.locked.unwrap_or(self.rules).profile;
        c.title(NEW);
        c.centred(67, NAME, Face::Entry, Ink::Dim);
        let (name, face) = c.pen.look.fit(&format!("{}_", shown(&self.name)), Face::Head, COLUMN);
        c.centred(93, &name, face, self.ink(0));
        let line = (c.pen.look.width(&name, face) + 12).max(300);
        c.pen.underline(c.cx - line / 2, c.top + 116, line);
        c.centred(149, RULES, Face::Entry, Ink::Dim);
        let ink = if self.locked.is_some() { Ink::Dim } else { self.ink(1) };
        c.pen.stepper(c.cx, c.top + 171, rules_text(Some(rules)), ink);
        let mut notes = vec![options::RULES_NOTE];
        notes.push(if self.locked.is_some() { options::FROM_ENV } else { RULES_LATER });
        if rules == Profile::Original {
            notes.push(options::ORIGINAL_FREEZES);
        }
        for (i, note) in notes.iter().enumerate() {
            let ink = if i == 1 { Ink::Dim } else { Ink::Plain };
            c.centred(200 + i as i32 * 17, note, Face::Note, ink);
        }
        if let Some(mission) = again {
            c.centred(254, &again_note(mission), Face::Entry, Ink::Plain);
        }
        c.centred(279, START, Face::Head, self.ink(2));
    }

    fn draw_skirmish(&self, c: &mut Canvas) {
        let profile = self.locked.unwrap_or(self.rules).profile;
        c.title(TITLE);
        let values = ROWS.map(|row| (row.label(), self.choice.value(row)));
        let rules = [(RULES, rules_text(Some(profile)).to_string())];
        for (i, (label, value)) in values.into_iter().chain(rules).enumerate() {
            let y = c.top + ROW_Y + i as i32 * ROW_STEP;
            c.pen.text(c.cx + LABEL_X, y + 2, label, Face::Entry, Ink::Plain);
            let locked = i == ROWS.len() && self.locked.is_some();
            c.pen.stepper(c.cx + VALUE_X, y, &value, if locked { Ink::Dim } else { self.ink(i) });
        }
        // What the difficulty is, always; then about the chosen line, and a warning.
        c.centred(NOTES_Y, &self.choice.stock_note(), Face::Note, Ink::Plain);
        let note = match ROWS.get(self.sel) {
            Some(&row) => self.choice.note(row),
            None if self.locked.is_some() => options::FROM_ENV,
            None => options::RULES_NOTE,
        };
        c.centred(NOTES_Y + 17, note, Face::Note, Ink::Dim);
        if profile == Profile::Original {
            c.centred(NOTES_Y + 34, options::ORIGINAL_FREEZES, Face::Note, Ink::Plain);
        }
        c.centred(START_Y, START, Face::Head, self.ink(SKIRMISH_START));
        c.centred(LOAD_Y, LOAD, Face::Entry, self.ink(SKIRMISH_LOAD));
    }

    fn draw_skirmishes(&self, c: &mut Canvas) {
        c.title(SAVES);
        c.centred(31, TITLE, Face::Note, Ink::Dim);
        if self.skirmishes.is_empty() {
            c.centred(140, NO_SAVES, Face::Entry, Ink::Plain);
        }
        self.draw_rows(c, |row| {
            let (from, s) = &self.skirmishes[row];
            let when = clock::local(s.modified);
            if from.is_skirmishes() {
                let name = shown(&s.name);
                Row { first: name, second: format!("{when} - {}", place(s)), ..Row::default() }
            } else {
                // From before the skirmishes had slots of their own, called after a mission.
                let from = Entry { campaign: from.clone(), saves: Vec::new() }.name();
                Row { first: kind(s), second: format!("{when} - {from}"), ..Row::default() }
            }
        });
    }

    /// The lines of a list that show, and which they are if that is not all.
    fn draw_rows(&self, c: &mut Canvas, line: impl Fn(usize) -> Row) {
        let (left, right) = (c.cx - COLUMN / 2, c.cx + COLUMN / 2);
        let n = self.rows();
        for (i, row) in (self.top..n).take(LIST_SHOWN).enumerate() {
            let (y, height) = self.list();
            let y = c.top + y + i as i32 * height;
            let Row { first, second, right: [above, below], grey } = line(row);
            let look = c.pen.look;
            // What stands at the right is always whole; the rest gets what is left.
            let room = |t: &str| COLUMN - if t.is_empty() { 0 } else { look.width(t, Face::Note) + 12 };
            let (first, face) = look.fit(&first, Face::Head, room(&above));
            c.pen.text(
                left,
                y + (look.line(Face::Head) - look.line(face)) / 2,
                &first,
                face,
                usable(self.ink(row), !grey),
            );
            c.pen.right(right, y + 3, &above, Face::Note, Ink::Dim);
            let (second, face) = look.fit(&second, Face::Note, room(&below));
            c.pen.text(left, y + 21, &second, face, usable(Ink::Plain, !grey));
            c.pen.right(right, y + 21, &below, Face::Note, Ink::Dim);
        }
        if n > LIST_SHOWN {
            let which = format!("{} a {} de {n}", self.top + 1, (self.top + LIST_SHOWN).min(n));
            c.pen.right(right, c.top + self.back_y(), &which, Face::Note, Ink::Dim);
        }
    }

    fn draw_list(&self, c: &mut Canvas) {
        c.title(CONTINUE);
        if self.list.is_empty() {
            for (i, t) in NONE_YET.iter().enumerate() {
                c.centred(140 + i as i32 * 26, t, Face::Entry, Ink::Plain);
            }
        }
        self.draw_rows(c, |row| {
            let e = &self.list[row];
            let (second, when) =
                e.newest().map_or((NOT_SAVED.into(), String::new()), |s| (what(s), clock::local(s.modified)));
            Row {
                first: e.name(),
                second,
                right: [rules_text(profile(&e.campaign)), &when].map(String::from),
                grey: false,
            }
        });
    }

    fn draw_campaign(&self, c: &mut Canvas, e: &Entry) {
        c.title(&e.name());
        c.centred(62, GO_ON, Face::Head, self.ink(0));
        match e.newest().map(marker) {
            Some((first, second)) => {
                c.centred(86, &first, Face::Entry, Ink::Plain);
                c.centred(104, &second, Face::Entry, Ink::Dim);
            }
            None => c.centred(94, NOT_SAVED, Face::Entry, Ink::Plain),
        }
        c.centred(142, ANOTHER, Face::Entry, self.ink(1));
        c.centred(172, AGAIN, Face::Entry, self.ink(2));
        if e.campaign.deletable() {
            c.centred(202, DELETE, Face::Entry, self.ink(3));
        } else {
            c.centred(202, NOT_DELETABLE, Face::Note, Ink::Dim);
        }
        if let Some(p) = profile(&e.campaign) {
            let rules = format!("{}{}", crate::campaign::NOTICE, rules_text(Some(p)).to_lowercase());
            c.centred(256, &rules, Face::Entry, Ink::Dim);
        }
    }

    fn draw_saves(&self, c: &mut Canvas, e: &Entry) {
        c.title(SAVES);
        c.centred(31, &e.name(), Face::Note, Ink::Dim);
        if e.saves.is_empty() {
            c.centred(140, NO_SAVES, Face::Entry, Ink::Plain);
        }
        self.draw_rows(c, |row| Row::of(&e.saves[row]));
    }

    fn draw_missions(&self, c: &mut Canvas, e: &Entry) {
        c.title(AGAIN);
        c.centred(31, &e.name(), Face::Note, Ink::Dim);
        let missions = e.missions();
        if missions.is_empty() {
            c.centred(120, NO_MISSIONS, Face::Entry, Ink::Plain);
            let why = if e.saves.is_empty() { &[NOT_BEGUN][..] } else { &NOT_KEPT };
            for (i, t) in why.iter().enumerate() {
                c.centred(160 + i as i32 * 26, t, Face::Entry, Ink::Dim);
            }
        }
        self.draw_rows(c, |row| Row::of(missions[row]));
    }

    fn draw_delete(&self, c: &mut Canvas, e: &Entry) {
        c.title(DELETE);
        c.centred(60, ASK, Face::Entry, Ink::Plain);
        c.centred(88, &e.name(), Face::Head, Ink::Plain);
        let last = e.newest().map_or(NOT_SAVED.into(), |s| {
            let m = marker(s);
            format!("{} - {}", m.0, m.1)
        });
        c.centred(118, &last, Face::Note, Ink::Dim);
        c.centred(135, &format!("Jogos salvos: {}", e.saves.len()), Face::Note, Ink::Dim);
        c.pen.lines(c.cx, c.top + 165, KEPT, Face::Note, Ink::Plain, COLUMN);
        self.draw_no_and_yes(c);
    }

    fn draw_no_and_yes(&self, c: &mut Canvas) {
        for (x, i, t) in [(-110, 0, NO), (110, 1, YES)] {
            c.pen.centred(c.cx + x, c.top + 224, t, Face::Head, self.ink(i));
        }
    }

    fn draw_recordings(&self, c: &mut Canvas) {
        c.title(recorded::TITLE);
        c.centred(31, recorded::NOT_TO_SHARE, Face::Note, Ink::Dim);
        if self.recordings.is_empty() {
            c.centred(140, recorded::NONE_YET, Face::Entry, Ink::Plain);
            let how = if self.recording { recorded::COMING } else { recorded::SWITCHED_OFF };
            c.centred(166, how, Face::Entry, Ink::Plain);
        }
        self.draw_rows(c, |row| {
            let r = &self.recordings[row];
            let below = if r.info.kept() { format!("guardada - {}", r.length()) } else { r.length() };
            Row {
                first: r.what(),
                second: r.refused.clone().unwrap_or_else(|| r.when()),
                right: [rules_text(r.rules()).into(), below],
                grey: r.refused.is_some(),
            }
        });
    }

    fn draw_recording(&self, c: &mut Canvas, of: usize) {
        let r = &self.recordings[of];
        c.title(&r.what());
        for (i, b) in self.buttons(of).into_iter().enumerate() {
            let ink = self.ink(i);
            match b {
                Button::Watch => c.centred(62, recorded::WATCH, Face::Head, usable(ink, r.refused.is_none())),
                Button::Keep => c.centred(170, recorded::KEEP, Face::Entry, ink),
                Button::Delete => c.centred(222, recorded::DELETE, Face::Entry, ink),
            }
        }
        c.centred(86, &r.when(), Face::Entry, Ink::Plain);
        c.centred(104, &r.rules_and_length(), Face::Entry, Ink::Dim);
        if let Some(why) = &r.refused {
            c.pen.lines(c.cx, c.top + 128, why, Face::Note, Ink::Plain, COLUMN);
        }
        let kept = r.info.kept();
        let (y, note) = if kept { (170, recorded::KEPT_NOTE) } else { (188, recorded::KEEP_NOTE) };
        c.centred(y, note, Face::Note, Ink::Dim);
    }

    fn draw_delete_recording(&self, c: &mut Canvas, r: &Item) {
        c.title(recorded::DELETE);
        c.centred(60, recorded::ASK, Face::Entry, Ink::Plain);
        c.centred(88, &r.what(), Face::Head, Ink::Plain);
        c.centred(118, &r.when(), Face::Note, Ink::Dim);
        c.centred(135, &r.rules_and_length(), Face::Note, Ink::Dim);
        c.centred(170, recorded::GONE, Face::Note, Ink::Plain);
        self.draw_no_and_yes(c);
    }
}

/// The ink of something that may be of no use: grey then, unless it is chosen.
fn usable(ink: Ink, usable: bool) -> Ink {
    if usable || ink == Ink::Chosen { ink } else { Ink::Grey }
}

/// A row of a list: two lines, and what stands at the right of each.
#[derive(Default)]
struct Row {
    first: String,
    second: String,
    right: [String; 2],
    /// Of no use.
    grey: bool,
}

impl Row {
    fn of(s: &Save) -> Row {
        let (first, second) = marker(s);
        Row { first, second, ..Row::default() }
    }
}

fn again_note(mission: u8) -> String {
    format!("Começa na missão {mission} - a outra campanha não muda")
}

/// The rules a campaign is played by, once they are settled.
fn profile(c: &Campaign) -> Option<Profile> {
    c.rules.as_deref().and_then(Rules::parse).map(|r| r.profile)
}

/// The column of a screen: heights are from the title's top.
struct Canvas<'a, 'b> {
    pen: &'a mut Pen<'b>,
    cx: i32,
    top: i32,
}

impl Canvas<'_, '_> {
    fn title(&mut self, text: &str) {
        self.pen.title(self.cx, self.top, text);
    }

    /// In the middle, as wide as the frames of 640 columns have room for.
    fn centred(&mut self, y: i32, text: &str, face: Face, ink: Ink) {
        self.pen.fitted(self.cx, self.top + y, text, face, ink, 600);
    }
}

#[cfg(test)]
#[path = "campaign_screens_tests.rs"]
mod tests;
