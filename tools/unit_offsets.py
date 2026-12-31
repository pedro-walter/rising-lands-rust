#!/usr/bin/env python3
"""Finds raw offsets into the unit, building and player records, their member lists and type tables, and into
the records of the computer clans (P6-20, P6-21, P6-36, P6-22).

The records are read and written through the fields named in `units.rs`, `buildings.rs`, `players.rs`, `ai.rs`
and `waves.rs` of `crates/rl-game/src/layout`, which the structs of `buildings/table.rs`, `players.rs` and `units/table.rs` own (P6-33 to P6-76): the
compiler does not notice an offset added to a plain address. This check does. In every function it
follows the plain addresses of these records (`UNITS_PTR.get(..)`, `unit(..).addr`, `UnitStats::BASE`,
a number that lies in a table, a function that returns one, a parameter that is given one somewhere)
and reports each offset added to one.

It also counts where the code takes the address that the original has for a unit, a building or a list (`.address()`
and its like, P6-62, P6-75): ports get the unit, the building or a handle of a list, a sound's place or a saved occupant. The
compiler sees to it that nobody takes one in another way (`view!`: owned, P6-63, P6-76).

It works on names, not on types, so it can miss an address that takes another way (through a stack
slot, say). What it reports and must stay is in ALLOWED, with the reason.

    tools/unit_offsets.py            # exit 1 when there is an offset that is not allowed
    tools/unit_offsets.py --count    # a count per file, tests apart, nothing allowed
    tools/unit_offsets.py --src DIR  # another tree's crates/rl-game/src
"""
import argparse
import collections
import pathlib
import re
import sys

SRC = pathlib.Path(__file__).resolve().parent.parent / "crates/rl-game/src"

# (file, function): (how many, why)
ALLOWED = {
    ("ai/saveload_tests.rs", "scribble"): (2, "fills any block of memory, whatever it holds"),
    ("buildings/helper_tests.rs", "static_tables_and_address_helpers"): (2, "two ports that return an address, compared with the original's"),
    ("buildings/helper_tests.rs", "progress_percentages_and_footprints"): (1, "the same: the address is left in the upper half of EAX"),
    ("groups/tests.rs", "an_address_in_a_register_tells_whose_list_it_is"): (6, "handles, compared with the original's addresses"),
    ("buildings/table_tests.rs", "the_last_clans_counts_go_on_in_the_first_building"): (1, "where the counts reach in the original"),
    ("buildings/table_tests.rs", "the_offsets_by_name"): (3, "the fields' offsets, compared with the names"),
    ("buildings/table_tests.rs", "an_address_that_is_no_handles_reads_the_structs"): (8, "addresses that are no handle's, against a plain memory"),
    ("buildings/table_tests.rs", "records_without_a_place_in_the_table_are_in_memory"): (2, "looks at the memory after the records"),
    ("difftest/moved_tests.rs", "a_building_past_the_table_is_a_list_of_the_clans"): (2, "a made-up recording: the original's addresses"),
    ("difftest/moved_tests.rs", "a_port_that_still_uses_a_building_in_memory_fails"): (1, "the same"),
    ("difftest/moved_tests.rs", "changes_a_building_at_the_old_place"): (1, "the mistake that the test is about"),
    ("map/regions.rs", "a_saved_occupant_lies_in_its_building_or_unit"): (6, "the same"),
    ("sound/tests.rs", "a_channel_index_is_kept_by_its_building_or_unit"): (5, "the same"),
    ("savefile.rs", "read_units_resetting"): (1, "the host reads the second half of a record from the file, in the original's memory"),
    ("players.rs", "in_memory"): (1, "a whole record out of the original's memory, for the host"),
    ("players.rs", "change_in_memory"): (1, "the same, back into it"),
    ("players.rs", "beyond"): (1, "a clan without a record: the memory after the records"),
    ("difftest/moved_tests.rs", "changes_a_unit_at_the_old_place"): (1, "a port that does what none may do any more"),
    ("map/regions.rs", "a_saved_occupant_lies_in_its_building_or_unit"): (7, "handles, compared with the original's addresses"),
    ("sound/tests.rs", "a_channel_index_is_kept_by_its_building_or_unit"): (6, "the same"),
    ("units/table.rs", "touches"): (1, "the last byte of any place, to compare it with the table's"),
    ("units/table_tests.rs", "a_freed_table_is_left_in_its_block"): (3, "the block after the table is freed"),
    ("units/tables.rs", "free_tables_releases_every_table_row_and_block"): (2, "the same, and the new block"),
    ("units/table_tests.rs", "a_port_that_reads_a_unit_in_memory_stops_a_test"): (1, "what none may do any more"),
    ("units/table_tests.rs", "a_units_list_goes_out_and_comes_back"): (1, "a handle, compared with the original's address"),
    ("units/table_tests.rs", "the_offsets_by_name"): (3, "the handles' addresses, compared with the fields'"),
    ("players.rs", "load"): (1, "the rows of the file, in the original's memory"),
    ("players.rs", "save"): (1, "the same"),
    ("players/tests.rs", "a_clan_without_a_record_has_the_bytes_after_the_records"): (4, "looks at the memory after the records"),
}

