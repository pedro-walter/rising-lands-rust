use super::*;
use crate::lockstep::{Config, Lockstep};
use crate::testing::bare_core;
use rl_game::port::Mem;
use rl_game::rules::Profile;
use std::path::PathBuf;

const FIXED: Rules = Rules { profile: Profile::Fixed, c40_off: false };
const ORIGINAL: Rules = Rules { profile: Profile::Original, c40_off: false };

/// A core whose user directory is a new one, with the save `data` in slot 2.
fn core(name: &str, data: &[u8]) -> (Core, PathBuf) {
    let d = std::env::temp_dir().join(format!("rl-ahead-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("save3.sav"), data).unwrap();
    let mut c = bare_core();
    c.vfs.overlay = d.clone();
    c.wr32(SLOT_FILE_PTRS + 8, 0x40_1000);
    c.wr_bytes(0x40_1000, b"save3.sav\0");
    (c, d)
}

#[test]
fn a_save_has_the_rules_of_its_content() {
    let (mut c, d) = core("made", b"mine");
    assert_eq!(ahead(&c, Some(2)), None, "no campaign");
    let rules = CampaignRules { chosen: FIXED, ..Default::default() };
    let made = |c: &mut Core, rules: CampaignRules| {
        c.campaign_rules = Some(rules);
        ahead(c, Some(2)).unwrap()
    };
    let want = |made, next| RulesAhead { made, next, rivals: None };
    assert_eq!(made(&mut c, rules.clone()), want(FIXED, FIXED), "nothing is known: nothing is repaired");
    let rules = CampaignRules { others: Some(ORIGINAL), saves: vec![(fingerprint(b"other"), FIXED)], ..rules };
    assert_eq!(made(&mut c, rules.clone()), want(ORIGINAL, FIXED));
    let no_c40 = Rules::new(Profile::Fixed, false);
    let saves = vec![(fingerprint(b"mine"), ORIGINAL), (fingerprint(b"mine"), no_c40)];
    assert_eq!(made(&mut c, CampaignRules { saves, ..rules }), want(no_c40, FIXED), "the last entry counts");
    assert_eq!(ahead(&c, None), Some(want(FIXED, FIXED)), "a mission");
    // A skirmish goes on by the rules it was saved under; one that is not known, by those of now.
    let saves = vec![(fingerprint(b"mine"), ORIGINAL)];
    let skirmish = CampaignRules { chosen: FIXED, keep: true, ..Default::default() };
    assert_eq!(made(&mut c, CampaignRules { saves, ..skirmish.clone() }), want(ORIGINAL, ORIGINAL));
    assert_eq!(made(&mut c, skirmish), want(FIXED, FIXED));
    std::fs::remove_dir_all(d).unwrap();
}

/// P6-64: the rivals of a saved game go by its content too, whether or not its rules are known.
#[test]
fn a_save_has_the_rivals_of_its_content() {
    let (mut c, d) = core("rivals", b"mine");
    let mut told = |rivals: &[(&[u8], u8)]| {
        let rivals = rivals.iter().map(|r| (fingerprint(r.0), r.1)).collect();
        c.campaign_rules = Some(CampaignRules { chosen: FIXED, rivals, ..Default::default() });
        assert_eq!(ahead(&c, None).unwrap().rivals, None, "a mission");
        ahead(&c, Some(2)).unwrap().rivals
    };
    assert_eq!(told(&[]), None);
    assert_eq!(told(&[(b"other", 3)]), None);
    assert_eq!(told(&[(b"mine", 1), (b"mine", 2), (b"other", 3)]), Some(2));
    assert_eq!((file(&c, "C:\\RISING\\save3.sav"), file(&c, "D:\\none")), (Some(b"mine".to_vec()), None));
    std::fs::remove_dir_all(d).unwrap();
}

/// Recordings, replays and network sessions keep their rules, a lockstep run that is neither does not have to.
#[test]
fn the_rules_stay_where_others_count_on_them() {
    let (mut c, d) = core("fixed", b"mine");
    c.campaign_rules = Some(CampaignRules { chosen: FIXED, ..Default::default() });
    let recording = |record: bool| {
        let file = |on: bool, name: &str| on.then(|| d.join(name));
        let cfg = Config {
            record: file(record, "r.rec"),
            hashes: file(!record, "r.hashes"),
            fps: 30.0,
            ..Default::default()
        };
        Some(Box::new(Lockstep::new(&cfg, vec![]).unwrap()))
    };
    let mut m = crate::testing::Idle::new(c);
    m.core.lockstep = recording(true);
    // Before the first step the rules of the recording are being settled.
    assert_eq!(m.core.set_rules(FIXED), Ok(()));
    crate::lockstep::before_step(&mut m);
    assert!(m.core.set_rules(ORIGINAL).is_err() && m.core.rules == FIXED);
    assert_eq!(m.core.set_rules(FIXED), Ok(()), "no change");
    assert_eq!(ahead(&m.core, None), None);
    m.core.lockstep = recording(false);
    crate::lockstep::before_step(&mut m);
    assert!(m.core.set_rules(ORIGINAL).is_ok() && m.core.rules == ORIGINAL && ahead(&m.core, None).is_some());
    m.core.lockstep = None;

    struct Session;
    impl rl_host::dplay::Network for Session {
        fn sessions(&self) -> Vec<rl_host::dplay::SessionInfo> {
            Vec::new()
        }
        fn players(&self) -> Vec<(u32, String, bool)> {
            vec![(1, "a".into(), true)]
        }
    }
    m.core.com.dplay = rl_host::dplay::Objects::new(Session);
    assert!(m.core.set_rules(FIXED).is_err() && m.core.rules == ORIGINAL);
    assert_eq!((ahead(&m.core, None), ahead(&m.core, Some(2))), (None, None));
    drop(m);
    std::fs::remove_dir_all(d).unwrap();
}
