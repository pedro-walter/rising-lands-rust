//! The calls made up for each function: values at random, with those that matter to it (the
//! limits of its branches, special numbers, ties of rounding) much more often than chance.

use rl_game::port::{F80, Fpu, Regs};
use rl_hybrid::synthetic::{Answer, Call, SCRATCH, SCRATCH_SIZE, Value};

/// The functions with a generator.
#[rustfmt::skip]
pub const ADDRESSES: &[u32] = &[
    // scanf
    0x48dc7e, 0x48dcbd, 0x48dd52, 0x48de75, 0x48ded3, 0x48df16, 0x48e010,
    // errno
    0x48e783, 0x48e796,
    // printf and its helpers
    0x48f483, 0x48f4a6, 0x48f504, 0x48f5f9, 0x48fae9, 0x49131a, 0x491364, 0x49137f,
    // streams, console, heap
    0x48eee8, 0x48fcba, 0x4905a6, 0x4912d3, 0x491b31, 0x491b8f, 0x491c45, 0x491c71, 0x491cda,
    0x491ce5, 0x491e18, 0x491f23, 0x491f99, 0x493718, 0x4936f9,
    // numbers to text and back
    0x490208, 0x490254, 0x490338, 0x490397, 0x491549, 0x4915ec, 0x49164f, 0x4916c0, 0x49190f,
    0x492525, 0x492663, 0x4926a4, 0x4927c1, 0x492a2e, 0x492a79, 0x493314, 0x49334e, 0x4933b9,
    0x493423, 0x4934da,
    // mathematics
    0x491494, 0x492240, 0x4925ba, 0x4925ff, 0x492627, 0x492b24, 0x492c3b, 0x4930d7, 0x49315c,
    0x4932fa,
    // errors of mathematics
    0x4914c8, 0x492440, 0x49244a, 0x493246, 0x49328e, 0x4932bd, 0x4936f4, 0x4937a5,
];

/// Segment selector of the flat data segment.
const DS: u32 = 0x10;
/// Bit 0: divide, and take arctangents, in software.
const FPU_FLAWS: u32 = 0x0049_946c;
/// Pointer to the routine that may handle an error of mathematics.
const MATHERR: u32 = 0x0049_94f4;
/// The standard error stream, as the start-up leaves it.
const STDERR: u32 = 0x0049_9114 + 2 * 0x1a;

/// The call number `i` of the function at `addr` for `seed`, if there is a generator for it. `cw`:
/// the x87 control word the game runs with.
pub fn generate(addr: u32, seed: u64, i: u64, cw: u16) -> Option<Call> {
    // Each call has a sequence of its own, so that it can be made alone.
    let mut g = Gen { state: seed, call: Call::default(), free: SCRATCH + 0x1000, cw };
    for x in [addr.into(), i] {
        g.state = g.next() ^ x;
    }
    let mut r = || g.next() as u32;
    let regs = Regs { eax: r(), ebx: r(), ecx: r(), edx: r(), esi: r(), edi: r(), ebp: r(), esp: 0, eflags: 0 };
    g.call.regs = regs;
    let depth = g.below(3);
    g.fpu(&[], depth);
    g.function(addr)?;
    Some(g.call)
}

struct Gen {
    state: u64,
    call: Call,
    /// Where the next block of [`Gen::block`] goes.
    free: u32,
    /// The control word the game runs with.
    cw: u16,
}

