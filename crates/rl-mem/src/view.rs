//! Typed access to guest memory: [`Scalar`], [`Global`] and [`Array`]. Records: [`crate::view!`].

use crate::Mem;

/// A named field of a [`crate::view!`] record: its offset and size in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordField {
    pub name: &'static str,
    pub off: u32,
    pub size: u32,
}

/// What has the records of an owned [`crate::view!`], for the accessors of its handle.
pub trait Table<R> {
    fn record(&self, index: u32) -> &R;
    fn record_mut(&mut self, index: u32) -> &mut R;
}

/// A value stored little-endian in guest memory.
pub trait Scalar: Copy {
    const SIZE: u32;
    fn read<M: Mem + ?Sized>(m: &M, addr: u32) -> Self;
    fn write<M: Mem + ?Sized>(self, m: &mut M, addr: u32);
}

macro_rules! scalar {
    ($($t:ty),*) => {$(
        impl Scalar for $t {
            const SIZE: u32 = size_of::<$t>() as u32;
            fn read<M: Mem + ?Sized>(m: &M, addr: u32) -> Self {
                let mut b = [0; size_of::<$t>()];
                m.rd_bytes(addr, &mut b);
                <$t>::from_le_bytes(b)
            }
            fn write<M: Mem + ?Sized>(self, m: &mut M, addr: u32) {
                m.wr_bytes(addr, &self.to_le_bytes());
            }
        }
    )*};
}
scalar!(u8, i8, u16, i16, u32, i32, f32, f64);

/// A global variable of type `T` at a fixed guest address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Global<T> {
    pub addr: u32,
    _t: std::marker::PhantomData<T>,
}

impl<T: Scalar> Global<T> {
    pub const fn new(addr: u32) -> Global<T> {
        Global { addr, _t: std::marker::PhantomData }
    }

    pub fn get<M: Mem + ?Sized>(self, m: &M) -> T {
        T::read(m, self.addr)
    }

    pub fn set<M: Mem + ?Sized>(self, m: &mut M, v: T) {
        v.write(m, self.addr)
    }
}

/// `len` values of type `T` from `addr` on. Indices are not checked, as in the original:
/// [`Array::get`] past `len` reads whatever follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Array<T> {
    pub addr: u32,
    pub len: u32,
    _t: std::marker::PhantomData<T>,
}

impl<T: Scalar> Array<T> {
    pub const fn new(addr: u32, len: u32) -> Array<T> {
        Array { addr, len, _t: std::marker::PhantomData }
    }

    /// Address of element `i`.
    pub const fn at(self, i: u32) -> u32 {
        self.addr.wrapping_add(i.wrapping_mul(T::SIZE))
    }

    pub fn get<M: Mem + ?Sized>(self, m: &M, i: u32) -> T {
        T::read(m, self.at(i))
    }

