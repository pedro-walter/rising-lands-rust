//! Predicates on unit types (0-25). Each original takes the type in AL and answers in AL, so
//! the rest of EAX is kept, except in the ones that clear it first (`0x440c44`, `0x442394`,
//! `0x442434`: the answer is 1, else the input with AL cleared) and `0x442347` (AH and AL both
//! hold the answer). The class names are neutral: what the classes mean is *unverified*.

use crate::port::{Ctx, port};

/// The register of the predicates that test a range with a jump table: 1 for a type in
/// `lo..=hi`, otherwise the input with AL cleared.
fn range_reg(eax: u32, lo: u8, hi: u8) -> u32 {
    if (lo..=hi).contains(&(eax as u8)) { 1 } else { eax & !0xff }
}

/// Guest `0x440c44`: 1 for types 0xb-0x10, otherwise EAX with AL cleared.
#[port(0x440c44, abi = "eax=kind:u32 -> eax", check = 0x1f6c_33a4, clobbers = "eflags")]
pub fn class_0b_10(_ctx: &mut Ctx, kind: u32) -> u32 {
    range_reg(kind, 0xb, 0x10)
}

/// Guest `0x440e78`: whether the type is below 0x10 or above 0x18.
#[port(0x440e78, abi = "eax=kind:u8 -> al", check = 0x9dc1_4606, clobbers = "eflags")]
pub fn class_outside_10_18(_ctx: &mut Ctx, kind: u8) -> u8 {
    !(0x10..=0x18).contains(&kind) as u8
}

/// Guest `0x4422b0`: whether the type is 0-10 or 0x19.
#[port(0x4422b0, abi = "eax=kind:u8 -> al", check = 0x284e_3fd0, clobbers = "eflags")]
pub fn class_low_or_19(_ctx: &mut Ctx, kind: u8) -> u8 {
    (kind <= 10 || kind == 0x19) as u8
}

/// Guest `0x4422cf`: whether the type is 0x10 or 0x11.
#[port(0x4422cf, abi = "eax=kind:u8 -> al", check = 0x0d19_47e5, clobbers = "eflags")]
pub fn class_10_11(_ctx: &mut Ctx, kind: u8) -> u8 {
    matches!(kind, 0x10 | 0x11) as u8
}

/// Guest `0x4422dd`: whether the type is 0x14-0x18.
#[port(0x4422dd, abi = "eax=kind:u8 -> al", check = 0xd993_7e62, clobbers = "eflags")]
pub fn class_14_18(_ctx: &mut Ctx, kind: u8) -> u8 {
    (0x14..=0x18).contains(&kind) as u8
}

/// Guest `0x4422eb`: whether the type is 0xe or 0x10.
#[port(0x4422eb, abi = "eax=kind:u8 -> al", check = 0x803a_9c54, clobbers = "eflags")]
pub fn class_0e_10(_ctx: &mut Ctx, kind: u8) -> u8 {
    matches!(kind, 0xe | 0x10) as u8
}

/// Guest `0x4422fc`: whether the type is not 0x10 or 0x11.
#[port(0x4422fc, abi = "eax=kind:u8 -> al", check = 0x0c19_4652, clobbers = "eflags")]
pub fn class_not_10_11(_ctx: &mut Ctx, kind: u8) -> u8 {
    !matches!(kind, 0x10 | 0x11) as u8
}

/// Guest `0x44230c`: whether the type is 0-3, 8, 0xb, 0xc, 0xf, 0x10 or 0x12-0x19.
#[port(0x44230c, abi = "eax=kind:u8 -> al", check = 0x5040_7351, clobbers = "eflags")]
pub fn class_a(_ctx: &mut Ctx, kind: u8) -> u8 {
    matches!(kind, 0..=3 | 8 | 0xb | 0xc | 0xf | 0x10 | 0x12..=0x19) as u8
}

/// Guest `0x442347`: whether the type is not 3, 0xb-0x11 or 0x19. The answer is in both AH and
/// AL; the upper half of EAX is kept.
#[port(0x442347, abi = "eax=kind:u32 -> eax", check = 0x7ddd_7c1a, clobbers = "eflags")]
pub fn class_b(_ctx: &mut Ctx, kind: u32) -> u32 {
    let v = !matches!(kind as u8, 3 | 0xb..=0x11 | 0x19) as u32;
    (kind & 0xffff_0000) | v << 8 | v
}

