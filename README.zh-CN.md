# AeroP/3

[English](README.md) · [线协议](docs/p3-wire.md) · [安全边界](SECURITY.md)

AeroP 只保留 P3 一套实现。P3 用自主设计的 UDP 报文承载点对点 IPv4、IPv6 流量，使用双向认证的 TLS 1.3 控制连接协商会话和轮换密钥。Rust 用户态和 Linux 内核模块共用线协议。

## 构建与验证

使用 Rust 1.97.1 及对应平台的编译工具。默认构建生成 `aerop3`。SDK 回环自检无需管理员权限。

```sh
cargo build --locked --release
cargo test --locked --workspace --all-targets
cargo run --locked --release --example aerop3-probe
```

请阅读[运行指南](p3/README.md)、[架构](docs/architecture.md)及[研发决定](docs/adr/0004-p3.md)。Linux 内核组件使用 GPL-2.0-only，限专用可销毁测试环境。Rust 包使用 Apache-2.0。[下载 v3.0.0 并查看测试限制](https://github.com/shu2223/AeroP/releases/tag/v3.0.0)。Windows 实际 Wintun 网卡互通仍待验证。
