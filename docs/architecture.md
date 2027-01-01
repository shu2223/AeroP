# AeroP/3 架构

[控制层](../p3/src/control.rs)以专属 CA 验证双方身份，通过 TLS 1.3 协商地址、套件、MTU 以及密钥代次。[会话管理](../p3/src/session.rs)协调保活、收发和换钥。客户端主动建立 TCP 控制连接，实际 IP 业务分方向走 UDP。

- [Rust 数据通道](../p3/src/lib.rs)通过 SDK 或 TUN 连接本端 IP 栈，使用 ring 原地加解密。
- [Linux 数据通道](../p3/kernel/aerop3.c)使用原生网卡、UDP tunnel 与 Kernel Crypto API。关闭控制设备时释放链路和密钥。
- [互通测试](../p3/lab/pair.sh)覆盖双端后端组合、MTU 协商、弱网和密钥轮换。

点对点模式两端可独立选择后端，使用相同的[线协议](p3-wire.md)。见[架构决定](adr/0004-p3.md)。

## VPN 网络配置

新版用户态通道在 [vpn.rs](../p3/src/vpn.rs) 校验本地策略和 UDP 映射，复用现有帧、会话和换钥逻辑。[网络设置](../p3/src/network.rs)由命令行会话管理。客户端保护规则在首次连接前建立，跨重连保留。路由、DNS 和网关 NAT 与每次虚拟网卡连接一起建立并清理。SDK 的 with_channel 仅提供包收发和地址检查，不修改操作系统设置。