/// Guest `0x442394`: 1 for types 0xb-0xf, otherwise EAX with AL cleared.
#[port(0x442394, abi = "eax=kind:u32 -> eax", check = 0x3988_3693, clobbers = "eflags")]
pub fn class_0b_0f(_ctx: &mut Ctx, kind: u32) -> u32 {
    range_reg(kind, 0xb, 0xf)
}

/// Guest `0x4423b0`: whether the type is not 3 and not 0xb-0x11.
#[port(0x4423b0, abi = "eax=kind:u8 -> al", check = 0x90ce_56b2, clobbers = "eflags")]
pub fn class_not_3_0b_11(_ctx: &mut Ctx, kind: u8) -> u8 {
    !matches!(kind, 3 | 0xb..=0x11) as u8
}

/// Guest `0x4423d5`: whether the type is 0-2, 4-0xa, 0x12, 0x13, 0x16 or at least 0x1a.
#[port(0x4423d5, abi = "eax=kind:u8 -> al", check = 0x236a_5a40, clobbers = "eflags")]
pub fn class_c(_ctx: &mut Ctx, kind: u8) -> u8 {
    matches!(kind, 0..=2 | 4..=0xa | 0x12 | 0x13 | 0x16 | 0x1a..=0xff) as u8
}

/// Guest `0x442409`: whether the type is 0xc or 0xf.
#[port(0x442409, abi = "eax=kind:u8 -> al", check = 0x1bbe_fd0b, clobbers = "eflags")]
pub fn class_0c_0f(_ctx: &mut Ctx, kind: u8) -> u8 {
    matches!(kind, 0xc | 0xf) as u8
}

/// Guest `0x442434`: 1 for types 0xb-0x11, otherwise EAX with AL cleared.
#[port(0x442434, abi = "eax=kind:u32 -> eax", check = 0xa0f3_8e31, clobbers = "eflags")]
pub fn class_0b_11(_ctx: &mut Ctx, kind: u32) -> u32 {
    range_reg(kind, 0xb, 0x11)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;

    fn on(f: fn(&mut Ctx, u8) -> u8, c: &mut Ctx) -> Vec<u8> {
        (0..=255u8).filter(|k| f(c, *k) != 0).collect()
    }

    #[test]
    fn tables_match_the_branches() {
        let mut b = FlatBackend::default();
        let c = &mut b.ctx();
        assert_eq!(
            on(class_a, c),
            [0, 1, 2, 3, 8, 0xb, 0xc, 0xf, 0x10, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19]
        );
        assert_eq!(on(class_0c_0f, c), [0xc, 0xf]);
        assert_eq!(on(class_0e_10, c), [0xe, 0x10]);
        assert_eq!(on(class_10_11, c), [0x10, 0x11]);
        assert_eq!(on(class_14_18, c).len(), 5);
        assert_eq!(on(class_not_10_11, c).len(), 254);
        let v = on(class_c, c);
        assert!(v.starts_with(&[0, 1, 2, 4, 5]) && !v.contains(&0x14) && v.contains(&0x16));
        assert_eq!(on(class_not_3_0b_11, c).len(), 256 - 8);
        assert_eq!(on(class_outside_10_18, c).len(), 256 - 9);
        assert_eq!(on(class_low_or_19, c).len(), 12);
    }

    #[test]
    fn register_forms_keep_the_other_bits() {
        assert_eq!(range_reg(0x1234_560c, 0xb, 0xf), 1);
        assert_eq!(range_reg(0x1234_5610, 0xb, 0xf), 0x1234_5600);
        let mut b = FlatBackend::default();
        let c = &mut b.ctx();
        assert_eq!(class_b(c, 0xabcd_0003), 0xabcd_0000);
        assert_eq!(class_b(c, 0xabcd_0004), 0xabcd_0101);
        assert_eq!(class_0b_10(c, 0x10), 1);
        assert_eq!(class_0b_0f(c, 0x110), 0x100);
        assert_eq!(class_0b_11(c, 0x11), 1);
    }
}