# Where the code takes the address that the original has for a unit, a building, a clan's list or a member list, and does
# more with it than keep its upper bytes in a register's (P6-62, P6-75). No port reads or writes a record by one. (file, function):
# (how many, why)
JUNK = "left over in ESI or EDI, as in the original: its upper half goes into a result, for a few types EDI is a column"
ENTRY = "a unit's, in ECX, which `entry_field` gives back for a field that it does not know: not here"
LEFT = "a unit's, left over in a register that `occupy` or `vacate` may leave in the stack or in a result"
CALLED = "EBX of a call by `Ctx::call`, for the original's stack: the port turns it into the unit again (`FromReg::from_call`)"
ADDRESSES = {
    ("groups.rs", "address"): (3, "the handle's own"),
    ("groups.rs", "into_call"): (1, "the register of a recorded call"),
    ("groups.rs", "has_plain_unit"): (1, "what the scan leaves in EAX"),
    ("sound.rs", "address"): (2, "the handle's own"),
    ("sound.rs", "into_call"): (1, "the register of a recorded call"),
    ("sound.rs", "start_channel"): (2, "a channel remembers the place of its index, in memory and in the hashes"),
    ("map/regions.rs", "address"): (2, "the handle's own"),
    ("map/regions.rs", "into_call"): (1, "the register of a recorded call"),
    ("savegame.rs", "read_buildings"): (1, "the host reads the file into the record, in the original's memory"),
    ("savegame.rs", "write_parts"): (1, "the same, to the file"),
    ("input/slot_row.rs", "handle"): (1, "whether there is a list: a clan's row of the heap table may be null"),
    ("ai/squad_steps.rs", "grant_workers"): (1, "EBX, which `has_room` reads for no unit"),
    ("ai/war.rs", "add_worker"): (1, "the same"),
    ("buildings.rs", "kind"): (1, "the offset in the table, its upper bytes"),
    ("buildings/crew.rs", "step"): (1, JUNK),
    ("buildings/crew.rs", "finish"): (1, JUNK),
    ("buildings/events.rs", "remove_building"): (1, JUNK),
    ("buildings/orders.rs", "order_unit_in"): (1, JUNK),
    ("buildings/traffic.rs", "finish_training"): (1, JUNK),
    ("buildings/training.rs", "feed_group_units"): (2, JUNK),
    ("buildings/kind_step.rs", "fire"): (1, "left over in ESI: an offset of the shot for a facing that is none, as in the original"),
    ("units/work.rs", "k5_work"): (1, ENTRY),
    ("units/init.rs", "init_fields"): (1, ENTRY),
    ("units/orders.rs", "in_reach_reg"): (2, ENTRY),
    ("units/unit_step.rs", "common"): (4, f"{ENTRY}; {LEFT}"),
    ("units/unit_step.rs", "dead"): (2, LEFT),
    ("units/unit_step.rs", "dispatch"): (2, LEFT),
    ("units/unit_step.rs", "enter"): (1, LEFT),
    ("units/unit_step.rs", "order"): (1, LEFT),
    ("units/work.rs", "land"): (1, LEFT),
    ("units/events.rs", "group_action"): (1, LEFT),
    ("units/orders.rs", "pushes_aside"): (2, "what the original leaves in EAX, the result's upper bytes"),
    ("ai/unit_events.rs", "unit_retarget"): (1, "what the original leaves in EAX, a result that nobody reads"),
    ("map.rs", "occupant_word"): (1, "what the arithmetic leaves in EAX"),
    ("savefile.rs", "read_units"): (1, "the host reads the file into the record, in the original's memory"),
    ("savefile.rs", "read_units_resetting"): (1, "the same, in two halves"),
    ("savefile.rs", "write_units"): (1, "the same, to the file"),
    ("units/lifecycle.rs", "flee_to_storage"): (1, CALLED),
    ("units/walk.rs", "kill_body"): (1, CALLED),
    ("units/walk.rs", "move_tick_body"): (1, CALLED),
    ("units/walk.rs", "tick_timer_body"): (1, CALLED),
    ("units/work.rs", "alert"): (1, CALLED),
}

