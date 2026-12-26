//! COM objects as the guest sees them: a pointer to a vtable whose slots point at `ret N` stubs.
//! Ported code goes straight to the host service and needs only the object's address; the stubs
//! stay because the original's memory held them.
//!
//! Objects and vtables are guest heap blocks, so when each one is made is part of the exact
//! behaviour: whoever creates an object does it through [`Table::new_object`].

use crate::heap::Heap;
use rl_mem::Mem;
use std::cell::{RefCell, RefMut};
use std::collections::HashMap;
use std::rc::Rc;

/// A method's name and the number of its arguments (the object included).
pub type Method = (&'static str, u32);

/// A COM interface: its name and its methods in vtable order.
pub struct Interface {
    pub name: &'static str,
    pub methods: &'static [Method],
}

impl Interface {
    /// The byte offset of `method` in the vtable.
    pub fn slot(&self, method: &str) -> Option<u32> {
        self.methods.iter().position(|m| m.0 == method).map(|i| i as u32 * 4)
    }
}

/// The vtables built so far and the reference counts of the objects.
#[derive(Default)]
pub struct Table {
    /// Where the next method stub goes.
    pub next_stub: u32,
    methods: HashMap<u32, (&'static str, &'static str)>,
    vtables: HashMap<&'static str, u32>,
    refs: HashMap<u32, u32>,
}

/// What a [`Table`] holds, as plain values (P6-46).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TableState {
    pub next_stub: u32,
    /// Each stub, and the names of its interface and method.
    pub methods: Vec<(u32, String, String)>,
    pub vtables: Vec<(String, u32)>,
    pub refs: Vec<(u32, u32)>,
}

/// The interfaces the game uses.
static INTERFACES: [&Interface; 6] = [
    &crate::ddraw::DDRAW,
    &crate::ddraw::SURFACE,
    &crate::ddraw::PALETTE,
    &crate::dsound::DSOUND,
    &crate::dsound::DSBUFFER,
    &crate::dplay::DPLAY,
];

impl Table {
    /// Everything in it, in a fixed order.
    pub fn state(&self) -> TableState {
        let mut s = TableState {
            next_stub: self.next_stub,
            methods: self.methods.iter().map(|(a, (i, m))| (*a, i.to_string(), m.to_string())).collect(),
            vtables: self.vtables.iter().map(|(i, a)| (i.to_string(), *a)).collect(),
            refs: self.refs.iter().map(|(a, n)| (*a, *n)).collect(),
        };
        s.methods.sort_unstable();
        s.vtables.sort_unstable();
        s.refs.sort_unstable();
        s
    }

    /// The table that [`Table::state`] tells of. None if it names an interface or a method there is not.
    pub fn from_state(s: &TableState) -> Option<Table> {
        let interface = |n: &str| INTERFACES.iter().find(|i| i.name == n);
        let mut t = Table { next_stub: s.next_stub, refs: s.refs.iter().copied().collect(), ..Table::default() };
        for (a, i, m) in &s.methods {
            let i = interface(i)?;
            t.methods.insert(*a, (i.name, i.methods.iter().find(|x| x.0 == m)?.0));
        }
        for (i, a) in &s.vtables {
            t.vtables.insert(interface(i)?.name, *a);
        }
        Some(t)
    }

    /// The interface and method name of the stub at `addr`.
    pub fn method(&self, addr: u32) -> Option<(&'static str, &'static str)> {
        self.methods.get(&addr).copied()
    }

    /// The guest vtable of `iface`, built (stubs included) on first use.
    fn vtable(&mut self, mem: &mut impl Mem, heap: &mut Heap, iface: &'static Interface) -> u32 {
        if let Some(&v) = self.vtables.get(iface.name) {
            return v;
        }
        let vt = heap.alloc(iface.methods.len() as u32 * 4);
        for (i, (name, nargs)) in iface.methods.iter().enumerate() {
            let stub = self.next_stub;
            self.next_stub += 16;
            let bytes = nargs * 4;
            mem.wr_bytes(stub, &[0xc2, bytes as u8, (bytes >> 8) as u8]);
            self.methods.insert(stub, (iface.name, name));
            mem.wr32(vt + i as u32 * 4, stub);
        }
        self.vtables.insert(iface.name, vt);
        vt
    }

