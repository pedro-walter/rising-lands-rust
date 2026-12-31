//! Debug console: commands that poke the running game's memory (stockpile, cheats, ...).
//! Opened with the key left of `1` in the window, or from scripts with `dbg <command>`.

use crate::core::{AsCore, Console, Core, rd_bytes, rd32, wr_bytes, wr32};
use rl_game::layout::economy::StockEntry;
use rl_game::players;
use rl_game::rules::Rules;
use rl_host::dplay::Message;

/// Per-player resource table: 8-byte entries indexed `player * 4 + kind`, current amount at +2 (u16).
const RES_TABLE: u32 = StockEntry::BASE;
const RES_NAMES: [&str; 4] = ["metal", "comida", "pedra", "extra"];

fn res_addr(kind: u32, player: u32) -> u32 {
    RES_TABLE + (player * 4 + kind) * 8 + 2
}

fn kind_of(s: &str) -> Option<u32> {
    match s {
        "0" | "metal" | "scrap" | "restos" => Some(0),
        "1" | "food" | "comida" => Some(1),
        "2" | "stone" | "pedra" | "pedras" => Some(2),
        "3" | "extra" => Some(3),
        _ => None,
    }
}

fn set_u16(m: &mut (impl AsCore + ?Sized), addr: u32, v: u16) {
    wr_bytes(m, addr, &v.to_le_bytes());
}

pub const HELP: &str = "res <metal|comida|pedra|all> <n> [jogador] | tech [area n [jogador]] | instant [on|off] | spawn <tipo> [x y] [jogador] | tab <addr> <tam> <n> [deref] | peek <addr> [n] | poke <addr> <valor> [1|2|4] | str <addr> <texto> | clas | att <a> <b> [valor] | ally <a> <b> [0|1] | purge [jogador] | rally [<predio> <x> <y>|<predio> no <predio>|<predio> nada] | queue [<predio> add <unidade>|<predio> del <lugar>|<predio> repeat <on|off>] | owner <de> <para> [tipo] | diplo <proponente> <ia> | aiexec <jogador> [n] | grudge <vitima> <ofensor> <evento> | steal <unidade> <predio> <0-3> | call <addr> [eax edx ebx ecx] [pilha...] [esi=v] [edi=v] | dp <join id [nome] | left id | lost | host | cmd de comando [args...] | msg de para bytes...> | rules [original|fixed|fixed-no-c40] | skirmish <mapa> [1-3] [easy|normal|hard|comida/pedra] [tech] [monsters] | snap | diff | save <arquivo> | help";

/// Memory snapshot taken by `snap`, for `diff` (region start, bytes).
static SNAP: std::sync::Mutex<Vec<(u64, Vec<u8>)>> = std::sync::Mutex::new(Vec::new());

fn hex(s: &str) -> Option<u32> {
    u32::from_str_radix(s.trim_start_matches("0x"), 16).ok()
}

/// Guest regions worth diffing (the game's data, not the 512 MB heap window).
fn data_regions(c: &Core) -> Vec<(u64, usize)> {
    c.ram.iter().filter(|r| r.len() < 0x400_0000).map(|r| (r.base() as u64, r.len() as usize)).collect()
}

/// The guest bytes `[b, b + n)`, if they are all mapped.
fn read_vec(c: &Core, b: u64, n: usize) -> Option<Vec<u8>> {
    let mut v = vec![0; n];
    c.read(b as u32, &mut v).then_some(v)
}

/// Slots of the building table (0x114 bytes each, 1000 of them). Byte +5 is the state (2 = under
/// construction, 5 = finished), byte +8 the building type and, while under construction, the u16
/// at +0xa counts progress up to the type's build time (u16 at `BLD_TIME + type * 0x34`).
const BLD_TABLE: u32 = 0x49a0c8;
const BLD_TIME: u32 = 0x495d90;
const BLD_SLOTS: u32 = 1000;
const BLD_SIZE: u32 = 0x114;

/// Techs: research items per area (0..4), 30 per area. `TECH_DONE` holds, per player (16 bytes) and
/// area, how many items are done; `TECH_TOTAL` is the per-player grand total.
const TECH_DONE: u32 = 0x5080f4;
const TECH_TOTAL: u32 = 0x50871c;
const AREAS: [&str; 4] = ["agricultura", "militar", "civil", "religiao"];

/// Called once per frame: applies the toggles that need to keep acting.
pub fn tick(c: &mut Core) {
    if c.instant_build {
        c.with_memory(finish_buildings);
    }
}

/// `instant`: every building under construction is one tick from its end.
fn finish_buildings(c: &mut Core) {
    let mem = rd_bytes(c, BLD_TABLE, (BLD_SLOTS * BLD_SIZE) as usize);
    for i in 0..BLD_SLOTS {
        let o = (i * BLD_SIZE) as usize;
        if mem[o + 5] == 2 {
            let max = u16::from_le_bytes(rd_bytes(c, BLD_TIME + mem[o + 8] as u32 * 0x34, 2).try_into().unwrap());
            if u16::from_le_bytes([mem[o + 0xa], mem[o + 0xb]]) <= max {
                // One step past the end: the builder's next tick sees it as done.
                set_u16(c, BLD_TABLE + i * BLD_SIZE + 0xa, max + 4);
            }
        }
    }
}

/// The DirectPlay message the arguments of `dp` describe (hex numbers): a player joining or leaving,
/// the session lost, this machine becoming the host, the game's command record (word 0 the command,
/// words 1 to 4 its arguments, a "present" dword at +0xc) or any bytes from player `de` (0: the
/// system). The message goes to this machine's receive queue, as if the network had brought it;
/// nothing is sent.
fn dplay_message(c: &Core, args: &[&str]) -> Option<Message> {
    Some(match args {
        ["join", id, name @ ..] => {
            let players = c.com.dplay.net.players().len() as u32 + 1;
            Message::player_joined(hex(id)?, &name.join(" "), players)
        }
        ["left", id] => Message::player_left(hex(id)?),
        ["lost"] => Message::session_lost(),
        ["host"] => Message::now_host(),
        ["cmd", from, words @ ..] if (1..=5).contains(&words.len()) => {
            let mut data = vec![0u8; 0x10];
            for (i, w) in words.iter().enumerate() {
                data[i * 2..i * 2 + 2].copy_from_slice(&(hex(w)? as u16).to_le_bytes());
            }
            data[0xc] = 1;
            Message { from: hex(from)?, to: 0, data }
        }
        ["msg", from, to, bytes @ ..] if !bytes.is_empty() => {
            let data = bytes.iter().map(|b| u8::from_str_radix(b, 16).ok()).collect::<Option<Vec<u8>>>()?;
            Message { from: hex(from)?, to: hex(to)?, data }
        }
        _ => return None,
    })
}

/// Runs one console command; the returned text is shown to the user.
pub fn run(uc: &mut (impl Console + ?Sized), line: &str) -> String {
    crate::recording::note_command(uc.core_mut(), line);
    crate::lockstep::note_command(uc.core_mut(), line);
    // The commands work on guest memory; the ports they call get the structs ([`Console`]).
    let exported = uc.core_mut().export_state();
    let out = run_in_memory(uc, line);
    crate::recording::after_step(uc.core_mut());
    if exported {
        uc.core_mut().import_state();
    }
    if let Some(rest) = line.trim_start().strip_prefix("skirmish ") {
        return start_skirmish(uc.core_mut(), rest);
    }
    out
}

