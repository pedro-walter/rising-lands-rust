mod audio;
mod difftest;
mod digest;
mod disc;
mod mp;
mod mp_relay;
mod observe;
mod profile;
mod reach;
mod replay;
mod retired;
mod slice;
mod validate;

use rl_assets::{Palette, cmp::SpriteArchive, eta, lzs, pie};
use std::{env, error::Error, fs, fs::File, io::BufWriter, path::Path, process::ExitCode};

const USAGE: &str = "\
usage:
  rl-tool disc <image.bin> <out-dir>     extract game files and CD audio from a BIN/CUE image
  rl-tool dump <game-dir> <out-dir>      convert screens and sprites to PNG
                                         (<game-dir> is the INSTALHD folder)
  rl-tool map <game-dir> <file.eta> <out.png> [x y w h]
                                         render a scenario's terrain (cells, default 0 0 80 70)
  rl-tool difftest [--dir DIR] [--clobber-ok REG,...] [-v] [-j N] [ADDR|NAME...]
                                         replay fixtures through the ported functions (default:
                                         every port) and report differences
  rl-tool record [NAME...|all]           play scenarios/NAME.script headless, write NAME.rec
                                         (input) and NAME.hashes (state and screen hash per
                                         frame), NAME.pixels and, if the game saved, NAME.saves;
                                         new scenarios only, nothing is written over
  rl-tool replay [--twice] [NAME...|all] replay recordings against NAME.hashes
  rl-tool validate [--dir DIR] [--clobber-ok REG,...] [-v] [--no-difftest] [--no-replay] [--no-twice]
                  [--ports ADDR|NAME,...] [NAME...|all]
                                         the batch checks at once: difftest of every port and
                                         replay of the scenarios, twice, on one pool of -j
                                         threads; runs are tagged run0 and run1 in --work; each
                                         run stops at its first divergent frame; --ports: quick
                                         check while porting: difftest of those ports, one replay
                                         of each scenario, stop at the first failure
  rl-tool validate --reach SPEC,... [--map FILE]
                                         short check while iterating (docs/REACH.md): one replay of
                                         the scenarios that reach SPEC (0xADDR, function, source
                                         file or `changed`) or a changed function; not the gate
  rl-tool mp-pair [--dumps STEP,...] [--timeout S] [--work DIR] [--relay] [--delay MS] [--uneven MS] [--vanish STEP] NAME...
                                         two copies on loopback (sockets on 127.0.0.1, no UPnP):
                                         scenarios/mp-pair/NAME.host.script hosts, NAME.join.script
                                         joins; per game step the shared-state hash of each, the
                                         first drift, and the bytes that differ at the dumps
                                         (work local/mp; MP-01, local only); every step is checked
                                         (RL_MP_CHECK_EVERY=1), scripts may add `env`, `user-copy`,
                                         `mod-copy` and `expect resync|refused` (MP-02); RL_MP_KEEP=STEP,...
                                         keeps early dumps in memory. --relay: over a relay server
                                         (P6-50), its bytes are printed; --delay: the joiner's bytes, to
                                         and from the relay or the host, come MS later; --uneven: and
                                         up to MS more, by the piece; --vanish: after STEP steps they
                                         no longer come (over the relay)
  rl-tool mp-compare DIR DIR             two runs of a pair (say two builds): shared state of host
                                         against host, join against join, by step
  rl-tool mp-diff A.bin B.bin            the bytes two state dumps differ in, named
  rl-tool audio-hash [NAME...|all]       does the mixer play the same in two runs (RL_AUDIO_HASH;
                                         the files stay in --work, to compare builds).
                                         replay and validate compare NAME.audio
  rl-tool digest [--base BIN] [--frames] NAME...|all
                                         where does this build's state leave NAME.hashes, and in
                                         which subsystem (P6-13): replays, then compares state dumps
                                         of that frame with those of BIN (default RL_BASE_BIN, else
                                         local/oracle-archive/p6-base/rising-lands); --frames: both
                                         builds write a digest per subsystem and frame (RL_DIGEST,
                                         BIN not older than P6-13) and those are compared instead
  rl-tool digest --diff A B              two state dumps (RL_STATE_DUMP) or two digest files
  rl-tool digest --cover DUMP...         what each subsystem owns of the hashed state, what no field
                                         claims, and the addresses that have no stand-in
  rl-tool slice [--callers] [--asm-only] [--full] [--local DIR] ADDR|NAME...
                                         a function's inventory row, Ghidra C and disassembly with
                                         our names (from local/, or RL_LOCAL); --callers: the call
                                         sites in its callers instead
  common: --scenarios DIR (scenarios), --work DIR (local/replay), -j N (parallel runs or difftest
          threads, default: one per core)";

