#!/usr/bin/env python3
"""Tests of tools/reach.py's selection: it must run more, never less, when the map cannot tell."""
import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import reach  # noqa: E402

FILE = "crates/rl-game/src/units/step.rs"
SRC = """const SPEED: u32 = 2;

#[port(0x1000, abi = "")]
pub fn walk(ctx: &mut Ctx) {
    let a = SPEED;
    halt(ctx, a);
}

fn halt(ctx: &mut Ctx, a: u32) {
    ctx.wr8(a, 0);
}

fn dead() {
    one();
}

pub const fn table() -> u32 {
    7
}

#[cfg(test)]
mod tests {
    #[test]
    fn t() {}
}
"""
ROWS = [{"addr": "0x1000", "name": "unit_walk", "rust": "units::step::walk"},
        {"addr": "0x2000", "name": "gone", "rust": ""}]
RECS = {"a": "1", "b": "2", "c": "3"}


class FakeMap(reach.Map):
    def __init__(self):
        funcs = [[FILE, 4, 7, "walk", "1"], [FILE, 9, 11, "halt", "3"], [FILE, 13, 15, "dead", "0"],
                 [FILE, 17, 19, "table", "4"]]
        self.__dict__.update(commit="x", made="now", sources={FILE: SRC}, others={"Cargo.lock": "l"},
                             scenarios=[[n, h] for n, h in RECS.items()], funcs=funcs, names=list(RECS))
        self.by_name, self.by_file = {}, {}
        for rel, first, last, name, mask in funcs:
            self.by_name[(rel, name)] = [(first, last, int(mask, 16))]
            self.by_file.setdefault(rel, []).append((first, last, name))


def select(specs, src=SRC, others=None, recs=None):
    run, addrs, msgs = reach.select(FakeMap(), specs, {FILE: src}, others or {"Cargo.lock": "l"}, recs or RECS, ROWS)
    return run, addrs, "\n".join(msgs)


class Select(unittest.TestCase):
    def test_address_names_and_files_pick_the_reaching_scenarios(self):
        for spec in ("0x1000", "unit_walk", "walk", "units::step::walk"):
            self.assertEqual(select([spec])[:2], (["a"], [0x1000]), spec)
        self.assertEqual(select(["halt"])[0], ["a", "b"])
        run, _, msg = select(["units/step.rs"])
        self.assertIsNone(run, "the file holds a function no scenario reaches")
        self.assertIn("dead: no scenario reaches it", msg)

    def test_unknown_or_unreached_runs_everything_and_says_so(self):
        for spec, why in (("nothing", "unknown function"), ("0x2000", "unknown function"),
                          ("dead", "no scenario reaches it"), ("units/none.rs", "no mapped function")):
            run, _, msg = select([spec])
            self.assertIsNone(run, spec)
            self.assertIn(why, msg)
            self.assertIn("EVERYTHING", msg)

    def test_a_changed_function_is_added(self):
        run, addrs, msg = select(["walk"], SRC.replace("ctx.wr8(a, 0)", "ctx.wr8(a, 1)"))
        self.assertEqual((run, addrs), (["a", "b"], [0x1000]))
        self.assertIn("STALE", msg)
        self.assertIn("units::step::halt", msg)
        self.assertEqual(select(["changed"], SRC.replace("halt(ctx, a);", "halt(ctx, a + 1);"))[0], ["a"])

    def test_comments_and_tests_are_no_change(self):
        src = SRC.replace("    let a", "    // why\n\n    let a").replace("fn t() {}", "fn t() { walk() }")
        run, _, msg = select(["walk"], src)
        self.assertEqual(run, ["a"])
        self.assertIn("up to date", msg)

    def test_a_change_the_map_cannot_bound_runs_everything(self):
        for src, why in ((SRC.replace("SPEED: u32 = 2", "SPEED: u32 = 3"), "outside any mapped function"),
                         (SRC.replace("    7\n", "    8\n"), "const fn"),
                         (SRC.replace("#[port(0x1000, abi = \"\")]", "#[port(0x1000, abi = \"eax\")]"), "outside"),
                         (SRC.replace("fn halt(", "fn new_one() {}\n\nfn halt("), "outside")):
            run, _, msg = select(["walk"], src)
            self.assertIsNone(run, msg)
            self.assertIn(why, msg)
        self.assertIsNone(select(["walk"], others={"Cargo.lock": "other"})[0])

    def test_new_and_rerecorded_scenarios_always_run(self):
        run, _, msg = select(["walk"], recs={"a": "1", "b": "changed", "d": "4"})
        self.assertEqual(run, ["a", "b", "d"])
        self.assertIn("STALE", msg)


if __name__ == "__main__":
    unittest.main()
