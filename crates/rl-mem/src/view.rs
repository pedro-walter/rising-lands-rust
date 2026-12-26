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

/// The memory past the end of an owned table, for the accessors of its handle. That place may belong to another
/// owned table, whose values are not in memory: what has such tables overrides both.
pub trait Beyond: Mem {
    fn rd_beyond(&self, addr: u32, out: &mut [u8]) {
        self.rd_bytes(addr, out);
    }
    fn wr_beyond(&mut self, addr: u32, data: &[u8]) {
        self.wr_bytes(addr, data);
    }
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

    impl Beyond for Rows {}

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

    crate::view! {
        /// Arrays in a table with a place: one has a place of its own, one is bytes of it.
        Lists @ 0x40_1000, owned ListsRecord, stride 0x10, count 2 {
            values: [u16; 4] @ 0x2,
            low: [u8; 3] @ 0x2,
            kinds: [u8; 2] @ 0xb,
        }
    }

    impl Table<ListsRecord> for (Vec<ListsRecord>, Flat) {
        fn record(&self, index: u32) -> &ListsRecord {
            &self.0[index as usize]
        }
        fn record_mut(&mut self, index: u32) -> &mut ListsRecord {
            &mut self.0[index as usize]
        }
    }

    impl Mem for (Vec<ListsRecord>, Flat) {
        fn rd_bytes(&self, addr: u32, out: &mut [u8]) {
            self.1.rd_bytes(addr, out);
        }
        fn wr_bytes(&mut self, addr: u32, data: &[u8]) {
            self.1.wr_bytes(addr, data);
        }
    }

    impl Beyond for (Vec<ListsRecord>, Flat) {}

    /// In the record while the element lies in it, behind that by its address.
    #[test]
    fn an_element_past_an_array_of_a_placed_table_is_what_follows_it() {
        let was: [u8; 0x10] = std::array::from_fn(|i| 0xf0 | i as u8);
        let mut t = (vec![ListsRecord::from_bytes(&was); 2], Flat::new());
        let r = Lists::at(1);
        assert_eq!((r.values(&t, 3), r.values(&t, 4), r.values(&t, 6)), (0xf9f8, 0xfbfa, 0xfffe));
        assert_eq!((r.low(&t, 2), r.low(&t, 3), r.kinds(&t, 4)), (0xf4, 0xf5, 0xff));
        // Index -1: in front of the array.
        assert_eq!((r.values(&t, u32::MAX), r.kinds(&t, u32::MAX)), (0xf1f0, 0xfa));
        r.set_values(&mut t, 5, 0x0d0c);
        r.set_low(&mut t, 4, 6);
        let want = [0xf0, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 6, 0xf7, 0xf8, 0xf9, 0xfa, 0xfb, 0x0c, 0x0d, 0xfe, 0xff];
        assert_eq!((t.0[0].to_bytes(), t.0[1].to_bytes()), (was, want));
        // Behind the record, and before the table.
        r.set_values(&mut t, 7, 0x1211);
        r.set_kinds(&mut t, 5, 0x10);
        r.set_low(&mut t, 0x20, 0x13);
        Lists::at(0).set_kinds(&mut t, 0u32.wrapping_sub(0xc), 0x14);
        assert_eq!((t.1.rd32(0x40_1020), t.1.rd8(0x40_1032), t.1.rd8(0x40_0fff)), (0x1210, 0x13, 0x14));
        assert_eq!((r.values(&t, 7), r.low(&t, 0x20)), (0x1210, 0x13));
        assert_eq!((t.0[0].to_bytes(), t.0[1].to_bytes()), (was, want));
    }

    crate::view! {
        /// A table in a block that left guest memory.
        Heap @ *0x40_2000, owned HeapRecord, stride 4, count 2 {
            kind: u8 @ 0x0,
            words: [i8; 2] @ 0x2,
        }
    }

    impl Table<HeapRecord> for (Vec<HeapRecord>, Flat) {
        fn record(&self, index: u32) -> &HeapRecord {
            &self.0[index as usize]
        }
        fn record_mut(&mut self, index: u32) -> &mut HeapRecord {
            &mut self.0[index as usize]
        }
    }

    impl Mem for (Vec<HeapRecord>, Flat) {
        fn rd_bytes(&self, addr: u32, out: &mut [u8]) {
            self.1.rd_bytes(addr, out);
        }
        fn wr_bytes(&mut self, addr: u32, data: &[u8]) {
            self.1.wr_bytes(addr, data);
        }
    }

