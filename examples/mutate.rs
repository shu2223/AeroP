//! Portable deterministic parser soak, independent of the coverage-guided libFuzzer target.
use aerop::wire::*;
use std::time::{Duration, Instant};
fn main() {
    let seconds = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "86400".into())
        .parse::<u64>()
        .unwrap();
    let mut seed = 0xf512ca711ca38d15u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as usize
    };
    let mut n = 0u64;
    let start = Instant::now();
    let mut last = 0;
    let mut v = [0u8; 2048];
    while start.elapsed().as_secs() < seconds {
        for _ in 0..8192 {
            let len = match next() % 6 {
                0 => 8,
                1 => 7,
                2 => 19,
                3 => 20,
                4 => 40,
                _ => next() % 2049,
            };
            for b in &mut v[..len.min(40)] {
                *b = next() as u8;
            }
            match next() % 7 {
                0 => v[..4].copy_from_slice(b"AP\x01\0"),
                1 => v[0] = 4,
                2 => v[0] = 6,
                3 => {
                    v[0] = 69;
                    v[2..4].copy_from_slice(&(len as u16).to_be_bytes())
                }
                4 if len >= 40 => {
                    v[0] = 96;
                    v[4..6].copy_from_slice(&((len - 40) as u16).to_be_bytes())
                }
                _ => {}
            }
            let data = &v[..len];
            if let Ok(c) = negotiate(data, ALL) {
                assert!((1..=7).contains(&c));
                assert_eq!(len, 8)
            }
            if let Ok(a) = address(data) {
                assert_eq!(target(a), data)
            }
            if let Ok((a, b)) = packet(data) {
                assert_eq!(a.is_ipv4(), b.is_ipv4());
                assert!(len <= MTU)
            }
            n += 1;
        }
        let elapsed = start.elapsed().as_secs();
        if last == 0 || elapsed >= last + 300 {
            println!("seconds={elapsed} inputs_per_parser={n}");
            last = elapsed + 1;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    println!(
        "completed seconds={} inputs_per_parser={n}",
        start.elapsed().as_secs()
    );
}
