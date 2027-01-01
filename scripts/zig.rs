use std::{env,process::{exit,Command}};
fn main(){
 let mut c=Command::new("zig");
 if env::args().next().unwrap().contains("ap-ar"){c.arg("ar");}else{c.args(["cc","-target","x86_64-linux-musl"]);}
 exit(c.args(env::args().skip(1).filter(|s|!s.starts_with("--target="))).status().unwrap().code().unwrap_or(1))
}
