use super::*;

fn ms(all: &[u64]) -> Vec<Duration> {
    all.iter().map(|m| Duration::from_millis(*m)).collect()
}

const STEP: Duration = Duration::from_micros(33_333);

#[test]
fn n_covers_the_way_and_is_nothing_on_a_local_network() {
    let n = |m: u64| turns(Duration::from_millis(m), STEP);
    assert_eq!([0, 1, 3, 4, 20, 36, 37, 50, 150, 300].map(n), [0, 0, 0, 1, 1, 1, 2, 2, 5, 9]);
    assert_eq!(n(60_000), MOST);
    assert_eq!(turns(Duration::from_millis(50), STEP / 2), 3, "at double speed");
    assert_eq!(turns(Duration::from_millis(50), Duration::ZERO), MOST);
}

#[test]
fn the_way_is_half_the_trip_of_two_and_both_halves_of_more() {
    assert_eq!(way(&[], false), Duration::ZERO);
    assert_eq!(way(&[vec![]], true), Duration::ZERO);
    assert_eq!(way(&[ms(&[40])], false), Duration::from_millis(20));
    // One late answer is not the line.
    assert_eq!(way(&[ms(&[40, 400, 42, 41])], false), Duration::from_millis(21));
    let three = [ms(&[40, 40]), ms(&[100, 100]), ms(&[60, 60])];
    assert_eq!(way(&three, false), Duration::from_millis(80));
    assert_eq!(way(&three, true), Duration::from_millis(100), "the host's computer clans");
}

#[test]
fn a_test_can_force_n() {
    let f = Forced::parse("2,6,0:50").unwrap();
    assert_eq!([0, 49, 50, 100, 149, 150].map(|t| f.at(t)), [2, 2, 6, 0, 0, 2]);
    assert_eq!(Forced::parse("4").unwrap().at(9999), 4);
    for bad in ["", "x", "31", "1:0", "1,2,3,4,5,6,7,8,9", "1:"] {
        assert_eq!(Forced::parse(bad), None, "{bad}");
    }
}
