//! The recordings of the player's games (P6-46) as the screen GRAVAÇÕES shows them, which is one of the campaign
//! screens (`campaign_screens`): what each is of, and why one cannot be played.

use crate::clock;
use rl_game::rules::{Profile, Rules};
use rl_game::skirmish;
use rl_hybrid::core::Core;
use rl_hybrid::recording::{self, file::Began, file::Info};
use std::time::{Duration, UNIX_EPOCH};

pub const TITLE: &str = "GRAVAÇÕES";
/// Below the title: a recording has the game's own pictures and sounds in it.
pub const NOT_TO_SHARE: &str = "Só para este computador: contêm dados do jogo e não devem ser compartilhadas";
pub const NONE_YET: &str = "Ainda não há gravações";
pub const COMING: &str = "As próximas partidas vão aparecer aqui";
pub const SWITCHED_OFF: &str = "Ligue \"Gravar partidas\" nas opções (F10)";
pub const WATCH: &str = "ASSISTIR";
pub const KEEP: &str = "GUARDAR PARA SEMPRE";
pub const KEEP_NOTE: &str = "Sem isso ela sai da lista quando houver cinco mais novas";
pub const KEPT_NOTE: &str = "Guardada: fica na lista até você apagar";
pub const DELETE: &str = "APAGAR GRAVAÇÃO";
pub const ASK: &str = "Quer mesmo apagar esta gravação?";
pub const GONE: &str = "O arquivo é apagado do disco - não há como recuperar";
/// What the driver tells when it could not be done.
pub const KEEP_FAILED: &str = "Não foi possível guardar a gravação";
pub const DELETE_FAILED: &str = "Não foi possível apagar a gravação";

pub struct Item {
    pub info: Info,
    /// Why this game cannot play it, as far as that shows without reading all of it.
    pub refused: Option<String>,
}

/// The recordings there are, the newest first. `fixed`: the rules of this run, if they may not change.
pub fn items(core: &Core, fixed: Option<Rules>) -> Vec<Item> {
    let exe = recording::exe_hash(core);
    let all = recording::file::list(&recording::folder(&core.vfs.overlay));
    all.into_iter()
        .map(|info| Item { refused: recording::head_fits(&info.head, exe, fixed).err().map(|r| r.0), info })
        .collect()
}

impl Item {
    /// What was played.
    pub fn what(&self) -> String {
        let h = &self.info.head;
        match h.map.as_str() {
            _ if h.mission != skirmish::MISSION => format!("Missão {}", h.mission),
            "" => "Jogo personalizado".into(),
            map => format!("Jogo personalizado - {map}"),
        }
    }

    /// When, and how it began.
    pub fn when(&self) -> String {
        let how = match self.info.head.began {
            Began::Loaded => "de um jogo salvo",
            Began::Mission => "do início da missão",
            Began::Skirmish => "do início do jogo",
        };
        format!("{} - {how}", clock::local(UNIX_EPOCH + Duration::from_secs(self.info.head.date)))
    }

    pub fn rules(&self) -> Option<Profile> {
        Rules::parse(&self.info.head.rules).map(|r| r.profile)
    }

    pub fn length(&self) -> String {
        clock::length(self.info.frames)
    }

    pub fn rules_and_length(&self) -> String {
        let rules = match self.rules() {
            Some(Profile::Fixed) => "Regras corrigidas - ",
            Some(Profile::Original) => "Regras originais - ",
            None => "",
        };
        format!("{rules}{}", self.length())
    }
}
