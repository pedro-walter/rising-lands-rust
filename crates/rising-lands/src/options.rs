//! The options menu (F10), in two pages: sound and screen (the volume sliders of the music, the builder's hammer, the sound effects and
//! the unit voices, scrolling at the screen edges, full screen) and the game (the rules profile, fix C40 alone, computer clans in a
//! network game the player hosts: fix C20, autosave: P6-44, and whether games are recorded: P6-46). Drawn as `look` says: on the wall in the menus, on a stone panel during a mission;
//! the volumes themselves live in `audio::Volumes` and the rest in `Prefs`.
//!
//! The rules are the campaign's, and a change takes effect at its next load or mission (P6-59), or with none open those
//! of new campaigns (P6-51); in a run without a campaign
//! (`--mission` and the like) the next time the game starts. The panel says so, and `RL_RULES`, when set, wins and
//! is shown instead.

use crate::audio::Volumes;
use crate::look::{self, Face, GAUGE_H, GAUGE_W, Ink, Pen, Rect, ink};
use rl_game::rules::{Profile, Rules};

/// File in the user directory holding the volumes and the switches.
pub const FILE: &str = "options.txt";

/// The autosave row's choices, in minutes (0: off).
pub const AUTOSAVE_MAX: u8 = 30;
const AUTOSAVE_STEP: u8 = 5;
const AUTOSAVE_DEFAULT: u8 = 5;
/// Whether games are recorded before the player says anything.
const RECORD_DEFAULT: bool = true;

/// A row of the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Music,
    Hammer,
    Effects,
    Speech,
    EdgeScroll,
    Fullscreen,
    Rules,
    C40,
    NetAi,
    Autosave,
    Record,
}

impl Row {
    fn label(self) -> &'static str {
        match self {
            Row::Music => "Música",
            Row::Hammer => "Martelo do construtor",
            Row::Effects => "Efeitos sonoros",
            Row::Speech => "Vozes",
            Row::EdgeScroll => "Rolar mapa nas bordas",
            Row::Fullscreen => "Tela cheia",
            Row::Rules => "Regras do jogo",
            Row::C40 => "Correção das ondas",
            Row::NetAi => "Clãs do computador em rede",
            Row::Autosave => "Salvamento automático",
            Row::Record => "Gravar partidas",
        }
    }

    /// The volume slider a row is, if it is one.
    pub fn slider(self) -> Option<usize> {
        match self {
            Row::Music => Some(0),
            Row::Hammer => Some(1),
            Row::Effects => Some(2),
            Row::Speech => Some(3),
            _ => None,
        }
    }

    /// The line under the page about the selected row.
    fn note(self) -> &'static str {
        match self {
            Row::Rules => RULES_NOTE,
            Row::C40 => "Sim: só monstros vivos impedem novas ondas - mais difícil no fim da missão",
            Row::Autosave => "Grava a campanha sozinho de tempos em tempos - os três últimos ficam guardados",
            Row::Record => "Para assistir depois em GRAVAÇÕES: as cinco últimas - vale a partir da próxima partida",
            _ => "",
        }
    }
}

/// What the two profiles are.
pub const RULES_NOTE: &str = "Originais: como em 1998 - Corrigidas: sem os erros de regra";

const PAGES: [&str; 2] = ["SOM E TELA", "JOGO"];
const FIRST_PAGE: [Row; 6] = [Row::Music, Row::Hammer, Row::Effects, Row::Speech, Row::EdgeScroll, Row::Fullscreen];
const SECOND_PAGE: [Row; 5] = [Row::Rules, Row::C40, Row::NetAi, Row::Autosave, Row::Record];

const TITLE: &str = "OPÇÕES";
const HELP: &str = "Cima/Baixo escolhem - Esq/Dir ajustam - PageUp/PageDown trocam a página - Esc fecha";
const NEXT_START: &str = "Regras e correção das ondas valem na próxima vez que o jogo abrir";
/// With no campaign open, which is in the menus: the rows are the start of those to come (P6-51).
const NEW_CAMPAIGNS: &str = "Vale para as campanhas novas - as que já existem ficam com as suas regras";
/// In a campaign. These three are the owner's texts, 2026-12-23.
const NEXT_LOAD: &str = "A mudança vale ao carregar um jogo salvo ou ao começar uma missão";
const THIS_MISSION: &str = "Esta missão continua com as regras de agora";
/// The same in a skirmish (P6-48).
const THIS_SKIRMISH: &str = "Este jogo personalizado continua com as regras de agora";
pub const ORIGINAL_FREEZES: &str = "Atenção: as regras originais têm erros que podem travar o jogo. Salve sempre";
pub const FROM_ENV: &str = "Regras definidas por RL_RULES nesta execução";
const NOT_APPLYING: &str = "Não se aplica";
const STEP: i32 = 5;