type Res<T = ()> = Result<T, Box<dyn Error>>;

fn main() -> ExitCode {
    run(&env::args().skip(1).collect::<Vec<_>>())
}

fn run(a: &[String]) -> ExitCode {
    match a.first().map(String::as_str) {
        Some("slice") => return finish(parse_slice(&a[1..]).and_then(|s| slice::cmd_slice(&s))),
        Some("difftest") => {
            return verdict(parse_difftest(&a[1..]).and_then(|d| difftest::cmd_difftest(&d)));
        }
        Some("validate") if a.iter().any(|x| x == "--reach") => return verdict(reach::cmd(&a[1..])),
        Some("validate") => {
            return verdict(parse_validate(&a[1..]).and_then(|v| validate::cmd_validate(&v)));
        }
        Some("digest") => return verdict(digest::cmd(&a[1..])),
        Some("mp-pair") => {
            return verdict(parse_mp_pair(&a[1..]).and_then(|(o, names)| {
                let g = replay::parse_globals(&fs::read_to_string("inventory/globals.csv").unwrap_or_default());
                let mut all = true;
                for n in names {
                    all &= mp::cmd_mp_pair(&mp::PairOpts { name: n, ..o.clone() }, &g)?;
                }
                Ok(all)
            }));
        }
        Some("mp-compare") if a.len() == 3 => {
            return verdict(mp::cmd_mp_compare(a[1].as_ref(), a[2].as_ref()));
        }
        Some("mp-diff") if a.len() == 3 => {
            let g = replay::parse_globals(&fs::read_to_string("inventory/globals.csv").unwrap_or_default());
            return finish(mp::diff_files(a[1].as_ref(), a[2].as_ref(), &g, usize::MAX).map(|_| ()));
        }
        Some(cmd @ ("record" | "replay" | "audio-hash")) => {
            return verdict(parse_replay(&a[1..]).and_then(|(o, which, twice)| match cmd {
                "record" => replay::cmd_record(&o, &which).map(|_| true),
                "replay" => replay::cmd_replay(&o, &which, twice),
                _ => replay::cmd_audio_hash(&o, &which),
            }));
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

/// The exit code of a check: failure when it did not pass or could not run.
fn verdict(r: Res<bool>) -> ExitCode {
    match r {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => finish(Err(e)),
    }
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

fn parse_mp_pair(a: &[String]) -> Res<(mp::PairOpts, Vec<String>)> {
    let mut o = mp::PairOpts {
        scenarios: "scenarios/mp-pair".into(),
        work: "local/mp".into(),
        dumps: String::new(),
        timeout: 900,
        name: String::new(),
        line: Default::default(),
    };
    let mut names = Vec::new();
    let mut i = 0;
    while i < a.len() {
        match a[i].as_str() {
            "--scenarios" => o.scenarios = opt_value(a, &mut i)?.into(),
            "--work" => o.work = opt_value(a, &mut i)?.into(),
            "--dumps" => o.dumps = opt_value(a, &mut i)?.into(),
            "--timeout" => o.timeout = opt_value(a, &mut i)?.parse()?,
            "--relay" => o.line.relayed = true,
            "--delay" => o.line.delay.always = opt_value(a, &mut i)?.parse()?,
            "--uneven" => o.line.delay.uneven = opt_value(a, &mut i)?.parse()?,
            // A direct line that falls silent is nobody's to notice.
            "--vanish" => (o.line.relayed, o.line.vanish) = (true, Some(opt_value(a, &mut i)?.parse()?)),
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

/// The options of `record`, `replay` and `audio-hash`: the runs, the scenarios named and `--twice`.
fn parse_replay(a: &[String]) -> Res<(replay::Opts, Vec<String>, bool)> {
    let mut o = replay::Opts::new("scenarios".into(), "local/replay".into(), replay::default_jobs());
    let mut twice = false;
    let mut which = Vec::new();
    let mut i = 0;
    while i < a.len() {
        match a[i].as_str() {
            "--scenarios" => o.scenarios = opt_value(a, &mut i)?.into(),
            "--work" => o.work = opt_value(a, &mut i)?.into(),
            "-j" => o.jobs = opt_value(a, &mut i)?.parse()?,
            "--twice" => twice = true,
            f if f.starts_with('-') => return Err(format!("unknown option `{f}`").into()),
            // `m01-build`, `scenarios/m01-build.rec` and `m01-build.script` all name the same scenario.
            n => which.push(Path::new(n).file_stem().and_then(|s| s.to_str()).unwrap_or(n).to_string()),
        }
        i += 1;
    }
    Ok((o, which, twice))
}

fn parse_difftest(a: &[String]) -> Res<difftest::DifftestArgs> {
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
            p => d.ports.push(p.into()),
        }
        i += 1;
    }
    Ok(d)
}

fn parse_validate(a: &[String]) -> Res<validate::ValidateArgs> {
    let mut v = validate::ValidateArgs {
        opts: replay::Opts::new("scenarios".into(), "local/replay".into(), replay::default_jobs()),
        difftest: parse_difftest(&[])?,
        which: Vec::new(),
        run_difftest: true,
        run_replay: true,
        run_twice: true,
    };
    let mut i = 0;
    while i < a.len() {
        match a[i].as_str() {
            "--scenarios" => v.opts.scenarios = opt_value(a, &mut i)?.into(),
            "--work" => v.opts.work = opt_value(a, &mut i)?.into(),
            "-j" => v.opts.jobs = opt_value(a, &mut i)?.parse()?,
            "--dir" => v.difftest.dir = opt_value(a, &mut i)?.into(),
            "--clobber-ok" => {
                v.difftest.opts.clobber_ok = opt_value(a, &mut i)?.split(',').map(str::to_string).collect()
            }
            "-v" => v.difftest.verbose = true,
            "--no-difftest" => v.run_difftest = false,
            "--no-replay" => v.run_replay = false,
            "--no-twice" => v.run_twice = false,
            "--ports" => {
                v.difftest.ports.extend(opt_value(a, &mut i)?.split(',').filter(|p| !p.is_empty()).map(str::to_string))
            }
            f if f.starts_with('-') => return Err(format!("unknown option `{f}`").into()),
            n => v.which.push(Path::new(n).file_stem().and_then(|s| s.to_str()).unwrap_or(n).to_string()),
        }
        i += 1;
    }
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
    fn disc_command_extracts_the_image_and_the_cue_tracks() {
        let d = tmp("discok");
        fs::write(d.join("g.bin"), disc::tests::image()).unwrap();
        let (bin, out) = (d.join("g.bin"), d.join("out"));
        cmd_disc(&bin, &out).unwrap();
        assert_eq!(fs::read(out.join("README.TXT")).unwrap(), b"hello");
        assert!(!out.join("DIRECTX").exists() && !out.join("track02.raw").exists());
        // The sheet next to the image, in either case.
        for cue in ["g.CUE", "g.cue"] {
            fs::write(d.join(cue), "TRACK 02 AUDIO\nINDEX 01 00:00:40\n").unwrap();
            cmd_disc(&bin, &out).unwrap();
            assert_eq!(fs::metadata(out.join("track02.raw")).unwrap().len(), 5 * 2352, "{cue}");
            fs::remove_file(out.join("track02.raw")).unwrap();
            fs::remove_file(d.join(cue)).unwrap();
        }
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn checks_that_pass_fail_or_cannot_run_set_the_exit_code() {
        let d = tmp("checks");
        assert_eq!(verdict(Ok(true)), ExitCode::SUCCESS);
        assert_eq!(verdict(Ok(false)), ExitCode::FAILURE);
        assert_eq!(verdict(Err("no".into())), ExitCode::FAILURE);
        let fx = d.join("fx");
        fs::create_dir_all(&fx).unwrap();
        let fx_s = fx.to_str().unwrap();
        let validate = |extra: &[&str]| {
            let mut a = vec!["validate", "--dir", fx_s, "--no-replay", "--no-twice"];
            a.extend(extra);
            run(&args(&a))
        };
        assert_eq!(validate(&[]), ExitCode::SUCCESS);
        assert_eq!(validate(&["--ports", "0x4704dc"]), ExitCode::FAILURE);
        assert_eq!(validate(&["--wat"]), ExitCode::FAILURE);

        let trace = |run_dir: &str, hash: u32| {
            for side in ["host", "join"] {
                let p = d.join(run_dir).join(side);
                fs::create_dir_all(&p).unwrap();
                fs::write(p.join("trace.txt"), format!("1 1 1 0 {hash} 0\n")).unwrap();
            }
            d.join(run_dir).to_str().unwrap().to_string()
        };
        let (a, b, c) = (trace("a", 1), trace("b", 1), trace("c", 2));
        assert_eq!(run(&args(&["mp-compare", &a, &b])), ExitCode::SUCCESS);
        assert_eq!(run(&args(&["mp-compare", &a, &c])), ExitCode::FAILURE);
        assert_eq!(run(&args(&["mp-compare", &a, "/nonexistent"])), ExitCode::FAILURE);
        assert_eq!(run(&args(&["mp-compare", &a])), ExitCode::from(2));

        let dump = d.join("state-1.bin");
        fs::write(&dump, b"RLSD1").unwrap();
        let dump = dump.to_str().unwrap();
        assert_eq!(run(&args(&["mp-diff", dump, dump])), ExitCode::SUCCESS);
        assert_eq!(run(&args(&["mp-diff", dump, "/nonexistent"])), ExitCode::FAILURE);
        assert_eq!(run(&args(&["mp-diff", dump])), ExitCode::from(2));
        // A pair without its scripts.
        let w = d.join("w");
        let pair = ["mp-pair", "--scenarios", fx_s, "--work", w.to_str().unwrap(), "nosuch"];
        assert_eq!(run(&args(&pair)), ExitCode::FAILURE);
        assert_eq!(run(&args(&["mp-pair"])), ExitCode::FAILURE);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn mp_pair_options_name_the_pairs() {
        let (o, names) = parse_mp_pair(&args(&["a"])).unwrap();
        assert_eq!((o.scenarios.to_str(), o.work.to_str()), (Some("scenarios/mp-pair"), Some("local/mp")));
        assert_eq!((o.dumps.as_str(), o.timeout, names), ("", 900, vec!["a".to_string()]));
        assert_eq!(o.line, Default::default());
        let line = |a: &[&str]| {
            let l = parse_mp_pair(&args(a)).unwrap().0.line;
            (l.relayed, l.delay.always, l.delay.uneven, l.vanish)
        };
        assert_eq!(line(&["--relay", "a"]), (true, 0, 0, None));
        assert_eq!(line(&["--delay", "50", "--uneven", "9", "a"]), (false, 50, 9, None));
        assert_eq!(line(&["--delay", "50", "--vanish", "9", "a"]), (true, 50, 0, Some(9)));
        let a = ["--scenarios", "s", "a", "--work", "w", "--dumps", "1,9", "--timeout", "5", "b"];
        let (o, names) = parse_mp_pair(&args(&a)).unwrap();
        assert_eq!((o.scenarios.to_str(), o.work.to_str()), (Some("s"), Some("w")));
        assert_eq!((o.dumps.as_str(), o.timeout, names), ("1,9", 5, vec!["a".to_string(), "b".to_string()]));
        for bad in [&["--wat", "a"][..], &["--timeout", "x", "a"], &["--dumps"], &[]] {
            assert!(parse_mp_pair(&args(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn option_parsers_read_flags_values_and_targets() {
        let s = parse_slice(&args(&["--callers", "--asm-only", "--full", "--local", "d", "0x401000", "name"])).unwrap();
        assert!(s.callers && s.asm_only && s.full);
        assert_eq!((s.local.to_str(), s.targets.len()), (Some("d"), 2));
        assert!(parse_slice(&args(&[])).is_err());
        assert!(parse_slice(&args(&["--bogus", "x"])).is_err());
        assert!(parse_slice(&args(&["--local"])).err().unwrap().to_string().contains("needs a value"));

        let (o, which, twice) =
            parse_replay(&args(&["--scenarios", "sc", "--work", "w", "-j", "3", "--twice", "dir/m01.rec", "m02"]))
                .unwrap();
        assert_eq!((o.jobs, o.work.to_str(), twice), (3, Some("w"), true));
        assert_eq!(which, ["m01", "m02"]);
        assert!(parse_replay(&args(&["--wat"])).is_err());

        let d = parse_difftest(&args(&["--dir", "x", "--clobber-ok", "eax,ebx", "-v", "-j", "3", "0x4704dc"])).unwrap();
        assert!(d.verbose && d.opts.clobber_ok.len() == 2 && d.ports == ["0x4704dc"] && d.jobs == 3);
        assert!(parse_difftest(&args(&[])).unwrap().jobs >= 1);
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
            "--ports",
            "0x4704dc",
            "dir/m01.rec",
        ]))
        .unwrap();
        assert_eq!((v.opts.jobs, v.opts.work.to_str(), v.difftest.dir.to_str()), (5, Some("w"), Some("fx")));
        assert!(v.difftest.verbose && v.difftest.opts.clobber_ok == ["edx"] && v.which == ["m01"]);
        assert!(!v.run_difftest && !v.run_replay && !v.run_twice && v.difftest.ports == ["0x4704dc"]);
        assert!(parse_validate(&args(&["--wat"])).is_err());
    }

    #[test]
    fn replay_family_commands_report_errors_through_the_exit_code() {
        let d = tmp("family");
        let sc = d.join("sc");
        fs::create_dir_all(&sc).unwrap();
        let (sc_s, w) = (sc.to_str().unwrap(), d.join("w"));
        for cmd in ["record", "replay", "audio-hash"] {
            // No scenarios in the directory.
            assert_eq!(run(&args(&[cmd, "--scenarios", sc_s, "--work", w.to_str().unwrap()])), ExitCode::FAILURE);
        }
        assert_eq!(run(&args(&["replay", "--wat"])), ExitCode::FAILURE);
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
