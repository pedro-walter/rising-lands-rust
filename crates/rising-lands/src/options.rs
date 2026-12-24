//! The options menu (F10), in two pages: sound and screen (the volume sliders of the music, the builder's hammer, the sound effects and
//! the unit voices, scrolling at the screen edges, full screen) and the game (the rules profile, fix C40 alone, computer clans in a
//! network game the player hosts: fix C20, and autosave: P6-44). Drawn over the game with the bitmap font in `overlay`;
//! the volumes themselves live in `audio::Volumes` and the rest in `Prefs`.
//!
//! The rules are the campaign's, and a change takes effect at its next load or mission (P6-59), or with none open those
//! of new campaigns (P6-51); in a run without a campaign
//! (`--mission` and the like) the next time the game starts. The panel says so, and `RL_RULES`, when set, wins and
//! is shown instead.

use crate::{audio::Volumes, overlay};
use rl_game::rules::{Profile, Rules};

/// File in the user directory holding the volumes and the switches.
pub const FILE: &str = "options.txt";

/// The autosave row's choices, in minutes (0: off).
pub const AUTOSAVE_MAX: u8 = 30;
const AUTOSAVE_STEP: u8 = 5;
const AUTOSAVE_DEFAULT: u8 = 5;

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
}

impl Row {
    fn label(self) -> &'static str {
        match self {
            Row::Music => "MUSICA",
            Row::Hammer => "MARTELO DO CONSTRUTOR",
            Row::Effects => "EFEITOS SONOROS",
            Row::Speech => "VOZES",
            Row::EdgeScroll => "ROLAR MAPA NAS BORDAS",
            Row::Fullscreen => "TELA CHEIA",
            Row::Rules => "REGRAS DO JOGO",
            Row::C40 => "CORRECAO DAS ONDAS",
            Row::NetAi => "CLAS DO COMPUTADOR EM REDE",
            Row::Autosave => "SALVAMENTO AUTOMATICO",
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
            Row::C40 => "SIM: SO MONSTROS VIVOS IMPEDEM NOVAS ONDAS - MAIS DIFICIL NO FIM DA MISSAO",
            Row::Autosave => "GRAVA A CAMPANHA SOZINHO DE TEMPOS EM TEMPOS - OS TRES ULTIMOS FICAM GUARDADOS",
            _ => "",
        }
    }
}

/// What the two profiles are.
pub const RULES_NOTE: &str = "ORIGINAIS: COMO EM 1998 - CORRIGIDAS: SEM OS ERROS DE REGRA";

const PAGES: [&str; 2] = ["SOM E TELA", "JOGO"];
const FIRST_PAGE: [Row; 6] = [Row::Music, Row::Hammer, Row::Effects, Row::Speech, Row::EdgeScroll, Row::Fullscreen];
const SECOND_PAGE: [Row; 4] = [Row::Rules, Row::C40, Row::NetAi, Row::Autosave];

const TITLE: &str = "OPCOES";
const HELP: &str = "CIMA/BAIXO ESCOLHEM - ESQ/DIR AJUSTAM - PAGEUP/PAGEDOWN TROCAM A PAGINA - ESC FECHA";
const NEXT_START: &str = "REGRAS E CORRECAO DAS ONDAS VALEM NA PROXIMA VEZ QUE O JOGO ABRIR";
/// With no campaign open, which is in the menus: the rows are the start of those to come (P6-51).
const NEW_CAMPAIGNS: &str = "VALE PARA AS CAMPANHAS NOVAS - AS QUE JA EXISTEM FICAM COM AS SUAS REGRAS";
/// In a campaign. These three are the owner's texts, 2026-12-23.
const NEXT_LOAD: &str = "A MUDANCA VALE AO CARREGAR UM JOGO SALVO OU AO COMECAR UMA MISSAO";
const THIS_MISSION: &str = "ESTA MISSAO CONTINUA COM AS REGRAS DE AGORA";
pub const ORIGINAL_FREEZES: &str = "ATENCAO: AS REGRAS ORIGINAIS TEM ERROS QUE PODEM TRAVAR O JOGO. SALVE SEMPRE";
pub const FROM_ENV: &str = "REGRAS DEFINIDAS POR RL_RULES NESTA EXECUCAO";
const NOT_APPLYING: &str = "NAO SE APLICA";
const STEP: i32 = 5;