/// What closes the panel with the mouse.
const CLOSE: [&str; 2] = ["VOLTAR AO JOGO", "VOLTAR"];

const PANEL_W: i32 = 572;
const PANEL_H: i32 = 420;
/// Heights from the panel's top; on the wall the title is where the other screens have it.
const TITLE_Y: i32 = 12;
const TAB_Y: i32 = 46;
/// The carved part.
const BOX: Rect = Rect::new(16, 70, PANEL_W - 32, 272);
const ROWS_Y: i32 = 86;
/// The height of a row, by page.
const ROW_H: [i32; 2] = [42, 27];
const NOTES_Y: i32 = 222;
/// The width of the notes: on the panel, inside the carved part, and on the wall.
const NOTES_W: [i32; 2] = [BOX.w - 10, 560];
const CLOSE_Y: i32 = 355;
const HELP_Y: i32 = 381;
/// The left edge of each page's tab, from the middle.
const TAB_X: [i32; 2] = [-135, 10];
const TAB_W: i32 = 125;

/// The switches, saved next to the volumes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Prefs {
    /// The map scrolls when the pointer touches the screen edge (the original behaviour).
    pub edge_scroll: bool,
    pub fullscreen: bool,
    /// Fix C20: a network game this copy hosts gives the clans nobody plays to the computer (off:
    /// the original, which has no computer clans in a network game).
    pub net_ai: bool,
    /// The rules the player chose; `None` until asked (the first launch) or changed here. No
    /// silent default is saved.
    pub rules: Option<Profile>,
    /// Fix C40 within `fixed`.
    pub c40: bool,
    /// Minutes between autosaves, 0: off.
    pub autosave: u8,
    /// The player's games are recorded, to be watched.
    pub record: bool,
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs {
            edge_scroll: true,
            fullscreen: false,
            net_ai: false,
            rules: None,
            c40: true,
            autosave: AUTOSAVE_DEFAULT,
            record: RECORD_DEFAULT,
        }
    }
}

impl Prefs {
    pub fn parse(text: &str) -> Prefs {
        let mut p = Prefs::default();
        for line in text.lines() {
            let Some((k, val)) = line.split_once('=') else { continue };
            let (k, val) = (k.trim(), val.trim());
            let on = match val {
                "1" => Some(true),
                "0" => Some(false),
                _ => None,
            };
            match (k, on) {
                ("edge_scroll", Some(on)) => p.edge_scroll = on,
                ("fullscreen", Some(on)) => p.fullscreen = on,
                ("net_ai", Some(on)) => p.net_ai = on,
                ("c40", Some(on)) => p.c40 = on,
                ("record", Some(on)) => p.record = on,
                _ => {}
            }
            if k == "rules" {
                p.rules = Profile::parse(val).or(p.rules);
            }
            if k == "autosave"
                && let Ok(n) = val.parse::<u8>()
            {
                p.autosave = n.min(AUTOSAVE_MAX) / AUTOSAVE_STEP * AUTOSAVE_STEP;
            }
        }
        p
    }

    pub fn to_text(self) -> String {
        let mut t = format!(
            "edge_scroll={}\nfullscreen={}\nnet_ai={}\nc40={}\nautosave={}\nrecord={}\n",
            self.edge_scroll as u8,
            self.fullscreen as u8,
            self.net_ai as u8,
            self.c40 as u8,
            self.autosave,
            self.record as u8
        );
        if let Some(r) = self.rules {
            t += &format!("rules={}\n", r.name());
        }
        t
    }

    /// The rules these switches ask for, `unasked` while no profile was chosen.
    pub fn chosen_rules(self, unasked: Profile) -> Rules {
        Rules::new(self.rules.unwrap_or(unasked), self.c40)
    }
}

