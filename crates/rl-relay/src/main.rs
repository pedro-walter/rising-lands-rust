//! `rl-relay`: the relay server for network games (P6-50, `docs/HOWTO.md`).

use rl_relay::{Limits, Relay};
use std::net::TcpListener;
use std::process::ExitCode;
use std::time::Duration;

const USAGE: &str = "usage: rl-relay [--listen ADDRESS:PORT] [--rooms N] [--connections N] [--day-gb N] [--log MINUTES]

  --listen       where to listen (default 127.0.0.1:47625: this machine only; [::]:47625 for everyone)
  --rooms        games at a time (default 200)
  --connections  connections at a time, 7 for a game of four (default 1500)
  --day-gb       traffic a day after which no new game starts (default 20)
  --log          print the number of rooms, connections and bytes every so many minutes (default: never)";

#[derive(Debug, PartialEq)]
struct Options {
    listen: String,
    limits: Limits,
    log: u64,
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut o = Options { listen: format!("127.0.0.1:{}", rl_net::relay::PORT), limits: Limits::default(), log: 0 };
    let mut args = args.iter();
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{a} needs a value"));
        let number = |v: &String| v.parse::<u64>().map_err(|_| format!("{a}: `{v}` is not a number"));
        match a.as_str() {
            "--listen" => o.listen = value()?.clone(),
            "--rooms" => o.limits.rooms = number(value()?)? as usize,
            "--connections" => o.limits.connections = number(value()?)? as usize,
            "--day-gb" => o.limits.day_bytes = number(value()?)?.saturating_mul(1 << 30),
            "--log" => o.log = number(value()?)?,
            _ => return Err(format!("unknown option `{a}`")),
        }
    }
    Ok(o)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let o = match parse(&args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let relay = match TcpListener::bind(&o.listen).and_then(|l| Relay::start(l, o.limits)) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {}: {e}", o.listen);
            return ExitCode::FAILURE;
        }
    };
    println!("listening on {}", relay.address());
    if o.log == 0 {
        relay.wait();
        return ExitCode::SUCCESS;
    }
    loop {
        std::thread::sleep(Duration::from_secs(o.log.saturating_mul(60)));
        let s = relay.stats();
        println!("rooms {}, joiners {}, connections {}, bytes {}", s.rooms, s.joined, s.connections, s.bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(a: &[&str]) -> Result<Options, String> {
        parse(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn options_change_the_limits() {
        let d = p(&[]).unwrap();
        assert_eq!((d.listen.as_str(), &d.limits, d.log), ("127.0.0.1:47625", &Limits::default(), 0));
        let o =
            p(&["--listen", "[::]:9", "--rooms", "3", "--connections", "21", "--day-gb", "2", "--log", "5"]).unwrap();
        assert_eq!((o.listen.as_str(), o.log), ("[::]:9", 5));
        assert_eq!((o.limits.rooms, o.limits.connections, o.limits.day_bytes), (3, 21, 2 << 30));
        for bad in [&["--rooms"][..], &["--rooms", "x"], &["--rooms", "-1"], &["go"]] {
            assert!(p(bad).is_err(), "{bad:?}");
        }
    }
}
