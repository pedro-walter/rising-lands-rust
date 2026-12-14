mod difftest;
mod disc;
mod mp;
mod replay;
mod slice;
#[cfg(feature = "emu")]
mod synthetic;
mod validate;

use rl_assets::{Palette, cmp::SpriteArchive, eta, lzs, pie};
use std::{
    env,
    error::Error,
    fs,
    fs::File,
    io::BufWriter,
    path::{Path, PathBuf},
    process::ExitCode,
};

const USAGE: &str = "\
usage:
  rl-tool disc <image.bin> <out-dir>     extract game files and CD audio from a BIN/CUE image
  rl-tool dump <game-dir> <out-dir>      convert screens and sprites to PNG
                                         (<game-dir> is the INSTALHD folder)
  rl-tool map <game-dir> <file.eta> <out.png> [x y w h]
                                         render a scenario's terrain (cells, default 0 0 80 70)
  rl-tool capture [--scenario NAME|all] [-n N] [--force] [--out DIR] [--shards K] [--no-check]
                  [ADDR...]
                                         record calls of guest functions as difftest fixtures
                                         (default: every game function, all scenarios, 64 calls,
                                         into local/fixtures; needs RL_INSTALL and RL_DISC);
                                         --shards: split the targets over K runs per scenario
                                         (default -j above 64 targets, else 1); --no-check: skip
                                         comparing each run with the recorded state hashes
  rl-tool difftest [--dir DIR] [--clobber-ok REG,...] [-v] [-j N] [ADDR|NAME...]
                                         replay fixtures through the ported functions (default:
                                         every port) and report differences
  rl-tool difftest --synthetic N [--seed S] [--only K] [-j N] ADDR|NAME...|all
                                         the same on N calls per function made up from seed S
                                         (default 1) instead of fixtures, for functions no
                                         scenario runs (needs RL_INSTALL and RL_DISC; all: every
                                         function with a generator); --only: call K alone
  rl-tool record [NAME...|all]           play scenarios/NAME.script headless with every port off,
                                         write NAME.rec (input) and NAME.hashes (state and
                                         screen hash per frame)
  rl-tool replay [--backend flat|emu] [--native SEL] [--compare] [--bisect] [--twice] [NAME...|all]
                                         replay recordings (RL_NATIVE selection SEL, default all)
                                         against NAME.hashes; --compare: original against SEL,
                                         first divergent frame, changed bytes and, if the screen
                                         differs, both frames as PPM images; --bisect: halve
                                         the ports to find the one that diverges
  rl-tool validate [--backend flat|emu] [--dir DIR] [--clobber-ok REG,...] [-v] [--no-difftest] [--no-replay]
                  [--no-twice] [--esp-trace] [--ports ADDR|NAME,...] [NAME...|all]
                                         the batch checks at once: difftest of every port,
                                         replay --native all and replay --native none --twice
                                         of the scenarios, on one pool of -j threads; runs are
                                         tagged all, none-run0 and none-run1 in --work; each run
                                         stops at its first divergent frame;
                                         --esp-trace: RL_ESP_TRACE=1 for all and none-run0;
                                         --ports: quick check while porting: difftest of those
                                         ports, replay --native all of the scenarios whose
                                         coverage (rl-tool coverage) runs them, no none runs,
                                         stop at the first failure; --backend flat: the runs
                                         with every port on use the flat machine, and the second
                                         check is a second such run (all-run1) instead of none
  rl-tool mp-pair [--native SEL] [--dumps STEP,...] [--timeout S] [--work DIR] NAME...
                                         two copies on loopback (sockets on 127.0.0.1, no UPnP):
                                         scenarios/mp-pair/NAME.host.script hosts, NAME.join.script
                                         joins; per game step the shared-state hash of each, the
                                         first drift, and the bytes that differ at the dumps
                                         (default SEL all, work local/mp; MP-01, local only);
                                         every step is checked (RL_MP_CHECK_EVERY=1), scripts may
                                         add `env`, `user-copy` and `expect resync|refused` (MP-02);
                                         RL_MP_KEEP=STEP,... keeps early dumps in memory
  rl-tool mp-compare DIR DIR             two runs of a pair (say --native none and all): shared
                                         state of host against host, join against join, by step
  rl-tool mp-diff A.bin B.bin            the bytes two state dumps differ in, named
  rl-tool coverage [--native SEL] [NAME...|all]
                                         guest basic blocks run per game function (default SEL none)
  rl-tool stubs [--native SEL] [NAME...|all]
                                         import stubs (Win32, COM) reached per caller: guest function
                                         or native port (default SEL all); writes <work>/stubs.csv
  rl-tool audio-hash [--backend flat|emu] [--native SEL] [NAME...|all]
                                        is what the mixer plays the same with ports (default SEL
                                        all) as without (RL_AUDIO_HASH)
  rl-tool slice [--callers] [--asm-only] [--full] [--local DIR] ADDR|NAME...
                                         a function's inventory row, Ghidra C and disassembly with
                                         our names (from local/, or RL_LOCAL); --callers: the call
                                         sites in its callers instead
  common: --scenarios DIR (scenarios), --work DIR (local/replay), -j N (parallel runs or difftest threads,
          default: one per core; capture: 4); --backend flat|emu (default flat): the machine of the runs
          with every port on (RL_BACKEND); runs with ports off always use the emulator.
  The emulator is behind the feature `emu` (cargo build --release --workspace --features emu):
  capture, record, difftest --synthetic, coverage, stubs, replay with ports off (--compare,
  --bisect, --native) and --backend emu need it.";

