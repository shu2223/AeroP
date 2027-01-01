# AeroP

[English](README.md) · 简体中文 · [下载 v1.0.0](https://github.com/shu2223/AeroP/releases/tag/v1.0.0) · [Apache-2.0](LICENSE)

AeroP 是用 Rust 编写的传输协议实现，在经过身份验证的两端之间转发 TCP 连接、UDP 数据报和 IP 包。应用可以直接嵌入 [SDK](examples/sdk.rs)，也可以独立运行命令行客户端与服务端。

| 模式 | 数据通道 | 适用范围 |
| --- | --- | --- |
| AeroP/1 | QUIC 流和数据报，TLS 1.3 双向认证 | TCP、UDP 和 IP 参考实现 |
| AeroP/2 | BoringTun 加密 UDP | 实验性点对点 IP 及多路径 |
| Linux `kernel` | QUIC 控制会话，Linux XFRM 与 ESP | 仅供一次性网络命名空间内的 IP 隧道实验 |

**v1.0.0 是首次公开的软件版本。** 线协议独立编号。独立安全审计、长时间稳定性测试和完整性能验收仍待完成。请先阅读[安全边界](SECURITY.md)，仅在受控环境中试用。

## 从源码试用 SDK

在源码根目录使用 Rust 1.97.1 和本机编译工具链。Windows 需要 x64 MSVC 和 Windows SDK。

```sh
cargo run --locked --release --example sdk
cargo build --locked --release --bins
cargo test --locked --workspace --all-targets
cargo clippy --locked --all-targets -- -D warnings
```

第一条命令在本机回环启动两端，生成临时身份并校验 TCP 回显。成功时显示 `AeroP/1 echo OK`。构建后的三个程序位于 `target/release`。

## 直接试用发行包

从[发布页](https://github.com/shu2223/AeroP/releases/tag/v1.0.0)下载 Windows x64 ZIP 或 Linux x64 musl 压缩包。用 `Get-FileHash` 或 `sha256sum` 计算文件摘要，与 `SHA256SUMS` 核对。解压到仅自己可访问的目录，在解压后的程序目录运行。Windows 可在程序名后加 `.exe`。

```sh
./aerop-server init keys localhost
./aerop-server check examples/server.toml
```

配置检查成功会输出 `valid`。初始化会拒绝覆盖已有的 `keys` 目录。请妥善保管其中的凭据。接下来按顺序在四个独立终端各运行一行。

```sh
./aerop-bench listen 127.0.0.1:40101
./aerop-server serve examples/server.toml
./aerop-client run examples/client.toml
./aerop-bench run 127.0.0.1:40111 --samples 500 --rounds 5
```

最后一条命令通过本地客户端和服务端访问基准监听器，仅验证回环转发。用 Ctrl+C 停止各进程。可选 UDP 示例需要另行在 40102 端口启动应用。上述演示无需虚拟网卡，Windows TUN 模式需自行提供 Wintun DLL。

## 进一步阅读

- [线协议与测试向量](docs/protocol.md) · [架构](docs/architecture.md) · [术语](GLOSSARY.md)
- [部署、本机控制和 SDK](docs/deployment.md) · [Linux 内核通道](docs/kernel.md)
- [性能与待验证项](docs/performance.md) · [版本记录](CHANGELOG.md)

二进制发行包附有第三方许可声明，也可从源码目录执行 `python scripts/notice.py` 生成。
