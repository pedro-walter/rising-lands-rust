use super::construction::claim_site;
use super::test_world::*;

const AT: u16 = 0x1010;

/// (offset from the building's tile, class).
type Claims = &'static [(u16, u8)];

/// What the site of a building of `kind` claims at progress `p` (+0x84): the tiles set in the
/// class plane around it.
fn claims(kind: u8, p: u16) -> Vec<(u16, u8)> {
    let mut b = town();
    let mut ctx = b.ctx();
    house(&mut ctx, 1, HUMAN, kind, AT).set_field_84(&mut ctx, p);
    claim_site(&mut ctx, 1);
    (0..0x400u16).filter_map(|o| Some((o, class(&ctx, AT + o).0)).filter(|c| c.1 != 0)).collect()
}

/// The fixed tiles of `kind`, then for each step of the progress the further tiles claimed below
/// that limit (and none from the last limit on). Every limit is checked on both sides.
fn check(kind: u8, fixed: Claims, steps: &[(u16, Claims)]) {
    let want = |extra: Claims| {
        let mut v = [fixed, extra].concat();
        v.sort_unstable();
        v
    };
    let mut from = 0;
    for &(limit, extra) in steps {
        assert_eq!(claims(kind, from), want(extra), "kind {kind:#x} at {from:#x}");
        assert_eq!(claims(kind, limit - 1), want(extra), "kind {kind:#x} below {limit:#x}");
        from = limit;
    }
    assert_eq!(claims(kind, from), want(&[]), "kind {kind:#x} from {from:#x}");
}

#[test]
fn site_of_type_0() {
    check(0, &[(0, 0x3d), (1, 0x3b)], &[(0x82, &[(0x100, 0x40)]), (0xa0, &[(0x101, 0x41)])]);
}

#[test]
fn site_of_type_1() {
    check(
        1,
        &[(0x101, 0x3d), (0x102, 0x3b), (0x201, 0x3b), (0x202, 0x3c), (0x203, 0x3b)],
        &[
            (0x50, &[(0x200, 0x40)]),
            (0x6e, &[(0x303, 0x41)]),
            (0x8c, &[(0x302, 0x3f)]),
            (0xa0, &[(0x300, 0x3f), (0x301, 0x40)]),
        ],
    );
}

#[test]
fn sites_of_types_2_6_and_8() {
    // 0x203 is claimed twice; the first class stays.
    const FIXED: Claims = &[(0x201, 0x3c), (0x203, 0x3d), (0x302, 0x3c)];
    const THIRD: Claims = &[(0x300, 0x3f), (0x301, 0x40)];
    const LAST: Claims = &[(0x303, 0x41), (0x304, 0x40)];
    check(
        2,
        FIXED,
        &[(0x28, &[(0x104, 0x3f)]), (0x50, &[(0x202, 0x40), (0x305, 0x3f)]), (0x82, THIRD), (0xa0, LAST)],
    );
    // Type 6 claims its second row lower, where the class is already set.
    check(6, FIXED, &[(0x28, &[(0x104, 0x3f)]), (0x50, &[(0x305, 0x3f)]), (0x82, THIRD), (0xa0, LAST)]);
    check(
        8,
        FIXED,
        &[(0x32, &[(0x104, 0x3f)]), (0x78, &[(0x202, 0x40), (0x305, 0x3f)]), (0xaa, THIRD), (0xbe, LAST)],
    );
}

#[test]
fn site_of_type_3() {
    check(
        3,
        &[(0x101, 0x3d), (0x102, 0x3b), (0x103, 0x3b), (0x203, 0x3c)],
        &[(0x50, &[(0x104, 0x3f)]), (0x82, &[(0x100, 0x41)]), (0xb4, &[(0x200, 0x40), (0x202, 0x41)])],
    );
}

#[test]
fn site_of_type_4() {
    check(
        4,
        &[(0, 0x3b), (1, 0x3d)],
        &[(0x5a, &[(0x102, 0x3f)]), (0x82, &[(0x100, 0x40)]), (0xbe, &[(0x201, 0x41)])],
    );
}

#[test]
fn site_of_type_5_adds_up_its_early_steps() {
    check(
        5,
        &[(3, 0x3c), (0x102, 0x3d), (0x202, 0x3c), (0x300, 0x3f)],
        &[
            (0x32, &[(0x101, 0x3f), (0x200, 0x3f), (0x203, 0x40), (0x301, 0x40)]),
            (0x50, &[(0x101, 0x3f), (0x200, 0x3f), (0x301, 0x40)]),
            (0x6e, &[(0x200, 0x3f), (0x301, 0x40)]),
            (0x8c, &[(0x302, 0x41)]),
            (0xa0, &[(0x304, 0x40)]),
        ],
    );
}

#[test]
fn site_of_type_7() {
    // Its last step claims a tile already taken.
    check(
        7,
        &[(0x101, 0x3c), (0x102, 0x3c), (0x103, 0x3b), (0x200, 0x3d), (0x201, 0x3b)],
        &[(0x46, &[(0x203, 0x3f)]), (0x82, &[(0x202, 0x41)])],
    );
}