type Res<T = ()> = Result<T, Box<dyn Error>>;

/// The options of `difftest --synthetic`.
pub struct SyntheticArgs {
    pub calls: u64,
    pub seed: u64,
    /// This call only.
    pub only: Option<u64>,
    pub install: PathBuf,
    pub disc: PathBuf,
    /// `local/` (the disassembly).
    pub local: PathBuf,
    pub inventory: PathBuf,
}

#[cfg(feature = "emu")]
use synthetic::cmd_synthetic;

#[cfg(not(feature = "emu"))]
fn cmd_synthetic(_: &SyntheticArgs, _: &[String], _: &rl_game::difftest::Options, _: usize) -> Res<bool> {
    Err(format!("difftest --synthetic {}", rl_hybrid::NEEDS_EMU).into())
}

/// An error for `what`, which runs the original's code, in a build without the emulator.
fn need_emu(what: &str) -> Res {
    if rl_hybrid::EMU { Ok(()) } else { Err(format!("{what} {}", rl_hybrid::NEEDS_EMU).into()) }
}

fn main() -> ExitCode {
    run(&env::args().skip(1).collect::<Vec<_>>())
}

fn run(a: &[String]) -> ExitCode {
    match a.first().map(String::as_str) {
        Some("slice") => return finish(parse_slice(&a[1..]).and_then(|s| slice::cmd_slice(&s))),
        Some("capture") => {
            return finish(
                need_emu("capture").and_then(|_| parse_capture(&a[1..])).and_then(|c| difftest::cmd_capture(&c)),
            );
        }
        Some("difftest") => {
            return match parse_difftest(&a[1..]).and_then(|(d, s)| match s {
                Some(s) => cmd_synthetic(&s, &d.ports, &d.opts, d.jobs),
                None => difftest::cmd_difftest(&d),
            }) {
                Ok(true) => ExitCode::SUCCESS,
                Ok(false) => ExitCode::FAILURE,
                Err(e) => finish(Err(e)),
            };
        }
        Some("validate") => {
            return match parse_validate(&a[1..]).and_then(|v| {
                if !v.opts.flat() {
                    need_emu("validate --backend emu")?;
                }
                validate::cmd_validate(&v)
            }) {
                Ok(true) => ExitCode::SUCCESS,
                Ok(false) => ExitCode::FAILURE,
                Err(e) => finish(Err(e)),
            };
        }
        Some("mp-pair") => {
            return match parse_mp_pair(&a[1..]).and_then(|(o, names)| {
                let g = replay::parse_globals(&fs::read_to_string("inventory/globals.csv").unwrap_or_default());
                let mut all = true;
                for n in names {
                    all &= mp::cmd_mp_pair(&mp::PairOpts { name: n, ..o.clone() }, &g)?;
                }
                Ok(all)
            }) {
                Ok(true) => ExitCode::SUCCESS,
                Ok(false) => ExitCode::FAILURE,
                Err(e) => finish(Err(e)),
            };
        }
        Some("mp-compare") if a.len() == 3 => {
            return match mp::cmd_mp_compare(a[1].as_ref(), a[2].as_ref()) {
                Ok(true) => ExitCode::SUCCESS,
                Ok(false) => ExitCode::FAILURE,
                Err(e) => finish(Err(e)),
            };
        }
        Some("mp-diff") if a.len() == 3 => {
            let g = replay::parse_globals(&fs::read_to_string("inventory/globals.csv").unwrap_or_default());
            return finish(mp::diff_files(a[1].as_ref(), a[2].as_ref(), &g, usize::MAX).map(|_| ()));
        }
        Some(cmd @ ("record" | "replay" | "coverage" | "stubs" | "audio-hash")) => {
            return match parse_replay(&a[1..]).and_then(|(o, r, rest)| {
                if matches!(cmd, "record" | "coverage" | "stubs") {
                    need_emu(cmd)?;
                } else if cmd == "replay" && (r.compare || r.native != "all" || !o.flat()) {
                    need_emu("replay with ports off, or --backend emu,")?;
                }
                match cmd {
                    "record" => replay::cmd_record(&o, &rest).map(|_| true),
                    "replay" => {
                        let g = fs::read_to_string("inventory/globals.csv").unwrap_or_default();
                        replay::cmd_replay(&o, &r, &replay::parse_globals(&g))
                    }
                    "audio-hash" => replay::cmd_audio_hash(&o, &rest, &r.native),
                    "stubs" => {
                        let sel = if r.native_set { r.native.as_str() } else { "all" };
                        replay::cmd_stubs(&o, &rest, sel, Path::new("inventory/functions.csv")).map(|_| true)
                    }
                    _ => {
                        let sel = if r.native_set { r.native.as_str() } else { "none" };
                        replay::cmd_coverage(&o, &rest, sel, Path::new("inventory/functions.csv")).map(|_| true)
                    }
                }
            }) {
                Ok(true) => ExitCode::SUCCESS,
                Ok(false) => ExitCode::FAILURE,
                Err(e) => finish(Err(e)),
            };
        }
        _ => {}
    }
    let r = match a.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["disc", bin, out] => cmd_disc(bin.as_ref(), out.as_ref()),
        ["dump", game, out] => cmd_dump(game.as_ref(), out.as_ref()),
        ["map", game, eta, out] => cmd_map(game.as_ref(), eta.as_ref(), out.as_ref(), [0, 0, 80, 70]),
        ["map", game, eta, out, x, y, w, h] => {
            let r = [x, y, w, h].map(|v| v.parse::<usize>().unwrap_or(0));
            cmd_map(game.as_ref(), eta.as_ref(), out.as_ref(), r)
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    finish(r)
}

fn finish(r: Res) -> ExitCode {
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The value after option `a[*i]`.
fn opt_value<'a>(a: &'a [String], i: &mut usize) -> Res<&'a str> {
    *i += 1;
    a.get(*i).map(String::as_str).ok_or_else(|| format!("{} needs a value", a[*i - 1]).into())
}