/// `text` (the volumes' and switches' lines) after the lines of the file as it was that `text` does
/// not set, so that what this build does not know survives a save.
pub fn keep_unknown_lines(old: &str, text: &str) -> String {
    let key = |l: &str| l.split_once('=').map(|(k, _)| k.trim().to_string());
    let set: Vec<String> = text.lines().filter_map(key).collect();
    let kept = old.lines().filter(|l| key(l).is_none_or(|k| !set.contains(&k)));
    kept.flat_map(|l| [l, "\n"]).collect::<String>() + text
}

/// Menu state: the selected row (among all rows of all pages) and the row being dragged with the
/// mouse, and what the panel has to know about the run.
#[derive(Default)]
pub struct Options {
    pub sel: usize,
    pub drag: Option<usize>,
    /// The rules this run plays by.
    pub running: Rules,
    /// `RL_RULES` set them: the rows show them and cannot change them.
    pub locked: bool,
    /// The run plays in campaigns, and the rules of one change at its next load or mission.
    pub campaign: bool,
    /// None of them is open: the rows are for new ones.
    pub new_campaigns: bool,
    /// A mission is under way, which keeps the rules it has.
    pub mission: bool,
    /// That is a skirmish.
    pub skirmish: bool,
    /// Drawn on the menus' wall, not as a panel.
    pub wall: bool,
    /// Whether that is only over the list of the game's menu, which is what the frame shows.
    pub menu: bool,
    /// The pointer is on what closes the panel.
    pub over_close: bool,
}

struct Layout {
    x: i32,
    y: i32,
    /// The ends of a row.
    left: i32,
    right: i32,
    bar_x: i32,
}

fn layout(w: usize, h: usize, wall: bool) -> Layout {
    let (cx, half) = (w as i32 / 2, if wall { 210 } else { 260 });
    let y = if wall { look::wall_top(h) - TITLE_Y } else { (h as i32 - PANEL_H) / 2 };
    Layout { x: cx - PANEL_W / 2, y, left: cx - half, right: cx + half, bar_x: cx + half - GAUGE_W }
}

/// The top of the `i`th row of a page.
fn row_top(l: &Layout, page: usize, i: usize) -> i32 {
    l.y + ROWS_Y + i as i32 * ROW_H[page]
}

fn tab(l: &Layout, t: usize) -> Rect {
    Rect::new(l.x + PANEL_W / 2 + TAB_X[t], l.y + TAB_Y - 4, TAB_W, 24)
}

fn close_button(l: &Layout) -> Rect {
    Rect::new(l.x + PANEL_W / 2 - 90, l.y + CLOSE_Y - 5, 180, 26)
}

/// Where a row's gauge is in the panel of a `w` x `h` frame (for tests).
#[cfg(test)]
pub fn bar_x(w: usize) -> i32 {
    layout(w, 600, false).bar_x
}

#[cfg(test)]
pub fn row_y(w: usize, h: usize, i: usize) -> i32 {
    row_top(&layout(w, h, false), 0, i)
}

