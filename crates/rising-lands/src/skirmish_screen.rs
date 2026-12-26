//! What the player chooses for a skirmish (P6-48) on the screen JOGO PERSONALIZADO, which is one of the campaign
//! screens (`campaign_screens`), and the file that keeps the last choice.

use rl_game::skirmish::{self, Level, Setup};
use rl_hybrid::campaign::write_whole;
use std::path::Path;

pub const TITLE: &str = "JOGO PERSONALIZADO";
/// The file in the user directory with the last choice.
pub const FILE: &str = "skirmish.txt";

/// A line of the screen; the rules follow them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Map,
    Rivals,
    Level,
    Research,
    Monsters,
}

pub const ROWS: [Row; 5] = [Row::Map, Row::Rivals, Row::Level, Row::Research, Row::Monsters];

impl Row {
    pub fn label(self) -> &'static str {
        match self {
            Row::Map => "Mapa",
            Row::Rivals => "Rivais",
            Row::Level => "Dificuldade",
            Row::Research => "Tecnologias",
            Row::Monsters => "Monstros",
        }
    }
}

/// What is chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Choice {
    /// An index of [`skirmish::maps`].
    map: u8,
    rivals: u8,
    level: Level,
    all_known: bool,
    monsters: bool,
}

/// For who has not chosen yet: one rival is the shortest game.
impl Default for Choice {
    fn default() -> Choice {
        Choice { map: 0, rivals: 1, level: Level::Normal, all_known: false, monsters: false }
    }
}

fn level_name(level: Level) -> &'static str {
    match level {
        Level::Easy => "Fácil",
        Level::Normal => "Normal",
        Level::Hard => "Difícil",
    }
}

impl Choice {
    /// The last one, or what of it can be read.
    pub fn remembered(userdir: &Path) -> Choice {
        std::fs::read_to_string(userdir.join(FILE)).map(|t| Choice::parse(&t)).unwrap_or_default()
    }

    fn parse(text: &str) -> Choice {
        let mut c = Choice::default();
        for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
            let (value, on) = (value.trim(), value.trim() == "1");
            match key.trim() {
                "map" => c.map = skirmish::maps().position(|m| m == value).map_or(c.map, |i| i as u8),
                "rivals" => c.rivals = value.parse().ok().filter(|n| (1..=3).contains(n)).unwrap_or(c.rivals),
                "level" => c.level = Level::ALL.into_iter().find(|l| l.name() == value).unwrap_or(c.level),
                "all_tech" => c.all_known = on,
                "monsters" => c.monsters = on,
                _ => {}
            }
        }
        c
    }

    fn map_name(&self) -> &'static str {
        skirmish::maps().nth(self.map.into()).unwrap_or_default()
    }

    pub fn setup(&self) -> Setup {
        let Choice { map, rivals, level, all_known, monsters } = *self;
        Setup { map, rivals, stock: level.stock(), all_known, monsters }
    }

    /// The next value of a line (`d` 1), or the one before (-1), going round.
    pub fn step(&mut self, row: Row, d: i32) {
        let around = |i: usize, n: usize| (i as i32 + d).rem_euclid(n as i32) as usize;
        match row {
            Row::Map => self.map = around(self.map.into(), skirmish::maps().count()) as u8,
            Row::Rivals => self.rivals = around(usize::from(self.rivals) - 1, 3) as u8 + 1,
            Row::Level => self.level = Level::ALL[around(self.level as usize, Level::ALL.len())],
            Row::Research => self.all_known = !self.all_known,
            Row::Monsters => self.monsters = !self.monsters,
        }
    }

    pub fn value(&self, row: Row) -> String {
        match row {
            Row::Map => self.map_name().into(),
            Row::Rivals => self.rivals.to_string(),
            Row::Level => level_name(self.level).into(),
            Row::Research => if self.all_known { "Todas" } else { "Pesquisar" }.into(),
            Row::Monsters => if self.monsters { "Sim" } else { "Não" }.into(),
        }
    }

    /// What the difficulty means.
    pub fn stock_note(&self) -> String {
        let (food, stone) = self.level.stock();
        let who = if self.rivals == 1 { "o rival começa" } else { "cada rival começa" };
        format!("Dificuldade {}: {who} com {food} de comida e {stone} rochas", level_name(self.level).to_lowercase())
    }

    /// The line about the chosen row.
    pub fn note(&self, row: Row) -> &'static str {
        match row {
            Row::Map => "Um dos cinco mapas do jogo em rede",
            Row::Rivals if self.rivals == 1 => "Um clã do computador - vence quem destruir as construções dele",
            Row::Rivals => "Clãs do computador, que podem se aliar - para vencer é preciso derrotar todos, até aliados",
            Row::Level => "Com mais comida e rochas os rivais crescem e atacam mais cedo",
            Row::Research if self.all_known => "Todos os clãs já conhecem todas as tecnologias",
            Row::Research => "Cada clã pesquisa as tecnologias durante o jogo",
            Row::Monsters if self.monsters => "Monstros aparecem nas bordas do mapa de tempos em tempos",
            Row::Monsters => "Nenhum monstro aparece",
        }
    }
}

/// Keeps what was started, for the next time.
pub fn remember(userdir: &Path, s: Setup) -> std::io::Result<()> {
    let map = skirmish::maps().nth(s.map.into()).unwrap_or_default();
    let level = Level::ALL.into_iter().find(|l| l.stock() == s.stock).unwrap_or_default().name();
    let (tech, monsters) = (u8::from(s.all_known), u8::from(s.monsters));
    let text = format!("map={map}\nrivals={}\nlevel={level}\nall_tech={tech}\nmonsters={monsters}\n", s.rivals);
    std::fs::create_dir_all(userdir)?;
    write_whole(&userdir.join(FILE), text.as_bytes())
}

#[cfg(test)]
#[path = "skirmish_screen_tests.rs"]
mod tests;
