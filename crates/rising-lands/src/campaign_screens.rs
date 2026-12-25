//! The campaign screens (P6-51), behind NOVA CAMPANHA and CONTINUAR CAMPANHA of the one-player menu: a new
//! campaign with its name and rules, the list of campaigns, what to load in one, playing one of its missions again
//! (P6-52: in a new campaign, which begins there), and deleting it. Drawn over the
//! game's menu as the options are; what the player chooses is an [`Action`] for the driver, which has the files and
//! the game. Nothing here writes.

use crate::{clock, options, overlay};
use rl_game::campaign_menu;
use rl_game::rules::{Profile, Rules};
use rl_hybrid::campaign::{Campaign, Kind, Save};
use rl_platform::Key;
use std::path::Path;

/// The longest name the player can give, in letters.
const NAME_MAX: usize = 24;
/// The same for a mission played again, whose campaign is first called after the old one: as long as a name shows whole
/// on every screen.
const AGAIN_NAME_MAX: usize = 33;

const NEW: &str = "NOVA CAMPANHA";
const CONTINUE: &str = "CONTINUAR CAMPANHA";
const SAVES: &str = "JOGOS SALVOS";
const DELETE: &str = "APAGAR CAMPANHA";
const NAME: &str = "NOME";
const RULES: &str = "REGRAS";
const START: &str = "COMECAR";
const BACK: &str = "VOLTAR";
/// The campaign of the saves from before there were campaigns: it has no name of its own.
const OLDER: &str = "JOGOS SALVOS DE ANTES";
const NO_NAME: &str = "CAMPANHA SEM NOME";
const NONE_YET: [&str; 2] = ["AINDA NAO HA CAMPANHAS", "VOLTE E ESCOLHA NOVA CAMPANHA"];
const GO_ON: &str = "CONTINUAR";
const NOT_SAVED: &str = "AINDA SEM JOGO SALVO - COMECA NA MISSAO 1";
const NO_SAVES: &str = "NENHUM JOGO SALVO";
const ANOTHER: &str = "CARREGAR OUTRO JOGO SALVO";
const AGAIN: &str = "JOGAR DE NOVO UMA MISSAO";
/// Between the old campaign's name and the mission's number, in the name of the new one.
const AGAIN_NAME: &str = " - missao ";
const NO_MISSIONS: &str = "NENHUMA MISSAO PARA JOGAR DE NOVO";
const NOT_BEGUN: &str = "ESTA CAMPANHA AINDA NAO COMECOU";
const NOT_KEPT: [&str; 2] =
    ["O INICIO DAS MISSOES JOGADAS ANTES NAO FOI GUARDADO", "AS PROXIMAS QUE COMECAREM VAO APARECER AQUI"];
const NOT_DELETABLE: &str = "OS JOGOS SALVOS DE ANTES NAO PODEM SER APAGADOS AQUI";
const ASK: &str = "QUER MESMO APAGAR ESTA CAMPANHA?";
const NO: &str = "NAO";
const YES: &str = "SIM, APAGAR";
const KEPT: &str = "A PASTA DA CAMPANHA VAI PARA CAMPAIGNS/.DELETED - NENHUM ARQUIVO E DESTRUIDO";
const RULES_LATER: &str = "PODEM SER MUDADAS DEPOIS NAS OPCOES (F10)";

const HELP_NEW: &str = "DIGITE O NOME - CIMA/BAIXO ESCOLHEM - ESQ/DIR MUDAM AS REGRAS - ENTER COMECA - ESC VOLTA";
const HELP_LIST: &str = "CIMA/BAIXO ESCOLHEM - ENTER ABRE - DEL APAGA - ESC VOLTA";
const HELP_SAVES: &str = "CIMA/BAIXO ESCOLHEM - ENTER CARREGA - ESC VOLTA";
const HELP_DELETE: &str = "ESQ/DIR ESCOLHEM - ENTER CONFIRMA - ESC VOLTA";
const HELP: &str = "CIMA/BAIXO ESCOLHEM - ENTER CONFIRMA - ESC VOLTA";

