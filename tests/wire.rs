use aerop::wire::*;
#[test]
fn hello_vector() {
    let bytes = b"AP\x01\x00\x00\x07\x00\x01";
    assert_eq!(offer(7, 1), *bytes);
    assert_eq!(negotiate(bytes, 3).unwrap(), 3);
    assert!(negotiate(bytes, 2).is_err());
    for n in 0..8 {
        assert!(negotiate(&bytes[..n], 7).is_err());
    }
    assert!(negotiate(b"AP\x02\x00\x00\x07\x00\x01", 7).is_err());
}