impl Gen {
    /// SplitMix64.
    fn next(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn u32(&mut self) -> u32 {
        self.next() as u32
    }

    fn below(&mut self, n: u32) -> u32 {
        (((self.next() >> 32) * u64::from(n)) >> 32) as u32
    }

    /// From `lo` to `hi`, both included.
    fn int(&mut self, lo: i32, hi: i32) -> i32 {
        lo + self.below((hi - lo + 1) as u32) as i32
    }

    /// True once in `n`.
    fn one_in(&mut self, n: u32) -> bool {
        self.below(n) == 0
    }

    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len() as u32) as usize]
    }

    // ---- memory ----

    /// Puts `bytes` at `addr`.
    fn put(&mut self, addr: u32, bytes: &[u8]) {
        self.call.memory.push((addr, bytes.to_vec()));
    }

    fn put32(&mut self, addr: u32, v: u32) {
        self.put(addr, &v.to_le_bytes());
    }

    /// `n` bytes of scratch memory, random, with room around them.
    fn block(&mut self, n: u32) -> u32 {
        let at = self.free + 0x40 + self.below(4);
        self.free = at + n + 0x40;
        assert!(self.free < SCRATCH + SCRATCH_SIZE, "scratch memory exhausted");
        let junk: Vec<u8> = (0..n + 0x40).map(|_| self.next() as u8).collect();
        self.put(at - 0x20, &junk);
        at
    }

    fn block_of(&mut self, bytes: &[u8]) -> u32 {
        let at = self.block(bytes.len() as u32);
        self.put(at, bytes);
        at
    }

    /// A NUL-terminated string.
    fn string(&mut self, s: &str) -> u32 {
        let mut b = s.as_bytes().to_vec();
        b.push(0);
        self.block_of(&b)
    }

    /// A string of up to `max` characters of `of`.
    fn text(&mut self, of: &str, max: u32) -> String {
        let of: Vec<char> = of.chars().collect();
        (0..self.below(max + 1)).map(|_| self.pick(&of)).collect()
    }

    // ---- numbers ----

    fn f64(&mut self) -> f64 {
        const SPECIAL: [u64; 24] = [
            0,
            1 << 63,
            0x7ff0 << 48,
            0xfff0 << 48,
            0x7ff8 << 48,
            0xfff8 << 48,
            0x7ff8_1234_5678_9abc,
            0x7ff0_0000_0000_0001,
            0xfff4_0000_0000_0000,
            0x7ff0_0001_0000_0000,
            1,
            0x8000_0000_0000_0001,
            0x000f_ffff_ffff_ffff,
            0x0010_0000_0000_0000,
            0x0010_0000_0000_0001,
            0x7fef_ffff_ffff_ffff,
            0xffef_ffff_ffff_ffff,
            0x3ff0_0000_0000_0000,
            0xbff0_0000_0000_0000,
            0x3fef_ffff_ffff_ffff,
            0x3ff0_0000_0000_0001,
            0x3fe0_0000_0000_0000,
            0x4330_0000_0000_0000,
            0x4340_0000_0000_0000,
        ];
        let sign = if self.one_in(3) { -1.0 } else { 1.0 };
        match self.below(10) {
            0 => f64::from_bits(self.pick(&SPECIAL)),
            1 => f64::from_bits(self.next()),
            // Decimal numbers: few digits, or many.
            2 | 3 => {
                let digits = self.next() >> self.int(11, 63);
                let e = self.int(-12, 6);
                format!("{digits}e{e}").parse::<f64>().unwrap() * sign
            }
            // A power of ten, exactly or next to it.
            4 => {
                let e = self.int(-320, 308);
                let v: f64 = format!("1e{e}").parse().unwrap();
                f64::from_bits(v.to_bits().wrapping_add_signed(self.int(-2, 2).into())) * sign
            }
            // A run of nines, which rounds up to the next power of ten.
            5 => {
                let nines = "9".repeat(self.int(1, 17) as usize);
                let e = self.int(-30, 20);
                format!("{nines}e{e}").parse::<f64>().unwrap() * sign
            }
            // Halves and other exact fractions: ties of rounding.
            6 => f64::from(self.int(-4096, 4096)) / f64::from(1 << self.below(12)),
            7 => f64::from(self.int(-20, 20)),
            // Any magnitude near 1.
            _ => {
                let e = u64::from(1023u32.wrapping_add_signed(self.int(-40, 64)));
                f64::from_bits(e << 52 | self.next() >> 12) * sign
            }
        }
    }

    fn f80(&mut self) -> F80 {
        let mant = self.next();
        let se = self.u32() as u16;
        match self.below(16) {
            0 => F80 { mant: mant | 1 << 63, se },
            // Denormals and pseudo-denormals.
            1 => F80 { mant: mant >> self.below(8), se: se & 0x8000 },
            // Unnormals, which are not numbers.
            2 if self.one_in(4) => F80 { mant: mant >> 1, se },
            // Infinities and NaNs.
            3 => {
                let mant = self.pick(&[1 << 63, 3 << 62, mant | 1 << 63, (mant | 3 << 62) ^ 1 << 62]);
                F80 { mant, se: se | 0x7fff }
            }
            // The least and the greatest exponents.
            4 => F80 { mant: mant | 1 << 63, se: (se & 0x8000) | self.pick(&[0, 1, 2, 0x7ffe, 0x7ffd]) },
            // Any number of the size of those that matter, with all its bits.
            5..8 => F80 { mant: mant | 1 << 63, se: (se & 0x8000) | (0x3fff + self.int(-70, 70)) as u16 },
            _ => F80::from_f64(self.f64()),
        }
    }

    /// Splits a double in the two dwords of a stack argument.
    fn dwords(v: f64) -> [u32; 2] {
        [v.to_bits() as u32, (v.to_bits() >> 32) as u32]
    }

    fn block_f64(&mut self, v: f64) -> u32 {
        self.block_of(&v.to_le_bytes())
    }

    /// The x87 state: `st` on the stack (ST(0) first), above `below` other numbers.
    fn fpu(&mut self, st: &[F80], below: u32) {
        // Mostly the game's control word; every exception is masked in all of them.
        let cw = if self.one_in(3) {
            self.pick(&[0x037f, 0x027f, 0x007f, 0x067f, 0x0a7f, 0x0e7f, 0x077f, 0x0b7f, 0x0f7f, 0x1e7f])
        } else {
            self.cw
        };
        let mut f = Fpu { cw, sw: (self.u32() as u16) & 0x7f00, ..Fpu::default() };
        for r in &mut f.regs {
            *r = self.f80();
        }
        for _ in 0..below {
            f.push(self.f80());
        }
        for v in st.iter().rev() {
            f.push(*v);
        }
        self.call.fpu = f;
    }

    // ---- what the functions take ----

    /// A division or arctangent in software, or not.
    fn flaws(&mut self) {
        let v = self.u32() & !1 | self.below(2);
        self.put32(FPU_FLAWS, v);
    }

    /// Two significands' top bits that the division treats apart, or any.
    fn divisor(&mut self) -> F80 {
        let v = self.f80();
        if !self.one_in(3) && v.mant >> 63 != 0 {
            let top = self.pick(&[1u64, 4, 7, 10, 13, 2]);
            let ones = if self.one_in(8) { 5 } else { 7 };
            let mant = 1 << 63 | top << 59 | ones << 56 | (v.mant & ((1 << 56) - 1));
            return F80 { mant, se: v.se };
        }
        v
    }

    /// The answers of up to a dozen writes to the standard error stream. The first that fails
    /// ends the message, mostly; without an answer left, the writes of a machine without a
    /// console take no byte.
    fn writes(&mut self) {
        for _ in 0..12 {
            let all = (3, Value::Argument(2));
            let some = (3, Value::Bytes(self.below(2).to_le_bytes().to_vec()));
            let (eax, n) = match self.below(40) {
                0 => (0, all),
                1 => (1, some),
                _ => (1, all),
            };
            self.call.answers.push(Answer { name: "WriteFile", eax, writes: vec![n] });
        }
    }

    /// An error of mathematics may happen: what handles it, and what its message meets.
    fn math_error(&mut self) {
        if self.one_in(3) {
            // Handled: a function that returns something other than 0 (its argument; a count).
            let f = self.pick(&[0x48e7cc, 0x48fcba]);
            self.put32(MATHERR, f);
        }
        self.writes();
    }

    /// A scanf stream on `text`, and where the arguments are (`n` pointers to blocks).
    fn scan(&mut self, text: &str, conversion_flags: &[u8]) -> (u32, u32) {
        let at = self.string(text);
        let mut flags = if self.one_in(5) { 0 } else { 1 };
        flags |= self.pick(conversion_flags);
        if self.one_in(6) {
            flags |= self.pick(&[0x04, 0x08]);
        }
        let width = if self.one_in(2) { u32::MAX } else { self.below(9) };
        let stream = self.block(0x14);
        for (k, v) in [0x48c3c8, 0x48c3f1, at, width].into_iter().enumerate() {
            self.put32(stream + 4 * k as u32, v);
        }
        self.put(stream + 0x10, &[flags]);
        let dest = self.block(0x40);
        let list = self.block(8);
        self.put32(list, dest);
        self.put32(list + 4, DS);
        let ap = self.block(4);
        self.put32(ap, list);
        (stream, ap)
    }

    /// A printf conversion record: letter, precision and flags.
    fn record(&mut self, letter: u8, precision: u32, flags: u8) -> u32 {
        let s = self.block(0x1c);
        self.put32(s + 8, precision);
        self.put(s + 0x14, &[flags, letter]);
        s
    }

    /// A number as text: what scanf and strtod read.
    fn number(&mut self) -> String {
        let digits = "0123456789";
        let space = self.text(" \t\n\r", 2);
        let sign = self.pick(&["", "", "-", "+", "--"]);
        let zeros = if self.one_in(3) { self.text("0", 20) } else { String::new() };
        let whole = {
            let max = self.pick(&[1, 3, 9, 25]);
            self.text(digits, max)
        };
        let point = self.pick(&["", ".", ".", ".."]);
        let mut fraction = if self.one_in(3) { self.text("0", 12) } else { String::new() };
        let max = self.pick(&[1, 4, 20]);
        fraction += &self.text(digits, max);
        if point.is_empty() {
            fraction.clear();
        }
        let exponent = if self.one_in(2) {
            let e = self.pick(&["e", "E", "e+", "E-", "e-"]);
            let max = self.pick(&[1, 2, 3, 3, 6]);
            format!("{e}{}", self.text(digits, max))
        } else {
            String::new()
        };
        let tail = self.text("x e5.-", 2);
        let mut s = format!("{space}{sign}{zeros}{whole}{point}{fraction}{exponent}{tail}");
        // The numbers of a double's limits.
        if self.one_in(12) {
            s = self
                .pick(&[
                    "1.7976931348623157e308",
                    "-1.7976931348623159e308",
                    "1e309",
                    "-1e309",
                    "9.99e307",
                    "2.2250738585072014e-308",
                    "4.9e-324",
                    "-1e-309",
                    "1e-308",
                    "0.1e310",
                    "123456789012345678e300",
                    "-0",
                    "-0.0e5",
                    "9007199254740993",
                    "18446744073709551616",
                ])
                .to_string();
        }
        s
    }

    /// A key from the console: `down` or not, one that counts or not, with a character or not.
    fn key(&mut self) -> Vec<u8> {
        let mut r: Vec<u8> = (0..20).map(|_| self.next() as u8).collect();
        let kind: u16 = if self.one_in(4) { 2 } else { 1 };
        r[0..2].copy_from_slice(&kind.to_le_bytes());
        let down: u32 = if self.one_in(4) { 0 } else { 1 };
        r[4..8].copy_from_slice(&down.to_le_bytes());
        let repeat: u16 = if self.one_in(2) { 1 } else { self.below(4) as u16 };
        r[8..10].copy_from_slice(&repeat.to_le_bytes());
        let code: u16 = if self.one_in(2) { self.int(0xe, 0x14) as u16 } else { self.u32() as u16 };
        r[10..12].copy_from_slice(&code.to_le_bytes());
        if self.one_in(3) {
            r[14] = 0;
        }
        r
    }

    /// The console: opened or not, its hooks, keys waiting and to come.
    fn console(&mut self) {
        if self.one_in(2) {
            let (i, o) = (self.u32() & 0xffff, self.u32() & 0xffff);
            self.put32(0x49_9480, i);
            self.put32(0x49_9484, o);
        } else if self.one_in(2) {
            let h = self.u32() & 0xffff;
            let which = self.pick(&[0x49_9480, 0x49_9484]);
            self.put32(which, h);
        }
        // A character pushed back.
        if self.one_in(4) {
            let c = self.below(0x80);
            self.put32(0x49_9080, c);
        }
        // Keys left from the last one.
        let state = self.pick(&[0, 0, 0, 1, 1, 2, 3, 7]);
        self.put32(0x49_9488, state);
        let (scan, char, left) = (self.below(0x100), self.below(3) * 0x41, self.below(4));
        for (k, v) in [scan, char, left].into_iter().enumerate() {
            self.put32(0x52_23c8 + 4 * k as u32, v);
        }
        for hook in [0x49_935c, 0x49_9364] {
            if self.one_in(8) {
                self.put32(0x49_9328, 0x49_137f);
                self.put32(hook, 0x49_137f);
            }
        }
        for name in ["CreateFileA", "CreateFileA"] {
            let eax = self.pick(&[u32::MAX, 0x44, 0x48]);
            self.call.answers.push(Answer { name, eax, writes: vec![] });
        }
    }

    fn console_in(&mut self) {
        let mode = self.u32() & 0x1f7;
        let writes = vec![(1, Value::Bytes(mode.to_le_bytes().to_vec()))];
        // The answers are taken in the order the imports are called in; those of the console's
        // opening come first, and are dropped here when it is open.
        self.call.answers.push(Answer { name: "GetConsoleMode", eax: 1, writes });
        self.call.answers.push(Answer { name: "SetConsoleMode", eax: 1, writes: vec![] });
        self.keys();
    }

    fn keys(&mut self) {
        for _ in 0..self.below(5) {
            let key = self.key();
            let writes = vec![(1, Value::Bytes(key)), (3, Value::Bytes(vec![1, 0, 0, 0]))];
            self.call.answers.push(Answer { name: "ReadConsoleInputA", eax: 1, writes });
        }
        for _ in 0..1 {
            self.call.answers.push(Answer { name: "ReadConsoleInputA", eax: 0, writes: vec![] });
        }
    }

    /// A stream record with a buffer.
    fn stream(&mut self) -> u32 {
        let f = self.block(0x1a);
        let size = self.pick(&[1u32, 2, 8, 0x86]);
        let used = self.below(size);
        let buffer = self.block(size + 8);
        let base = if self.one_in(6) { 0 } else { buffer };
        let mut flags = self.pick(&[2u8, 2, 2, 2, 2, 3, 1]);
        for bit in [0x8, 0x10, 0x40] {
            if self.one_in(2) {
                flags |= bit;
            }
        }
        let flags2 = self.pick(&[0u8, 0, 0, 1, 2, 4, 4, 0x10, 0x12, 0x20, 0x24, 0x14]);
        let size = if base == 0 && self.one_in(2) { 0 } else { size };
        for (k, v) in [(0, buffer + used), (4, used), (8, base), (0x10, self.below(3)), (0x14, size)] {
            self.put32(f + k, v);
        }
        self.put(f + 0xc, &[flags, flags2, 0, 0]);
        f
    }

    /// Sets the registers and the rest for the function at `addr`.
    fn function(&mut self, addr: u32) -> Option<()> {
        let depth = self.below(3);
        match addr {
            // scanf
            0x48dc7e => {
                let t = self.text("  \t\nab", 6);
                let (s, _) = self.scan(&t, &[0, 2]);
                self.call.regs.eax = s;
            }
            0x48dcbd => {
                let t = self.text(" abc\n\u{7f}", 12);
                let (s, ap) = self.scan(&t, &[0, 0x20]);
                (self.call.regs.eax, self.call.regs.edx) = (s, ap);
            }
            0x48dd52 => {
                let t = format!("{}{}", self.text(" \t\r\n", 2), self.text("abcdef ", 14));
                let (s, ap) = self.scan(&t, &[0, 0x20, 0x10]);
                (self.call.regs.eax, self.call.regs.edx) = (s, ap);
            }
            0x48de75 => {
                let (s, ap) = self.scan("", &[0, 0x10, 0x20]);
                (self.call.regs.eax, self.call.regs.edx) = (s, ap);
            }
            0x48ded3 => {
                let t = format!("{}]x", self.text("abc]^-\u{1}z09", 8));
                let t = match self.below(10) {
                    0 => String::new(),
                    1 => t.replace(']', ""),
                    _ => t,
                };
                (self.call.regs.eax, self.call.regs.edx) = (self.string(&t), self.block(0x20));
            }
            0x48df16 => {
                let t = self.text("abcab c]", 12);
                let (s, ap) = self.scan(&t, &[0, 0x20]);
                let set = format!("{}]d", self.text("abc] ^", 4));
                let set = if self.one_in(2) { format!("^{set}") } else { set };
                let set = self.string(&set);
                let pfmt = self.block(4);
                self.put32(pfmt, set);
                (self.call.regs.eax, self.call.regs.edx, self.call.regs.ebx) = (s, ap, pfmt);
            }
            0x48e010 => {
                let t = self.number();
                let (s, ap) = self.scan(&t, &[0, 0, 0, 0x02, 0x10, 0x20, 0x40]);
                let width = if self.one_in(3) { self.below(14) } else { u32::MAX };
                self.put32(s + 0xc, width);
                (self.call.regs.eax, self.call.regs.edx) = (s, ap);
            }
            // errno, and what takes nothing
            0x48e783 | 0x48e796 | 0x493423 | 0x4905a6 | 0x4936f4 | 0x4937a5 => {}
            0x48fcba => {
                let n = self.u32();
                self.put32(0x49_936c, n);
            }
            // printf
            0x48f483 => {
                let mut b: Vec<u8> = self.text("ab\u{1}\u{2}", 12).into_bytes();
                b.resize(b.len() & !1, 0);
                b.extend([0, 0]);
                let max = if self.one_in(2) { u32::MAX } else { self.below(8) };
                (self.call.regs.eax, self.call.regs.ebx, self.call.regs.edx) = (self.block_of(&b), max, DS);
            }
            0x48f4a6 => {
                let v = self.u32() >> self.below(32);
                (self.call.regs.eax, self.call.regs.edx) = (v, self.block(0x20));
                self.call.regs.ebx = self.pick(&[8, 4, 4, 1, 9, 12]);
            }
            0x48f504 => {
                let v = match self.below(3) {
                    0 => self.u32(),
                    1 => self.pick(&[0x0009_ffff, 0x0063_fff0, 0xffff_ffff, 0x8000_0000, 0x0000_8000, 0x7fff_ffff]),
                    _ => self.u32() >> self.below(20),
                };
                let precision = if self.one_in(4) { u32::MAX } else { self.below(7) };
                let s = self.record(b'f', precision, 0x10);
                (self.call.regs.eax, self.call.regs.edx, self.call.regs.ebx) = (self.block(0x30), v, s);
            }
            0x48fae9 => {
                let t = self.text("azAZ`{0 x", 10);
                self.call.regs.eax = self.string(&t);
            }
            0x49131a | 0x491364 => {
                let v = self.u32() >> self.below(32);
                let v = if self.one_in(3) { v.wrapping_neg() } else { v };
                (self.call.regs.eax, self.call.regs.edx) = (v, self.block(0x24));
                self.call.regs.ebx = if self.one_in(2) { 10 } else { self.int(2, 36) as u32 };
            }
            0x49137f => {
                if !self.one_in(4) {
                    self.call.regs.eax = self.below(0x100);
                }
            }
            0x48f5f9 | 0x490254 => {
                let v = self.f64();
                let list = self.block_f64(v);
                let ap = self.block(4);
                self.put32(ap, list);
                let letter = if self.one_in(12) { self.u32() as u8 } else { self.pick(b"eEfFgG") };
                let precision = match self.below(8) {
                    0 | 1 => u32::MAX,
                    2 => self.pick(&[0, 0, 1, 25, 40, 0x100, 0x7fff_ffff, 0x8000_0000]),
                    _ => self.below(18),
                };
                let flags = self.u32() as u8;
                let s = self.record(letter, precision, flags);
                (self.call.regs.eax, self.call.regs.edx, self.call.regs.ebx) = (self.block(0x40), ap, s);
            }
            // streams
            0x48eee8 => {
                let c = if self.one_in(3) { 0xa } else { self.u32() & 0x1ff };
                let f = self.stream();
                (self.call.regs.eax, self.call.regs.edx) = (c, f);
                self.writes();
                if self.one_in(6) {
                    self.call.answers[0].eax = 0;
                }
            }
            0x493718 => {
                let t = self.text("abc\n%", 14);
                let f = if self.one_in(3) { STDERR } else { self.stream() };
                (self.call.regs.eax, self.call.regs.edx) = (self.string(&t), f);
                self.writes();
                if self.one_in(6) {
                    let k = self.below(3) as usize;
                    self.call.answers[k].eax = 0;
                }
            }
            0x4936f9 => {
                if !self.one_in(4) {
                    self.call.regs.eax = self.below(6);
                }
            }
            0x493246 => {
                let name = self.text("abc_xyz", 8);
                (self.call.regs.eax, self.call.regs.edx) = (self.below(7), self.string(&name));
                self.writes();
            }
            // console
            0x491c45 => {
                let key = self.key();
                self.call.regs.eax = self.block_of(&key);
            }
            0x491c71 | 0x491cda | 0x491ce5 => self.console(),
            0x491e18 => {
                self.console();
                self.call.answers.clear();
                self.keys();
            }
            0x491f23 | 0x4912d3 | 0x491f99 => {
                self.console();
                let opened = |g: &Gen, at: u32| g.call.memory.iter().any(|m| m.0 == at && m.1 != [0xff; 4]);
                let missing = [0x49_9480, 0x49_9484].iter().filter(|a| !opened(self, **a)).count();
                let all = self.call.answers.split_off(0);
                // A console that could not be opened is opened again at the next use.
                let open: Vec<Answer> = all.into_iter().take(missing).collect();
                let failed = open.iter().any(|a| a.eax == u32::MAX);
                self.call.answers.extend(open);
                if addr != 0x491f99 {
                    self.console_in();
                    self.call.answers.push(Answer { name: "SetConsoleMode", eax: 1, writes: vec![] });
                }
                if addr != 0x491f23 {
                    if !failed {
                        let writes = vec![(3, Value::Argument(2))];
                        self.call.answers.push(Answer { name: "WriteConsoleA", eax: 1, writes });
                    }
                    self.call.regs.eax = self.below(0x100);
                }
            }
            // heap
            0x491b31 | 0x491b8f => {
                let [mh, prev, next, other] = [0; 4].map(|_| self.block(0x30));
                let prev = if self.one_in(2) { 0 } else { prev };
                let next = if self.one_in(2) { 0 } else { next };
                self.put32(mh + 4, prev);
                self.put32(mh + 8, next);
                for at in [0x49_90bc, 0x49_90c0, 0x52_223c] {
                    let v = if self.one_in(2) { mh } else { other };
                    self.put32(at, v);
                }
                self.put32(0x49_90c4, other);
                let eax = if self.one_in(5) { 0 } else { 1 };
                self.call.answers.push(Answer { name: "VirtualFree", eax, writes: vec![] });
                self.call.regs.eax = mh;
            }
            // numbers to text and back
            0x490208 => {
                let v = match self.below(5) {
                    // A NaN whose rounding carries out of the 64 bits.
                    4 if self.one_in(8) => f64::from_bits(u64::MAX),
                    // Around the greatest and the least float, and ties.
                    0 => f64::from_bits(
                        self.pick(&[0x47ef_ffff_e000_0000u64, 0x47ef_ffff_f000_0000, 0x3810_0000_0000_0000])
                            .wrapping_add_signed(self.int(-2, 2).into()),
                    ),
                    1 => f64::from(self.f64() as f32),
                    2 => f64::from_bits(f64::from(self.f64() as f32).to_bits() | 0x1000_0000),
                    _ => self.f64(),
                };
                [self.call.regs.eax, self.call.regs.edx] = Gen::dwords(v);
            }
            0x490338 => {
                let v = self.f64();
                let p = self.below(8) as usize;
                let t = match self.below(5) {
                    0 => format!("{v:.p$}"),
                    1 => format!("{}.{}E+10", self.text("0123", 4), self.text("0012", 5)),
                    2 => self.text("0.eE15*", 8),
                    3 => format!("{}.{}", self.text("01", 3), self.text("0", 6)),
                    _ => format!("{v:.p$e}"),
                };
                let letter = self.pick(b"gGeEf");
                let flags = self.u32() as u8 & if self.one_in(3) { 0xff } else { 0xfe };
                // A character before the text stops the search for zeros.
                let at = self.string(&format!(" {t}")) + 1;
                (self.call.regs.eax, self.call.regs.edx) = (at, self.record(letter, 6, flags));
            }
            0x490397 | 0x49190f => {
                let t = self.number();
                self.call.regs.eax = self.string(&t);
                let end = self.block(8);
                self.call.regs.edx = if addr == 0x49190f && self.one_in(3) { 0 } else { end };
            }
            0x491549 => {
                let e = match self.below(3) {
                    0 => self.pick(&[0, 9, 10, 11, 99, 100, 101, -9, -10, -99, -100, 999, 1000, i32::MIN, i32::MAX]),
                    1 => self.u32() as i32,
                    _ => self.int(-330, 330),
                };
                let r = &mut self.call.regs;
                r.edx = e as u32;
                self.call.regs.eax = self.block(0x20);
                self.call.regs.ebx = self.below(6);
                self.call.regs.ecx = self.int(-1, 8) as u32;
            }
            0x4915ec => {
                let t = self.text("0123456789", 18);
                self.call.regs.eax = self.block(0x60);
                self.call.regs.edx = self.string(&t);
                self.call.regs.ebx = self.int(-8, 20) as u32;
                self.call.regs.ecx = self.int(-3, 20) as u32;
            }
            0x49164f => {
                let t = format!("{}{}", self.pick(&["", "-", "+", ".", "-.", "+."]), self.text("0123.5", 9));
                let t = if t.is_empty() { ".".to_string() } else { t };
                let width = t.len() as u32 + self.below(12);
                let at = self.block(0x40);
                self.put(at, t.as_bytes());
                self.call.regs.eax = at;
                self.call.regs.edx = t.len() as u32;
                self.call.regs.ebx = width;
            }
            0x4916c0 => {
                let v = self.f64();
                let (at, buf) = (self.block_f64(v), self.block(0x200));
                let width = if self.one_in(2) { 0x27 } else { self.int(1, 60) as u32 };
                let whole = if self.one_in(2) { 1 } else { self.int(-5, 6) as u32 };
                let letter = self.pick(b"EFG");
                let junk = self.u32() & !0xff;
                let mark = if self.one_in(4) { 0 } else { self.pick(b"eE") };
                self.call.stack =
                    vec![width, whole, self.pick(&[0, 2, 3, 3, 4]), junk | u32::from(mark), junk | u32::from(letter)];
                self.call.regs.eax = buf;
                self.call.regs.edx = at;
                let wild = self.pick(&[-30, 30, 60, 1000, -1000]);
                self.call.regs.ebx = if self.one_in(10) { wild } else { self.int(-3, 18) } as u32;
                self.call.regs.ecx = junk | u32::from(self.pick(&[0u8, 0, 1, 0x80]));
            }
            0x492525 | 0x4934da | 0x4932fa => {
                let v = self.f64();
                let [lo, hi] = Gen::dwords(v);
                let [lo, hi] = if self.one_in(6) { [lo, hi | 0x7ff0_0000] } else { [lo, hi] };
                self.call.stack = vec![lo, hi, self.block(8)];
            }
            0x492663 => {
                let v = self.f64();
                let [lo, hi] = Gen::dwords(if self.one_in(8) { v } else { v.abs() });
                let near = if v.is_normal() { v.abs().log10().floor() as i32 + 1 } else { 0 };
                let n = self.int(0, 17);
                // The decimal exponent its caller passes, or about it.
                let e = if self.one_in(6) { self.int(-330, 330) } else { near + self.int(-1, 1) };
                // Moved so that the number has about `n` digits before the point.
                let e = if self.one_in(6) { n } else { e };
                self.call.regs.eax = e as u32;
                self.call.stack = vec![lo, hi, n as u32, self.block(8)];
                self.flaws();
            }
            0x4926a4 => {
                let v = self.f64();
                let [lo, hi] = Gen::dwords(v);
                let n = match self.below(6) {
                    0 => self.pick(&[0, 1, -1, 308, 309, -308, -309, 216, 217, 215, -216, 524, -524, 2000, -2000]),
                    1 => self.int(-700, 700),
                    _ => self.int(-30, 30),
                };
                self.call.stack = vec![lo, hi, n as u32];
                self.flaws();
            }
            0x4927c1 => {
                let v = self.f64();
                let [lo, hi] = Gen::dwords(v);
                let letter = self.pick(b"EFEFX");
                let digits = self.int(-4, 21) as u32;
                let [e, sign] = [0; 2].map(|_| self.block(4));
                self.call.stack = vec![lo, hi, digits, e, sign, letter.into(), self.block(0x20)];
                self.flaws();
            }
            0x492a2e => {
                let mut t = self.text("0123456789", 17);
                if self.one_in(8) {
                    // More than 64 bits hold.
                    t += "98765432109876543210";
                }
                (self.call.regs.eax, self.call.regs.edx) = (self.string(&t), self.block(8));
            }
            0x492a79 => {
                let v = self.next() >> self.below(64);
                let v = self.pick(&[v, v, v, v, 0, 1 << 52, (1 << 53) - 1, 1 << 53, u64::MAX, (1 << 54) - 1]);
                (self.call.regs.eax, self.call.regs.edx) = (v as u32, (v >> 32) as u32);
                if !self.one_in(4) {
                    self.call.regs.edi = 0x4330_0000;
                }
            }
            0x493314 => {
                let n = self.below(19);
                let power = 10u64.pow(n);
                let v = match self.below(4) {
                    0 => power.wrapping_add_signed(self.int(-1, 1).into()),
                    1 => power.wrapping_mul(10).wrapping_add_signed(self.int(-1, 1).into()),
                    2 => self.next() % power.max(2),
                    _ => self.next() >> self.below(64),
                };
                (self.call.regs.eax, self.call.regs.edx) = (n, self.block_of(&v.to_le_bytes()));
            }
            0x49334e => {
                let e = self.int(-3, 70);
                let v = f64::from_bits(u64::from(1023u32.wrapping_add_signed(e)) << 52 | self.next() >> 12);
                let k = self.below(12);
                let tie = (self.next() >> 20) as f64 / f64::from(1 << k);
                // Just above a tie, by a bit that is lost to a 32-bit remainder.
                let near = f64::from(self.below(2048)) + 0.5 + f64::from_bits(u64::from(1023 - 33 - k) << 52);
                let v = match self.below(5) {
                    0 => self.f64(),
                    1 => tie,
                    2 => near,
                    _ => v,
                };
                (self.call.regs.eax, self.call.regs.edx) = (self.block_f64(v), self.block(8));
            }
            0x4933b9 => {
                let v = self.next() >> self.below(64);
                let v = self.pick(&[v, v, v, 0, 9999, 10000, 99_999_999, 1 << 32, u64::MAX]);
                self.call.regs.eax = self.block_of(&v.to_le_bytes());
                self.call.regs.edx = self.block(0x30);
                self.call.regs.ebx = self.int(1, 22) as u32;
            }
            // mathematics
            0x491494 | 0x492240 => {
                let v = [self.f80(), self.f80()];
                // Two numbers of about the same size, the usual case.
                let v = if self.one_in(2) {
                    let e = (v[0].se & 0x7fff).clamp(8, 0x7ff0).wrapping_add_signed(self.int(-6, 6) as i16);
                    [v[0], F80 { mant: self.divisor().mant | 1 << 63, se: (v[1].se & 0x8000) | e }]
                } else {
                    v
                };
                // The caller saves the FPU, so that nothing else is on its stack.
                let below = if addr == 0x492240 { 0 } else { depth };
                self.fpu(&v, below);
            }
            0x4925ba | 0x4925ff => {
                let v = match self.below(8) {
                    0 => self.f80(),
                    1 => F80::from_f64(self.f64()),
                    _ => F80::from_f64(self.f64().abs()),
                };
                self.fpu(&[v], depth);
                let kind = self.pick(&[9, 10, 11, 11, 8]);
                self.call.regs.eax = self.u32() & !0xff | kind;
                self.math_error();
            }
            0x492627 => {
                let v = self.f64();
                self.call.stack = Gen::dwords(v).to_vec();
            }
            0x492b24 => {
                let (mut d, n) = (self.divisor(), self.f80());
                if self.one_in(4) {
                    // A denormal, or one and a 0 exponent.
                    d.se &= 0x8000;
                    d.mant >>= self.below(6);
                }
                let junk = self.u32();
                let mut b = d.to_le_bytes().to_vec();
                b.extend(&junk.to_le_bytes()[..2]);
                b.extend(n.to_le_bytes());
                b.extend(&junk.to_le_bytes()[2..]);
                b.extend(self.next().to_le_bytes());
                b.extend(self.next().to_le_bytes());
                // The slots at +0x1c and +0x20 of the stack, like the rest.
                self.call.stack = b.chunks(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
            }
            0x492c3b => {
                let k = self.below(64);
                let mut v: Vec<F80> = (0..8).map(|_| self.divisor()).collect();
                v[0] = self.divisor();
                self.fpu(&v, 0);
                self.call.regs.eax = k;
            }
            0x4930d7 => {
                let v = [self.divisor(), self.f80()];
                self.fpu(&v, depth);
            }
            0x49315c => {
                let v = match self.below(4) {
                    0 => self.f64(),
                    _ => self.divisor().to_f64(),
                };
                let st = [self.f80()];
                // The stack is full (or empty) when TOP is 0, which it looks at.
                let below = if self.one_in(2) { 7 } else { depth };
                self.fpu(&st, below);
                if below == 7 {
                    let t = self.call.fpu.top();
                    self.call.fpu.regs.rotate_left(t);
                    self.call.fpu.sw &= !0x3800;
                }
                self.call.stack = Gen::dwords(v).to_vec();
            }
            // errors of mathematics
            0x4914c8 => {
                let [lo, hi] = Gen::dwords(self.f64());
                let kind = self.u32() & !0xff | self.below(12);
                self.call.stack = vec![lo, hi, kind];
                self.math_error();
            }
            0x492440 | 0x49244a => {
                let group = self.pick(&[0x40, 0x80, 0x100, 0x200, 0x400, 0x800, 0]);
                let result = self.pick(&[0x1000, 0x2000, 0x4000, 0x8000, 0]);
                let extra = if self.one_in(3) { self.u32() & 0xffff_ffc0 } else { 0 };
                let name = self.int(1, 0x17) as u32;
                self.call.regs.eax = group | result | extra | name;
                // The kind of an error without a group is what ESI holds.
                self.call.regs.esi = self.below(7);
                let (a, b) = (self.f64(), self.f64());
                self.call.regs.edx = self.block_f64(a);
                self.call.regs.ebx = self.block_f64(b);
                self.math_error();
            }
            0x49328e => {
                let e = self.block(0x20);
                let name = self.text("abc", 5);
                let name = self.string(&name);
                let v = self.f64();
                let kind = self.below(7);
                self.put32(e, kind);
                self.put32(e + 4, name);
                self.put(e + 0x18, &v.to_le_bytes());
                self.call.regs.eax = e;
                self.math_error();
            }
            0x4932bd => {
                let [lo, mut hi] = Gen::dwords(self.f64());
                if self.one_in(8) {
                    hi &= 1 << 31;
                }
                let kind = self.u32() & !0x1f | self.int(1, 0x17) as u32;
                let kind = if self.one_in(4) { kind & !0x1f | 8 } else { kind };
                self.call.stack = vec![lo, hi, kind];
                self.math_error();
            }
            _ => return None,
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_depends_on_its_seed_and_number_only() {
        let call = |addr, seed, i| format!("{:?}", generate(addr, seed, i, 0x127f));
        for addr in ADDRESSES {
            assert_ne!(call(*addr, 1, 0), "None", "{addr:#x} has no generator");
            assert_eq!(call(*addr, 1, 5), call(*addr, 1, 5));
            assert_ne!(call(*addr, 1, 5), call(*addr, 1, 6));
            assert_ne!(call(*addr, 1, 5), call(*addr, 2, 5));
        }
        assert!(generate(0x401000, 1, 0, 0x127f).is_none());
    }

    #[test]
    fn every_generated_function_is_ported() {
        for addr in ADDRESSES {
            assert!(rl_game::port::find(*addr).is_some(), "{addr:#x}");
        }
    }
}
