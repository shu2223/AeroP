#![no_main]
use aerop::wire::*;
libfuzzer_sys::fuzz_target!(|data:&[u8]|{
 if let Ok(c)=negotiate(data,ALL){assert!((1..=7).contains(&c));}
 if let Ok(a)=address(data){assert_eq!(target(a),data);}
 if let Ok((a,b))=packet(data){assert_eq!(a.is_ipv4(),b.is_ipv4());assert!(data.len()<=MTU);}
});