fn parse_slice(a: &[String]) -> Res<slice::SliceArgs> {
    let mut s = slice::SliceArgs {
        targets: Vec::new(),
        callers: false,
        asm_only: false,
        full: false,
        local: env::var_os("RL_LOCAL").map_or_else(|| "local".into(), Into::into),
        functions: "inventory/functions.csv".into(),
        globals: "inventory/globals.csv".into(),
    };
    let mut i = 0;
    while i < a.len() {
        match a[i].as_str() {
            "--callers" => s.callers = true,
            "--asm-only" => s.asm_only = true,
            "--full" => s.full = true,
            "--local" => s.local = opt_value(a, &mut i)?.into(),
            o if o.starts_with("--") => return Err(format!("unknown option {o}").into()),
            t => s.targets.push(t.to_string()),
        }
        i += 1;
    }
    if s.targets.is_empty() {
        return Err("slice needs at least one address or name".into());
    }
    Ok(s)
}

fn parse_capture(a: &[String]) -> Res<difftest::CaptureArgs> {
    let mut c = difftest::CaptureArgs {
        scenario: "all".into(),
        scenarios: "scenarios".into(),
        n: 64,
        force: false,
        out: "local/fixtures".into(),
        cache: "local/capture".into(),
        inventory: "inventory/functions.csv".into(),
        targets: Vec::new(),
        jobs: 4,
        shards: None,
        check: true,
    };
    let mut i = 0;
    while i < a.len() {
        match a[i].as_str() {
            "--scenario" => c.scenario = opt_value(a, &mut i)?.into(),
            "--scenarios" => c.scenarios = opt_value(a, &mut i)?.into(),
            "-n" => c.n = opt_value(a, &mut i)?.parse()?,
            "--force" => c.force = true,
            "--out" => c.out = opt_value(a, &mut i)?.into(),
            "--cache" => c.cache = opt_value(a, &mut i)?.into(),
            "--inventory" => c.inventory = opt_value(a, &mut i)?.into(),
            "-j" => c.jobs = opt_value(a, &mut i)?.parse()?,
            "--shards" => c.shards = Some(opt_value(a, &mut i)?.parse()?),
            "--no-check" => c.check = false,
            t => c.targets.push(
                u32::from_str_radix(t.strip_prefix("0x").unwrap_or(t), 16).map_err(|_| format!("bad address `{t}`"))?,
            ),
        }
        i += 1;
    }
    Ok(c)
}

