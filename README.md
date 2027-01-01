# AeroP/3

[简体中文](README.zh-CN.md) · [Wire format](docs/p3-wire.md) · [Security](SECURITY.md)

AeroP 3.1 adds full and CIDR-based split VPN clients with a Linux Internet gateway. See the [VPN guide](docs/vpn.md). The original point-to-point profile is still the default for existing configurations. A mutually authenticated TLS 1.3 control channel coordinates traffic keys, link parameters and rotation. VPN mode uses the Rust userspace backend. The isolated kernel module remains point-to-point.

## Build and test

Use Rust 1.97.1 with the native build tools for your platform. The default build produces `aerop3`. The SDK example runs on loopback without administrator privileges.

```sh
cargo build --locked --release
cargo test --locked --workspace --all-targets
cargo run --locked --release --example aerop3-probe
```

See the [operator guide](p3/README.md) and [architecture](docs/architecture.md). Use the kernel module only on a dedicated disposable Linux machine with matching headers. The kernel component is GPL-2.0-only. The Rust package is Apache-2.0. P3 is the only maintained implementation. [Download v3.1.0](https://github.com/shu2223/AeroP/releases/tag/v3.1.0). The 3.1 Windows Wintun client was tested over a real WAN with a Linux gateway. See [verification scope](docs/vpn-validation.md).
