//! The peers of a game played turn by turn, without a game: [`Ahead`] alone.

use super::*;

/// The order that player `clan` gives in turn `turn`: one in three turns.
fn order_of(clan: u8, turn: u32) -> Order {
    if (turn + clan as u32).is_multiple_of(3) { [5, turn as u16, clan as u16, 0, 0, (turn & 1) as u16] } else { BLANK }
}

/// `players` peers, the first the host, play `turns` turns with N as `delay` says for each; each message arrives when the
/// peer it is for has nothing else to go on with. Answers what each ran: the turn, the clan, the order.
fn play(players: u8, turns: u32, delay: impl Fn(u32) -> u8) -> Vec<Vec<(u32, u8, Order)>> {
    let clans: Vec<u8> = (0..players).collect();
    let mut peers = vec![Ahead::default(); players as usize];
    let mut ways = vec![vec![VecDeque::new(); players as usize]; players as usize];
    for (i, p) in peers.iter_mut().enumerate() {
        p.begin(i == 0, delay(0));
    }
    let mut ran = vec![Vec::new(); players as usize];
    let mut given = vec![0; players as usize];
    while ran.iter().any(|r: &Vec<_>| r.len() < (turns * players as u32) as usize) {
        for me in 0..players as usize {
            let p = &mut peers[me];
            if p.turn == turns {
                continue;
            }
            if given[me] == p.turn {
                given[me] += 1;
                if me == 0 {
                    p.ask(delay(p.turn));
                }
                if let Some(m) = p.give(me as u8, order_of(me as u8, p.turn)) {
                    assert!(m.len() != 0x10 && m.len() != 0x48);
                    (0..players as usize).filter(|o| *o != me).for_each(|o| ways[me][o].push_back(m.clone()));
                }
            }
            let turn = p.turn;
            for (from, to) in (0..).zip(&mut ways) {
                if !p.ready(&clans)
                    && let Some(m) = to[me].pop_front()
                {
                    p.take(from, &m);
                }
            }
            if p.ready(&clans) {
                let orders = p.turn_over(me as u8, &clans);
                for &(c, o) in &orders {
                    // An order says in which turn it was given, whatever it had to wait for.
                    assert!(o == Some(BLANK) || o.unwrap()[1] as u32 == p.clicked(c));
                }
                ran[me].extend(orders.into_iter().map(|(c, o)| (turn, c, o.unwrap())));
            }
        }
    }
    ran
}

#[test]
fn every_peer_runs_the_same_orders_and_loses_none_however_n_changes() {
    let changing = |t: u32| [2, 9, 0, 30, 1, 1, 5][(t / 11) as usize % 7];
    for players in 2..=4 {
        let steady: [Box<dyn Fn(u32) -> u8>; 4] =
            [Box::new(|_| 0), Box::new(|_| 1), Box::new(|_| 6), Box::new(changing)];
        for (kind, delay) in steady.into_iter().enumerate() {
            let ran = play(players, 300, delay);
            for r in &ran[1..] {
                assert_eq!(r, &ran[0], "{players} players, {kind}");
            }
            for clan in 0..players {
                let got: Vec<Order> = ran[0].iter().filter(|r| r.1 == clan && r.2 != BLANK).map(|r| r.2).collect();
                let want: Vec<Order> = (0..300).map(|t| order_of(clan, t)).filter(|o| *o != BLANK).collect();
                // In their order; the last ones are still on their way.
                assert_eq!(got[..], want[..got.len()], "{players} players, {kind}");
                assert!(want.len() - got.len() <= 14, "{} of {}", got.len(), want.len());
            }
        }
    }
}

#[test]
fn an_order_is_run_n_turns_after_it_was_given() {
    for n in [0, 1, 4] {
        for (turn, clan, order) in play(2, 60, |_| n).concat() {
            let want = turn.checked_sub(n as u32).map_or(BLANK, |t| order_of(clan, t));
            assert_eq!(order, want, "{n} ahead, turn {turn}");
        }
    }
}

