use super::*;

#[test]
fn a_choice_goes_round_and_is_what_starts() {
    let mut c = Choice::default();
    let plain = Setup { map: 0, rivals: 1, stock: (180, 120), all_known: false, monsters: false };
    assert_eq!(c.setup(), plain);
    let values = |c: &Choice| ROWS.map(|r| c.value(r));
    assert_eq!(values(&c), ["CIRQUE", "1", "Normal", "Pesquisar", "Não"]);
    ROWS.iter().for_each(|&r| c.step(r, -1));
    assert_eq!(values(&c), ["ALIBABA", "3", "Fácil", "Todas", "Sim"]);
    assert_eq!(c.setup(), Setup { map: 4, rivals: 3, stock: (100, 60), all_known: true, monsters: true });
    ROWS.iter().for_each(|&r| c.step(r, -1));
    assert_eq!(c.setup(), Setup { map: 3, rivals: 2, stock: (300, 200), all_known: false, monsters: false });
    ROWS.iter().for_each(|&r| c.step(r, 1));
    ROWS.iter().for_each(|&r| c.step(r, 1));
    assert_eq!(c.setup(), plain);
}

/// What is said about the difficulty is what the rivals get.
#[test]
fn the_difficulty_is_told_in_numbers() {
    let mut c = Choice::default();
    assert_eq!(c.stock_note(), "Dificuldade normal: o rival começa com 180 de comida e 120 rochas");
    c.step(Row::Rivals, 1);
    c.step(Row::Level, 1);
    assert_eq!(c.stock_note(), "Dificuldade difícil: cada rival começa com 300 de comida e 200 rochas");
}

#[test]
fn the_last_choice_is_remembered() {
    let d = std::env::temp_dir().join(format!("rl-skirmish-choice-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    assert_eq!(Choice::remembered(&d), Choice::default());
    let mut c = Choice::default();
    for row in ROWS {
        c.step(row, 1);
        remember(&d, c.setup()).unwrap();
        assert_eq!(Choice::remembered(&d), c, "{row:?}");
    }
    std::fs::remove_dir_all(&d).unwrap();
    // What is damaged or unknown is as if it were not there.
    let read = Choice::parse("map=MONDE05\nrivals=4\nlevel=hard\n\nall_tech=yes\nmonsters = 1\nother=2");
    assert_eq!(read, Choice { level: Level::Hard, monsters: true, ..Choice::default() });
}