/// `skirmish <map> [rivals] [level] [tech] [monsters]`: starts a skirmish from a menu screen (P6-48).
fn start_skirmish(c: &mut Core, args: &str) -> String {
    use rl_game::{layout::SCREEN_ID, skirmish};
    let Some(setup) = skirmish::Setup::parse(args) else {
        let maps: Vec<_> = skirmish::maps().collect();
        return format!("USO: skirmish <{}> [1-3] [easy|normal|hard|comida/pedra] [tech] [monsters]", maps.join("|"));
    };
    // The menus, but for the lobby, which holds a session.
    if !matches!(rd_bytes(c, SCREEN_ID.addr, 1)[0], 2 | 3 | 0x11) || !c.bridge.is_owned() {
        return "SO NO MENU PRINCIPAL".into();
    }
    c.bridge.state_mut().skirmish = Some(setup);
    wr_bytes(c, SCREEN_ID.addr, &[0]);
    format!("{setup:?}")
}

fn run_in_memory(uc: &mut (impl Console + ?Sized), line: &str) -> String {
    let w: Vec<&str> = line.split_whitespace().collect();
    match w.as_slice() {
        ["res", what, n, rest @ ..] => {
            let Ok(n) = n.parse::<u16>() else { return "QUANTIDADE INVALIDA".into() };
            let player: u32 = rest.first().and_then(|p| p.parse().ok()).unwrap_or(0);
            let kinds: Vec<u32> = if *what == "all" { (0..4).collect() } else { kind_of(what).into_iter().collect() };
            if kinds.is_empty() {
                return format!("RECURSO DESCONHECIDO: {what}");
            }
            for k in &kinds {
                set_u16(uc, res_addr(*k, player), n.min(9999));
            }
            format!("{} = {n}", if *what == "all" { "TODOS" } else { what })
        }
        ["res"] => {
            let v: Vec<String> = (0..4)
                .map(|k| {
                    format!(
                        "{} {}",
                        RES_NAMES[k as usize],
                        u16::from_le_bytes(rd_bytes(uc, res_addr(k, 0), 2).try_into().unwrap())
                    )
                })
                .collect();
            v.join(", ")
        }
        ["tech"] => {
            let t = |c: &Core, a| rd_bytes(c, TECH_DONE + a, 1)[0];
            (0..4).map(|a| format!("{} {}", AREAS[a as usize], t(uc.core(), a))).collect::<Vec<_>>().join(", ")
        }
        ["tech", area, n, rest @ ..] => {
            let Some(a) = AREAS.iter().position(|x| x == area).or_else(|| area.parse().ok().filter(|a| *a < 4)) else {
                return format!("AREA: {}", AREAS.join("|"));
            };
            let (Ok(n), player) = (n.parse::<u32>(), rest.first().and_then(|p| p.parse::<u32>().ok()).unwrap_or(0))
            else {
                return "QUANTIDADE INVALIDA".into();
            };
            let n = n.min(30);
            let slot = TECH_DONE + player * 16 + a as u32;
            let cur = rd_bytes(uc, slot, 1)[0] as u32;
            for idx in cur..n {
                if let Err(e) = uc.console_call(0x470f98, [player, idx, a as u32, 1], None, None, &[]) {
                    return e;
                }
            }
            if n > cur {
                wr_bytes(uc, slot, &[n as u8]);
                let tot = rd_bytes(uc, TECH_TOTAL + player, 1)[0] as u32 + (n - cur);
                wr_bytes(uc, TECH_TOTAL + player, &[tot.min(255) as u8]);
            }
            format!("{}: {n} DESCOBERTAS", AREAS[a])
        }
        // Lists the entity table: slot, owner (+4), state (+5), type (+8), tile (+2: y*256+x).
        ["ents"] => {
            let mem = rd_bytes(uc, BLD_TABLE, (BLD_SLOTS * BLD_SIZE) as usize);
            let mut n = 0;
            let mut first_free = None;
            for i in 0..BLD_SLOTS as usize {
                let o = i * BLD_SIZE as usize;
                if mem[o + 5] == 0 {
                    first_free.get_or_insert(i);
                    continue;
                }
                n += 1;
                let tile = u16::from_le_bytes([mem[o + 2], mem[o + 3]]);
                eprintln!(
                    "[ent] {i} owner={} state={} type={} tile=({},{})",
                    mem[o + 4],
                    mem[o + 5],
                    mem[o + 8],
                    tile & 0xff,
                    tile >> 8
                );
            }
            format!("{n} ENTIDADES, PRIMEIRO LIVRE: {first_free:?}")
        }
        // `spawn <type 0-25> [x y] [player]`: create a unit the way a finished training does.
        ["spawn", args @ ..] => {
            let n: Vec<u32> = args.iter().filter_map(|a| a.parse().ok()).collect();
            let Some(&ty) = n.first().filter(|&&t| t < 26) else {
                return "USO: spawn <tipo 0-25> [x y] [jogador]".into();
            };
            let player = n.get(3).copied().unwrap_or(0);
            let (x, y) = if n.len() >= 3 {
                (n[1], n[2])
            } else {
                // Next to the first building when no tile is given.
                let t =
                    u16::from_le_bytes([rd_bytes(uc, BLD_TABLE + 2, 2)[0], rd_bytes(uc, BLD_TABLE + 3, 2)[0]]) as u32;
                ((t & 0xff) + 2, (t >> 8) + 4)
            };
            let base = rd32(uc, 0x4e19a0);
            let Some(slot) = (1..800u32).find(|&i| rd_bytes(uc, base + i * 0x114 + 2, 1)[0] == 0) else {
                return "SEM ESPACO NA TABELA".into();
            };
            let rec = base + slot * 0x114;
            wr_bytes(uc, rec, &[player as u8]);
            wr_bytes(uc, rec + 2, &[7]);
            let tile = (y << 8) | x;
            // Directions run from 1 to 16; the picture for 0 is another one's (a dead unit, "CACHE BLOC
            // TRAME") until the unit turns. The recordings were made with 0 and must stay as they are.
            let facing = u32::from(uc.core().lockstep.is_none());
            for (f, regs) in [
                (0x457b87, [slot, tile, facing, ty]),
                (0x457122, [slot, 1000, 0, 0]),
                (0x4530fd, [slot, 0, 0, 0]),
                (0x44fe42, [slot, tile, 0, 0]),
                (0x445fbc, [slot, tile, 0, 0]),
            ] {
                let r = uc.console_call(f, regs, None, None, &[]);
                if let Err(e) = r {
                    return format!("ERRO EM {f:#x}: {e}");
                }
            }
            format!("UNIDADE {ty} CRIADA NO SLOT {slot} EM ({x},{y})")
        }
        // `tab <hex addr> <stride> <count> [deref]`: dump the non-empty records of a table (deref: the address holds a pointer).
        ["tab", a, stride, count, rest @ ..] => {
            let (Some(mut a), Ok(stride), Ok(count)) = (hex(a), stride.parse::<usize>(), count.parse::<usize>()) else {
                return "USO: tab <addr> <tamanho> <n> [deref]".into();
            };
            if !rest.is_empty() {
                a = rd32(uc, a);
            }
            let mem = rd_bytes(uc, a, stride * count);
            let mut n = 0;
            for (i, rec) in mem.chunks(stride).enumerate() {
                if rec.iter().any(|&b| b != 0 && b != 0xff) {
                    n += 1;
                    eprintln!("[tab] {i}: {rec:02x?}");
                }
            }
            format!("{n} REGISTROS EM {a:#x}")
        }
        // `purge [clan]`: removes every unit of that clan (default 4, the black clan) the way a spent thief goes: the
        // game's own order reset (`FUN_00457058`, AX = slot) and then state 0. For the black clan it also empties the
        // wave bookkeeping (live monsters `0x50b178`, queued squads `0x50b134`, pending actions `0x50ae80`).
        ["purge", rest @ ..] => {
            let Some(owner) = rest.first().map_or(Some(4u8), |a| a.parse().ok()) else {
                return "USO: purge [jogador]".into();
            };
            let base = rd32(uc, 0x4e19a0);
            let mut n = 0;
            for slot in 1..800u32 {
                let rec = base + slot * 0x114;
                let b = rd_bytes(uc, rec, 3);
                if b[0] == owner && b[2] != 0 {
                    let _ = uc.console_call(0x457058, [slot, 0, 0, 0], None, None, &[]);
                    wr_bytes(uc, rec + 2, &[0]);
                    n += 1;
                }
            }
            if owner == 4 {
                wr32(uc, 0x50b178, 0);
                wr_bytes(uc, 0x50b134, &[0]);
                wr32(uc, 0x50ae80, 0);
            }
            format!("{n} unidades removidas (jogador {owner})")
        }
        // `rally <building> <x> <y>`, `rally <building> no <building>`, `rally <building> nada`: sets or clears a rally
        // point (C54) by the order in the player's command record that a click will give, so it goes to every peer of a
        // network game; `rally` lists them.
        ["rally"] => {
            let points = &uc.core().bridge.extra().rally;
            points.iter().for_each(|r| eprintln!("[rally] {r:?}"));
            format!("{} PONTOS DE ENCONTRO", points.len())
        }
        ["rally", building, to @ ..] => {
            use rl_game::buildings::rally::{CLEAR, SET, TO_BUILDING, TO_TILE};
            let n = |s: &str| s.parse::<u32>().ok().filter(|&n| n < BLD_SLOTS);
            let xy = |s: &str| s.parse::<u8>().ok().map(u32::from);
            let order = match to {
                ["nada"] => Some((CLEAR, 0, 0)),
                ["no", other] => n(other).map(|other| (SET, TO_BUILDING, other)),
                [x, y] => xy(x).zip(xy(y)).map(|(x, y)| (SET, TO_TILE, y << 8 | x)),
                _ => None,
            };
            let (Some(building), Some((command, what, value))) = (n(building), order) else {
                return "USO: rally [<predio> <x> <y>|<predio> no <predio>|<predio> nada]".into();
            };
            if !uc.core().rules.has(rl_game::rules::Fix::C54) {
                return "SO COM AS REGRAS CORRIGIDAS".into();
            }
            let me = rd_bytes(uc, rl_game::layout::players::LocalClan::BASE + 1, 1)[0];
            let regs = [me.into(), command.into(), building, what.into()];
            match uc.console_call(0x45ecd4, regs, None, None, &[value, 0]) {
                Ok(_) => "ORDEM DADA".into(),
                Err(e) => e,
            }
        }
        // `queue <building> add <unit>`, `.. del <place>`, `.. repeat <on|off>`: changes the queue of the building's type
        // (C56) by an order in the player's command record, as `rally` does; `queue` lists what is in training there
        // and what waits, the next one first.
        ["queue"] => {
            let queues = uc.core().bridge.extra().queues.clone();
            for q in &queues {
                let busy = (0..BLD_SLOTS).filter_map(|id| {
                    let b = rd_bytes(uc, BLD_TABLE + id * BLD_SIZE, 0x7c);
                    (b[5] != 0 && b[4] == q.clan && b[8] == q.kind && b[0x74] != 0).then_some((id, b[0x7b]))
                });
                let busy: Vec<_> = busy.collect();
                eprintln!("[queue] {q:?} em treino (predio, unidade): {busy:?}");
            }
            format!("{} FILAS", queues.len())
        }
        ["queue", building, what @ ..] => {
            use rl_game::buildings::queue::{ADD, REPEAT, TAKE_OUT};
            const USAGE: &str = "USO: queue [<predio> add <unidade>|<predio> del <lugar>|<predio> repeat <on|off>]";
            let Some(building) = building.parse::<u32>().ok().filter(|&n| n < BLD_SLOTS) else { return USAGE.into() };
            let me = rd_bytes(uc, rl_game::layout::players::LocalClan::BASE + 1, 1)[0];
            let kind = rd_bytes(uc, BLD_TABLE + building * BLD_SIZE + 8, 1)[0];
            let n = |s: &str| s.parse::<u8>().ok();
            let (command, words) = match what {
                ["add", unit] if n(unit).is_some() => (ADD, [building, n(unit).unwrap().into(), 0]),
                ["del", place] if n(place).is_some() => {
                    let place = n(place).unwrap();
                    let queues = &uc.core().bridge.extra().queues;
                    let queue = queues.iter().find(|q| (q.clan, q.kind) == (me, kind));
                    let Some(&unit) = queue.and_then(|q| q.units.get(place as usize)) else {
                        return "NADA NESSE LUGAR".into();
                    };
                    (TAKE_OUT, [kind.into(), place.into(), unit.into()])
                }
                ["repeat", on @ ("on" | "off")] => (REPEAT, [kind.into(), (*on == "on").into(), 0]),
                _ => return USAGE.into(),
            };
            if !uc.core().rules.has(rl_game::rules::Fix::C56) {
                return "SO COM AS REGRAS CORRIGIDAS".into();
            }
            let regs = [me.into(), command.into(), words[0], words[1]];
            match uc.console_call(0x45ecd4, regs, None, None, &[words[2], 0]) {
                Ok(_) => "ORDEM DADA".into(),
                Err(e) => e,
            }
        }
        ["clas"] => {
            let c = uc.core();
            for clan in 0..4u32 {
                let p = players::in_memory(c, clan);
                eprintln!(
                    "[clan] {clan} ctrl={} aliados={:04b} atitude={:?}",
                    p.controller,
                    p.ally_mask & 15,
                    p.attitude
                );
            }
            "OK".into()
        }
        ["att", a, b, rest @ ..] => {
            let (Ok(a), Ok(b)) = (a.parse::<u32>(), b.parse::<u32>()) else { return "USO: att <a> <b> [valor]".into() };
            if a > 3 || b > 3 {
                return "CLA 0-3".into();
            }
            let c = uc.core_mut();
            if let Some(v) = rest.first().and_then(|v| v.parse::<i16>().ok()) {
                players::change_in_memory(c, a, |p| p.attitude[b as usize] = v);
            }
            format!("atitude[{a}][{b}] = {}", players::in_memory(c, a).attitude[b as usize])
        }
        // `owner <from> <to> [type]`: gives every building of clan `from` (optionally only of that type, 9 = wall) to clan `to`.
        // Allied buildings cannot be attacked (FUN_0041a61c), so this frees e.g. the allied walls of mission 23.
        ["owner", from, to, rest @ ..] => {
            let (Ok(from), Ok(to)) = (from.parse::<u8>(), to.parse::<u8>()) else {
                return "USO: owner <de> <para> [tipo]".into();
            };
            let ty = rest.first().and_then(|t| t.parse::<u8>().ok());
            let mut n = 0;
            for i in 0..1000u32 {
                let rec = BLD_TABLE + i * BLD_SIZE;
                let b = rd_bytes(uc, rec, 0x10);
                if b[4] == from && b[5] != 0 && ty.is_none_or(|t| b[8] == t) {
                    wr_bytes(uc, rec + 4, &[to]);
                    n += 1;
                }
            }
            format!("{n} construcoes: dono {from} -> {to}")
        }
        ["ally", a, b, rest @ ..] => {
            let (Ok(a), Ok(b)) = (a.parse::<u32>(), b.parse::<u32>()) else { return "USO: ally <a> <b> [0|1]".into() };
            if a > 3 || b > 3 {
                return "CLA 0-3".into();
            }
            let c = uc.core_mut();
            let mut m = players::in_memory(c, a).ally_mask;
            match rest.first() {
                Some(&"1") => m |= 1 << b,
                Some(&"0") => m &= !(1 << b),
                _ => {}
            }
            players::change_in_memory(c, a, |p| p.ally_mask = m);
            format!("{a} aliado de {b}: {}", m >> b & 1)
        }
        // `grudge <vitima> <ofensor> <evento 0-21>`: fires one of the game's goodwill events (table at 0x497288).
        ["grudge", a, b, e] => {
            let (Ok(a), Ok(b), Ok(e)) = (a.parse::<u32>(), b.parse::<u32>(), e.parse::<u32>()) else {
                return "USO: grudge <vitima> <ofensor> <evento>".into();
            };
            match uc.console_call(0x475118, [a, b, e, 0], None, None, &[]) {
                Ok(_) => "EVENTO APLICADO".into(),
                Err(e) => e,
            }
        }
        // `steal <unidade> <predio> <0-3>`: orders a unit to steal from a building, like the thief command (0-2 resource, 3 technology).
        ["steal", u, b, k] => {
            let (Ok(u), Ok(b), Ok(k)) = (u.parse::<u32>(), b.parse::<u32>(), k.parse::<u32>()) else {
                return "USO: steal <unidade> <predio> <0-3>".into();
            };
            match uc.console_call(0x4456c9, [u, 3, b, k], None, None, &[]) {
                Ok(_) => "ORDEM DE ROUBO DADA".into(),
                Err(e) => e,
            }
        }
        // `save <file>`: what a save would hold now, the game untouched (P6-44).
        ["save", file] => match std::fs::write(file, crate::snapshot::take(uc.core_mut())) {
            Ok(()) => format!("SALVO: {file}"),
            Err(e) => format!("ERRO: {e}"),
        },
        // `call <addr> [eax edx ebx ecx] [stack...] [esi=v] [edi=v]`: runs any guest function (hex numbers) and
        // prints EAX, for tests of game logic. Values past the fourth are pushed as stack arguments.
        ["call", addr, args @ ..] => {
            let usage = || "USO: call <endereco> [eax edx ebx ecx] [pilha...] [esi=v] [edi=v]".to_string();
            let Some(a) = hex(addr) else { return usage() };
            let (mut vals, mut esi, mut edi) = (Vec::new(), None, None);
            for t in args {
                let (r, v) = match t.split_once('=') {
                    Some(("esi", v)) => (Some(&mut esi), v),
                    Some(("edi", v)) => (Some(&mut edi), v),
                    Some(_) => return usage(),
                    None => (None, *t),
                };
                let Some(v) = hex(v) else { return usage() };
                match r {
                    Some(r) => *r = Some(v),
                    None => vals.push(v),
                }
            }
            let mut regs4 = [0u32; 4];
            let n = vals.len().min(4);
            regs4[..n].copy_from_slice(&vals[..n]);
            match uc.console_call(a, regs4, esi, edi, &vals[n..]) {
                Ok(eax) => format!("EAX = {eax:#x}"),
                Err(e) => e,
            }
        }
        // `aiexec <clan> [n]`: runs the AI's command executor on that clan's task list n times (the game only reaches it
        // for clans 1-3 when its build and economy modules are idle, which takes minutes).
        ["aiexec", p, rest @ ..] => {
            let Ok(p) = p.parse::<u32>() else { return "USO: aiexec <jogador> [n]".into() };
            let n: u32 = rest.first().and_then(|n| n.parse().ok()).unwrap_or(1);
            for _ in 0..n {
                if let Err(e) = uc.console_call(0x47d314, [0x5148b0 + p.min(4) * 16, 0, 0, 0], None, None, &[]) {
                    return e;
                }
            }
            format!("EXECUTOR RODOU {n}x")
        }
        // `diplo <proponente> <ia>`: what happens when a messenger of `proponente` enters the sanctuary of the AI clan `ia`.
        ["diplo", a, b] => {
            let (Ok(a), Ok(b)) = (a.parse::<u32>(), b.parse::<u32>()) else {
                return "USO: diplo <proponente> <ia>".into();
            };
            match uc.console_call(0x47fc1b, [a, b, 0, 0], None, None, &[0, 0, 0, 0]) {
                Ok(_) => "PROPOSTA ENVIADA".into(),
                Err(e) => e,
            }
        }
        ["instant", rest @ ..] => {
            let on = !matches!(rest.first(), Some(&"off"));
            uc.core_mut().instant_build = on;
            format!("CONSTRUCAO INSTANTANEA {}", if on { "LIGADA" } else { "DESLIGADA" })
        }
        ["peek", a, rest @ ..] => {
            let (Some(a), n) = (hex(a), rest.first().and_then(|n| n.parse::<usize>().ok()).unwrap_or(16)) else {
                return "ENDERECO INVALIDO".into();
            };
            let b = rd_bytes(uc, a, n.min(512));
            eprintln!("[peek {a:#x}] {b:02x?}");
            b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")
        }
        ["poke", a, v, rest @ ..] => {
            let (Some(a), Ok(v)) = (hex(a), v.parse::<u32>()) else { return "ARGUMENTO INVALIDO".into() };
            let w: usize = rest.first().and_then(|n| n.parse().ok()).unwrap_or(2);
            wr_bytes(uc, a, &v.to_le_bytes()[..w.clamp(1, 4)]);
            format!("{a:#x} = {v}")
        }
        // `str <addr> <text>`: writes the text (words joined by one space) and a 0 at `addr`, e.g. a path for `call`.
        ["str", a, text @ ..] => {
            let Some(a) = hex(a) else { return "ENDERECO INVALIDO".into() };
            let mut b = text.join(" ").into_bytes();
            b.push(0);
            wr_bytes(uc, a, &b);
            format!("{a:#x} = {} BYTES", b.len())
        }
        ["dp", args @ ..] => match dplay_message(uc.core(), args) {
            Some(m) => {
                let queue = &mut uc.core_mut().com.dplay.queue;
                queue.push_back(m);
                format!("MENSAGEM NA FILA ({})", queue.len())
            }
            None => "USO: dp join <id> [nome] | left <id> | lost | host | cmd <de> <comando> [args...] | msg <de> <para> <bytes...>".into(),
        },
        // `rules [profile]`: the rules of the running game, and changes them at once, for trials (P6-53). Nothing
        // is repaired and nothing is kept. Not where others count on the rules: recordings, replays, network games.
        ["rules"] => uc.core().rules.name().into(),
        ["rules", name] => {
            let Some(rules) = Rules::parse(name) else { return "USO: rules [original|fixed|fixed-no-c40]".into() };
            let core = uc.core_mut();
            if core.lockstep.as_ref().is_some_and(|l| l.keeps_rules()) || crate::netsync::in_session(core) {
                return "RECUSADO: GRAVACAO, REPLAY OU JOGO EM REDE".into();
            }
            let old = core.rules;
            if let Err(e) = core.set_rules(rules) {
                return e;
            }
            format!("{} -> {}", old.name(), rules.name())
        }
        ["snap"] => {
            let regs = data_regions(uc.core());
            let snap: Vec<_> =
                regs.iter().filter_map(|&(b, n)| read_vec(uc.core(), b, n).map(|d| (b, d))).collect();
            let total: usize = snap.iter().map(|s| s.1.len()).sum();
            *SNAP.lock().unwrap() = snap;
            format!("SNAP: {} KB", total / 1024)
        }
        // `diff up`: only u16 words that grew by 1..=200; the snapshot is renewed so repeated calls show steady growth.
        ["diff", "up"] => {
            let mut snap = SNAP.lock().unwrap();
            let mut n = 0;
            for (b, old) in snap.iter_mut() {
                let Some(new) = read_vec(uc.core(), *b, old.len()) else { continue };
                for i in (0..old.len().saturating_sub(1)).step_by(2) {
                    let (o, v) = (u16::from_le_bytes([old[i], old[i + 1]]), u16::from_le_bytes([new[i], new[i + 1]]));
                    if v > o && v - o <= 200 && *b < 0xf00_0000 {
                        n += 1;
                        eprintln!("[up] {:#x} {o} -> {v}", *b + i as u64);
                    }
                }
                *old = new;
            }
            format!("UP: {n} PALAVRAS")
        }
        ["diff"] => {
            let snap = SNAP.lock().unwrap();
            let mut n = 0;
            for (b, old) in snap.iter() {
                let Some(new) = read_vec(uc.core(), *b, old.len()) else { continue };
                let mut i = 0;
                while i + 2 <= old.len() {
                    if old[i..i + 2] != new[i..i + 2] {
                        n += 1;
                        if n <= 3000 && *b < 0xf00_0000 {
                            eprintln!(
                                "[diff] {:#x}: {:02x?} -> {:02x?}",
                                b + i as u64,
                                &old[i..(i + 4).min(old.len())],
                                &new[i..(i + 4).min(new.len())]
                            );
                        }
                    }
                    i += 2;
                }
            }
            format!("DIFF: {n} PALAVRAS")
        }
        [] => String::new(),
        _ => format!("COMANDOS: {HELP}"),
    }
}

