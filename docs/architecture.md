# Architecture · 架构

## AeroP/1

A client connects over QUIC, authenticates both peers with TLS 1.3 and negotiates capabilities. A session owns the transport connection. Each TCP request gets its own bidirectional stream. UDP associations preserve message boundaries. IP mode carries packets over datagrams with a stream fallback when required. The server checks authorization before opening a target. Reconnecting creates a new session and leaves replay decisions to the application.

```text
Application → local listener → Client → authenticated QUIC → Server → allowed target
                                  ↑                           ↑
                             Rust SDK                   local control
```

客户端与服务端完成双向身份验证后协商能力。每条 TCP 连接使用独立双向流，UDP 关联保留数据报边界。IP 通道优先使用数据报，必要时回退到流。服务端在连接目标前执行策略检查。重新建连后由应用决定是否重试旧请求。

| Source | Responsibility · 职责 |
| --- | --- |
| [wire](../src/wire.rs) | Framing and input validation · 编解码与输入检查 |
| [identity](../src/identity.rs), [session](../src/session.rs) | Certificates, negotiation, session lifetime · 证书、协商与会话生命周期 |
| [relay](../src/relay.rs), [forward](../src/forward.rs) | TCP, UDP and IP forwarding · 业务转发 |
| [paths](../src/paths.rs), [adaptive](../src/adaptive.rs) | Path selection and window sizing · 路径选择与窗口控制 |
| [control](../src/control.rs) | Local management API · 本机管理接口 |
| [device](../src/device.rs) | Shared IP channel and TUN adapter · IP 通道与虚拟设备 |

## Experimental IP paths · 实验性 IP 通道

[AeroP/2](../src/v2.rs) uses BoringTun over fixed UDP endpoints. Peers can alternate paths or replicate packets. The separate [Linux backend](../src/kernel.rs) authenticates over QUIC and installs narrowly scoped XFRM policies for ESP. It requires privileged, disposable network namespaces. Neither backend is selected automatically by AeroP/1.

AeroP/2 使用固定 UDP 对端，可轮转路径或复制数据包。Linux 内核通道使用独立的 QUIC 控制会话和 ESP 数据通道。两种实现均须显式选择。设计取舍见[传输实现](adr/0001-transport.md)与[内核通道](adr/0002-kernel.md)。
