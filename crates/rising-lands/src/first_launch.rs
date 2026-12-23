//! The question of the first launch (P6-40): which rules to play by. Asked before the main menu of a
//! player whose `options.txt` has no answer; nothing of the game runs until it is answered
//! (`HybridApp::tick`). There is no default: an answer is chosen with the arrows and Enter, or
//! clicked.

use crate::overlay;
use rl_game::rules::Profile;

const TITLE: &str = "REGRAS DO JOGO";
const ASK: &str = "COM QUAIS REGRAS VOCE QUER JOGAR";
/// The two answers: the profile, its name and what it means.
const ANSWERS: [(Profile, &str, &str); 2] = [
    (Profile::Original, "REGRAS ORIGINAIS", "COMO EM 1998 - COM OS ERROS DA EPOCA"),
    (Profile::Fixed, "REGRAS CORRIGIDAS", "COM OS ERROS DE REGRA JA ACERTADOS"),
];
const LATER: &str = "PODE SER MUDADO DEPOIS NAS OPCOES (F10)";
const HELP: &str = "CIMA/BAIXO ESCOLHEM - ENTER CONFIRMA - OU CLIQUE EM UMA OPCAO";

const PANEL_W: usize = 640;
const PANEL_H: usize = 320;
const BOX_Y: usize = 96;
const BOX_H: usize = 68;
const BOX_STEP: usize = 80;

/// The answer the arrows are on; none at first.
#[derive(Default)]
pub struct Question {
    pub sel: Option<usize>,
}

fn origin(w: usize, h: usize) -> (usize, usize) {
    (w.saturating_sub(PANEL_W) / 2, h.saturating_sub(PANEL_H) / 2)
}

impl Question {
    /// Up (`d` < 0) or down.
    pub fn select(&mut self, d: i32) {
        self.sel = Some(match self.sel {
            None => usize::from(d < 0),
            Some(s) => (s as i32 + d).rem_euclid(ANSWERS.len() as i32) as usize,
        });
    }

    /// The answer Enter gives.
    pub fn confirm(&self) -> Option<Profile> {
        self.sel.map(|s| ANSWERS[s].0)
    }

    /// The answer whose box is at (x, y) of a `w` x `h` frame.
    pub fn at(w: usize, h: usize, x: i32, y: i32) -> Option<Profile> {
        let (px, py) = origin(w, h);
        ANSWERS.iter().enumerate().find_map(|(i, a)| {
            let top = (py + BOX_Y + i * BOX_STEP) as i32;
            let inside = x >= (px + 20) as i32 && x < (px + PANEL_W - 20) as i32 && y >= top && y < top + BOX_H as i32;
            inside.then_some(a.0)
        })
    }

    /// Moves the mark to the answer under the pointer.
    pub fn hover(&mut self, w: usize, h: usize, x: i32, y: i32) {
        if let Some(p) = Question::at(w, h, x, y) {
            self.sel = ANSWERS.iter().position(|a| a.0 == p);
        }
    }

    pub fn draw(&self, rgba: &mut [u8], w: usize, h: usize) {
        let (px, py) = origin(w, h);
        let (bg, gold, text, dim) = ([20, 12, 8, 255], [220, 170, 90, 255], [230, 200, 140, 255], [120, 90, 50, 255]);
        let white = [255, 255, 255, 255];
        overlay::fill_rect(rgba, w, px, py, PANEL_W.min(w), PANEL_H, bg);
        overlay::fill_rect(rgba, w, px, py, PANEL_W.min(w), 2, gold);
        overlay::fill_rect(rgba, w, px, py + PANEL_H - 2, PANEL_W.min(w), 2, gold);
        let centred = |rgba: &mut [u8], y: usize, t: &str, scale: usize, color| {
            let x = px + (PANEL_W.saturating_sub(overlay::text_width(t, scale))) / 2;
            overlay::draw_text(rgba, w, x, y, t, scale, color);
        };
        centred(rgba, py + 18, TITLE, 3, white);
        centred(rgba, py + 60, ASK, 2, text);
        for (i, (_, name, means)) in ANSWERS.iter().enumerate() {
            let top = py + BOX_Y + i * BOX_STEP;
            let here = self.sel == Some(i);
            let edge = if here { gold } else { dim };
            for (x, y, bw, bh) in [
                (px + 20, top, PANEL_W - 40, 2),
                (px + 20, top + BOX_H - 2, PANEL_W - 40, 2),
                (px + 20, top, 2, BOX_H),
                (px + PANEL_W - 22, top, 2, BOX_H),
            ] {
                overlay::fill_rect(rgba, w, x, y, bw, bh, edge);
            }
            centred(rgba, top + 14, name, 2, if here { white } else { text });
            centred(rgba, top + 42, means, 2, if here { text } else { dim });
        }
        centred(rgba, py + 264, LATER, 2, text);
        centred(rgba, py + PANEL_H - 24, HELP, 1, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_is_no_default_answer() {
        let mut q = Question::default();
        assert_eq!(q.confirm(), None);
        q.select(1);
        assert_eq!(q.confirm(), Some(Profile::Original));
        q.select(1);
        assert_eq!(q.confirm(), Some(Profile::Fixed));
        q.select(1);
        assert_eq!(q.confirm(), Some(Profile::Original));
        let mut q = Question::default();
        q.select(-1);
        assert_eq!(q.confirm(), Some(Profile::Fixed));
    }

    #[test]
    fn the_boxes_are_clickable_and_everything_fits() {
        for (w, h) in [(640, 480), (800, 600)] {
            let (px, py) = origin(w, h);
            let at = |i: usize| Question::at(w, h, (px + 320) as i32, (py + BOX_Y + i * BOX_STEP + 30) as i32);
            assert_eq!((at(0), at(1), at(2)), (Some(Profile::Original), Some(Profile::Fixed), None));
            assert_eq!(Question::at(w, h, 2, 2), None);
            let mut q = Question::default();
            q.hover(w, h, (px + 320) as i32, (py + BOX_Y + BOX_STEP + 5) as i32);
            assert_eq!(q.sel, Some(1));
            q.hover(w, h, 2, 2);
            assert_eq!(q.sel, Some(1));
            let mut buf = vec![0u8; w * h * 4];
            q.draw(&mut buf, w, h);
        }
        for (t, scale) in [(TITLE, 3), (ASK, 2), (LATER, 2), (HELP, 1)] {
            assert!(overlay::text_width(t, scale) <= PANEL_W - 10, "{t}");
        }
        for (_, name, means) in ANSWERS {
            assert!(overlay::text_width(name, 2) <= PANEL_W - 60 && overlay::text_width(means, 2) <= PANEL_W - 50);
        }
    }
}
