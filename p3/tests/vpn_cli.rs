use aerop3::{Config, Mode};
use std::process::Command;

#[test]
fn generate_full_and_split_without_exposing_a_server_to_unauthenticated_clients() {
    let root = tempfile::tempdir().unwrap();
    for split in [false, true] {
        let dir = root.path().join(split.to_string());
        let mut init = Command::new(env!("CARGO_BIN_EXE_aerop3"));
        init.arg("init-vpn")
            .arg(&dir)
            .arg("192.0.2.5:42000")
            .args(["--dns", "9.9.9.9"]);
        if split {
            init.args(["--route", "8.8.8.0/24", "--route", "2606:4700::/32"]);
        }
        assert!(init.status().unwrap().success());
        let mut c = Config::read(&dir.join("client/p3.toml")).unwrap();
        let s = Config::read(&dir.join("server/p3.toml")).unwrap();
        assert_eq!(s.mode, Mode::Gateway);
        assert_eq!(c.mode, if split { Mode::Split } else { Mode::Full });
        assert_eq!(c.dns[0].to_string(), "9.9.9.9");
        assert_eq!(c.routes.len(), if split { 2 } else { 0 });
        assert!(!init.output().unwrap().status.success());
        c.routes = vec!["8.0.0.0/6".parse().unwrap()];
        assert!(c.validate().is_err(), "must not capture private subnets");
        c.routes = vec!["0.0.0.0/0".parse().unwrap()];
        assert!(c.validate().is_err());
        c.dns.clear();
        assert!(c.validate().is_err());
    }
}