struct ReplayCli {
    native: String,
    native_set: bool,
    compare: bool,
    bisect: bool,
    twice: bool,
}

fn parse_mp_pair(a: &[String]) -> Res<(mp::PairOpts, Vec<String>)> {
    let mut o = mp::PairOpts {
        scenarios: "scenarios/mp-pair".into(),
        work: "local/mp".into(),
        native: "all".into(),
        dumps: String::new(),
        timeout: 900,
        name: String::new(),
    };
    let mut names = Vec::new();
    let mut i = 0;
    while i < a.len() {
        match a[i].as_str() {
            "--scenarios" => o.scenarios = opt_value(a, &mut i)?.into(),
            "--work" => o.work = opt_value(a, &mut i)?.into(),
            "--native" => o.native = opt_value(a, &mut i)?.into(),
            "--dumps" => o.dumps = opt_value(a, &mut i)?.into(),
            "--timeout" => o.timeout = opt_value(a, &mut i)?.parse()?,
            f if f.starts_with('-') => return Err(format!("unknown option `{f}`").into()),
            n => names.push(n.to_string()),
        }
        i += 1;
    }
    if names.is_empty() {
        return Err("mp-pair: name a pair (scenarios/mp-pair/NAME.host.script and NAME.join.script)".into());
    }
    Ok((o, names))
}

/// A `--backend` value.
fn backend(v: &str) -> Res<String> {
    match v {
        "emu" | "flat" => Ok(v.into()),
        _ => Err(format!("--backend: `{v}` is neither emu nor flat").into()),
    }
}

fn parse_replay(a: &[String]) -> Res<(replay::Opts, replay::ReplayArgs, Vec<String>)> {
    let mut o = replay::Opts::new("scenarios".into(), "local/replay".into(), replay::default_jobs());
    let mut c = ReplayCli { native: "all".into(), native_set: false, compare: false, bisect: false, twice: false };
    let mut which = Vec::new();
    let mut i = 0;
    while i < a.len() {
        match a[i].as_str() {
            "--scenarios" => o.scenarios = opt_value(a, &mut i)?.into(),
            "--work" => o.work = opt_value(a, &mut i)?.into(),
            "-j" => o.jobs = opt_value(a, &mut i)?.parse()?,
            "--backend" => o.backend = backend(opt_value(a, &mut i)?)?,
            "--native" => {
                c.native = opt_value(a, &mut i)?.into();
                c.native_set = true;
            }
            "--compare" => c.compare = true,
            "--bisect" => c.bisect = true,
            "--twice" => c.twice = true,
            f if f.starts_with('-') => return Err(format!("unknown option `{f}`").into()),
            // `m01-build`, `scenarios/m01-build.rec` and `m01-build.script` all name the same scenario.
            n => which.push(Path::new(n).file_stem().and_then(|s| s.to_str()).unwrap_or(n).to_string()),
        }
        i += 1;
    }
    let r = replay::ReplayArgs {
        which: which.clone(),
        native: c.native.clone(),
        compare: c.compare || c.bisect,
        bisect: c.bisect,
        twice: c.twice,
        native_set: c.native_set,
    };
    Ok((o, r, which))
}

fn parse_difftest(a: &[String]) -> Res<(difftest::DifftestArgs, Option<SyntheticArgs>)> {
    let dir = |var| env::var_os(var).map(Into::into).unwrap_or_default();
    let mut s = SyntheticArgs {
        calls: 0,
        seed: 1,
        only: None,
        install: dir("RL_INSTALL"),
        disc: dir("RL_DISC"),
        local: env::var_os("RL_LOCAL").map_or_else(|| "local".into(), Into::into),
        inventory: "inventory/functions.csv".into(),
    };
    let mut d = difftest::DifftestArgs {
        dir: "local/fixtures".into(),
        opts: Default::default(),
        verbose: false,
        ports: Vec::new(),
        jobs: replay::default_jobs(),
    };
    let mut i = 0;
    while i < a.len() {
        match a[i].as_str() {
            "--dir" => d.dir = opt_value(a, &mut i)?.into(),
            "--clobber-ok" => d.opts.clobber_ok = opt_value(a, &mut i)?.split(',').map(str::to_string).collect(),
            "-v" => d.verbose = true,
            "-j" => d.jobs = opt_value(a, &mut i)?.parse()?,
            "--synthetic" => s.calls = opt_value(a, &mut i)?.parse()?,
            "--seed" => s.seed = opt_value(a, &mut i)?.parse()?,
            "--only" => s.only = Some(opt_value(a, &mut i)?.parse()?),
            p => d.ports.push(p.into()),
        }
        i += 1;
    }
    let synthetic = s.calls > 0 || s.only.is_some();
    Ok((d, synthetic.then_some(s)))
}