const EMPTY_NAME: &str = "DIGITE UM NOME PARA A CAMPANHA";
const NAME_TAKEN: &str = "JA EXISTE UMA CAMPANHA COM ESSE NOME";
/// What the driver tells when an [`Action`] could not be done.
pub const CREATE_FAILED: &str = "NAO FOI POSSIVEL CRIAR A CAMPANHA";
pub const LOAD_FAILED: &str = "NAO FOI POSSIVEL ABRIR O JOGO SALVO";
pub const DELETE_FAILED: &str = "NAO FOI POSSIVEL APAGAR A CAMPANHA";

const PANEL_W: usize = 640;
const PANEL_H: usize = 440;
/// The rows of a list: the first one's top, their height and how many show at once.
const LIST_Y: usize = 56;
const LIST_ROW: usize = 44;
const LIST_SHOWN: usize = 7;
const COUNT_Y: usize = 370;
/// The line that tells an error, above the last button.
const ERROR_Y: usize = 370;
const BACK_Y: usize = 384;
const HELP_Y: usize = 422;

const BG: [u8; 4] = [20, 12, 8, 255];
const GOLD: [u8; 4] = [220, 170, 90, 255];
const TEXT: [u8; 4] = [230, 200, 140, 255];
const DIM: [u8; 4] = [120, 90, 50, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];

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
    Delete(Campaign),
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
    let Some((name, rest)) = old.rsplit_once(AGAIN_NAME) else { return old };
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
}

/// Where a click or Enter can go: a rectangle, from the panel's corner.
#[derive(Clone, Copy)]
struct Area {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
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
    /// The rules of a new campaign, first those of F10, or for a mission played again those of its campaign.
    rules: Rules,
    /// Those of F10.
    new_rules: Rules,
    /// `RL_RULES` set those of this run: these, whatever a campaign has.
    locked: Option<Rules>,
    /// What went wrong with the last thing asked for.
    error: Option<&'static str>,
}

/// `text` as the host's font can show it: capitals, without accents, and a question mark for what it has no letter for.
fn shown(text: &str) -> String {
    text.chars().map(|c| letter(c).unwrap_or('?')).collect()
}

/// The letter of the host's font for `c`.
fn letter(c: char) -> Option<char> {
    const ACCENTS: [(&str, char); 8] = [
        ("ÁÀÂÃÄÅ", 'A'),
        ("ÉÈÊË", 'E'),
        ("ÍÌÎÏ", 'I'),
        ("ÓÒÔÕÖ", 'O'),
        ("ÚÙÛÜ", 'U'),
        ("Ç", 'C'),
        ("Ñ", 'N'),
        ("Ý", 'Y'),
    ];
    let c = c.to_uppercase().next()?;
    let c = ACCENTS.iter().find(|(from, _)| from.contains(c)).map_or(c, |a| a.1);
    overlay::has_glyph(c).then_some(c)
}

/// `text`, cut to `max` letters with dots at its end.
fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.into();
    }
    text.chars().take(max - 3).chain("...".chars()).collect()
}

fn kind(s: &Save) -> String {
    match s.kind {
        _ if !s.in_campaign() => format!("JOGO PERSONALIZADO - {}", place(s)),
        Kind::Checkpoint(_) => "INICIO DA MISSAO".into(),
        Kind::Autosave(_) => "SALVAMENTO AUTOMATICO".into(),
        Kind::Slot(_) | Kind::Older(_) => place(s),
    }
}

/// Where a save of the player's own is, by its place in the game's list.
fn place(s: &Save) -> String {
    match s.kind {
        Kind::Slot(n) => format!("JOGO SALVO {}", n + 1),
        Kind::Older(n) => format!("JOGO SALVO {} DE ANTES", n + 1),
        _ => String::new(),
    }
}

