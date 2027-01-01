# AeroP/3

[简体中文](README.zh-CN.md) · [Wire format](docs/p3-wire.md) · [Security](SECURITY.md)

AeroP carries point-to-point IPv4 and IPv6 traffic in authenticated UDP datagrams. A mutually authenticated TLS 1.3 control channel coordinates traffic keys, link parameters and rotation. The Rust SDK, userspace tunnel and Linux kernel link share one wire format.

## Build and test

Use Rust 1.97.1 with the native build tools for your platform. The default build produces `aerop3`. The SDK example runs on loopback without administrator privileges.

```sh
cargo build --locked --release
cargo test --locked --workspace --all-targets
cargo run --locked --release --example aerop3-probe
```

See the [operator guide](p3/README.md) and [architecture](docs/architecture.md). Use the kernel module only on a dedicated disposable Linux machine with matching headers. The kernel component is GPL-2.0-only. The Rust package is Apache-2.0. P3 is the only maintained implementation. [Download v3.0.0 and review the test limitations](https://github.com/shu2223/AeroP/releases/tag/v3.0.0). Windows Wintun operation remains unverified.