# The computer clans: their state, economy and battles, squads, tasks and the script's nodes, monster waves.
AI = "ClanState|AiClan|AiClanB|AiClanC|AiEcon|AiZone|ZoneTarget|Squad|Task|ScriptNode|WaveTimer|MonsterOrder"
HANDLE = rf"(?:Unit|MemberList|List|ClanList|UnitStats|Building|BuildingType|BuildingFootprint|Player|GrudgeEvent|ListHeader|ListEntry|{AI})"
BASES = rf"(?:UnitStats|Building|BuildingType|BuildingFootprint|GrudgeEvent|HostileActs|PairFlag|{AI})::BASE"
# Their tables that are no records: each has an `addr`, like a record. TASK_LISTS is an address itself.
ARRAYS = "SQUAD_HEADS|CLAN_STATE_TAIL|TASKS_HEADER|SCRIPT_ENTRIES|SITE_COUNT|SITE_TILES|SITE_MASKS|SITE_OCCUPANTS|AI_RADII"
ARRAYS += "|AI_WEIGHTS|AI_PLANNER_VALUES|WAVE_UNITS|WAVE_SIZES|TARGET_CHANCES|MONSTERS_GATHERED|MONSTER_LOST|WAVE_TIMER_COUNT"
# The tables at a fixed address: an address written as a number that lies in one is a raw offset too.
TABLES = [(0x4965AE, 26 * 0x32), (0x49A0C8, 1000 * 0x114), (0x4DD6E8, 4 * 0x8F0), (0x495D8C, 22 * 0x34)]
# The new game flag and local clan, the hostile acts and the pointers, the pair flags, thefts left, grudge events (P6-36).
TABLES += [(0x508040, 0x70), (0x5080B0, 0x40), (0x4E19BC, 4), (0x497288, 22 * 16)]
# Waves and orders, the building sites, tasks to script entries, clan states to planner values (P6-22).
TABLES += [(0x50A9BC, 0x50B18C - 0x50A9BC), (0x50B18C, 0x50C612 - 0x50B18C), (0x512320, 0x51A7A0 - 0x512320), (0x51A98C, 0x521368 - 0x51A98C)]
# A number that may be an address: `0x51ba80`, also `0x51ba80_u32` and `0x0051_ba80`.
NUMBER = r"0x(?:00)?[0-9a-f]{2}_?[0-9a-f]{4}(?:_?u32)?\b"
# The methods that make a record of a record; `target(ctx)` and `entry(ctx)` read a field.
# The methods that give a unit's, a building's, a clan list's or a list's address in the original (P6-62).
ADDRESS = r"\.(?:address|members_address|load_address|sound_address)\((?:&?ctx)?\)"
METHOD = r"\.(?:target\((?!ctx)|entry\(ctx, )"
LAYOUT = set()
CALL = re.compile(r"(?<![\w.])((?:\w+::)*\w+)\(")
FN = re.compile(r"^([ ]*)(?:pub(?:\([^)]*\))? )?(?:const )?fn (\w+)(?:<[^>]*>)?\(", re.M)