/// The two lines that say what a save is: the mission and the kind, then when it was made and what the game calls it.
fn marker(s: &Save) -> (String, String) {
    let first = if s.in_campaign() { format!("MISSAO {} - {}", s.mission, kind(s)) } else { kind(s) };
    let mut second = clock::local(s.modified);
    if matches!(s.kind, Kind::Slot(_) | Kind::Older(_)) && s.in_campaign() && !s.name.trim().is_empty() {
        second += &format!(" - {}", shown(&s.name));
    }
    (first, second)
}

fn rules_text(rules: Option<Profile>) -> &'static str {
    match rules {
        Some(Profile::Fixed) => "CORRIGIDAS",
        Some(Profile::Original) => "ORIGINAIS",
        None => "",
    }
}

fn origin(w: usize, h: usize) -> (usize, usize) {
    (w.saturating_sub(PANEL_W) / 2, h.saturating_sub(PANEL_H) / 2)
}

impl Screens {
    /// The screen behind this entry of the one-player menu ([`campaign_menu`]). `rules` are those F10 has for new
    /// campaigns, or with `locked` those `RL_RULES` has set.
    pub fn open(entry: u8, userdir: &Path, rules: Rules, locked: bool) -> Screens {
        let mut s = Screens {
            page: if entry == campaign_menu::NEW { Page::New { again: None } } else { Page::List },
            list: Vec::new(),
            sel: 0,
            top: 0,
            name: String::new(),
            rules,
            new_rules: rules,
            locked: locked.then_some(rules),
            error: None,
        };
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

    /// What was asked for could not be done.
    pub fn fail(&mut self, why: &'static str) {
        self.error = Some(why);
    }

    /// What went wrong, as it is shown.
    #[cfg(test)]
    pub fn error(&self) -> Option<&'static str> {
        self.error
    }

