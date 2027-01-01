use aerop::wire::*;
use proptest::prelude::*;
#[test]
fn target_vector() {
    let addr = "127.0.0.1:443".parse().unwrap();
    assert_eq!(target(addr), [4, 127, 0, 0, 1, 1, 187]);
    for n in 0..7 {
        assert!(address(&target(addr)[..n]).is_err());
    }
    assert!(address(&[6; 19]).is_ok());
    assert!(address(&[4; 19]).is_err());
}
proptest! {#[test] fn roundtrip(ip in any::<std::net::IpAddr>(), port in 1..=65535u16){
 let a=std::net::SocketAddr::new(ip,port);
 prop_assert_eq!(address(&target(a)).unwrap(),a);
}}
