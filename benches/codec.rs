use aerop::wire::*;
use criterion::{Criterion, criterion_group, criterion_main};
use std::hint::black_box;
fn codec(c: &mut Criterion) {
    let hello = offer(ALL, TCP);
    c.bench_function("hello", |b| {
        b.iter(|| negotiate(black_box(&hello), ALL).unwrap())
    });
    let dst = target("[2001:db8::1]:443".parse().unwrap());
    c.bench_function("target6", |b| b.iter(|| address(black_box(&dst)).unwrap()));
    let mut v = [0u8; MTU];
    v[0] = 0x60;
    v[4..6].copy_from_slice(&1240u16.to_be_bytes());
    c.bench_function("ip6_1280", |b| b.iter(|| packet(black_box(&v)).unwrap()));
}
criterion_group!(benches, codec);
criterion_main!(benches);
