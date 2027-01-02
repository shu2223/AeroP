# AeroP/3

[English](README.md) · [线协议](docs/p3-wire.md) · [安全边界](SECURITY.md)

AeroP 3.1 支持通过 Linux 网关访问互联网。详见[全局 VPN 与 CIDR 分流指南](docs/vpn.md)。旧配置仍为点对点模式。P3 用自主设计的 UDP 报文承载点对点 IPv4、IPv6 流量，使用双向认证的 TLS 1.3 控制连接协商会话和轮换密钥。VPN 使用 Rust 用户态后端，Linux 内核模块保留隔离点对点模式。

## 构建与验证

使用 Rust 1.97.1 及对应平台的编译工具。默认构建生成 `aerop3`。SDK 回环自检无需管理员权限。

```sh
cargo build --locked --release
cargo test --locked --workspace --all-targets
cargo run --locked --release --example aerop3-probe
```

请阅读[运行指南](p3/README.md)、[架构](docs/architecture.md)及[研发决定](docs/adr/0004-p3.md)。Linux 内核组件使用 GPL-2.0-only，限专用可销毁测试环境。Rust 包使用 Apache-2.0。[下载 v3.1.0](https://github.com/shu2223/AeroP/releases/tag/v3.1.0)。3.1 已通过 Windows Wintun 到 Linux 网关的公网短测，详见[验证记录](docs/vpn-validation.md)。

可选的[用户态网关研究日志与隧道回显](docs/research.md)默认关闭，需由网关管理员分别启用。