    impl Beyond for (Vec<HeapRecord>, Flat) {}

    #[test]
    fn an_owned_record_past_the_end_of_a_block_is_found_by_the_pointer() {
        let records = [[1, 2, 3, 4], [5, 6, 7, 8]].map(|b| HeapRecord::from_bytes(&b)).to_vec();
        let mut t = (records, Flat::new());
        for block in [0x40_1000, 0x40_1800] {
            t.1.wr32(Heap::POINTER, block);
            t.1.wr32(block + 8, 0xfd0b_0a09);
            let (last, past) = (Heap::at(1), Heap::at(2));
            assert_eq!((last.words(&t, 1), past.kind(&t), past.words(&t, 1)), (8, 9, -3));
            past.set_kind(&mut t, 0x11);
            past.set_words(&mut t, 0, 0x22);
            assert_eq!((t.1.rd32(block + 4), t.1.rd32(block + 8)), (0, 0xfd22_0a11));
            // "Nobody", and the address wraps.
            t.1.wr8(block + 0x3_fffc, 7);
            assert_eq!((Heap::at(0xffff).kind(&t), Heap::at(0x4000_0002).kind(&t)), (7, 0x11));
        }
        assert_eq!(t.0[1].to_bytes(), [5, 6, 7, 8]);
        assert_eq!((Heap::POINTER, Heap::STRIDE, Heap::COUNT), (0x40_2000, 4, 2));
    }

    crate::view! {
        /// Fields that overlap, in any order.
        Mixed, owned MixedRecord, stride 0x10 {
            low: u8 @ 0x4,
            high: i8 @ 0x7,
            word: u32 @ 0x4,
            across: u32 @ 0x3,
            first: u16 @ 0x0,
            list: [u16; 3] @ 0x8,
            second: u16 @ 0xa,
            bytes: [i8; 4] @ 0xc,
        }
    }

    impl Table<MixedRecord> for [MixedRecord; 1] {
        fn record(&self, _: u32) -> &MixedRecord {
            &self[0]
        }
        fn record_mut(&mut self, _: u32) -> &mut MixedRecord {
            &mut self[0]
        }
    }

    #[test]
    fn overlapping_fields_are_the_same_bytes() {
        let was: [u8; 0x10] = std::array::from_fn(|i| 0xf0 | i as u8);
        let mut t = [MixedRecord::from_bytes(&was)];
        assert_eq!(t[0].to_bytes(), was);
        (0..0x10).for_each(|i| assert_eq!(t[0].byte(i), was[i]));
        // The longest has the place.
        let r = Mixed::at(0);
        assert_eq!((t[0].word, t[0].list), (0xf7f6_f5f4, [0xf9f8, 0xfbfa, 0xfdfc]));
        assert_eq!((r.low(&t), r.high(&t), r.across(&t), r.second(&t)), (0xf4, -9, 0xf6f5_f4f3, 0xfbfa));
        assert_eq!(std::array::from_fn(|i| r.bytes(&t, i as u32)), [-4, -3, -2, -1]);
        // Every accessor does with a record what the same field does with memory.
        let mut m = Flat::new();
        m.wr_bytes(0x40_1000, &was);
        macro_rules! both {
            ($($set:ident($($a:expr),*), $off:expr;)*) => {$(
                Mixed::at(0).$set(&mut t, $($a),*);
                let args = [$($a.to_le_bytes().to_vec()),*];
                m.wr_bytes(0x40_1000 + $off, args.last().expect("the value"));
                let mut b = [0; 0x10];
                m.rd_bytes(0x40_1000, &mut b);
                assert_eq!(t[0].to_bytes(), b, stringify!($set));
            )*};
        }
        both! {
            set_low(0x11u8), 4;
            set_across(0x2524_2322u32), 3;
            set_high(-0x33i8), 7;
            set_word(0x4746_4544u32), 4;
            set_first(0x5150u16), 0;
            set_list(1u32, 0x6b6au16), 0xa;
            set_second(0x7b7au16), 0xa;
            set_bytes(1u32, 0x0di8), 0xd;
            set_bytes(3u32, -1i8), 0xf;
        }
        for i in 0..0x10 {
            t[0].set_byte(i, i as u8);
        }
        assert_eq!(t[0].to_bytes(), std::array::from_fn(|i| i as u8));
    }

    #[test]
    #[should_panic(expected = "element 4 of bytes")]
    fn an_element_past_an_overlapping_array_panics() {
        Mixed::at(0).bytes(&[MixedRecord::from_bytes(&[0; 0x10])], 4);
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