const PANEL_W: usize = 640;
const PANEL_H: usize = 440;
const ROWS_Y: usize = 84;
const ROW_H: usize = 46;
const BAR_W: usize = 200;
const BAR_H: usize = 14;
const SCALE: usize = 2;
const TAB_Y: usize = 48;
/// The left edge of each page's tab, from the panel's.
const TAB_X: [usize; 2] = [190, 390];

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
            "edge_scroll={}\nfullscreen={}\nnet_ai={}\nc40={}\nautosave={}\n",
            self.edge_scroll as u8, self.fullscreen as u8, self.net_ai as u8, self.c40 as u8, self.autosave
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
}

struct Layout {
    x: usize,
    y: usize,
    bar_x: usize,
}

fn layout(w: usize, h: usize) -> Layout {
    let x = w.saturating_sub(PANEL_W) / 2;
    Layout { x, y: h.saturating_sub(PANEL_H) / 2, bar_x: x + 350 }
}

/// The top of the bar of the `i`th row of a page.
fn bar_y(l: &Layout, i: usize) -> usize {
    l.y + ROWS_Y + i * ROW_H + 6
}

/// Where a row's bar is in a `w` x `h` frame (for tests).
#[cfg(test)]
pub fn bar_x(w: usize) -> usize {
    layout(w, 600).bar_x
}