fn parse_validate(a: &[String]) -> Res<validate::ValidateArgs> {
    let mut v = validate::ValidateArgs {
        opts: replay::Opts::new("scenarios".into(), "local/replay".into(), replay::default_jobs()),
        difftest: parse_difftest(&[])?.0,
        which: Vec::new(),
        run_difftest: true,
        run_replay: true,
        run_twice: true,
        esp_trace: false,
        ports: Vec::new(),
    };
    let mut i = 0;
    while i < a.len() {
        match a[i].as_str() {
            "--scenarios" => v.opts.scenarios = opt_value(a, &mut i)?.into(),
            "--work" => v.opts.work = opt_value(a, &mut i)?.into(),
            "-j" => v.opts.jobs = opt_value(a, &mut i)?.parse()?,
            "--backend" => v.opts.backend = backend(opt_value(a, &mut i)?)?,
            "--dir" => v.difftest.dir = opt_value(a, &mut i)?.into(),
            "--clobber-ok" => {
                v.difftest.opts.clobber_ok = opt_value(a, &mut i)?.split(',').map(str::to_string).collect()
            }
            "-v" => v.difftest.verbose = true,
            "--no-difftest" => v.run_difftest = false,
            "--no-replay" => v.run_replay = false,
            "--no-twice" => v.run_twice = false,
            "--esp-trace" => v.esp_trace = true,
            "--ports" => v.ports.extend(opt_value(a, &mut i)?.split(',').filter(|p| !p.is_empty()).map(str::to_string)),
            f if f.starts_with('-') => return Err(format!("unknown option `{f}`").into()),
            n => v.which.push(Path::new(n).file_stem().and_then(|s| s.to_str()).unwrap_or(n).to_string()),
        }
        i += 1;
    }
    v.difftest.ports = v.ports.clone();
    Ok(v)
}

fn cmd_disc(bin: &Path, out: &Path) -> Res {
    let disc = disc::Disc::open(bin)?;
    let n = disc.extract(out, &["DIRECTX"])?;
    println!("extracted {n} files to {}", out.display());
    // CD audio tracks come from the CUE sheet next to the image.
    let cue = bin.with_extension("CUE");
    let cue = if cue.exists() { cue } else { bin.with_extension("cue") };
    if cue.exists() {
        let t = disc.extract_audio(&cue, out)?;
        println!("extracted {t} audio tracks");
    }
    Ok(())
}

