# AeroP

English · [简体中文](README.zh-CN.md) · [Download v1.0.0](https://github.com/shu2223/AeroP/releases/tag/v1.0.0) · [Apache-2.0](LICENSE)

AeroP is a Rust transport protocol implementation for forwarding TCP connections, UDP datagrams and IP packets between authenticated peers. Embed the [SDK](examples/sdk.rs) or run the client and server from a terminal.

| Mode | Data path | Scope |
| --- | --- | --- |
| AeroP/1 | QUIC streams and datagrams with mutual TLS 1.3 | Reference implementation for TCP, UDP and IP |
| AeroP/2 | Encrypted UDP via BoringTun | Experimental point-to-point IP and multipath |
| Linux `kernel` | QUIC control session with Linux XFRM and ESP | Experimental IP tunnel in disposable network namespaces |

**v1.0.0 is the first public software release.** Wire versions are separate. Independent security review, long-duration testing and the full performance comparison remain open. Use controlled environments and read the [security limits](SECURITY.md) before testing.

## Try the SDK

With Rust 1.97.1 and a native build toolchain, run these commands in the source directory. On Windows use the x64 MSVC toolchain with the Windows SDK.

```sh
cargo run --locked --release --example sdk
cargo build --locked --release --bins
cargo test --locked --workspace --all-targets
cargo clippy --locked --all-targets -- -D warnings
```

The first command runs both peers on loopback, creates temporary identities and checks a TCP echo. Look for `AeroP/1 echo OK`. The build puts the three executables in `target/release`.

## Try the binaries

Choose the Windows x64 ZIP or Linux x64 musl archive from [Releases](https://github.com/shu2223/AeroP/releases/tag/v1.0.0). Compare its SHA-256 digest with `SHA256SUMS` using `Get-FileHash` or `sha256sum`. Extract into a private directory and run from the extracted folder. Windows users can append `.exe`.

```sh
./aerop-server init keys localhost
./aerop-server check examples/server.toml
```

Check for `valid`. Initialization refuses to overwrite an existing `keys` directory. Keep it private. Run each line below in a separate terminal, in order.

```sh
./aerop-bench listen 127.0.0.1:40101
./aerop-server serve examples/server.toml
./aerop-client run examples/client.toml
./aerop-bench run 127.0.0.1:40111 --samples 500 --rounds 5
```

The last command sends traffic through the local client and server to the benchmark listener. This checks loopback forwarding only. Stop the processes with Ctrl+C. The optional UDP example requires a separate application on port 40102. The demo needs no TUN device. Windows TUN requires a separately supplied Wintun DLL.

## Explore the implementation

- [Wire format and test vectors](docs/protocol.md) · [Architecture](docs/architecture.md) · [Glossary](GLOSSARY.md)
- [Deployment, local control and SDK](docs/deployment.md) · [Linux kernel channel](docs/kernel.md)
- [Performance and open validation work](docs/performance.md) · [Changes](CHANGELOG.md)

Detailed protocol and deployment notes are in Chinese. Dependency notices ship with each binary archive and can be generated from the source tree with `python scripts/notice.py`.