    pub fn set<M: Mem + ?Sized>(self, m: &mut M, i: u32, v: T) {
        v.write(m, self.at(i))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Flat;

    crate::view! {
        /// A test table.
        pub Rec @ 0x40_1000, stride 0x20, count 4 {
            /// The kind.
            kind: u8 @ 0x0,
            delta: i8 @ 0x1,
            tile: u16 @ 0x2,
            small: i16 @ 0x4,
            word: u32 @ 0x8,
            signed: i32 @ 0xc,
            progress: f64 @ 0x10,
            words: [i16; 3] @ 0x18,
        }
    }

    crate::view! {
        Loose, stride 6 {
            a: u16 @ 0,
        }
    }

    crate::view! {
        /// A record that left guest memory.
        pub Own, owned OwnRecord, stride 0x10 {
            /// The kind.
            kind: u8 @ 0x1,
            tile: u16 @ 0x2,
            words: [i16; 2] @ 0x6,
            last: i32 @ 0xa,
        }
    }

    impl Table<OwnRecord> for Vec<OwnRecord> {
        fn record(&self, index: u32) -> &OwnRecord {
            &self[index as usize]
        }
        fn record_mut(&mut self, index: u32) -> &mut OwnRecord {
            &mut self[index as usize]
        }
    }

    #[test]
    fn an_owned_record_has_every_byte() {
        let was: [u8; 0x10] = std::array::from_fn(|i| 0xf0 | i as u8);
        let mut t = vec![OwnRecord::from_bytes(&[0; 0x10]), OwnRecord::from_bytes(&was)];
        assert_eq!((t[0].to_bytes(), t[1].to_bytes()), ([0; 0x10], was));
        let r = Own::at(1);
        assert_eq!((r.kind(&t), r.tile(&t), r.words(&t, 0), r.words(&t, 1)), (0xf1, 0xf3f2, -0x80a, -0x608));
        assert_eq!(r.last(&t), i32::from_le_bytes([0xfa, 0xfb, 0xfc, 0xfd]));
        // Each named byte changes in its place, the unnamed ones stay.
        r.set_kind(&mut t, 1);
        r.set_tile(&mut t, 0x0302);
        r.set_words(&mut t, 0, 0x0706);
        r.set_words(&mut t, 1, 0x0908);
        r.set_last(&mut t, 0x0d0c_0b0a);
        assert_eq!(t[1].to_bytes(), [0xf0, 1, 2, 3, 0xf4, 0xf5, 6, 7, 8, 9, 0xa, 0xb, 0xc, 0xd, 0xfe, 0xff]);
        assert_eq!(t[0].to_bytes(), [0; 0x10], "the record before");
        let fields: Vec<_> = Own::FIELDS.iter().map(|f| (f.name, f.off, f.size)).collect();
        assert_eq!(fields, [("kind", 1, 1), ("tile", 2, 2), ("words", 6, 4), ("last", 0xa, 4)]);
        assert_eq!(Own::STRIDE, 0x10);
    }

    crate::view! {
        /// A table at a fixed address that left guest memory.
        Row @ 0x40_1000, owned RowRecord, stride 4, count 2 {
            kind: u8 @ 0x0,
            words: [i8; 2] @ 0x2,
        }
    }

    /// Two owned rows, and the memory with what follows them.
    struct Rows([RowRecord; 2], Flat);

    impl Table<RowRecord> for Rows {
        fn record(&self, index: u32) -> &RowRecord {
            &self.0[index as usize]
        }
        fn record_mut(&mut self, index: u32) -> &mut RowRecord {
            &mut self.0[index as usize]
        }
    }

    impl Mem for Rows {
        fn rd_bytes(&self, addr: u32, out: &mut [u8]) {
            self.1.rd_bytes(addr, out);
        }
        fn wr_bytes(&mut self, addr: u32, data: &[u8]) {
            self.1.wr_bytes(addr, data);
        }
    }

    #[test]
    fn an_owned_row_past_the_end_is_in_memory() {
        let mut t = Rows([[1, 2, 3, 4], [5, 6, 7, 8]].map(|b| RowRecord::from_bytes(&b)), Flat::new());
        t.wr32(0x40_1008, 0xfd0b_0a09);
        let (last, past) = (Row::at(1), Row::at(2));
        assert_eq!((last.kind(&t), last.words(&t, 1), past.kind(&t), past.words(&t, 1)), (5, 8, 9, -3));
        for r in [last, past] {
            r.set_kind(&mut t, 0x11);
            r.set_words(&mut t, 0, 0x22);
        }
        assert_eq!(t.0.each_ref().map(|r| r.to_bytes()), [[1, 2, 3, 4], [0x11, 6, 0x22, 8]]);
        assert_eq!((t.1.rd32(0x40_1004), t.1.rd32(0x40_1008)), (0, 0xfd22_0a11));
        assert_eq!((Row::BASE, Row::STRIDE, Row::COUNT), (0x40_1000, 4, 2));
        // The address wraps, as in the original.
        assert_eq!(Row::at(0x4000_0002).kind(&t), 0x11);
    }

    #[test]
    fn view_accessors_round_trip() {
        let mut m = Flat::new();
        let r = Rec::at(2);
        assert_eq!(r.addr, 0x40_1040);
        let names: Vec<_> = Rec::FIELDS.iter().map(|f| (f.name, f.off, f.size)).collect();
        assert_eq!((names[2], names[6], names[7]), (("tile", 2, 2), ("progress", 0x10, 8), ("words", 0x18, 6)));
        assert_eq!((Rec::BASE, Rec::STRIDE, Rec::COUNT, Rec::WORDS_LEN), (0x40_1000, 0x20, 4, 3));
        r.set_kind(&mut m, 0xfe);
        r.set_delta(&mut m, -3);
        r.set_tile(&mut m, 0x1234);
        r.set_small(&mut m, -2);
        r.set_word(&mut m, 0xdead_beef);
        r.set_signed(&mut m, -100_000);
        r.set_progress(&mut m, 1.0 / 3.0);
        r.set_words(&mut m, 0, 7);
        r.set_words(&mut m, 2, -7);
        assert_eq!((r.kind(&m), r.delta(&m), r.tile(&m), r.small(&m)), (0xfe, -3, 0x1234, -2));
        assert_eq!((r.word(&m), r.signed(&m), r.progress(&m)), (0xdead_beef, -100_000, 1.0 / 3.0));
        assert_eq!((r.words(&m, 0), r.words(&m, 1), r.words(&m, 2)), (7, 0, -7));
        // Raw layout: the bytes are where the offsets say.
        assert_eq!(m.rd8(0x40_1041), 0xfd);
        assert_eq!(m.rd16(0x40_1042), 0x1234);
        assert_eq!(m.rd32(0x40_1048), 0xdead_beef);
        assert_eq!(m.rd16(0x40_105c), (-7i16) as u16);
        assert_eq!((r.tile_addr(), r.words_addr(1)), (0x40_1042, 0x40_101a + 0x40));
        // Neighbours, and an unchecked index past the array (reads the next record).
        assert_eq!(r.offset(-1), Rec::at(1));
        assert_eq!(Rec::from_addr(0x40_1040), r);
        Rec::at(3).set_kind(&mut m, 9);
        assert_eq!(r.words(&m, 4), 9);
        // No base: only from_addr.
        let l = Loose::from_addr(0x40_2000).offset(2);
        l.set_a(&mut m, 5);
        assert_eq!((l.addr, m.rd16(0x40_200c), Loose::STRIDE), (0x40_200c, 5, 6));
    }

    #[test]
    fn views_follow_the_out_of_range_policy() {
        let mut m = Flat::new();
        // Building-table style: index 0xffff runs past the image window.
        let r = Rec::at(0xffff_ff00);
        r.set_word(&mut m, 1);
        assert_eq!(r.word(&m), 0);
    }

    #[test]
    fn globals_and_arrays() {
        let mut m = Flat::new();
        const G: Global<i16> = Global::new(0x40_0010);
        G.set(&mut m, -5);
        assert_eq!((G.get(&m), m.rd16(0x40_0010)), (-5, 0xfffb));
        const A: Array<u16> = Array::new(0x40_0020, 3);
        A.set(&mut m, 2, 0xabcd);
        assert_eq!((A.at(2), A.get(&m, 2), A.get(&m, 0), A.len), (0x40_0024, 0xabcd, 0, 3));
        let f: Global<f32> = Global::new(0x40_0030);
        f.set(&mut m, 1.5);
        assert_eq!(f.get(&m), 1.5);
        let b: Global<i8> = Global::new(0x40_0032);
        assert_eq!(b.get(&m), 0xc0u8 as i8, "high byte of 1.5f32");
        assert_eq!((u8::SIZE, i16::SIZE, u32::SIZE, f64::SIZE), (1, 2, 4, 8));
    }
}
