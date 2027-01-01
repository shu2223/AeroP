use aerop::wire::*;
use proptest::prelude::*;
#[test]
fn boundaries() {
    let mut ip = vec![0; 1280];
    ip[0] = 0x60;
    ip[4..6].copy_from_slice(&1240u16.to_be_bytes());
    assert!(packet(&ip).is_ok());
    for i in 0..ip.len() {
        assert!(packet(&ip[..i]).is_err());
    }
    ip.push(0);
    assert!(packet(&ip).is_err());
    let mut ip = [0; 20];
    ip[0] = 0x45;
    ip[3] = 20;
    ip[12] = 10;
    ip[16] = 127;
    assert_eq!(packet(&ip).unwrap().0.to_string(), "10.0.0.0");
    ip[0] = 0x46;
    assert!(packet(&ip).is_err());
    ip[0] = 0x44;
    assert!(packet(&ip).is_err());
    assert!(address(&[4, 127, 0, 0, 1, 0, 0]).is_err());
    assert!(negotiate(&offer(0, 0), 7).is_err());
    assert!(negotiate(&offer(1, 2), 7).is_err());
}
proptest! {
 #[test]fn arbitrary(v in prop::collection::vec(any::<u8>(),0..1500)){
 if let Ok(a)=address(&v){prop_assert_eq!(target(a),v.clone());}
 if let Ok(c)=negotiate(&v,7){prop_assert!(c<=7);}
 if let Ok((s,d))=packet(&v){prop_assert_eq!(s.is_ipv4(),d.is_ipv4());}
 }
}
