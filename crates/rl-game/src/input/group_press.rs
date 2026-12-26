//! The double press of a control group's digit (P6-42, a host feature): the second press moves
//! the view to the group, as Shift + digit does. What it remembers is host state, not guest
//! memory: a backend keeps a [`GroupPress`] and answers [`crate::port::Backend::group_key`], only
//! while a player plays.

/// How many game loop passes (`TICK_COUNTER`, 30 a second at normal speed) may lie between the
/// two presses: half a second, the usual double-click time.
pub const DOUBLE_PRESS_TICKS: u32 = 15;

/// What the game tells its backend about the digit keys 1 to 9.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupKey {
    /// The window got a key press, or a repeat of a held key.
    Down(u8),
    /// The window got the key's release.
    Up(u8),
    /// The game screen acts on the digit (without Ctrl or Shift) in loop pass `tick`.
    Plain { digit: u8, tick: u32 },
    /// The game screen acts on a digit with Ctrl or Shift: not part of a double press.
    Modified,
}

/// The presses seen so far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GroupPress {
    /// Bit `d`: digit `d` is down.
    held: u16,
    /// Bit `d`: digit `d` went down and was not acted on yet. A held key's repeats do not set it.
    fresh: u16,
    /// The last single press: its digit and loop pass.
    last: Option<(u8, u32)>,
}

impl GroupPress {
    /// All of it as numbers, for a recording of the game (P6-46).
    pub fn to_words(self) -> [u32; 5] {
        let (digit, tick) = self.last.unwrap_or_default();
        [self.held.into(), self.fresh.into(), self.last.is_some().into(), digit.into(), tick]
    }

    pub fn from_words([held, fresh, pressed, digit, tick]: [u32; 5]) -> GroupPress {
        let last = (pressed != 0).then_some((digit as u8, tick));
        GroupPress { held: held as u16, fresh: fresh as u16, last }
    }

    /// Takes `key`; true when it is the second press of a double press.
    pub fn key(&mut self, key: GroupKey) -> bool {
        let bit = |d: u8| 1u16 << (d & 0xf);
        match key {
            GroupKey::Down(d) => {
                if self.held & bit(d) == 0 {
                    self.fresh |= bit(d);
                }
                self.held |= bit(d);
            }
            GroupKey::Up(d) => self.held &= !bit(d),
            GroupKey::Modified => {
                self.fresh = 0;
                self.last = None;
            }
            GroupKey::Plain { digit, tick } => {
                if self.fresh & bit(digit) == 0 {
                    return false;
                }
                self.fresh &= !bit(digit);
                let double = self.last.is_some_and(|(d, t)| d == digit && tick.wrapping_sub(t) <= DOUBLE_PRESS_TICKS);
                // A third press starts over.
                self.last = (!double).then_some((digit, tick));
                return double;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A press of `digit` at `tick`, released again.
    fn tap(g: &mut GroupPress, digit: u8, tick: u32) -> bool {
        g.key(GroupKey::Down(digit));
        let double = g.key(GroupKey::Plain { digit, tick });
        g.key(GroupKey::Up(digit));
        double
    }

    #[test]
    fn two_quick_presses_of_one_digit_are_a_double_press() {
        let mut g = GroupPress::default();
        assert!(!tap(&mut g, 3, 100));
        assert!(tap(&mut g, 3, 100 + DOUBLE_PRESS_TICKS));
        // The third starts over, the fourth completes the next pair.
        assert!(!tap(&mut g, 3, 116));
        assert!(tap(&mut g, 3, 117));
        // Too slow.
        assert!(!tap(&mut g, 4, 200));
        assert!(!tap(&mut g, 4, 201 + DOUBLE_PRESS_TICKS));
        // Two different digits, then the second one again.
        assert!(!tap(&mut g, 1, 300));
        assert!(!tap(&mut g, 2, 302));
        assert!(tap(&mut g, 2, 304));
        // The counter wraps.
        assert!(!tap(&mut g, 5, u32::MAX - 1));
        assert!(tap(&mut g, 5, 3));
    }

    #[test]
    fn the_repeats_of_a_held_key_are_one_press() {
        let mut g = GroupPress::default();
        for tick in 0..40 {
            g.key(GroupKey::Down(7));
            assert!(!g.key(GroupKey::Plain { digit: 7, tick }), "tick {tick}");
        }
        g.key(GroupKey::Up(7));
        // Released and pressed again long after the only press that counted.
        assert!(!tap(&mut g, 7, 40));
        assert!(tap(&mut g, 7, 45));
    }

    #[test]
    fn a_press_with_a_modifier_is_no_half_of_a_double_press() {
        let mut g = GroupPress::default();
        assert!(!tap(&mut g, 2, 10));
        g.key(GroupKey::Down(2));
        assert!(!g.key(GroupKey::Modified));
        g.key(GroupKey::Up(2));
        assert!(!tap(&mut g, 2, 12));
    }
}
