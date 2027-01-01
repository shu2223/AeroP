# 构建、运行和集成

## 两种部署

### AeroP/1

在可信机器上运行一次 `aerop-server init keys localhost`。生成的是研发凭据。生产环境应使用受管理的 CA 和证书生命周期。独立测试机分别放置 keys/server 或 keys/client 子目录，每个子目录包含 ca.der、cert.der 和 secret.key。客户端 name 必须匹配服务端证书 SAN。不要把整个 keys 目录分发到两台主机。

从 examples/server.toml 和 examples/client.toml 开始。相对路径以启动目录为基准。服务端只对 policy.targets 中精确 IP 与端口的组合提供转发。可在顶层配置 client_sha256，值为允许的客户端叶证书 DER 的 SHA-256 十六进制。身份检查通过后仍会执行目标检查。服务端 listen 是 QUIC 的 UDP 监听地址，客户端 server 指向该地址。客户端业务端口仅支持本机回环。

开启 IP 模式时，服务端设置 policy.tunnel 为 true。两端各增加一个顶层设备表。下面的地址属于同一对测试节点，对端配置交换 local 与 peer。使用独立、无重叠的网段，保持公网端点位于隧道网段外。

```toml
[device]
name = "aptun"
local4 = "10.85.0.1"
peer4 = "10.85.0.2"
local6 = "fd85::1"
peer6 = "fd85::2"
# Windows 需填可信 DLL 的绝对路径
# wintun = 'C:\AeroP\wintun.dll'
```

Linux 需要 /dev/net/tun 与相应权限。Windows 创建虚拟网卡需要管理员权限，交付包不捆绑 Wintun。程序仅建立设备地址和直连网段，不指定全局 DNS、NAT、默认路由或公网转发。先用命名空间验证。正常关闭时释放设备句柄，异常恢复和 Windows 系统行为仍待专项测试。

### AeroP/2

分别运行 `aerop-client v2 examples/direct-left.toml` 与 `aerop-client v2 examples/direct-right.toml`，示例外层地址 192.0.2.1 和 192.0.2.2 仅作演示。左端只需 left.key 和 right.pub，右端只需 right.key 和 left.pub。路径表是固定的 UDP 地址对。第二条路径可用另一对源和目的地址，或在沙箱里用不同端口。两端的 replicate 可独立设置。

```toml
[[paths]]
bind = "192.0.2.1:40201"
remote = "192.0.2.2:40201"
```

每个 paths 块单独配置，最多 4 条。复制模式适合验证首包到达和乱序去重，增加的带宽成本与路径数相关。内层包最大 1280 字节，外层路径应留出 IP、UDP、WireGuard 和 44 字节内部封装的空间。

## 本机控制 v1

在 server.toml 的首个表之前填写 control 和 control_key。control 是受保护目录下的 Unix socket 或 Windows Named Pipe。控制密钥由 init 生成，必须是独立的 32 字节文件。Unix socket 权限为 0600。Windows 管道拒绝远程客户端。对同一账户下能读取密钥的进程不提供额外隔离。

```sh
aerop-server control keys/aerop.sock keys/control.key health
aerop-server control keys/aerop.sock keys/control.key version
aerop-server control keys/aerop.sock keys/control.key status
aerop-server control keys/aerop.sock keys/control.key 'validate {"targets":["127.0.0.1:40101"]}'
aerop-server control keys/aerop.sock keys/control.key 'reload {"targets":["127.0.0.1:40101"]}'
```

Windows 将第一项参数换成示例中的管道名称。sessions 与 status 返回会话列表、路径 RTT、包计数、传输字节、拥塞窗口、数据报队列、进程占用和建连错误数。close 后接十进制会话 ID。ID 只在本次运行中有效。reload 替换目标列表，对新建业务流生效，现有流不被强制终止。更改 profile 或 tunnel 需重启。validate 检查策略字段合法性，重启限制由 reload 再校验。

第三方控制客户端按单次请求建立连接。先读服务端给出的 32 字节随机挑战，计算 HMAC-SHA256，输入为 ASCII aerop-control/1、挑战、命令 UTF-8 字节依次拼接。先发送 32 字节标签，再发送 u16 字节数和命令。响应为 u32 字节数和 JSON。均为大端。命令最多 65535 字节，响应最多 1 MiB，服务端限 16 个并发请求、3 秒超时。无效标签关闭连接。

## SDK

- 运行 `cargo run --example sdk --release` 查看完整示例。直接依赖项目路径即可导入 aerop 包。
- identity::Identity::load 导入 DER 凭据。Server::authorized 接收证书授权回调。回调同步执行，建议只查询已有的内存授权结果。
- Client::bind 可以绑定指定源地址。subscribe 监听建连、协商、就绪、失败和关闭。连接后以 Link::tcp、udp、tunnel 开通业务。Link 必须与业务通道共同存活。
- Paths::select 按可用能力、时延、丢包与发送队列估算选择新流使用的会话。连接恢复后由调用方创建新的流。不会把带副作用的旧请求自动重放。
- device::IpChannel 为两个版本提供统一的收发及 TUN 泵送接口。AeroP/1 使用 Link::tunnel，AeroP/2 使用 v2::Backend::start。
- Server::sessions、close、reload、shutdown 可供上层应用直接使用。示例和测试在独立进程及隔离套接字上运行，无需接入其他产品。

## Windows 交叉构建

原生 Linux 推荐执行 `cargo build --locked --release`。Windows 上交叉构建使用 Zig 0.13.0 和 Rust 自带的 rust-lld。将 zig.exe 所在目录加入本次终端 PATH，再运行下列命令。包装器只转换目标名称。

```powershell
$env:RUSTUP_TOOLCHAIN = '1.97.1-x86_64-pc-windows-msvc'
rustup target add x86_64-unknown-linux-musl
New-Item -ItemType Directory -Force .tools | Out-Null
rustc scripts/zig.rs -o .tools/ap-cc.exe
Copy-Item .tools/ap-cc.exe .tools/ap-ar.exe
$env:Path = "$PWD\.tools;$env:Path"
$env:CC_x86_64_unknown_linux_musl = 'ap-cc.exe'
$env:AR_x86_64_unknown_linux_musl = 'ap-ar.exe'
$env:CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER = 'rust-lld'
cargo build --release --locked --target x86_64-unknown-linux-musl
```