#[cfg(test)]
mod port_tests {
    /// The flat machine has no guest code: every game function a console command calls must be a port.
    #[test]
    fn the_commands_call_only_ports() {
        let called = [
            0x470f98, // tech
            0x457058, // purge
            0x475118, // grudge
            0x4456c9, // steal
            0x47d314, // aiexec
            0x47fc1b, // diplo
            0x45ecd4, // rally
            0x457b87, 0x457122, 0x4530fd, 0x44fe42, 0x445fbc, // spawn
        ];
        for addr in called {
            assert!(rl_game::port::find(addr).is_some(), "{addr:#x} is called by the console but is no port");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Call, Idle, bare_core};
    use rl_game::layout::players::PLAYERS_PTR;

    /// Guest with player records at 0x590000 and the resource table zeroed.
    fn game() -> Idle {
        let mut m = Idle::new(bare_core());
        PLAYERS_PTR.set(m.core_mut(), 0x59_0000);
        m
    }

    #[test]
    fn parsing_helpers() {
        assert_eq!(hex("0x4e2ea8"), Some(0x4e2ea8));
        assert_eq!(hex("ff"), Some(255));
        assert_eq!(hex("zz"), None);
        assert_eq!(
            [kind_of("scrap"), kind_of("food"), kind_of("pedras"), kind_of("3"), kind_of("x")],
            [Some(0), Some(1), Some(2), Some(3), None]
        );
        assert_eq!(res_addr(1, 2), 0x4e2ea8 + 9 * 8 + 2);
    }

    #[test]
    fn res_sets_and_reads_stock() {
        let mut m = game();
        assert_eq!(run(&mut m, "res comida 50"), "comida = 50");
        assert_eq!(rd_bytes(&m, res_addr(1, 0), 2), 50u16.to_le_bytes());
        assert_eq!(run(&mut m, "res pedra 99999 1"), "QUANTIDADE INVALIDA");
        run(&mut m, "res pedra 20000 1");
        assert_eq!(rd_bytes(&m, res_addr(2, 1), 2), 9999u16.to_le_bytes(), "capped at 9999");
        assert_eq!(run(&mut m, "res all 7"), "TODOS = 7");
        assert_eq!(run(&mut m, "res"), "metal 7, comida 7, pedra 7, extra 7");
        assert_eq!(run(&mut m, "res ouro 1"), "RECURSO DESCONHECIDO: ouro");
    }

    #[test]
    fn a_skirmish_starts_from_the_main_menu_only() {
        use rl_game::{layout::SCREEN_ID, skirmish::Setup};
        let mut m = game();
        m.core_mut().import_state();
        let asked = |m: &Idle| (m.core().bridge.state().skirmish, rd_bytes(m, SCREEN_ID.addr, 1)[0]);
        for (screen, line) in
            [(2, "skirmish"), (2, "skirmish MONDE05"), (0x12, "skirmish CRANE"), (6, "skirmish CRANE")]
        {
            wr_bytes(&mut m, SCREEN_ID.addr, &[screen]);
            run(&mut m, line);
            assert_eq!(asked(&m), (None, screen), "{line} on screen {screen:#x}");
        }
        wr_bytes(&mut m, SCREEN_ID.addr, &[2]);
        run(&mut m, "skirmish crane 1 50/30 tech");
        assert_eq!(asked(&m), (Setup::parse("CRANE 1 50/30 tech"), 0));
    }

    #[test]
    fn peek_and_poke() {
        let mut m = game();
        assert_eq!(run(&mut m, "poke 401000 258 2"), "0x401000 = 258");
        assert_eq!(run(&mut m, "peek 0x401000 4"), "02 01 00 00");
        run(&mut m, "poke 401010 65537 4");
        assert_eq!(rd32(&m, 0x40_1010), 65537);
        run(&mut m, "poke 401020 300 1");
        assert_eq!(rd_bytes(&m, 0x40_1020, 2), [44, 0], "width 1 keeps only the low byte");
        assert_eq!(run(&mut m, "peek zz"), "ENDERECO INVALIDO");
        assert_eq!(run(&mut m, "poke 401000 abc"), "ARGUMENTO INVALIDO");
    }

    #[test]
    fn dp_queues_directplay_messages_and_sends_nothing() {
        use rl_host::dplay::{Network, Objects, SessionInfo};
        /// A network nothing may be sent on.
        struct Quiet;
        impl Network for Quiet {
            fn sessions(&self) -> Vec<SessionInfo> {
                panic!("looked for sessions")
            }
            fn players(&self) -> Vec<(u32, String, bool)> {
                vec![(1, "me".into(), true)]
            }
            fn start_discovery(&self) {
                panic!("discovery")
            }
            fn host(&self, _: SessionInfo) -> Result<(), String> {
                panic!("host")
            }
            fn join(&self, _: &SessionInfo) -> Result<(), String> {
                panic!("join")
            }
            fn create_player(&self, _: &str) -> Result<u32, String> {
                panic!("create_player")
            }
            fn destroy_player(&self, _: u32) {
                panic!("destroy_player")
            }
            fn send(&self, _: u32, _: u32, _: &[u8]) {
                panic!("send")
            }
            fn close(&self) {
                panic!("close")
            }
        }
        let mut m = game();
        m.core.com.dplay = Objects::new(Quiet);
        for line in ["dp join 5 bob x", "dp left 5", "dp lost", "dp host", "dp cmd 5 1c 2 ffff", "dp msg 5 1 0a ff"] {
            assert!(run(&mut m, line).starts_with("MENSAGEM NA FILA ("), "{line}");
        }
        for line in [
            "dp",
            "dp join",
            "dp left zz",
            "dp cmd 5",
            "dp cmd 5 1 2 3 4 5 6",
            "dp cmd zz 1",
            "dp msg 5 1",
            "dp msg 5 1 100",
        ] {
            assert!(run(&mut m, line).starts_with("USO: dp"), "{line}");
        }
        let queue: Vec<Message> = m.core.com.dplay.queue.iter().cloned().collect();
        let record = [0x1c, 0, 2, 0, 0xff, 0xff, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0];
        assert_eq!(
            queue,
            [
                Message::player_joined(5, "bob x", 2),
                Message::player_left(5),
                Message::session_lost(),
                Message::now_host(),
                Message { from: 5, to: 0, data: record.to_vec() },
                Message { from: 5, to: 1, data: vec![10, 255] },
            ]
        );
    }

    #[test]
    fn rules_change_in_a_plain_game_only() {
        let mut m = game();
        assert_eq!(run(&mut m, "rules"), "original");
        assert_eq!(run(&mut m, "rules fixed-no-c40"), "original -> fixed-no-c40");
        assert_eq!(run(&mut m, "rules nope"), "USO: rules [original|fixed|fixed-no-c40]");
        assert_eq!(m.core.rules.name(), "fixed-no-c40");
        // With a network session.
        struct Session;
        impl rl_host::dplay::Network for Session {
            fn sessions(&self) -> Vec<rl_host::dplay::SessionInfo> {
                Vec::new()
            }
            fn players(&self) -> Vec<(u32, String, bool)> {
                vec![(1, "a".into(), true)]
            }
        }
        m.core.com.dplay = rl_host::dplay::Objects::new(Session);
        assert!(run(&mut m, "rules original").starts_with("RECUSADO"));
        // In a replay or a recording, not in a lockstep run that is neither.
        let with = |rec: Option<&str>, record: bool| {
            use crate::lockstep::{Config, Lockstep};
            let dir = std::env::temp_dir().join(format!("rl-rules-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let replay = rec.map(|t| (dir.join("r.rec"), t));
            if let Some((p, t)) = &replay {
                std::fs::write(p, t).unwrap();
            }
            let record = record.then(|| dir.join("w.rec"));
            let cfg = Config { replay: replay.map(|r| r.0), record, fps: 30.0, ..Default::default() };
            let mut m = game();
            m.core.lockstep = Some(Box::new(Lockstep::new(&cfg, vec![]).unwrap()));
            let said = run(&mut m, "rules fixed");
            drop(m);
            std::fs::remove_dir_all(&dir).unwrap();
            said
        };
        assert_eq!(with(None, false), "original -> fixed");
        assert!(with(None, true).starts_with("RECUSADO"));
        assert!(with(Some(crate::lockstep::FORMAT), false).starts_with("RECUSADO"));
    }

    #[test]
    fn str_writes_text_and_nul() {
        let mut m = game();
        wr_bytes(&mut m, 0x40_1030, &[0xff; 8]);
        assert_eq!(run(&mut m, "str 401030 a  b"), "0x401030 = 4 BYTES");
        assert_eq!(rd_bytes(&m, 0x40_1030, 5), *b"a b\0\xff");
        assert_eq!(run(&mut m, "str zz x"), "ENDERECO INVALIDO");
    }

    #[test]
    fn attitude_and_alliance_bits() {
        let mut m = game();
        assert_eq!(run(&mut m, "att 1 2 -30"), "atitude[1][2] = -30");
        assert_eq!(run(&mut m, "att 1 2"), "atitude[1][2] = -30");
        assert_eq!(rd_bytes(&m, 0x59_0000 + 0x14 + 0xc + 4, 2), (-30i16).to_le_bytes());
        assert_eq!(run(&mut m, "ally 0 2 1"), "0 aliado de 2: 1");
        assert_eq!(run(&mut m, "ally 0 3 1"), "0 aliado de 3: 1");
        assert_eq!(rd_bytes(&m, 0x59_0006, 1), [0b1100]);
        assert_eq!(run(&mut m, "ally 0 2 0"), "0 aliado de 2: 0");
        assert_eq!(run(&mut m, "ally 0 3"), "0 aliado de 3: 1");
        assert_eq!(run(&mut m, "att 4 0"), "CLA 0-3");
        assert_eq!(run(&mut m, "ally 0 9"), "CLA 0-3");
        assert_eq!(run(&mut m, "att x y"), "USO: att <a> <b> [valor]");
        assert_eq!(run(&mut m, "clas"), "OK");
    }

    #[test]
    fn instant_toggle_and_tick_finishes_buildings() {
        let mut m = game();
        assert_eq!(run(&mut m, "instant"), "CONSTRUCAO INSTANTANEA LIGADA");
        assert!(m.core.instant_build);
        // Slot 3 under construction (state 2, type 1, progress 0, build time 10).
        let slot = BLD_TABLE + 3 * BLD_SIZE;
        wr_bytes(&mut m, slot + 5, &[2]);
        wr_bytes(&mut m, slot + 8, &[1]);
        wr_bytes(&mut m, BLD_TIME + 0x34, &10u16.to_le_bytes());
        // A finished building must be left alone.
        wr_bytes(&mut m, BLD_TABLE + 5, &[5]);
        tick(m.core_mut());
        assert_eq!(rd_bytes(&m, slot + 0xa, 2), 14u16.to_le_bytes());
        assert_eq!(rd_bytes(&m, BLD_TABLE + 0xa, 2), [0, 0]);
        assert_eq!(run(&mut m, "instant off"), "CONSTRUCAO INSTANTANEA DESLIGADA");
        wr_bytes(&mut m, slot + 0xa, &[0, 0]);
        tick(m.core_mut());
        assert_eq!(rd_bytes(&m, slot + 0xa, 2), [0, 0]);
    }

    #[test]
    fn snapshot_and_diff_count_changed_words() {
        let mut m = game();
        run(&mut m, "snap");
        wr_bytes(&mut m, 0x40_2000, &5u16.to_le_bytes());
        wr_bytes(&mut m, 0x40_2100, &[1, 0, 2, 0]);
        assert_eq!(run(&mut m, "diff up"), "UP: 3 PALAVRAS");
        assert_eq!(run(&mut m, "diff up"), "UP: 0 PALAVRAS", "snapshot is renewed");
        run(&mut m, "snap");
        wr_bytes(&mut m, 0x40_2000, &9u16.to_le_bytes());
        assert_eq!(run(&mut m, "diff"), "DIFF: 1 PALAVRAS");
    }

    #[test]
    fn tab_lists_non_empty_records() {
        let mut m = game();
        wr_bytes(&mut m, 0x40_3008, &[7]);
        assert_eq!(run(&mut m, "tab 403000 8 4"), "1 REGISTROS EM 0x403000");
        wr32(&mut m, 0x40_3100, 0x40_3000);
        assert_eq!(run(&mut m, "tab 403100 8 4 deref"), "1 REGISTROS EM 0x403000");
        assert_eq!(run(&mut m, "tab zz 8 4"), "USO: tab <addr> <tamanho> <n> [deref]");
    }

    #[test]
    fn owner_moves_walls_between_clans() {
        let mut m = game();
        for (i, (own, ty)) in [(3u8, 9u8), (3, 9), (3, 6), (1, 9)].into_iter().enumerate() {
            wr_bytes(&mut m, BLD_TABLE + i as u32 * BLD_SIZE + 4, &[own, 5]);
            wr_bytes(&mut m, BLD_TABLE + i as u32 * BLD_SIZE + 8, &[ty]);
        }
        assert_eq!(run(&mut m, "owner 3 2 9"), "2 construcoes: dono 3 -> 2");
        assert_eq!(rd_bytes(&m, BLD_TABLE + 2 * BLD_SIZE + 4, 1), [3], "other types untouched");
        assert_eq!(rd_bytes(&m, BLD_TABLE + 4, 1), [2]);
        assert_eq!(run(&mut m, "owner x 2"), "USO: owner <de> <para> [tipo]");
    }

    #[test]
    fn ents_reports_used_slots_and_first_free() {
        let mut m = game();
        wr_bytes(&mut m, BLD_TABLE + 5, &[5]);
        assert_eq!(run(&mut m, "ents"), "1 ENTIDADES, PRIMEIRO LIVRE: Some(1)");
    }

    #[test]
    fn usage_errors_and_unknown_commands() {
        let mut m = game();
        assert_eq!(run(&mut m, ""), "");
        assert!(run(&mut m, "nada").starts_with("COMANDOS: res "));
        assert_eq!(run(&mut m, "spawn 99"), "USO: spawn <tipo 0-25> [x y] [jogador]");
        assert_eq!(run(&mut m, "grudge a b c"), "USO: grudge <vitima> <ofensor> <evento>");
        assert_eq!(run(&mut m, "aiexec x"), "USO: aiexec <jogador> [n]");
        assert_eq!(run(&mut m, "diplo a b"), "USO: diplo <proponente> <ia>");
        assert!(run(&mut m, "tech nope 3").starts_with("AREA: "));
        assert_eq!(run(&mut m, "tech agricultura x"), "QUANTIDADE INVALIDA");
        assert_eq!(run(&mut m, "tech"), "agricultura 0, militar 0, civil 0, religiao 0");
    }

    /// The registers of the last console call of `target`.
    fn args_of(m: &Idle, target: u32) -> [u32; 4] {
        m.calls.iter().rev().find(|c| c.target == target).unwrap_or_else(|| panic!("no call of {target:#x}")).regs
    }

    #[test]
    fn grudge_diplo_and_aiexec_call_the_game_with_the_right_arguments() {
        let mut m = game();
        assert_eq!(run(&mut m, "grudge 1 2 9"), "EVENTO APLICADO");
        assert_eq!(args_of(&m, 0x475118), [1, 2, 9, 0]);
        assert_eq!(run(&mut m, "diplo 0 2"), "PROPOSTA ENVIADA");
        assert_eq!(&args_of(&m, 0x47fc1b)[..2], [0, 2]);
        assert_eq!(run(&mut m, "steal 16 0 3"), "ORDEM DE ROUBO DADA");
        assert_eq!(args_of(&m, 0x4456c9), [16, 3, 0, 3], "unit, (unused), building, kind");
        assert_eq!(run(&mut m, "aiexec 2 3"), "EXECUTOR RODOU 3x");
        assert_eq!(args_of(&m, 0x47d314)[0], 0x5148b0 + 2 * 16);
        run(&mut m, "aiexec 9");
        assert_eq!(args_of(&m, 0x47d314)[0], 0x5148b0 + 4 * 16, "the clan index is capped at 4");
    }

    #[test]
    fn call_parses_registers_stack_and_esi_edi() {
        let mut m = game();
        assert_eq!(run(&mut m, "call 47fa88 0 7 0 0 100 edi=20 esi=3"), "EAX = 0x1");
        let call = Call { target: 0x47fa88, regs: [0, 7, 0, 0], esi: Some(3), edi: Some(0x20), stack: vec![0x100] };
        assert_eq!(m.calls, [call]);
        let usage = "USO: call <endereco> [eax edx ebx ecx] [pilha...] [esi=v] [edi=v]";
        assert_eq!(run(&mut m, "call zz"), usage);
        assert_eq!(run(&mut m, "call 47fa88 1 x=2"), usage);
        assert_eq!(m.calls.len(), 1);
    }

    #[test]
    fn game_faults_are_reported_not_fatal() {
        let mut m = game();
        for (target, line) in
            [(0x475118, "grudge 0 1 2"), (0x47fc1b, "diplo 0 1"), (0x47d314, "aiexec 1"), (0x470f98, "tech militar 3")]
        {
            m.fail_at = Some(target);
            assert!(run(&mut m, line).starts_with("falha no jogo"), "{line}");
        }
    }

    #[test]
    fn tech_researches_missing_items_and_updates_the_totals() {
        let mut m = game();
        wr_bytes(&mut m, TECH_DONE + 16 + 1, &[2]); // player 1, area "militar": 2 done
        wr_bytes(&mut m, TECH_TOTAL + 1, &[10]);
        assert_eq!(run(&mut m, "tech militar 5 1"), "militar: 5 DESCOBERTAS");
        assert_eq!(rd_bytes(&m, TECH_DONE + 16 + 1, 1), [5]);
        assert_eq!(rd_bytes(&m, TECH_TOTAL + 1, 1), [13]);
        assert_eq!(args_of(&m, 0x470f98), [1, 4, 1, 1], "the last call researches item 4 of area 1 for player 1");
        // Asking for fewer than already known changes nothing; the count is capped at 30.
        run(&mut m, "tech 1 3 1");
        assert_eq!(rd_bytes(&m, TECH_DONE + 16 + 1, 1), [5]);
        run(&mut m, "tech civil 99");
        assert_eq!(rd_bytes(&m, TECH_DONE + 2, 1), [30]);
        assert_eq!(run(&mut m, "tech"), "agricultura 0, militar 0, civil 30, religiao 0");
    }

    /// The console gives the order of the player here in his record, by the game's own function.
    #[test]
    fn rally_gives_the_order_of_a_click() {
        use rl_game::layout::players::LocalClan;
        let mut m = game();
        m.core_mut().rules = Rules::default();
        assert_eq!(run(&mut m, "rally 7 16 48"), "SO COM AS REGRAS CORRIGIDAS");
        assert!(m.calls.is_empty());
        m.core_mut().rules = Rules::parse("fixed").unwrap();
        wr_bytes(&mut m, LocalClan::BASE + 1, &[1]);
        let cases = [
            ("rally 7 16 48", [1, 0x2b, 7, 0], [0x3010, 0]),
            ("rally 7 no 9", [1, 0x2b, 7, 1], [9, 0]),
            ("rally 7 nada", [1, 0x2c, 7, 0], [0, 0]),
        ];
        for (line, regs, stack) in cases {
            m.calls.clear();
            assert_eq!(run(&mut m, line), "ORDEM DADA", "{line}");
            let [call] = &m.calls[..] else { panic!("{line}") };
            assert_eq!((call.target, call.regs, &call.stack[..]), (0x45ecd4, regs, &stack[..]), "{line}");
        }
        m.calls.clear();
        for line in ["rally 7", "rally 1000 1 1", "rally 7 256 1", "rally 7 no 1000", "rally x nada"] {
            assert!(run(&mut m, line).starts_with("USO"), "{line}");
        }
        assert!(m.calls.is_empty());
        assert_eq!(run(&mut m, "rally"), "0 PONTOS DE ENCONTRO");
    }

    #[test]
    fn queue_gives_the_order_of_a_click() {
        use rl_game::buildings::queue::Queue;
        use rl_game::layout::players::LocalClan;
        let mut m = game();
        m.core_mut().rules = Rules::default();
        assert_eq!(run(&mut m, "queue 7 add 2"), "SO COM AS REGRAS CORRIGIDAS");
        m.core_mut().rules = Rules::parse("fixed").unwrap();
        wr_bytes(&mut m, LocalClan::BASE + 1, &[1]);
        wr_bytes(&mut m, BLD_TABLE + 7 * BLD_SIZE + 8, &[0xd]);
        let queue = |clan, units: &[u8]| Queue { clan, kind: 0xd, units: units.to_vec(), last: None, repeat: false };
        m.core_mut().bridge.extra_mut().queues = vec![queue(0, &[3, 3, 3]), queue(1, &[3, 0x19])];
        let cases = [
            ("queue 7 add 2", [1, 0x2d, 7, 2], [0, 0]),
            ("queue 7 del 1", [1, 0x2e, 0xd, 1], [0x19, 0]),
            ("queue 7 repeat on", [1, 0x2f, 0xd, 1], [0, 0]),
            ("queue 7 repeat off", [1, 0x2f, 0xd, 0], [0, 0]),
        ];
        for (line, regs, stack) in cases {
            m.calls.clear();
            assert_eq!(run(&mut m, line), "ORDEM DADA", "{line}");
            let [call] = &m.calls[..] else { panic!("{line}") };
            assert_eq!((call.target, call.regs, &call.stack[..]), (0x45ecd4, regs, &stack[..]), "{line}");
        }
        m.calls.clear();
        assert_eq!(run(&mut m, "queue 7 del 2"), "NADA NESSE LUGAR");
        for line in ["queue 7", "queue 1000 add 1", "queue 7 add 256", "queue 7 add", "queue 7 repeat", "queue x del 1"]
        {
            assert!(run(&mut m, line).starts_with("USO"), "{line}");
        }
        assert!(m.calls.is_empty());
        assert_eq!(run(&mut m, "queue"), "2 FILAS");
    }

    #[test]
    fn purge_removes_the_units_of_one_clan() {
        let mut m = game();
        let table = 0x50_0000u32;
        wr32(&mut m, 0x4e19a0, table);
        for (slot, owner) in [(1u32, 4u8), (2, 0), (3, 4)] {
            wr_bytes(&mut m, table + slot * 0x114, &[owner]);
            wr_bytes(&mut m, table + slot * 0x114 + 2, &[7]);
        }
        wr32(&mut m, 0x50b178, 99);
        assert_eq!(run(&mut m, "purge"), "2 unidades removidas (jogador 4)");
        assert_eq!(rd_bytes(&m, table + 0x114 + 2, 1), [0]);
        assert_eq!(rd_bytes(&m, table + 0x114 * 2 + 2, 1), [7], "other clans stay");
        assert_eq!(rd32(&m, 0x50b178), 0);
    }

    #[test]
    fn spawn_creates_a_unit_in_the_first_free_slot() {
        let mut m = game();
        let table = 0x50_0000u32;
        wr32(&mut m, 0x4e19a0, table);
        wr_bytes(&mut m, table + 0x114 + 2, &[7]); // slot 1 is taken
        assert_eq!(run(&mut m, "spawn 4 10 12 2"), "UNIDADE 4 CRIADA NO SLOT 2 EM (10,12)");
        assert_eq!(rd_bytes(&m, table + 0x114 * 2, 1), [2], "owner");
        assert_eq!(rd_bytes(&m, table + 0x114 * 2 + 2, 1), [7], "state");
        // It looks in direction 1 of the 16; a recording keeps the 0 it was made with.
        assert_eq!(args_of(&m, 0x457b87), [2, (12 << 8) | 10, 1, 4]);
        let mut r = game();
        wr32(&mut r, 0x4e19a0, table);
        let session = crate::lockstep::Lockstep::new(&Default::default(), vec![]).unwrap();
        r.core_mut().lockstep = Some(Box::new(session));
        run(&mut r, "spawn 4 10 12 2");
        assert_eq!(args_of(&r, 0x457b87), [1, (12 << 8) | 10, 0, 4]);
        assert_eq!(args_of(&m, 0x445fbc)[..2], [2, (12 << 8) | 10]);
        // Without coordinates it goes next to the first building (tile in the entity table, +2 columns, +4 rows).
        wr_bytes(&mut m, BLD_TABLE + 2, &(5u16 << 8 | 3).to_le_bytes());
        assert!(run(&mut m, "spawn 1").contains("EM (5,9)"));
        // A full table answers politely.
        for i in 1..800u32 {
            wr_bytes(&mut m, table + i * 0x114 + 2, &[7]);
        }
        assert_eq!(run(&mut m, "spawn 1 1 1"), "SEM ESPACO NA TABELA");
        // A game function that fails aborts the spawn with its address.
        let mut m = game();
        wr32(&mut m, 0x4e19a0, table);
        m.fail_at = Some(0x445fbc);
        let r = run(&mut m, "spawn 1 1 1");
        assert!(r.starts_with("ERRO EM 0x445fbc"), "{r}");
    }
}