def in_table(number):
    """Whether a hexadecimal literal is an address in one of [`TABLES`]."""
    n = int(re.sub(r"_|u32$", "", number), 16)
    return any(at <= n < at + size for at, size in TABLES)


def blank(text):
    """The text without comments, strings and character literals, of the same length and lines."""
    rx = re.compile(r'//[^\n]*|/\*.*?\*/|b?r#".*?"#|b?"(?:\\.|[^"\\])*"|\'(?:\\.|[^\'\\])\'', re.S)
    return rx.sub(lambda m: re.sub(r"[^\n]", " ", m[0]), text)


def closing(s, i):
    """The index of the bracket that closes the one at `i`."""
    depth = 0
    for j in range(i, len(s)):
        depth += s[j] in "([{"
        depth -= s[j] in ")]}"
        if depth == 0:
            return j
    return len(s) - 1


def split(s):
    """The parts of `s` between its top-level commas."""
    out, depth, at = [], 0, 0
    for i, c in enumerate(s):
        depth += c in "([{"
        depth -= c in ")]}"
        if c == "," and depth == 0:
            out.append(s[at:i].strip())
            at = i + 1
    return [p for p in out + [s[at:].strip()] if p]


class Fields:
    """The struct fields of a file: records' handles, plain dwords, and those that hold a record's address."""

    def __init__(self, handles, plain, raw):
        self.handles, self.plain, self.raw = handles, plain, raw


class Fn:
    def __init__(self, path, name, params, ret, body, line, test):
        self.path, self.name, self.ret, self.body, self.line, self.test = path, name, ret, body, line, test
        self.params = [p.split(":", 1) for p in split(params) if ":" in p]
        self.params = [(a.replace("mut ", "").strip(), b.strip()) for a, b in self.params]
        # The ports of `groups.rs` work on a member list, also the ones that only get a building's today.
        self.raw_params = {"list"} if path == "groups.rs" else set()


def functions(path, text):
    code = blank(text)
    tests = code.find("#[cfg(test)]\nmod tests {")
    in_test_file = re.search(r"(^|/)(tests|test_\w+|\w+_tests)\.rs$", path) is not None
    for m in FN.finditer(code):
        p = m.end() - 1
        q = closing(code, p)
        brace = re.compile(r"[{;]").search(code, q)
        if not brace or brace[0] == ";":
            continue
        end = closing(code, brace.start())
        ret = code[q + 1 : brace.start()].replace("->", "").strip()
        test = in_test_file or (tests >= 0 and m.start() > tests)
        yield Fn(path, m[2], code[p + 1 : q], ret, code[brace.start() : end + 1], brace.start(), test), code


