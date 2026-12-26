//! Numbers and strings as bytes: small numbers take one.

/// Writes them one after the other.
#[derive(Default)]
pub struct Out(pub Vec<u8>);

impl Out {
    pub fn num(&mut self, v: impl Into<u64>) {
        let mut v = v.into();
        while v >= 0x80 {
            self.0.push(v as u8 | 0x80);
            v >>= 7;
        }
        self.0.push(v as u8);
    }

    pub fn signed(&mut self, v: i32) {
        self.num((v << 1 ^ v >> 31) as u32);
    }

    /// Eight bytes, for what looks random.
    pub fn hash(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    pub fn bytes(&mut self, b: &[u8]) {
        self.num(b.len() as u64);
        self.0.extend_from_slice(b);
    }

    pub fn list<T>(&mut self, items: impl ExactSizeIterator<Item = T>, mut f: impl FnMut(&mut Out, T)) {
        self.num(items.len() as u64);
        items.for_each(|i| f(self, i));
    }
}

/// Reads them back; `None` past the end and where a value does not fit.
pub struct In<'a>(pub &'a [u8]);

impl<'a> In<'a> {
    pub fn u64(&mut self) -> Option<u64> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let (&b, rest) = self.0.split_first()?;
            self.0 = rest;
            v |= u64::from(b & 0x7f) << shift;
            if b < 0x80 {
                return Some(v);
            }
        }
        None
    }

    pub fn num<T: TryFrom<u64>>(&mut self) -> Option<T> {
        T::try_from(self.u64()?).ok()
    }

    pub fn flag(&mut self) -> Option<bool> {
        Some(self.u64()? != 0)
    }

    pub fn signed(&mut self) -> Option<i32> {
        let v: u32 = self.num()?;
        Some((v >> 1) as i32 ^ -((v & 1) as i32))
    }

    pub fn hash(&mut self) -> Option<u64> {
        let (b, rest) = self.0.split_first_chunk()?;
        self.0 = rest;
        Some(u64::from_le_bytes(*b))
    }

    pub fn bytes(&mut self) -> Option<&'a [u8]> {
        let n = self.num()?;
        let (b, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(b)
    }

    pub fn string(&mut self) -> Option<String> {
        String::from_utf8(self.bytes()?.to_vec()).ok()
    }

    pub fn list<T>(&mut self, mut f: impl FnMut(&mut In<'a>) -> Option<T>) -> Option<Vec<T>> {
        let n: usize = self.num()?;
        (0..n).map(|_| f(self)).collect()
    }
}