#[test]
fn the_first_message_covers_the_first_turns() {
    let mut a = Ahead::default();
    a.begin(true, 3);
    let order = [5, 0x1234, 0, 0, 0, 0];
    let m = a.give(1, order).unwrap();
    assert_eq!(m.len(), HEAD + 4 * ORDER_SIZE);
    assert_eq!(read(&m), Some((0, Some(3), vec![(BLANK, 0), (BLANK, 0), (BLANK, 0), (order, 3)])));
    assert_eq!((a.sent_ahead(), a.given, a.run), (4, 1, 0));
    // Another player says nothing of N.
    let mut b = Ahead::default();
    b.begin(false, 0);
    assert_eq!(read(&b.give(0, BLANK).unwrap()), Some((0, None, vec![(BLANK, 0)])));
    b.ask(9);
    assert_eq!(b.wanted, None, "only the host asks");
}

#[test]
fn n_changes_a_turn_after_the_hosts_record_on_the_host_too() {
    let mut a = Ahead::default();
    a.begin(true, 0);
    a.ask(2);
    a.give(0, BLANK).unwrap();
    assert_eq!(a.delay(), 0);
    a.turn_over(0, &[0]);
    assert_eq!(a.delay(), 2);
    let m = a.give(0, [7; 6]).unwrap();
    assert_eq!(read(&m), Some((1, Some(2), vec![(BLANK, 0), (BLANK, 0), ([7; 6], 2)])));
    // Down again, said first in the record for turn 4; then an order waits for the next turn without a record.
    a.ask(1);
    a.turn_over(0, &[0]);
    for turn in 2..5 {
        assert_eq!((a.turn, a.delay()), (turn, 2));
        assert_eq!(read(&a.give(0, BLANK).unwrap()), Some((turn + 2, Some(1), vec![(BLANK, 0)])));
        a.turn_over(0, &[0]);
    }
    assert_eq!((a.turn, a.next, a.delay(), a.run), (5, 7, 1, 1));
    assert_eq!(a.give(0, [8; 6]), None);
    a.turn_over(0, &[0]);
    assert_eq!(read(&a.give(0, BLANK).unwrap()), Some((7, Some(1), vec![([8; 6], 2)])));
}

#[test]
fn what_is_no_record_for_a_turn_to_come_changes_nothing() {
    let mut host = Ahead::default();
    host.begin(true, 1);
    let m = host.give(0, [3; 6]).unwrap();
    let mut a = Ahead::default();
    a.begin(false, 0);
    let mut marked = m.clone();
    marked[0] ^= 1;
    for bad in [&m[..m.len() - 1], &m[..5], &[], &[0; 0x10], &marked] {
        a.take(0, bad);
    }
    assert!(a.records[0].is_empty());
    a.take(0, &m);
    a.take(0, &m);
    assert_eq!(a.records[0].len(), 2, "the second time they are there already");
    // More than the most is not believed.
    let mut much = host.clone();
    much.next = 2;
    much.delay = 2;
    let mut m = much.give(0, BLANK).unwrap();
    m[4] = 200;
    a.take(0, &m);
    assert_eq!(a.records[0].back().unwrap().delay, Some(MOST));
}

#[test]
fn a_player_who_leaves_is_out_after_his_last_record() {
    let mut a = Ahead::default();
    a.begin(false, 0);
    let mut other = Ahead::default();
    other.begin(true, 1);
    let m = other.give(0, [4; 6]).unwrap();
    a.take(0, &m);
    a.left[0] = Some(0x500);
    let clans = [0, 1];
    assert!(!a.ready(&clans), "our own is not there yet");
    for want in [Some(BLANK), Some([4; 6]), None] {
        a.give(1, BLANK);
        assert!(a.ready(&clans));
        assert_eq!(a.turn_over(1, &clans)[0], (0, want));
    }
}