#[cfg(test)]
pub fn row_y(w: usize, h: usize, i: usize) -> usize {
    bar_y(&layout(w, h), i)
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
        let l = layout(w, h);
        let rows = self.page_rows(self.page());
        let index = if press {
            let tab = (0..PAGES.len()).find(|&t| {
                let left = (l.x + TAB_X[t]) as i32 - 10;
                let right = (l.x + TAB_X[t] + overlay::text_width(PAGES[t], SCALE)) as i32 + 10;
                (left..right).contains(&x) && ((l.y + TAB_Y) as i32 - 8..(l.y + TAB_Y) as i32 + 22).contains(&y)
            });
            if let Some(t) = tab {
                self.turn(t as i32 - self.page() as i32);
                return true;
            }
            (0..rows.len()).find(|&i| {
                let by = bar_y(&l, i) as i32;
                y >= by - 12
                    && y < by + BAR_H as i32 + 12
                    && x >= l.bar_x as i32 - 10
                    && x < (l.bar_x + BAR_W + 60) as i32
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
        let pct = ((x - l.bar_x as i32) * 100 / BAR_W as i32).clamp(0, 100);
        // Snap to the same 5 percent grid as the keys, with the ends exact.
        *v.slot(slider) = ((pct + STEP / 2) / STEP * STEP).clamp(0, 100) as u8;
        true
    }

    /// The text of a row that is not a slider, and whether it can be changed.
    fn value(&self, row: Row, p: &Prefs) -> (String, bool) {
        let yes = |on: bool| if on { "SIM" } else { "NAO" };
        match row {
            Row::EdgeScroll => (yes(p.edge_scroll).into(), true),
            Row::Fullscreen => (yes(p.fullscreen).into(), true),
            Row::NetAi => (yes(p.net_ai).into(), true),
            Row::Rules => {
                let t = if self.shown_profile(p) == Profile::Fixed { "CORRIGIDAS" } else { "ORIGINAIS" };
                (t.into(), !self.locked)
            }
            Row::C40 if self.shown_profile(p) == Profile::Original => (NOT_APPLYING.into(), false),
            Row::C40 if self.locked => (yes(!self.running.c40_off).into(), false),
            Row::C40 => (yes(p.c40).into(), true),
            Row::Autosave if p.autosave == 0 => ("DESLIGADO".into(), true),
            Row::Autosave => (format!("A CADA {} MIN", p.autosave), true),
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
            lines.push(THIS_MISSION.into());
        }
        // Between two missions of a campaign no rules are in use.
        if p.chosen_rules(self.running.profile) != self.running && (self.mission || !self.campaign) {
            let rules = match (self.running.profile, self.running.c40_off) {
                (Profile::Original, _) => "REGRAS ORIGINAIS",
                (Profile::Fixed, false) => "REGRAS CORRIGIDAS",
                (Profile::Fixed, true) => "REGRAS CORRIGIDAS SEM A CORRECAO DAS ONDAS",
            };
            lines.push(format!("AGORA EM USO: {rules}"));
        }
        if self.shown_profile(p) == Profile::Original {
            lines.push(ORIGINAL_FREEZES.into());
        }
        lines
    }

    pub fn draw(&self, rgba: &mut [u8], w: usize, h: usize, v: &mut Volumes, prefs: Prefs) {
        let l = layout(w, h);
        let (bg, gold, text, dim) = ([20, 12, 8, 255], [220, 170, 90, 255], [230, 200, 140, 255], [120, 90, 50, 255]);
        let white = [255, 255, 255, 255];
        overlay::fill_rect(rgba, w, l.x, l.y, PANEL_W.min(w), PANEL_H, bg);
        overlay::fill_rect(rgba, w, l.x, l.y, PANEL_W.min(w), 2, gold);
        overlay::fill_rect(rgba, w, l.x, l.y + PANEL_H - 2, PANEL_W.min(w), 2, gold);
        let centred = |rgba: &mut [u8], y: usize, t: &str, scale: usize, color| {
            let x = l.x + (PANEL_W.saturating_sub(overlay::text_width(t, scale))) / 2;
            overlay::draw_text(rgba, w, x, y, t, scale, color);
        };
        centred(rgba, l.y + 14, TITLE, 3, white);
        for (t, name) in PAGES.iter().enumerate() {
            let here = t == self.page();
            overlay::draw_text(rgba, w, l.x + TAB_X[t], l.y + TAB_Y, name, SCALE, if here { white } else { dim });
            if here {
                let tw = overlay::text_width(name, SCALE) - SCALE;
                overlay::fill_rect(rgba, w, l.x + TAB_X[t], l.y + TAB_Y + 18, tw, 2, gold);
            }
        }
        let rows = self.page_rows(self.page());
        for (i, &row) in rows.iter().enumerate() {
            let by = bar_y(&l, i);
            let selected = row == self.row();
            let color = if selected { white } else { text };
            overlay::draw_text(rgba, w, l.x + 20, by, row.label(), SCALE, color);
            let Some(slider) = row.slider() else {
                let (value, can) = self.value(row, &prefs);
                overlay::draw_text(rgba, w, l.bar_x, by, &value, SCALE, if can { color } else { dim });
                continue;
            };
            overlay::fill_rect(rgba, w, l.bar_x, by, BAR_W, BAR_H, dim);
            let pct = *v.slot(slider) as usize;
            overlay::fill_rect(rgba, w, l.bar_x, by, BAR_W * pct / 100, BAR_H, if selected { gold } else { text });
            overlay::draw_text(rgba, w, l.bar_x + BAR_W + 14, by, &pct.to_string(), SCALE, color);
        }
        if self.page() == 1 {
            let y = l.y + ROWS_Y + SECOND_PAGE.len() * ROW_H + 20;
            for (i, note) in self.notes(&prefs).iter().enumerate() {
                centred(rgba, y + i * 18, note, 1, if i == 0 { text } else { gold });
            }
        }
        centred(rgba, l.y + PANEL_H - 20, HELP, 1, text);
    }
}

#[cfg(test)]
#[path = "options_tests.rs"]
mod tests;
