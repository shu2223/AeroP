#[path = "../src/kernel/budget.rs"]
mod budget;

use budget::*;

#[test]
fn common_mtu_never_exceeds_either_confirmed_outer_budget() {
    // 1472-byte UDP payload plus IPv4+UDP fits an outer MTU of 1500.
    assert_eq!(offer(1472), 1444);
    assert_eq!(offer(1452), 1424);
    assert_eq!(offer(1200), BASE_MTU);
    assert_eq!(common(1444, 1424), Some(1424));
    assert_eq!(common(1424, 1444), Some(1424));
    assert_eq!(common(1280, 1444), Some(BASE_MTU));
    for bad in [0, 1279, 1281, 1445, u16::MAX] {
        assert_eq!(common(1444, bad), None);
        assert_eq!(common(bad, 1444), None);
    }
    for udp in 1308..=1472 {
        let mtu = offer(udp);
        assert!(mtu >= BASE_MTU && mtu.is_multiple_of(4));
        assert!(mtu + 56 <= udp + 28);
    }
}

#[test]
fn shaped_batches_preserve_the_wire_budget_and_count_whole_segments() {
    let slow = Budget::new(100, 1280);
    assert_eq!(slow.kbit(), 97000);
    assert_eq!(slow.initial_window(), None);
    assert_eq!(slow.batch_bytes(), Some(5120));
    let weak = Budget::new(500, 1280);
    assert_eq!(weak.kbit(), 485000);
    assert_eq!(weak.initial_window(), Some(32));
    assert_eq!(weak.batch_bytes(), Some(28160));
    assert_eq!(Budget::new(250, 1280).initial_window(), Some(22));
    assert_eq!(Budget::new(10000, 1280).batch_bytes(), None);
    assert_eq!(Budget::new(1, 1280).batch_bytes(), Some(4096));
    assert_eq!(Budget::new(100, 1280).payload_ceiling_kbit(), 88964);
    assert_eq!(weak.payload_ceiling_kbit(), 444822);
}

#[test]
fn rate_limits_hold_at_every_supported_mtu_and_budget() {
    for mtu in (BASE_MTU..=1444).step_by(4) {
        let packet = u32::from(mtu) + OVERHEAD;
        for rate in 1..=10000 {
            let b = Budget::new(rate, mtu);
            assert!(b.payload_ceiling_kbit() < b.kbit());
            if let Some(n) = b.initial_window() {
                assert!((11..=32).contains(&n));
                assert!(n * packet * 8 <= b.kbit());
            }
            let bytes = b.batch_bytes().unwrap_or(65536);
            assert!((4096..=65536).contains(&bytes));
            if bytes > 4096 && bytes < 65536 {
                assert!(bytes.is_multiple_of(u32::from(mtu)));
                assert!(bytes / u32::from(mtu) * packet * 16 <= b.kbit());
            }
        }
    }
}