def analyse(src):
    fns, codes = [], {}
    for p in sorted(src.rglob("*.rs")):
        rel = p.relative_to(src).as_posix()
        if rel.startswith("layout/"):
            # Its functions that give a record: `ai_zone`, `task_list`, `player`. Methods are in METHOD.
            LAYOUT.update(m[1] for m in re.finditer(rf"^pub (?:const )?fn (\w+)[^{{;]*-> {HANDLE} \{{", p.read_text(), re.M))
            continue
        for f, code in functions(rel, p.read_text()):
            fns.append(f)
            codes[rel] = code
    by_name = collections.defaultdict(list)
    for f in fns:
        by_name[f.name].append(f)

    def callees(f, path):
        """The functions a call by `path` from `f` may mean: its own file's, else that module's."""
        parts = path.split("::")
        # The C library gets blocks (a whole record to load or save), not fields.
        found = [g for g in by_name.get(parts[-1], []) if not g.path.startswith("crt/")]
        if len(parts) == 1:
            own = [g for g in found if g.path == f.path]
            if own or len(found) == 1:
                return own or found
            use = re.search(rf"(\w+)::(?:{parts[0]}\b|\{{[^}}]*\b{parts[0]}\b)", uses[f.path])
            if use is None:
                # `use super::*` in a file of tests, or the helpers of another module by `use ..::name::*`.
                parent = re.sub(r"(/tests|_tests)\.rs$", ".rs", f.path)
                globs = {parent} | {f"{m}.rs" for m in re.findall(r"(\w+)::\*", uses[f.path])}
                near = [g for g in found if g.path in globs or g.path.split("/")[-1] in globs]
                # Else a name that means a record wherever it is defined.
                return near or (found if all(re.fullmatch(HANDLE, g.ret) for g in found) else [])
            parts = [use[1], parts[0]]
        mod = parts[-2]
        near = [g for g in found if re.search(rf"(^|/){mod}(\.rs$|/)", g.path)]
        return near if near else (found if len(found) == 1 else [])

    uses = {p: " ".join(re.findall(r"\buse [^;]*;", c)) for p, c in codes.items()}
    fields = {}
    for p, c in codes.items():
        structs = re.findall(r"\bstruct \w+(?:<[^>]*>)? \{([^}]*)\}", c)
        typed = [re.sub(r"^pub(\([^)]*\))? ", "", a.strip()).split(": ") for b in structs for a in b.split(",") if ": " in a]
        fields[p] = Fields({a for a, t in typed if re.fullmatch(HANDLE, t)}, {a for a, t in typed if t == "u32"}, set())
        consts = re.finditer(rf"\bconst (\w+): u32 = (?:({NUMBER})|(?:\w+::)*(?:{BASES}|(?:{ARRAYS})\.(?:addr|at)\b|TASK_LISTS\b))", c)
        fields[p].consts = {m[1]: m.start() for m in consts if m[2] is None or in_table(m[2])}
    returns_raw, hits = set(), {}
    while True:
        before = (len(returns_raw), sum(len(f.raw_params) for f in fns), sum(map(len, hits.values())), sum(len(x.raw) for x in fields.values()))
        for f in fns:
            hits[id(f)] = scan(f, callees, returns_raw, fields[f.path])
        if before == (len(returns_raw), sum(len(f.raw_params) for f in fns), sum(map(len, hits.values())), sum(len(x.raw) for x in fields.values())):
            break
    out = []
    # A name for the address of a table counts too.
    for p, x in fields.items():
        out += [(p, codes[p].count("\n", 0, at) + 1, name, False) for name, at in x.consts.items()]
    for f in fns:
        for at in sorted(hits[id(f)]):
            code = codes[f.path]
            line = code.count("\n", 0, f.line + at) + 1
            out.append((f.path, line, f.name, f.test))
    return out


def addresses(src):
    """The uses of a unit's, a building's or a list's address in the code, but for those that keep only upper bytes."""
    out = collections.defaultdict(list)
    for p in sorted(src.rglob("*.rs")):
        rel = p.relative_to(src).as_posix()
        if rel.startswith("layout/"):
            continue
        for f, code in functions(rel, p.read_text()):
            for m in re.finditer(rf"{ADDRESS}|\.(?:slot|saved_occupant)_address\(", f.body):
                if not f.test and not re.match(r"\s*& (?:!0xff|0xffff_0000)\b", f.body[m.end() :]):
                    out[rel, f.name].append(code.count("\n", 0, f.line + m.start()) + 1)
    return out