#[test]
fn sites_of_the_turrets() {
    for kind in [0xa, 0xb] {
        check(
            kind,
            &[(1, 0x3b)],
            &[(0x3c, &[(0x102, 0x3f)]), (0x78, &[(0x100, 0x40)]), (0xb4, &[(0x101, 0x3f)])],
        );
    }
}

#[test]
fn site_of_type_0xd() {
    check(
        0xd,
        &[(0x101, 0x3d), (0x102, 0x3c), (0x103, 0x3b)],
        &[(0x78, &[(0x201, 0x3f)]), (0x96, &[(0x202, 0x41)]), (0xb4, &[(0x200, 0x40)])],
    );
}

#[test]
fn site_of_type_0xe() {
    check(
        0xe,
        &[(0x101, 0x3c), (0x102, 0x3c), (0x103, 0x3b), (0x200, 0x3d), (0x201, 0x3b)],
        &[(0x5a, &[(0x203, 0x3f)]), (0x8c, &[(0x302, 0x41)]), (0xb4, &[(0x301, 0x41)])],
    );
}

#[test]
fn sites_of_types_0xf_and_0x14() {
    for kind in [0xf, 0x14] {
        check(
            kind,
            &[(0x101, 0x3c), (0x202, 0x3b)],
            &[(0x3c, &[(0x303, 0x3f)]), (0x78, &[(0x302, 0x41)]), (0xb4, &[(0x301, 0x40), (0x303, 0x40)])],
        );
    }
}

#[test]
fn site_of_type_0x10() {
    check(
        0x10,
        &[(0x101, 0x3c), (0x102, 0x3b), (0x200, 0x3c), (0x202, 0x3d)],
        &[
            (0x5a, &[(0x302, 0x3f)]),
            (0x78, &[(0x300, 0x40), (0x303, 0x41)]),
            (0xb4, &[(0x301, 0x41), (0x304, 0x40)]),
        ],
    );
}

#[test]
fn site_of_type_0x11() {
    // Nothing more below 0x3c; its last step claims a tile already taken.
    check(0x11, &[(1, 0x3b), (0x101, 0x3c)], &[(0x3c, &[]), (0x78, &[(0, 0x3f)])]);
}

#[test]
fn site_of_type_0x12() {
    check(
        0x12,
        &[(0x101, 0x3c), (0x202, 0x3b)],
        &[(0x3c, &[(0x103, 0x40)]), (0x78, &[(0x201, 0x40)]), (0xb4, &[(0x201, 0x40), (0x203, 0x41)])],
    );
}

#[test]
fn sites_of_types_0x13_and_0x15() {
    for kind in [0x13, 0x15] {
        check(
            kind,
            &[(0x100, 0x3b), (0x101, 0x3c)],
            &[(0x3c, &[(0x202, 0x3f)]), (0x78, &[(0x200, 0x40)]), (0xb4, &[(0x201, 0x41)])],
        );
    }
}

#[test]
fn walls_and_unknown_types_claim_nothing() {
    for kind in [9, 0xc, 0x16] {
        assert_eq!(claims(kind, 0), [], "kind {kind:#x}");
    }
}

#[test]
fn types_3_and_4_take_over_tiles_that_had_a_class() {
    let mut b = town();
    let mut ctx = b.ctx();
    for (id, kind, cleared, kept) in [(1, 3, 0x102, 0x100), (2, 4, 1, 0x101)] {
        house(&mut ctx, id, HUMAN, kind, AT).set_field_84(&mut ctx, 0x100);
        set_class(&mut ctx, AT + cleared, 7, 3);
        set_class(&mut ctx, AT + kept, 7, 3);
        claim_site(&mut ctx, id);
        assert_ne!(class(&ctx, AT + cleared).0, 7, "kind {kind}");
        assert_eq!(class(&ctx, AT + cleared).1, 0);
        assert_eq!(class(&ctx, AT + kept), (7, 3), "kind {kind}");
        set_class(&mut ctx, AT + kept, 0, 0);
    }
}

#[test]
fn a_step_of_type_3_or_4_clears_the_tile_it_claims() {
    for (kind, progress, at, class_after) in [
        (3, 0, 0x104, 0x3f),
        (3, 0x50, 0x100, 0x41),
        (3, 0x82, 0x200, 0x40),
        (3, 0x82, 0x202, 0x41),
        (4, 0, 0x102, 0x3f),
        (4, 0x5a, 0x100, 0x40),
        (4, 0x82, 0x201, 0x41),
    ] {
        let mut b = town();
        let mut ctx = b.ctx();
        house(&mut ctx, 1, HUMAN, kind, AT).set_field_84(&mut ctx, progress);
        set_class(&mut ctx, AT + at, 7, 3);
        claim_site(&mut ctx, 1);
        assert_eq!(class(&ctx, AT + at).0, class_after, "kind {kind} at {progress:#x}");
    }
}
