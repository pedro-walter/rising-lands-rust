//! The question of the first launch (P6-40): which rules to play by. Asked before the main menu of a
//! player whose `options.txt` has no answer; nothing of the game runs until it is answered
//! (`HybridApp::tick`). There is no default: an answer is chosen with the arrows and Enter, or
//! clicked.

use crate::look::{Face, Ink, Pen, Rect, ink, wall_top};
use rl_game::rules::Profile;

const TITLE: &str = "REGRAS DO JOGO";
const ASK: &str = "Com quais regras você quer jogar";
/// The two answers: the profile, its name and what it means.
const ANSWERS: [(Profile, &str, &str); 2] = [
    (Profile::Original, "REGRAS ORIGINAIS", "Como em 1998 - com os erros da época"),
    (Profile::Fixed, "REGRAS CORRIGIDAS", "Com os erros de regra já acertados"),
];
const LATER: &str = "Pode ser mudado depois nas opções (F10)";
const HELP: &str = "Cima/Baixo escolhem - Enter confirma - ou clique em uma opção";

/// The answers' places: the first one's top from the title's, their size and how far apart they are.
const BOX_Y: i32 = 114;
const BOX_W: i32 = 440;
const BOX_H: i32 = 60;
const BOX_STEP: i32 = 80;

/// The answer the arrows are on; none at first.
#[derive(Default)]
pub struct Question {
    pub sel: Option<usize>,
}

fn answer(w: usize, h: usize, i: usize) -> Rect {
    Rect::new(w as i32 / 2 - BOX_W / 2, wall_top(h) + BOX_Y + i as i32 * BOX_STEP, BOX_W, BOX_H)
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
        ANSWERS.iter().enumerate().find(|(i, _)| answer(w, h, *i).has(x, y)).map(|(_, a)| a.0)
    }

    /// Moves the mark to the answer under the pointer.
    pub fn hover(&mut self, w: usize, h: usize, x: i32, y: i32) {
        if let Some(p) = Question::at(w, h, x, y) {
            self.sel = ANSWERS.iter().position(|a| a.0 == p);
        }
    }

    pub fn draw(&self, pen: &mut Pen) {
        let (cx, top) = (pen.w as i32 / 2, wall_top(pen.h));
        pen.wall(false);
        pen.title(cx, top, TITLE);
        pen.centred(cx, top + 60, ASK, Face::Entry, Ink::Plain);
        for (i, (_, name, means)) in ANSWERS.iter().enumerate() {
            let y = answer(pen.w, pen.h, i).y;
            pen.centred(cx, y + 8, name, Face::Head, ink(self.sel == Some(i)));
            pen.centred(cx, y + 34, means, Face::Entry, Ink::Plain);
        }
        pen.centred(cx, top + 290, LATER, Face::Entry, Ink::Dim);
        pen.help(HELP);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::tests::{RED, SIZES, draw, holds, looks, made};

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
    fn the_answers_are_clickable_and_everything_fits() {
        for (w, h) in SIZES {
            let at = |i: i32| Question::at(w, h, w as i32 / 2, wall_top(h) + BOX_Y + i * BOX_STEP + 30);
            assert_eq!((at(0), at(1), at(2)), (Some(Profile::Original), Some(Profile::Fixed), None));
            assert_eq!(Question::at(w, h, 2, 2), None);
            let mut q = Question::default();
            q.hover(w, h, w as i32 / 2, wall_top(h) + BOX_Y + BOX_STEP + 5);
            assert_eq!(q.sel, Some(1));
            q.hover(w, h, 2, 2);
            assert_eq!(q.sel, Some(1));
            for look in looks() {
                draw(&look, w, h, |pen| q.draw(pen));
                assert!(look.width(ASK, Face::Entry) <= 620 && look.width(LATER, Face::Entry) <= 620);
                assert!(look.width(HELP, Face::Note) <= 620);
                for (_, name, means) in ANSWERS {
                    assert!(
                        look.width(name, Face::Head) <= BOX_W && look.width(means, Face::Entry) <= BOX_W,
                        "{means}"
                    );
                }
            }
            assert!(wall_top(h) + 290 + 16 < crate::look::help_top(h));
        }
    }

    /// The answer the mark is on is the one in red.
    #[test]
    fn the_marked_answer_is_red() {
        let look = made();
        let red = |sel| {
            let q = Question { sel };
            let rgba = draw(&look, 800, 600, |pen| q.draw(pen));
            [0, 1].map(|i| holds(&rgba, 800, answer(800, 600, i), RED))
        };
        assert_eq!([None, Some(0), Some(1)].map(red), [[false, false], [true, false], [false, true]]);
    }
}