    /// Whether a campaign shows under this name.
    fn taken(&self, name: &str) -> bool {
        let name = shown(name.trim());
        self.list.iter().any(|e| e.name().trim() == name) || name == OLDER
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
        let old = if !shown(own).trim().is_empty() {
            first_name(own).to_string()
        } else {
            let name = e.name();
            name[..1].to_string() + &name[1..].to_lowercase()
        };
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
            _ => 0,
        }
    }

    /// What can be chosen on the page, by its place: what shows of a list, then the way back.
    fn areas(&self) -> Vec<(usize, Area)> {
        let wide = |y: usize, h: usize| Area { x: 20, y, w: PANEL_W - 40, h };
        let back = Area { x: 240, y: BACK_Y, w: 160, h: 26 };
        let mut v: Vec<Area> = match self.page {
            Page::List | Page::Saves { .. } | Page::Missions { .. } => {
                let shown = (self.top..self.rows()).take(LIST_SHOWN).enumerate();
                let mut v: Vec<_> = shown.map(|(i, row)| (row, wide(LIST_Y + i * LIST_ROW, LIST_ROW - 4))).collect();
                v.push((self.rows(), back));
                return v;
            }
            Page::New { .. } => vec![wide(70, 44), wide(130, 44), Area { x: 200, y: 300, w: 240, h: 40 }],
            Page::Campaign { of } => {
                let mut v = vec![wide(64, 84), wide(160, 44), wide(216, 44)];
                if self.list[of].campaign.deletable() {
                    v.push(wide(272, 44));
                }
                v
            }
            Page::Delete { .. } => {
                return vec![(0, Area { x: 60, y: 260, w: 240, h: 44 }), (1, Area { x: 340, y: 260, w: 240, h: 44 })];
            }
        };
        v.push(back);
        v.into_iter().enumerate().collect()
    }

    /// How many things can be chosen.
    fn choices(&self) -> usize {
        match self.page {
            Page::List | Page::Saves { .. } | Page::Missions { .. } => self.rows() + 1,
            _ => self.areas().len(),
        }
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
        for c in text.chars().filter(|&c| letter(c).is_some()) {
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
            Key::Left | Key::Right if matches!(self.page, Page::Delete { .. }) => self.step(1),
            Key::Backspace if self.naming() => {
                self.name.pop();
                self.error = None;
            }
            Key::Delete => {
                if let (Page::List, Some(e)) = (self.page, self.list.get(self.sel)) {
                    if e.campaign.deletable() {
                        self.go(Page::Delete { of: self.sel }, 0);
                    } else {
                        self.error = Some(NOT_DELETABLE);
                    }
                }
            }
            Key::Escape => return self.back(),
            // On a line of the new campaign too: the name is all that one needs.
            Key::Enter | Key::NumpadEnter if self.naming() && self.sel < 2 => return self.create(),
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

    /// The page before this one.
    fn back(&mut self) -> Answer {
        match self.page {
            Page::New { again: Some((of, mission)) } => {
                let row = self.list[of].missions().iter().position(|s| s.mission == mission);
                self.go(Page::Missions { of }, row.unwrap_or(0));
            }
            Page::New { again: None } | Page::List => return Answer::Close,
            Page::Campaign { of } => self.go(Page::List, of),
            Page::Saves { of } => self.go(Page::Campaign { of }, 1),
            Page::Missions { of } => self.go(Page::Campaign { of }, 2),
            Page::Delete { of } => self.go(Page::Campaign { of }, 3),
        }
        Answer::Stay
    }

    fn create(&mut self) -> Answer {
        let name = self.name.trim();
        if name.is_empty() {
            self.error = Some(EMPTY_NAME);
        } else if self.taken(name) {
            self.error = Some(NAME_TAKEN);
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
            (Page::Delete { of }, 1) => return Answer::Do(Box::new(Action::Delete(self.list[of].campaign.clone()))),
            _ => return self.back(),
        }
        Answer::Stay
    }

    fn at(&self, w: usize, h: usize, x: i32, y: i32) -> Option<usize> {
        let (px, py) = origin(w, h);
        let inside = |a: &Area| {
            let (left, top) = ((px + a.x) as i32, (py + a.y) as i32);
            (left..left + a.w as i32).contains(&x) && (top..top + a.h as i32).contains(&y)
        };
        self.areas().iter().find(|(_, a)| inside(a)).map(|(i, _)| *i)
    }

    /// The pointer moved to (x, y) of a `w` x `h` frame.
    pub fn hover(&mut self, w: usize, h: usize, x: i32, y: i32) {
        self.sel = self.at(w, h, x, y).unwrap_or(self.sel);
    }

    pub fn click(&mut self, w: usize, h: usize, x: i32, y: i32) -> Answer {
        let Some(i) = self.at(w, h, x, y) else { return Answer::Stay };
        self.sel = i;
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

    pub fn draw(&self, rgba: &mut [u8], w: usize, h: usize) {
        let mut c = Canvas { rgba, w, at: origin(w, h) };
        c.fill(0, 0, PANEL_W.min(w), PANEL_H, BG);
        c.fill(0, 0, PANEL_W.min(w), 2, GOLD);
        c.fill(0, PANEL_H - 2, PANEL_W.min(w), 2, GOLD);
        for (i, a) in self.areas() {
            c.frame(a, if i == self.sel { GOLD } else { DIM });
        }
        if !matches!(self.page, Page::Delete { .. }) {
            c.centred(BACK_Y + 6, BACK, 2, self.colour(self.choices() - 1));
        }
        let help = match self.page {
            Page::New { .. } => HELP_NEW,
            Page::List => HELP_LIST,
            Page::Saves { .. } => HELP_SAVES,
            Page::Delete { .. } => HELP_DELETE,
            Page::Campaign { .. } | Page::Missions { .. } => HELP,
        };
        c.centred(HELP_Y, help, 1, TEXT);
        match self.page {
            Page::New { again } => self.draw_new(&mut c, again.map(|a| a.1)),
            Page::List => self.draw_list(&mut c),
            Page::Campaign { of } => self.draw_campaign(&mut c, &self.list[of]),
            Page::Saves { of } => self.draw_saves(&mut c, &self.list[of]),
            Page::Missions { of } => self.draw_missions(&mut c, &self.list[of]),
            Page::Delete { of } => self.draw_delete(&mut c, &self.list[of]),
        }
        if let Some(e) = self.error {
            c.fill(20, ERROR_Y - 6, PANEL_W - 40, 18, BG);
            c.centred(ERROR_Y - 6, e, 2, WHITE);
        }
    }

    /// The colour of the text of choice `i`.
    fn colour(&self, i: usize) -> [u8; 4] {
        if i == self.sel { WHITE } else { TEXT }
    }

    fn draw_new(&self, c: &mut Canvas, again: Option<u8>) {
        let rules = self.locked.unwrap_or(self.rules).profile;
        c.centred(16, NEW, 3, WHITE);
        c.text(34, 85, NAME, 2, self.colour(0));
        c.text(160, 85, &format!("{}_", shown(&self.name)), 2, WHITE);
        c.text(34, 145, RULES, 2, self.colour(1));
        c.text(160, 145, rules_text(Some(rules)), 2, if self.locked.is_some() { DIM } else { WHITE });
        let mut notes = vec![options::RULES_NOTE];
        notes.push(if self.locked.is_some() { options::FROM_ENV } else { RULES_LATER });
        if rules == Profile::Original {
            notes.push(options::ORIGINAL_FREEZES);
        }
        for (i, note) in notes.iter().enumerate() {
            c.centred(196 + i * 18, note, 1, if i == 0 { TEXT } else { GOLD });
        }
        if let Some(mission) = again {
            c.centred(262, &format!("COMECA NA MISSAO {mission} - A OUTRA CAMPANHA NAO MUDA"), 2, TEXT);
        }
        c.centred(313, START, 2, self.colour(2));
    }

    /// The lines of a list that show, and which they are if that is not all.
    fn draw_rows(&self, c: &mut Canvas, line: impl Fn(usize) -> (String, String, &'static str)) {
        let n = self.rows();
        for (i, row) in (self.top..n).take(LIST_SHOWN).enumerate() {
            let y = LIST_Y + i * LIST_ROW;
            let (first, second, right) = line(row);
            c.text(30, y + 6, &first, 2, self.colour(row));
            c.text(30, y + 27, &second, 1, if row == self.sel { TEXT } else { GOLD });
            c.text(PANEL_W - 30 - overlay::text_width(right, 1), y + 27, right, 1, DIM);
        }
        if n > LIST_SHOWN {
            c.centred(COUNT_Y, &format!("{} A {} DE {n}", self.top + 1, (self.top + LIST_SHOWN).min(n)), 1, TEXT);
        }
    }

    fn draw_list(&self, c: &mut Canvas) {
        c.centred(16, CONTINUE, 3, WHITE);
        if self.list.is_empty() {
            for (i, t) in NONE_YET.iter().enumerate() {
                c.centred(180 + i * 30, t, 2, TEXT);
            }
        }
        self.draw_rows(c, |row| {
            let e = &self.list[row];
            let last = e.newest().map_or(NOT_SAVED.into(), |s| {
                let m = marker(s);
                format!("{} - {}", m.0, m.1)
            });
            (cut(&e.name(), 48), cut(&last, 80), rules_text(profile(&e.campaign)))
        });
    }

    fn draw_campaign(&self, c: &mut Canvas, e: &Entry) {
        c.centred(16, &cut(&e.name(), 33), 3, WHITE);
        c.centred(74, GO_ON, 2, self.colour(0));
        match e.newest().map(marker) {
            Some((first, second)) => {
                c.centred(98, &first, 2, GOLD);
                c.centred(122, &cut(&second, 48), 2, GOLD);
            }
            None => c.centred(106, NOT_SAVED, 2, GOLD),
        }
        c.centred(175, ANOTHER, 2, self.colour(1));
        c.centred(231, AGAIN, 2, self.colour(2));
        if e.campaign.deletable() {
            c.centred(287, DELETE, 2, self.colour(3));
        } else {
            c.centred(287, NOT_DELETABLE, 1, DIM);
        }
        if let Some(p) = profile(&e.campaign) {
            c.centred(336, &format!("{}{}", crate::campaign::NOTICE, rules_text(Some(p))), 2, TEXT);
        }
    }

    fn draw_saves(&self, c: &mut Canvas, e: &Entry) {
        c.centred(10, SAVES, 3, WHITE);
        c.centred(38, &cut(&e.name(), 60), 1, GOLD);
        if e.saves.is_empty() {
            c.centred(180, NO_SAVES, 2, TEXT);
        }
        self.draw_rows(c, |row| {
            let (first, second) = marker(&e.saves[row]);
            (first, second, "")
        });
    }

    fn draw_missions(&self, c: &mut Canvas, e: &Entry) {
        c.centred(10, AGAIN, 3, WHITE);
        c.centred(38, &cut(&e.name(), 60), 1, GOLD);
        let missions = e.missions();
        if missions.is_empty() {
            c.centred(160, NO_MISSIONS, 2, TEXT);
            let why = if e.saves.is_empty() { &[NOT_BEGUN][..] } else { &NOT_KEPT };
            for (i, t) in why.iter().enumerate() {
                c.centred(200 + i * 30, t, 2, GOLD);
            }
        }
        self.draw_rows(c, |row| {
            let (first, second) = marker(missions[row]);
            (first, second, "")
        });
    }

    fn draw_delete(&self, c: &mut Canvas, e: &Entry) {
        c.centred(16, DELETE, 3, WHITE);
        c.centred(80, ASK, 2, TEXT);
        c.centred(120, &cut(&e.name(), 33), 3, WHITE);
        let missions = e.newest().map_or(NOT_SAVED.into(), |s| {
            let m = marker(s);
            format!("{} - {}", m.0, m.1)
        });
        c.centred(160, &cut(&missions, 100), 1, GOLD);
        c.centred(178, &format!("{SAVES}: {}", e.saves.len()), 1, GOLD);
        c.centred(214, KEPT, 1, TEXT);
        for (x, i, t) in [(180, 0, NO), (460, 1, YES)] {
            c.text(x - overlay::text_width(t, 2) / 2, 275, t, 2, self.colour(i));
        }
    }
}

/// The rules a campaign is played by, once they are settled.
fn profile(c: &Campaign) -> Option<Profile> {
    c.rules.as_deref().and_then(Rules::parse).map(|r| r.profile)
}

/// The panel on a frame: places are from its corner.
struct Canvas<'a> {
    rgba: &'a mut [u8],
    w: usize,
    at: (usize, usize),
}

impl Canvas<'_> {
    fn fill(&mut self, x: usize, y: usize, w: usize, h: usize, colour: [u8; 4]) {
        overlay::fill_rect(self.rgba, self.w, self.at.0 + x, self.at.1 + y, w, h, colour);
    }

    /// The edge of a rectangle.
    fn frame(&mut self, a: Area, colour: [u8; 4]) {
        self.fill(a.x, a.y, a.w, 1, colour);
        self.fill(a.x, a.y + a.h - 1, a.w, 1, colour);
        self.fill(a.x, a.y, 1, a.h, colour);
        self.fill(a.x + a.w - 1, a.y, 1, a.h, colour);
    }

    fn text(&mut self, x: usize, y: usize, t: &str, scale: usize, colour: [u8; 4]) {
        overlay::draw_text(self.rgba, self.w, self.at.0 + x, self.at.1 + y, t, scale, colour);
    }

    fn centred(&mut self, y: usize, t: &str, scale: usize, colour: [u8; 4]) {
        self.text(PANEL_W.saturating_sub(overlay::text_width(t, scale)) / 2, y, t, scale, colour);
    }
}

#[cfg(test)]
#[path = "campaign_screens_tests.rs"]
mod tests;