fn write_png(path: &Path, w: u32, h: u32, rgba: &[u8]) -> Res {
    let mut enc = png::Encoder::new(BufWriter::new(File::create(path)?), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(rgba)?;
    Ok(())
}

fn cmd_dump(game: &Path, out: &Path) -> Res {
    fs::create_dir_all(out.join("screens"))?;
    // The in-game palette is the one embedded in the loading screen.
    let charge = lzs::parse(&fs::read(game.join("CHARGE.LZS"))?)?;
    let game_palette: &Palette = &charge.palette;

    for e in fs::read_dir(game)? {
        let p = e?.path();
        let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
        let screen = match ext.as_str() {
            "pie" => {
                // The palette embedded in PIE files is not the one the game displays
                // them with; they are indexed against the global game palette.
                let mut s = pie::parse(&fs::read(&p)?)?;
                s.palette = game_palette.clone();
                s
            }
            "lzs" => lzs::parse(&fs::read(&p)?)?,
            _ => continue,
        };
        let stem = p.file_stem().unwrap().to_string_lossy().to_lowercase();
        write_png(
            &out.join("screens").join(format!("{stem}.png")),
            screen.width as u32,
            screen.height as u32,
            &screen.to_rgba(),
        )?;
        println!("screen {stem}");
    }

    for e in fs::read_dir(game.join("GRAPHICS"))? {
        let p = e?.path();
        let stem = p.file_stem().unwrap().to_string_lossy().to_lowercase();
        let dir = out.join("sprites").join(&stem);
        fs::create_dir_all(&dir)?;
        let arc = SpriteArchive::parse(&fs::read(&p)?)?;
        for (i, s) in arc.sprites.iter().enumerate() {
            let bm = s.decode()?;
            let mut rgba = Vec::with_capacity(bm.pixels.len() * 4);
            for (&px, &op) in bm.pixels.iter().zip(&bm.opaque) {
                // Index 3 is magenta (255,0,255), used by the art as a colour key.
                rgba.extend_from_slice(&if op { game_palette.rgba(px) } else { [0; 4] });
            }
            write_png(&dir.join(format!("{i:05}.png")), bm.width as u32, bm.height as u32, &rgba)?;
        }
        println!("sprites {stem}: {}", arc.sprites.len());
    }
    Ok(())
}

fn cmd_map(game: &Path, eta_path: &Path, out: &Path, [x0, y0, w, h]: [usize; 4]) -> Res {
    const T: usize = 32; // BLOCS tiles are 32x32
    let palette = lzs::parse(&fs::read(game.join("CHARGE.LZS"))?)?.palette;
    let blocs = SpriteArchive::parse(&fs::read(game.join("GRAPHICS").join("BLOCS.CMP"))?)?;
    let map = eta::Map::parse(&fs::read(eta_path)?)?;
    let (w, h) = (w.min(eta::MAP_SIZE - x0), h.min(eta::MAP_SIZE - y0));
    let mut img = vec![0u8; w * T * h * T * 4];
    for cy in 0..h {
        for cx in 0..w {
            let Some(s) = blocs.sprites.get(map.tile(x0 + cx, y0 + cy) as usize) else { continue };
            let bm = s.decode()?;
            for py in 0..bm.height as usize {
                for px in 0..bm.width as usize {
                    let i = py * bm.width as usize + px;
                    if bm.opaque[i] {
                        let o = ((cy * T + py) * w * T + cx * T + px) * 4;
                        img[o..o + 4].copy_from_slice(&palette.rgba(bm.pixels[i]));
                    }
                }
            }
        }
    }
    write_png(out, (w * T) as u32, (h * T) as u32, &img)?;
    println!("{} ({}) -> {}", eta_path.display(), map.version, out.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = env::temp_dir().join(format!("rl-tool-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    /// CHARGE.LZS for a 2x1 image whose palette maps index i to (i, i, i); pixels are indices 1 and 2.
    fn charge() -> Vec<u8> {
        let mut f = b"LZSS".to_vec();
        f.extend_from_slice(&[2, 0, 1, 0]);
        f.extend_from_slice(b"CMAP");
        f.extend((0..768).map(|i| (i / 3) as u8));
        f.extend_from_slice(b"FORM");
        f.extend_from_slice(&3u32.to_le_bytes());
        f.extend_from_slice(&[0b11, 1, 2]);
        f
    }

    /// A 32x32 tile (index 7 everywhere) in a one-sprite archive.
    fn blocs() -> Vec<u8> {
        let mut d = vec![1, 0, 32, 0, 32, 0];
        let mut data = Vec::new();
        for _ in 0..8 {
            data.push(0x80);
            data.extend([7u8; 128]);
        }
        d.extend_from_slice(&(data.len() as u32).to_le_bytes());
        d.extend(data);
        d
    }

    fn game_dir(name: &str) -> std::path::PathBuf {
        let d = tmp(name);
        fs::write(d.join("CHARGE.LZS"), charge()).unwrap();
        fs::create_dir_all(d.join("GRAPHICS")).unwrap();
        fs::write(d.join("GRAPHICS/BLOCS.CMP"), blocs()).unwrap();
        d
    }

    fn eta() -> Vec<u8> {
        let mut d = vec![0u8; 0x50030 + 8];
        d[..4].copy_from_slice(b"V0.3");
        d[0x5001c..0x5001e].copy_from_slice(&64u16.to_le_bytes());
        d[0x5001e..0x50020].copy_from_slice(&64u16.to_le_bytes());
        d
    }

    fn read_png(path: &Path) -> (u32, u32, Vec<u8>) {
        let dec = png::Decoder::new(File::open(path).unwrap());
        let mut r = dec.read_info().unwrap();
        let mut buf = vec![0; r.output_buffer_size()];
        let info = r.next_frame(&mut buf).unwrap();
        (info.width, info.height, buf[..info.buffer_size()].to_vec())
    }

    #[test]
    fn png_writer_round_trips() {
        let d = tmp("png");
        write_png(&d.join("a.png"), 2, 1, &[1, 2, 3, 255, 4, 5, 6, 0]).unwrap();
        assert_eq!(read_png(&d.join("a.png")), (2, 1, vec![1, 2, 3, 255, 4, 5, 6, 0]));
        assert!(write_png(&d.join("nodir/a.png"), 1, 1, &[0; 4]).is_err());
    }

    #[test]
    fn dump_converts_screens_and_sprites() {
        let g = game_dir("dump");
        // A PIE screen is shown with the game palette, not its own.
        let mut pie = b"Pie".to_vec();
        pie.extend_from_slice(&[1, 0, 1, 0, 0, 1]);
        pie.extend(std::iter::repeat_n(200, 768));
        pie.extend_from_slice(&[0, 9]);
        fs::write(g.join("TITLE.PIE"), pie).unwrap();
        fs::write(g.join("readme.txt"), b"ignored").unwrap();
        let out = g.join("out");
        cmd_dump(&g, &out).unwrap();
        assert_eq!(read_png(&out.join("screens/charge.png")), (2, 1, vec![1, 1, 1, 255, 2, 2, 2, 255]));
        assert_eq!(read_png(&out.join("screens/title.png")).2, vec![9, 9, 9, 255]);
        let (w, h, px) = read_png(&out.join("sprites/blocs/00000.png"));
        assert_eq!((w, h, &px[..4]), (32, 32, &[7, 7, 7, 255][..]));
        assert!(!out.join("screens/readme.png").exists());
        // No CHARGE.LZS: a clear error.
        assert!(cmd_dump(&tmp("empty"), &out).is_err());
    }

    #[test]
    fn map_renders_tiles_and_clips_the_window() {
        let g = game_dir("map");
        fs::write(g.join("m.eta"), eta()).unwrap();
        let out = g.join("m.png");
        cmd_map(&g, &g.join("m.eta"), &out, [0, 0, 2, 1]).unwrap();
        let (w, h, px) = read_png(&out);
        assert_eq!((w, h), (64, 32));
        assert_eq!(&px[..4], &[7, 7, 7, 255]);
        // A window past the edge is clipped to the 256x256 grid.
        cmd_map(&g, &g.join("m.eta"), &out, [255, 255, 10, 10]).unwrap();
        assert_eq!(read_png(&out).0, 32);
        assert!(cmd_map(&g, &g.join("missing.eta"), &out, [0, 0, 1, 1]).is_err());
    }

    #[test]
    fn command_line_dispatch() {
        let g = game_dir("cli");
        fs::write(g.join("m.eta"), eta()).unwrap();
        let out = g.join("cli.png");
        let (g_s, e_s, o_s) = (g.to_str().unwrap(), g.join("m.eta"), out.to_str().unwrap().to_string());
        assert_eq!(run(&args(&[])), ExitCode::from(2));
        assert_eq!(run(&args(&["nope"])), ExitCode::from(2));
        assert_eq!(run(&args(&["map", g_s, e_s.to_str().unwrap(), &o_s])), ExitCode::SUCCESS);
        assert_eq!(run(&args(&["map", g_s, e_s.to_str().unwrap(), &o_s, "0", "0", "1", "1"])), ExitCode::SUCCESS);
        assert_eq!(read_png(&out).0, 32);
        assert_eq!(run(&args(&["dump", g_s, g.join("o").to_str().unwrap()])), ExitCode::SUCCESS);
        assert_eq!(run(&args(&["dump", "/nonexistent", g.join("x").to_str().unwrap()])), ExitCode::FAILURE);
    }

    #[test]
    fn disc_command_extracts_files_and_audio_next_to_the_cue() {
        // An image with no ISO header fails cleanly.
        let d = tmp("disccmd");
        fs::write(d.join("x.bin"), vec![0u8; 20 * 2352]).unwrap();
        assert!(cmd_disc(&d.join("x.bin"), &d.join("out")).is_err());
        assert_eq!(
            run(&args(&["disc", d.join("x.bin").to_str().unwrap(), d.join("out").to_str().unwrap()])),
            ExitCode::FAILURE
        );
    }

    #[test]
    fn option_parsers_read_flags_values_and_targets() {
        let s = parse_slice(&args(&["--callers", "--asm-only", "--full", "--local", "d", "0x401000", "name"])).unwrap();
        assert!(s.callers && s.asm_only && s.full);
        assert_eq!((s.local.to_str(), s.targets.len()), (Some("d"), 2));
        assert!(parse_slice(&args(&[])).is_err());
        assert!(parse_slice(&args(&["--bogus", "x"])).is_err());
        assert!(parse_slice(&args(&["--local"])).err().unwrap().to_string().contains("needs a value"));

        let c = parse_capture(&args(&[
            "--scenario",
            "s",
            "--scenarios",
            "sc",
            "-n",
            "3",
            "--force",
            "--out",
            "o",
            "--cache",
            "c",
            "--inventory",
            "i",
            "-j",
            "2",
            "--shards",
            "5",
            "--no-check",
            "0x401000",
            "402000",
        ]))
        .unwrap();
        assert_eq!((c.scenario.as_str(), c.n, c.jobs, c.shards), ("s", 3, 2, Some(5)));
        assert!(c.force && !c.check);
        assert_eq!(c.targets, [0x401000, 0x402000]);
        assert!(parse_capture(&args(&["zz"])).err().unwrap().to_string().contains("bad address"));
        assert!(parse_capture(&args(&["-n", "x"])).is_err());

        let (o, r, which) = parse_replay(&args(&[
            "--scenarios",
            "sc",
            "--work",
            "w",
            "-j",
            "3",
            "--native",
            "0x1",
            "--twice",
            "--bisect",
            "dir/m01.rec",
            "m02",
        ]))
        .unwrap();
        assert_eq!((o.jobs, o.work.to_str()), (3, Some("w")));
        assert!(r.compare && r.bisect && r.twice && r.native_set);
        assert_eq!(which, ["m01", "m02"]);
        let (_, r, _) = parse_replay(&args(&["--compare"])).unwrap();
        assert!((r.native.as_str(), r.compare, r.native_set) == ("all", true, false));
        assert!(parse_replay(&args(&["--wat"])).is_err());

        let d =
            parse_difftest(&args(&["--dir", "x", "--clobber-ok", "eax,ebx", "-v", "-j", "3", "0x4704dc"])).unwrap().0;
        assert!(d.verbose && d.opts.clobber_ok.len() == 2 && d.ports == ["0x4704dc"] && d.jobs == 3);
        assert!(parse_difftest(&args(&["0x4704dc"])).unwrap().1.is_none());
        let (d, s) = parse_difftest(&args(&["--synthetic", "50", "--seed", "7", "0x490254"])).unwrap();
        let s = s.unwrap();
        assert_eq!((s.calls, s.seed, s.only, d.ports), (50, 7, None, vec!["0x490254".to_string()]));
        let s = parse_difftest(&args(&["--only", "3", "0x490254"])).unwrap().1.unwrap();
        assert_eq!((s.only, s.seed), (Some(3), 1));
        assert!(parse_difftest(&args(&[])).unwrap().0.jobs >= 1);
        let v = parse_validate(&args(&[
            "--scenarios",
            "sc",
            "--work",
            "w",
            "-j",
            "5",
            "--dir",
            "fx",
            "--clobber-ok",
            "edx",
            "-v",
            "--no-difftest",
            "--no-replay",
            "--no-twice",
            "--esp-trace",
            "dir/m01.rec",
        ]))
        .unwrap();
        assert_eq!((v.opts.jobs, v.opts.work.to_str(), v.difftest.dir.to_str()), (5, Some("w"), Some("fx")));
        assert!(v.difftest.verbose && v.difftest.opts.clobber_ok == ["edx"] && v.which == ["m01"]);
        assert!(!v.run_difftest && !v.run_replay && !v.run_twice && v.esp_trace);
        assert!(parse_validate(&args(&["--wat"])).is_err());
    }

    #[test]
    fn replay_family_commands_report_errors_through_the_exit_code() {
        let d = tmp("family");
        let sc = d.join("sc");
        fs::create_dir_all(&sc).unwrap();
        let (sc_s, w) = (sc.to_str().unwrap(), d.join("w"));
        for cmd in ["record", "replay", "coverage", "stubs", "audio-hash"] {
            // No scenarios in the directory.
            assert_eq!(run(&args(&[cmd, "--scenarios", sc_s, "--work", w.to_str().unwrap()])), ExitCode::FAILURE);
        }
        assert_eq!(run(&args(&["replay", "--wat"])), ExitCode::FAILURE);
        assert_eq!(run(&args(&["capture", "--scenarios", sc_s, "--inventory", "/nonexistent"])), ExitCode::FAILURE);
        assert_eq!(run(&args(&["capture", "zz"])), ExitCode::FAILURE);
        assert_eq!(run(&args(&["slice"])), ExitCode::FAILURE);
        let fx = d.join("fx");
        fs::create_dir_all(&fx).unwrap();
        let fx_s = fx.to_str().unwrap();
        assert_eq!(run(&args(&["difftest", "--dir", fx_s, "0x4704dc"])), ExitCode::FAILURE);
        assert_eq!(run(&args(&["difftest", "--dir", fx_s, "nothing"])), ExitCode::FAILURE);
        assert_eq!(run(&args(&["difftest", "--dir", fx_s])), ExitCode::SUCCESS);
        fs::remove_dir_all(d).unwrap();
    }
}
