//! Recordings of the test program 6 of [`crate::flat`]: it adds up its messages and the first bytes of two files, and
//! notes the clock.

use super::file::list;
use super::*;
use crate::core::{AsCore, rd32, wr32};
use crate::flat::FlatMachine;
use crate::flat::tests::{PUMP_FRAMES, PUMP_SUM, PUMP_TICK, flat};
use rl_game::rules::Profile;
use std::time::Duration;

const LIMITS: Limits = Limits { files: 5, bytes: 1 << 20, frames: 5 };

/// The program's folder, with the game's file and one of the player's.
fn machine(player: Option<&str>) -> FlatMachine {
    let mut m = flat(6);
    let exe = m.core().exe.clone();
    let d = exe.parent().unwrap().to_path_buf();
    let core = m.core_mut();
    core.vfs.overlay = d.join("user");
    core.image = vec![(0x40_3000, 0x40_4000)];
    std::fs::create_dir_all(d.join("user")).unwrap();
    std::fs::write(d.join("game.dat"), "a").unwrap();
    if let Some(p) = player {
        std::fs::write(d.join("user/save.dat"), p).unwrap();
    }
    m
}

/// Until the program waits for its next frame.
fn frame(m: &mut FlatMachine) {
    m.core_mut().yielded_idle = false;
    while !m.core().yielded_idle {
        assert_eq!(m.step().unwrap(), None);
    }
}

fn seen(m: &FlatMachine) -> [u32; 3] {
    [PUMP_SUM, PUMP_TICK, PUMP_FRAMES].map(|a| rd32(m.core(), a))
}

/// Plays `n` frames with input; what the program had after each.
fn played(m: &mut FlatMachine, n: u32) -> Vec<[u32; 3]> {
    (0..n)
        .map(|i| {
            if i % 3 == 0 {
                crate::input::post(m.core_mut(), 0x200, 0, i);
            }
            if i == 4 {
                m.core_mut().speed = 1.5;
                m.core_mut().keys[7] = true;
                m.console("poke 403240 5000 4");
            }
            if i == 6 {
                std::fs::write(m.core().vfs.overlay.join("save.dat"), "z").unwrap();
            }
            std::thread::sleep(Duration::from_millis(2));
            frame(m);
            seen(m)
        })
        .collect()
}

/// A recording of 20 frames that began in the program's third, and what the program had in them.
fn recorded() -> (FlatMachine, Recording, Vec<[u32; 3]>) {
    let mut m = machine(Some("b"));
    (0..3).for_each(|_| frame(&mut m));
    record(&mut m, Head::default(), LIMITS, Some(1), Writing::default()).unwrap();
    assert!(recording(m.core()) && holds(&mut m));
    assert!(record(&mut m, Head::default(), LIMITS, None, Writing::default()).is_err(), "one at a time");
    let seen = played(&mut m, 20);
    stop(m.core_mut(), true).wait();
    assert!(!recording(m.core()) && m.core().tape.is_none());
    let info = list(&folder(&m.core().vfs.overlay));
    assert_eq!((info.len(), info[0].frames), (1, 20));
    let r = Recording::read(&info[0].path).unwrap();
    (m, r, seen)
}

/// A machine that plays `r`, with other files of the player's and another clock.
fn playing_back(r: Recording) -> FlatMachine {
    let mut m = machine(Some("another"));
    crate::input::post(m.core_mut(), 0x200, 0, 77);
    (0..8).for_each(|_| frame(&mut m));
    let rules = fits(m.core(), &r, None).unwrap();
    play(&mut m, r, rules).unwrap();
    m
}

#[test]
fn a_recorded_game_is_played_back_frame_by_frame() {
    let (_, r, want) = recorded();
    let names: Vec<_> = r.used.iter().map(|u| u.name.as_str()).collect();
    assert_eq!(names, ["C:\\RISING\\game.dat"]);
    let mut m = playing_back(r);
    for (i, w) in want.iter().enumerate() {
        assert_eq!(playing(m.core()).unwrap().1, &Going::On, "frame {i}");
        frame(&mut m);
        assert_eq!(seen(&m), *w, "frame {i}");
    }
    assert!(want[19][0] > 5000 + 6 && want[19][1] > want[0][1], "{want:?}");
    let (p, going) = playing(m.core()).unwrap();
    assert_eq!((going, p.frame, p.sure, p.checks), (&Going::Over, 20, 20, 20));
    assert_eq!((m.core().speed, m.core().keys[7]), (1.5, true));
    let user = m.core().vfs.overlay.clone();
    assert!(!user.join("out.dat").exists() || std::fs::read(user.join("save.dat")).unwrap() == b"another");
}

#[test]
fn a_playback_that_goes_astray_says_where() {
    let (_, r, _) = recorded();
    let mut m = playing_back(r);
    (0..5).for_each(|_| frame(&mut m));
    let sum = rd32(m.core(), PUMP_SUM);
    wr32(&mut m, PUMP_SUM, sum + 1);
    frame(&mut m);
    let (p, going) = playing(m.core()).unwrap();
    assert_eq!((going, p.sure), (&Going::Astray(6, "the state".into()), 5));
    // It stays so.
    frame(&mut m);
    assert!(matches!(playing(m.core()).unwrap().1, Going::Astray(6, _)));
    assert_eq!(astray_text(30 * 65), "A reprodução parou aos 1min 05s: a partida não seguiu mais como foi gravada");
}

#[test]
fn a_recording_that_does_not_fit_is_refused() {
    let (m, r, _) = recorded();
    let core = m.core();
    assert_eq!(fits(core, &r, None), Ok(core.rules));
    let why = |f: &dyn Fn(&mut Recording), fixed| {
        let mut other = Recording::read(&list(&folder(&core.vfs.overlay))[0].path).unwrap();
        f(&mut other);
        fits(core, &other, fixed).unwrap_err().0
    };
    assert!(why(&|r| r.head.build = "x".into(), None).starts_with("Esta gravação é de outra versão do jogo (x)"));
    assert!(why(&|r| r.head.program ^= 1, None).starts_with("Esta gravação é de outra compilação do jogo"));
    assert!(why(&|r| r.head.rules = "x".into(), None).contains("regras que esta versão do jogo não conhece"));
    assert!(why(&|_| (), Some(Rules::new(Profile::Fixed, true))).contains("foi aberto com `fixed`"));
    assert!(why(&|r| r.head.exe ^= 1, None).contains("RISING.EXE"));
    let of_a_mod = file::Used { named: Named::Mod, name: "A".into(), hash: 1 };
    assert!(why(&|r| r.used.push(of_a_mod.clone()), None).contains("mods que não estão ligados"));
    assert!(why(&|r| r.used[0].hash ^= 1, None).contains("O arquivo C:\\RISING\\game.dat não é o mesmo"));
}

#[test]
fn an_unwritable_folder_ends_the_recording_and_not_the_game() {
    let mut m = machine(None);
    frame(&mut m);
    std::fs::write(folder(&m.core().vfs.overlay), "in the way").unwrap();
    record(&mut m, Head::default(), LIMITS, None, Writing::default()).unwrap();
    let error = (0..500).find_map(|_| {
        std::thread::sleep(Duration::from_millis(10));
        frame(&mut m);
        failure(m.core_mut())
    });
    assert!(error.unwrap().contains(FOLDER));
    assert!(!recording(m.core()));
    let n = seen(&m)[2];
    frame(&mut m);
    assert_eq!((seen(&m)[2], failure(m.core_mut())), (n + 1, None));
}