def scan(f, callees, returns_raw, fields):
    s = f.body
    handles = {n for n, t in f.params if re.fullmatch(HANDLE, t)} | set(ARRAYS.split("|"))
    raw = set(f.raw_params) | set(fields.consts) | {"TASK_LISTS"}
    closures = set()

    def from_layout(path):
        """Whether a call by `path` is one of [`LAYOUT`], and not of a function of the same name in the file."""
        name = path.split("::")[-1]
        return name in LAYOUT and (path != name or not any(g.path == f.path for g in callees(f, path)))

    def kind(e):
        """`h` for an expression that is a record's handle, `r` for one that is its plain address."""
        e = e.strip().rstrip(";").strip()
        if e in handles:
            return "h"
        if e in raw:
            return "r"
        e = re.sub(rf"^(?:\w+::)+(?=(?:{ARRAYS}|TASK_LISTS)\b)", "", e)
        m = re.match(rf"(?:{ARRAYS})\.at\(", e)
        if m:
            return tail("r", e[closing(e, m.end() - 1) + 1 :])
        m = re.match(r"(?:self|\w)\.(\w+)(?=$|\.(?:addr|address|members_address|sound_address|load|members|offset|wrapping_add)\b| \+)", e)
        if m and m[1] in fields.handles | fields.raw:
            return tail("h" if m[1] in fields.handles else "r", e[m.end() :])
        m = re.match(r"(?:\w+::)*(?:UNITS|(?:SAVED_)?PLAYERS)_PTR\.get\(", e)
        if m:
            return tail("r", e[closing(e, m.end() - 1) + 1 :])
        m = re.match(rf"(?:\w+::)*{BASES}\b", e)
        if m:
            return tail("r", e[m.end() :])
        m = re.match(NUMBER, e)
        if m and in_table(m[0]):
            return tail("r", e[m.end() :])
        m = re.match(rf"(?:\w+::)*{HANDLE}::(?:from_addr|at)\(", e)
        if m:
            return tail("h", e[closing(e, m.end() - 1) + 1 :])
        m = CALL.match(e)
        if m:
            rest = e[closing(e, m.end() - 1) + 1 :]
            if m[1] in closures:
                return tail("r", rest)
            if m[1].split("::")[-1] == "unit" and "ctx" in e[m.end() : m.end() + 8]:
                return tail("h", rest)
            if from_layout(m[1]):
                return tail("h", rest)
            for g in callees(f, m[1]):
                if re.fullmatch(HANDLE, g.ret):
                    return tail("h", rest)
                if id(g) in returns_raw:
                    return tail("r", rest)
            return None
        m = re.match(r"[\w]+(?:\.\w+)*?(?=\.(?:addr|address|members_address|sound_address|load|members|wrapping_add|offset|target|entry)\b| \+)", e)
        if m and m[0] in handles | raw:
            return tail("h" if m[0] in handles else "r", e[m.end() :])
        return None

    def tail(k, rest):
        """What `rest` makes of a handle or an address: the same record, or something else."""
        while rest:
            if k == "h" and (m := re.match(r"\.offset\(", rest)):
                rest = rest[closing(rest, m.end() - 1) + 1 :]
            elif k == "h" and (m := re.match(METHOD, rest)):
                rest = rest[closing(rest, rest.index("(")) + 1 :]
            elif k == "h" and (m := re.match(r"\.(?:load|members)\(\)", rest)):
                rest = rest[m.end() :]
            elif k == "h" and (m := re.match(ADDRESS, rest)):
                k, rest = "r", rest[m.end() :]
            elif k == "h" and re.fullmatch(r"\.addr", rest) or k == "h" and re.match(r"\.addr(?=\.wrap| \+)", rest):
                k, rest = "r", rest[5:]
            elif k == "r" and (m := re.match(r"\.wrapping_add\(", rest)):
                rest = rest[closing(rest, m.end() - 1) + 1 :]
            elif k == "r" and re.match(r" \+ ", rest):
                return "r"
            else:
                return None
        return k

    # The names this function gives to records and addresses, in the order of the text.
    for _ in range(2):
        for m in re.finditer(r"\blet (?:mut )?(\w+)(?:: ([\w:]+))? = ", s):
            e = s[m.end() : end_of(s, m.end())]
            c = re.match(r"(?:move )?\|[^|]*\|(?: -> \w+)? ?(.*)", e, re.S)
            if c:
                k = kind(c[1])
                if k == "r":
                    closures.add(m[1])
                continue
            k = "h" if m[2] and re.fullmatch(HANDLE, m[2]) else kind(e)
            (handles if k == "h" else raw if k == "r" else set()).add(m[1])
    # A loop over records.
    for m in re.finditer(r"\bfor (\w+) in \[([^\[\]]*)\]", s):
        if split(m[2]) and all(kind(e) == "h" for e in split(m[2])):
            handles.add(m[1])
    # A record that a function may return.
    for m in re.finditer(r"\bSome\((?:mut )?(\w+)\) = ((?:\w+::)*\w+)\(", s):
        for g in callees(f, m[2]):
            if re.fullmatch(rf"Option<{HANDLE}>", g.ret):
                handles.add(m[1])
    # The same by a closure: `squad_at(i).is_none_or(|s| ..)`.
    for m in re.finditer(r"((?:\w+::)*\w+)\([^|{};]*\)\s*\.\w+\((?:move )?\|(?:mut )?(\w+)\|", s):
        for g in callees(f, m[1]):
            if re.fullmatch(rf"Option<{HANDLE}>", g.ret):
                handles.add(m[2])
    # The records an iterator gives.
    each = rf"\.map\((?:\w+::)*{HANDLE}::(?:at|from_addr)\)"
    handles |= {m[1] for m in re.finditer(rf"\bfor (\w+) in [^{{}};]*{each}", s)}
    handles |= {m[1] for m in re.finditer(rf"{each}\s*\.\w+\((?:move )?\|&?(\w+)\|", s)}
    # Closure parameters, and the parts of a tuple that a function returns.
    handles |= set(re.findall(rf"\b(\w+): {HANDLE}\b(?!::)", s))
    for m in re.finditer(r"\blet \(([^()]*)\) = ((?:\w+::)*\w+)\(", s):
        for g in callees(f, m[2]):
            if g.ret.startswith("("):
                handles |= {n.replace("mut ", "") for n, t in zip(split(m[1]), split(g.ret[1:-1])) if re.fullmatch(HANDLE, t)}
    # A name that is a handle in one place and something else in another is judged by its use.
    raw -= handles
    if f.ret == "u32" and f.name not in ("get",):
        last = s[1:-1].strip().split(";")[-1].strip()
        if kind(last) == "r":
            returns_raw.add(id(f))

    # The fields of a struct it makes.
    for m in re.finditer(r"\b(\w+)(?:: ([^,{}|]+))?(?=[,}]| \})", s):
        if m[1] in fields.plain and kind(m[2] or m[1]) == "r":
            fields.raw.add(m[1])

    # The arguments it gives to others.
    for m in CALL.finditer(s):
        for g in callees(f, m[1]):
            for a, (n, t) in zip(split(s[m.end() : closing(s, m.end() - 1)]), g.params):
                if t == "u32" and kind(a) == "r":
                    g.raw_params.add(n)

    # An offset added to an address: each access counts once, at the start of its address.
    hits = set()
    names = "|".join(sorted(map(re.escape, raw | closures), key=len, reverse=True))
    starts = [r"(?:\w+::)*(?:UNITS|(?:SAVED_)?PLAYERS)_PTR\.get\(", rf"(?:\w+::)*{BASES}\b", rf"\w+(?:\.(?:load|members)\(\))?(?:\.addr\b|{ADDRESS})"]
    starts += [rf"(?:\w+::)*(?:{ARRAYS})\.at\(", r"(?:\w+::)+TASK_LISTS\b", rf"(?:\w+::)+(?:{ARRAYS})\.addr\b"]
    starts += [rf"(?:\w+::)*(?:unit|{HANDLE}::(?:from_addr|at))\("]
    starts.append(rf"(?:{'|'.join(sorted(map(re.escape, handles), key=len, reverse=True))})(?=\.offset\(|{METHOD})")
    if fields.handles:
        starts.append(rf"(?:self|\w)\.(?:{'|'.join(fields.handles)})(?:\.(?:load|members)\(\))?(?:\.addr\b|{ADDRESS})")
    if fields.raw:
        starts.append(rf"(?:self|\w)\.(?:{'|'.join(fields.raw)})\b(?!\()")
    calls = {m[1] for m in CALL.finditer(s) if from_layout(m[1]) or any(id(g) in returns_raw or re.fullmatch(HANDLE, g.ret) for g in callees(f, m[1]))}
    starts += [re.escape(c) + r"\(" for c in calls]
    starts += [n for n in re.findall(r"\b" + NUMBER, s) if in_table(n)]
    if names:
        starts.append(rf"(?:{names})\b(?!\()" + (r"|(?:" + "|".join(closures) + r")\(" if closures else ""))
    for m in re.finditer(r"(?<![\w.:])(?:" + "|".join(starts) + ")", s):
        i = m.end()
        if m[0].endswith("("):
            i = closing(s, i - 1) + 1
        head = s[m.start() : i]
        while n := re.match(rf"\.offset\(|\.(?:load|members)\(|{METHOD}", s[i:]):
            i = closing(s, s.index("(", i)) + 1
        if n := re.match(ADDRESS, s[i:]):
            i += n.end()
        elif s.startswith(".addr", i) and not re.match(r"\w", s[i + 5 : i + 6]):
            i += 5
        if kind(s[m.start() : i]) != "r":
            continue
        # A record's own place in the table is no offset into it.
        first = True
        while n := re.match(r"\s*\.wrapping_add\(| \+ ", s[i:]):
            if n[0].endswith("("):
                j = closing(s, i + n.end() - 1)
                term, i = s[i + n.end() : j], j + 1
            else:
                j = i + n.end()
                t = re.compile(r"(?:[\w.:]+(?:\([^()]*\))?|\([^()]*\))(?: as \w+)?(?: \* (?:[\w:]+|\([^()]*\)))*").match(s, j)
                term, i = (t[0], t.end()) if t else (s[j : j + 20], j + 1)
            place = re.search(r"STRIDE|0x114|0x3[24]\b|\* (?:69|52)\b|^off$|^rec$|^stride as u32$", term) is not None
            if not (first and place and not re.search(r"STRIDE \+|\+ (0x)?[0-9a-f]+$", term)) or "count" in head or head.startswith("0x") or head in fields.consts:
                hits.add(m.start())
            elif "S_PTR" in head or "BASE" in head:
                hits.add(m.start())
            first = False
        if re.match(rf"\s*\.wrapping_sub\((?!{NUMBER})\d|\s* - (?!{NUMBER})\d", s[i:]):
            hits.add(m.start())
    # The other way round: an address added to an offset.
    if raw:
        for m in re.finditer(rf"(?:\.wrapping_add\(| \+ )(?:{'|'.join(sorted(map(re.escape, raw), key=len, reverse=True))})\b(?![(.])", s):
            hits.add(m.start())
    return hits