impl Options {
    /// The rows of page `p` that show.
    fn page_rows(&self, p: usize) -> &'static [Row] {
        if p == 0 { &FIRST_PAGE } else { &SECOND_PAGE }
    }

    fn rows(&self) -> usize {
        (0..PAGES.len()).map(|p| self.page_rows(p).len()).sum()
    }

    /// The page the selected row is on.
    pub fn page(&self) -> usize {
        usize::from(self.sel >= FIRST_PAGE.len())
    }

    /// Where page `p` starts among all rows.
    fn page_start(p: usize) -> usize {
        p * FIRST_PAGE.len()
    }

    /// The selected row.
    pub fn row(&self) -> Row {
        self.page_rows(self.page())[self.sel - Self::page_start(self.page())]
    }

    /// Moves the selection by `d` rows, wrapping, over the pages.
    pub fn select(&mut self, d: i32) {
        self.sel = (self.sel as i32 + d).rem_euclid(self.rows() as i32) as usize;
    }

    /// Selects the first row of the page `d` pages on.
    pub fn turn(&mut self, d: i32) {
        let p = (self.page() as i32 + d).rem_euclid(PAGES.len() as i32) as usize;
        self.sel = Self::page_start(p);
        self.drag = None;
    }

    /// The profile the rules rows show.
    fn shown_profile(&self, p: &Prefs) -> Profile {
        if self.locked { self.running.profile } else { p.rules.unwrap_or(self.running.profile) }
    }

    /// Left (`d` < 0) or right on row `row`, a slider aside: off and on, the original and the fixed
    /// rules, shorter and longer.
    fn set(&self, row: Row, p: &mut Prefs, d: i32) {
        let on = d > 0;
        match row {
            Row::EdgeScroll => p.edge_scroll = on,
            Row::Fullscreen => p.fullscreen = on,
            Row::NetAi => p.net_ai = on,
            Row::Record => p.record = on,
            Row::Rules if !self.locked => p.rules = Some(if on { Profile::Fixed } else { Profile::Original }),
            Row::C40 if !self.locked && self.shown_profile(p) == Profile::Fixed => p.c40 = on,
            Row::Autosave => {
                let n = i32::from(p.autosave) + d.signum() * i32::from(AUTOSAVE_STEP);
                p.autosave = n.clamp(0, i32::from(AUTOSAVE_MAX)) as u8;
            }
            _ => {}
        }
    }

    /// A click on a row that is not a slider: flips it (autosave goes on, and from the longest to
    /// off).
    fn click(&self, row: Row, p: &mut Prefs) {
        let d = |on: bool| if on { -1 } else { 1 };
        let d = match row {
            Row::EdgeScroll => d(p.edge_scroll),
            Row::Fullscreen => d(p.fullscreen),
            Row::NetAi => d(p.net_ai),
            Row::Record => d(p.record),
            Row::Rules => d(self.shown_profile(p) == Profile::Fixed),
            Row::C40 => d(p.c40),
            Row::Autosave if p.autosave >= AUTOSAVE_MAX => return p.autosave = 0,
            _ => 1,
        };
        self.set(row, p, d);
    }

    /// Changes the selected volume by `d` steps of 5 percent, or the selected switch.
    pub fn adjust(&self, v: &mut Volumes, p: &mut Prefs, d: i32) {
        let row = self.row();
        let Some(i) = row.slider() else { return self.set(row, p, d) };
        let slot = v.slot(i);
        *slot = (*slot as i32 + d * STEP).clamp(0, 100) as u8;
    }

    /// Sets the slider under a mouse press or drag at (x, y) of a `w` x `h` frame. A press starts the
    /// drag on the row it lands on; while dragging, the row stays fixed whatever the height. A press
    /// on a page's tab turns to it.
    #[allow(clippy::too_many_arguments)] // replaced with the rl-platform input types in P1
    pub fn pointer(&mut self, v: &mut Volumes, p: &mut Prefs, w: usize, h: usize, x: i32, y: i32, press: bool) -> bool {
        let l = layout(w, h, self.wall);
        let page = self.page();
        let rows = self.page_rows(page);
        let index = if press {
            if let Some(t) = (0..PAGES.len()).find(|&t| tab(&l, t).has(x, y)) {
                self.turn(t as i32 - page as i32);
                return true;
            }
            (0..rows.len()).find(|&i| {
                // From above the text to above the next row's, so that no two rows share a place.
                let h = (GAUGE_H + 16).min(ROW_H[page]);
                Rect::new(l.bar_x - 10, row_top(&l, page, i) - 8, GAUGE_W + 20, h).has(x, y)
            })
        } else {
            self.drag
        };
        let Some(i) = index else { return false };
        self.sel = Self::page_start(self.page()) + i;
        let Some(slider) = rows[i].slider() else {
            // A click on a switch row flips it; there is nothing to drag.
            if press {
                self.click(rows[i], p);
            }
            return true;
        };
        self.drag = Some(i);
        let pct = ((x - l.bar_x) * 100 / GAUGE_W).clamp(0, 100);
        // Snap to the same 5 percent grid as the keys, with the ends exact.
        *v.slot(slider) = ((pct + STEP / 2) / STEP * STEP).clamp(0, 100) as u8;
        true
    }

    /// Whether (x, y) is on what closes the panel.
    pub fn closes(&self, w: usize, h: usize, x: i32, y: i32) -> bool {
        close_button(&layout(w, h, self.wall)).has(x, y)
    }

    /// The text of a row that is not a slider, and whether it can be changed.
    fn value(&self, row: Row, p: &Prefs) -> (String, bool) {
        let yes = |on: bool| if on { "Sim" } else { "Não" };
        match row {
            Row::EdgeScroll => (yes(p.edge_scroll).into(), true),
            Row::Fullscreen => (yes(p.fullscreen).into(), true),
            Row::NetAi => (yes(p.net_ai).into(), true),
            Row::Record => (yes(p.record).into(), true),
            Row::Rules => {
                let t = if self.shown_profile(p) == Profile::Fixed { "Corrigidas" } else { "Originais" };
                (t.into(), !self.locked)
            }
            Row::C40 if self.shown_profile(p) == Profile::Original => (NOT_APPLYING.into(), false),
            Row::C40 if self.locked => (yes(!self.running.c40_off).into(), false),
            Row::C40 => (yes(p.c40).into(), true),
            Row::Autosave if p.autosave == 0 => ("Desligado".into(), true),
            Row::Autosave => (format!("A cada {} min", p.autosave), true),
            Row::Music | Row::Hammer | Row::Effects | Row::Speech => (String::new(), true),
        }
    }

    /// The lines under the game page's rows: about the selected row, then about a change of rules.
    fn notes(&self, p: &Prefs) -> Vec<String> {
        let mut lines = vec![self.row().note().to_string()];
        if self.locked {
            lines.push(FROM_ENV.into());
            return lines;
        }
        let when = match (self.campaign, self.new_campaigns) {
            (false, _) => NEXT_START,
            (true, false) => NEXT_LOAD,
            (true, true) => NEW_CAMPAIGNS,
        };
        lines.push(when.into());
        if self.campaign && self.mission {
            lines.push(if self.skirmish { THIS_SKIRMISH } else { THIS_MISSION }.into());
        }
        // Between two missions of a campaign no rules are in use.
        if p.chosen_rules(self.running.profile) != self.running && (self.mission || !self.campaign) {
            let rules = match (self.running.profile, self.running.c40_off) {
                (Profile::Original, _) => "regras originais",
                (Profile::Fixed, false) => "regras corrigidas",
                (Profile::Fixed, true) => "regras corrigidas sem a correção das ondas",
            };
            lines.push(format!("Agora em uso: {rules}"));
        }
        if self.shown_profile(p) == Profile::Original {
            lines.push(ORIGINAL_FREEZES.into());
        }
        lines
    }

    pub fn draw(&self, pen: &mut Pen, v: &mut Volumes, prefs: Prefs) {
        let l = layout(pen.w, pen.h, self.wall);
        let cx = l.x + PANEL_W / 2;
        if self.wall {
            pen.wall(self.menu);
        } else {
            pen.panel(Rect::new(l.x, l.y, PANEL_W, PANEL_H));
            pen.carve(Rect::new(l.x + BOX.x, l.y + BOX.y, BOX.w, BOX.h));
        }
        pen.title(cx, l.y + TITLE_Y, TITLE);
        for (t, name) in PAGES.iter().enumerate() {
            let here = t == self.page();
            let r = tab(&l, t);
            let ink = if here { Ink::Plain } else { Ink::Dim };
            pen.centred(r.x + TAB_W / 2, l.y + TAB_Y, name, Face::Entry, ink);
            if here {
                let w = pen.look.width(name, Face::Entry);
                pen.underline(r.x + (TAB_W - w) / 2, l.y + TAB_Y + 16, w);
            }
        }
        for (i, &row) in self.page_rows(self.page()).iter().enumerate() {
            let y = row_top(&l, self.page(), i);
            let selected = row == self.row();
            pen.text(l.left, y, row.label(), Face::Entry, ink(selected));
            if let Some(slider) = row.slider() {
                pen.gauge(l.bar_x, y, *v.slot(slider), selected);
            } else {
                let (value, can) = self.value(row, &prefs);
                pen.right(l.right, y, &value, Face::Entry, if can { ink(selected) } else { Ink::Dim });
            }
        }
        if self.page() == 1 {
            let mut y = l.y + NOTES_Y;
            for (i, note) in self.notes(&prefs).iter().enumerate() {
                let ink = if i == 0 || note == ORIGINAL_FREEZES { Ink::Plain } else { Ink::Dim };
                y = pen.lines(cx, y, note, Face::Note, ink, NOTES_W[usize::from(self.wall)]);
            }
        }
        pen.centred(cx, l.y + CLOSE_Y, CLOSE[usize::from(!self.mission)], Face::Entry, ink(self.over_close));
        if self.wall {
            pen.help(HELP);
        } else {
            pen.lines(cx, l.y + HELP_Y, HELP, Face::Note, Ink::Plain, PANEL_W - 24);
        }
    }
}

#[cfg(test)]
#[path = "options_tests.rs"]
mod tests;
