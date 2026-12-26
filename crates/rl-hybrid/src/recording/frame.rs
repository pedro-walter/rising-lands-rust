//! One frame of a recording: what the player did and what the host answered.

use super::bytes::{In, Out};
use crate::lockstep::{FrameHash, Kind};
use rl_host::tape::{Answer, Source};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    /// By how many ms the clock moved at its end.
    pub clock: u32,
    /// The input, each before this step of the frame.
    pub events: Vec<(u32, Kind)>,
    pub files: Vec<(u32, Answer)>,
    pub sounds: Vec<(u32, u32)>,
    /// The hashes at its end, now and then.
    pub check: Option<FrameHash>,
}

impl Frame {
    pub fn write(&self, o: &mut Out) {
        let parts = u8::from(!self.events.is_empty())
            | u8::from(!self.files.is_empty()) << 1
            | u8::from(!self.sounds.is_empty()) << 2
            | u8::from(self.check.is_some()) << 3;
        o.num(parts);
        o.num(self.clock);
        if parts & 1 != 0 {
            o.list(self.events.iter(), |o, (step, k)| {
                o.num(*step);
                event(o, k);
            });
        }
        if parts & 2 != 0 {
            o.list(self.files.iter(), |o, (after, a)| {
                o.num(*after);
                answer(o, a);
            });
        }
        if parts & 4 != 0 {
            o.list(self.sounds.iter(), |o, (after, status)| {
                o.num(*after);
                o.num(*status);
            });
        }
        if let Some(h) = self.check {
            o.hash(h.state);
            o.hash(h.screen);
        }
    }

    pub fn read(i: &mut In) -> Option<Frame> {
        let parts: u8 = i.num()?;
        let mut f = Frame { clock: i.num()?, ..Frame::default() };
        if parts & 1 != 0 {
            f.events = i.list(|i| Some((i.num()?, event_in(i)?)))?;
        }
        if parts & 2 != 0 {
            f.files = i.list(|i| Some((i.num()?, answer_in(i)?)))?;
        }
        if parts & 4 != 0 {
            f.sounds = i.list(|i| Some((i.num()?, i.num()?)))?;
        }
        if parts & 8 != 0 {
            f.check = Some(FrameHash { state: i.hash()?, screen: i.hash()? });
        }
        Some(f)
    }
}

fn event(o: &mut Out, k: &Kind) {
    match k {
        Kind::Msg(h, m, w, l) => {
            o.num(0u8);
            [*h, *m, *w, *l].into_iter().for_each(|v| o.num(v));
        }
        Kind::Key(vk, down) => {
            o.num(1u8);
            o.num(*vk);
            o.num(*down);
        }
        Kind::Cursor(x, y) => {
            o.num(2u8);
            o.signed(*x);
            o.signed(*y);
        }
        Kind::Speed(s) => {
            o.num(3u8);
            o.hash(s.to_bits());
        }
        Kind::BlockEdges(b) => {
            o.num(4u8);
            o.num(*b);
        }
        Kind::Cmd(c) => {
            o.num(5u8);
            o.bytes(c.as_bytes());
        }
    }
}

fn event_in(i: &mut In) -> Option<Kind> {
    Some(match i.u64()? {
        0 => Kind::Msg(i.num()?, i.num()?, i.num()?, i.num()?),
        1 => Kind::Key(i.num()?, i.flag()?),
        2 => Kind::Cursor(i.signed()?, i.signed()?),
        3 => Kind::Speed(f64::from_bits(i.hash()?)),
        4 => Kind::BlockEdges(i.flag()?),
        5 => Kind::Cmd(i.string()?),
        _ => return None,
    })
}

fn answer(o: &mut Out, a: &Answer) {
    match a {
        Answer::Opened(s) => {
            o.num(0u8);
            o.num(*s as u8);
        }
        Answer::Number(n) => {
            o.num(1u8);
            o.num(*n);
        }
        Answer::Flag(b) => {
            o.num(2u8);
            o.num(*b);
        }
        Answer::Reply(n, b) => {
            o.num(3u8);
            o.num(*n);
            o.bytes(b);
        }
    }
}

fn answer_in(i: &mut In) -> Option<Answer> {
    Some(match i.u64()? {
        0 => Answer::Opened(*[Source::Game, Source::Player, Source::Nowhere].get(i.num::<usize>()?)?),
        1 => Answer::Number(i.num()?),
        2 => Answer::Flag(i.flag()?),
        3 => Answer::Reply(i.num()?, i.bytes()?.to_vec()),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_comes_back_as_it_was() {
        let events = [
            Kind::Msg(0x1000, 0x200, 0, 0x0257_031f),
            Kind::Key(27, true),
            Kind::Cursor(-3, 599),
            Kind::Speed(1.5),
            Kind::BlockEdges(true),
            Kind::Cmd("res all 5".into()),
        ];
        let files = [
            Answer::Opened(Source::Player),
            Answer::Opened(Source::Nowhere),
            Answer::Number(u32::MAX),
            Answer::Flag(true),
            Answer::Reply(1, vec![0, 255, 7]),
        ];
        let numbered = |n: usize| (0..n as u32).map(|i| i * 200);
        let full = Frame {
            clock: 300,
            events: numbered(6).zip(events).collect(),
            files: numbered(5).zip(files).collect(),
            sounds: vec![(3, 0), (0, 5)],
            check: Some(FrameHash { state: u64::MAX, screen: 1 }),
        };
        let idle = Frame { clock: 33, ..Frame::default() };
        let mut o = Out::default();
        full.write(&mut o);
        let n = o.0.len();
        idle.write(&mut o);
        assert_eq!(o.0.len() - n, 2, "a frame with nothing in it takes two bytes");
        let mut i = In(&o.0);
        assert_eq!((Frame::read(&mut i), Frame::read(&mut i)), (Some(full), Some(idle)));
        assert!(i.0.is_empty());
        for cut in 0..n {
            assert_eq!(Frame::read(&mut In(&o.0[..cut])), None, "{cut}");
        }
    }
}