def end_of(s, i):
    """The end of the statement that starts at `i`."""
    depth = 0
    for j in range(i, len(s)):
        depth += s[j] in "([{"
        depth -= s[j] in ")]}"
        if depth < 0 or (depth == 0 and s[j] == ";"):
            return j
    return len(s)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--count", action="store_true")
    ap.add_argument("--src", type=pathlib.Path, default=SRC)
    args = ap.parse_args()
    found = analyse(args.src)
    if args.count:
        per = collections.Counter((p, t) for p, _, _, t in found)
        for (p, t), n in sorted(per.items()):
            print(f"{n:5}  {p}{'  (tests)' if t else ''}")
        tests = sum(1 for f in found if f[3])
        print(f"{len(found):5}  in all: {len(found) - tests} in the code, {tests} in tests")
        return 0
    per = collections.defaultdict(list)
    for path, line, name, _ in found:
        per[path, name].append(line)
    bad = 0
    for key, lines in sorted(per.items()):
        if len(lines) > ALLOWED.get(key, (0, ""))[0]:
            bad += 1
            print(f"{key[0]}:{','.join(map(str, lines))}: {key[1]}: raw offset into a unit, building, player or computer clan's record; use a field of layout/units.rs, buildings.rs, players.rs, ai.rs or waves.rs")
    for key, (n, _) in sorted(ALLOWED.items()):
        if len(per.get(key, [])) < n:
            bad += 1
            print(f"{key[0]}: {key[1]}: ALLOWED says {n}, {len(per.get(key, []))} found; lower it in {pathlib.Path(__file__).name}")
    taken = addresses(args.src)
    for key in sorted(taken.keys() | ADDRESSES.keys()):
        n, want = len(taken.get(key, [])), ADDRESSES.get(key, (0, ""))[0]
        if n != want:
            bad += 1
            print(f"{key[0]}:{','.join(map(str, taken.get(key, [])))}: {key[1]}: takes {n} addresses of units, buildings or lists, ADDRESSES says {want}; pass the unit, the building or the `List`, `IndexPlace`, `SavedOccupant`")
    if not bad:
        print(f"no raw offset into a unit, building, player or computer clan's record outside layout/ ({sum(n for n, _ in ALLOWED.values())} allowed)")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
