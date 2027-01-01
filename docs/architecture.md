# AeroP/3 架构

[控制层](../p3/src/control.rs)以专属 CA 验证双方身份，通过 TLS 1.3 协商地址、套件、MTU 以及密钥代次。[会话管理](../p3/src/session.rs)协调保活、收发和换钥。客户端主动建立 TCP 控制连接，实际 IP 业务分方向走 UDP。

- [Rust 数据通道](../p3/src/lib.rs)通过 SDK 或 TUN 连接本端 IP 栈，使用 ring 原地加解密。
- [Linux 数据通道](../p3/kernel/aerop3.c)使用原生网卡、UDP tunnel 与 Kernel Crypto API。关闭控制设备时释放链路和密钥。
- [互通测试](../p3/lab/pair.sh)覆盖双端后端组合、MTU 协商、弱网和密钥轮换。

两端可独立选择后端，使用相同的[线协议](p3-wire.md)。见[架构决定](adr/0004-p3.md)。