    /// Makes a guest object of `iface` with one reference; its address.
    pub fn new_object(&mut self, mem: &mut impl Mem, heap: &mut Heap, iface: &'static Interface) -> u32 {
        let vt = self.vtable(mem, heap, iface);
        let p = heap.alloc(16);
        mem.wr32(p, vt);
        self.refs.insert(p, 1);
        p
    }

    /// `AddRef`: the new count.
    pub fn add_ref(&mut self, obj: u32) -> u32 {
        let r = self.refs.entry(obj).or_insert(0);
        *r += 1;
        *r
    }

    /// Every object made, released or not (its 16 bytes stay allocated), in no order.
    pub fn objects(&self) -> impl Iterator<Item = u32> + '_ {
        self.refs.keys().copied()
    }

    /// `Release`: the new count (never below 0). The object's memory is not given back.
    pub fn release(&mut self, obj: u32) -> u32 {
        let r = self.refs.entry(obj).or_insert(1);
        *r = r.saturating_sub(1);
        *r
    }
}

/// The guest's memory and COM objects, which the host services of one
/// [`Services`](crate::Services) share: each holds a clone.
pub struct Guest<'a, M: Mem>(Rc<RefCell<Inner<'a, M>>>);

/// What a [`Guest`] shares.
pub struct Inner<'a, M: Mem> {
    pub table: &'a mut Table,
    pub mem: M,
}

impl<'a, M: Mem> Guest<'a, M> {
    pub fn new(table: &'a mut Table, mem: M) -> Guest<'a, M> {
        Guest(Rc::new(RefCell::new(Inner { table, mem })))
    }

    /// Access for the length of one method: a service never calls another.
    pub fn get(&self) -> RefMut<'_, Inner<'a, M>> {
        self.0.borrow_mut()
    }

    /// [`Table::new_object`].
    pub fn new_object(&self, heap: &mut Heap, iface: &'static Interface) -> u32 {
        let Inner { table, mem } = &mut *self.get();
        table.new_object(mem, heap, iface)
    }
}

impl<M: Mem> Clone for Guest<'_, M> {
    fn clone(&self) -> Self {
        Guest(self.0.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rl_mem::Flat;

    static THING: Interface = Interface { name: "IThing", methods: &[("Release", 1), ("Do", 3)] };

    #[test]
    fn objects_share_one_vtable_and_count_references() {
        let (mut mem, mut heap) = (Flat::new(), Heap::default());
        let mut t = Table { next_stub: rl_mem::IMAGE_BASE, ..Table::default() };
        let a = t.new_object(&mut mem, &mut heap, &THING);
        let b = t.new_object(&mut mem, &mut heap, &THING);
        let vt = mem.rd32(a);
        assert_eq!((vt, a, b), (rl_mem::HEAP_BASE, vt + 16, vt + 32), "vtable first, then the objects");
        assert_eq!(mem.rd32(b), vt);
        let stub = mem.rd32(vt + THING.slot("Do").unwrap());
        assert_eq!(t.method(stub), Some(("IThing", "Do")));
        assert_eq!((mem.rd8(stub), mem.rd16(stub + 1)), (0xc2, 12), "ret 12");
        assert_eq!((t.method(1), THING.slot("Undo")), (None, None));
        assert_eq!((t.add_ref(a), t.release(a), t.release(a), t.release(a)), (2, 1, 0, 0));
        assert_eq!(t.release(b), 0);
    }

    #[test]
    fn services_share_one_table_and_memory() {
        let (mut mem, mut heap) = (Flat::new(), Heap::default());
        let mut t = Table { next_stub: rl_mem::IMAGE_BASE, ..Table::default() };
        let g = Guest::new(&mut t, &mut mem);
        let h = g.clone();
        let (a, b) = (g.new_object(&mut heap, &THING), h.new_object(&mut heap, &THING));
        // One borrow at a time.
        let vtable = g.get().mem.rd32(b);
        assert_eq!(vtable, h.get().mem.rd32(a), "one vtable");
        assert_eq!(g.get().table.add_ref(a), 2);
        assert_eq!(h.get().table.release(a), 1);
    }

    #[test]
    fn every_object_counted_is_listed() {
        let mut t = Table::default();
        t.release(0x20);
        t.release(0x40);
        let mut all: Vec<u32> = t.objects().collect();
        all.sort_unstable();
        assert_eq!(all, [0x20, 0x40]);
    }
}
