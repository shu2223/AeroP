# AeroP/3 · 3.1.0

P3 是 AeroP 唯一研发主线。[架构决定](../docs/adr/0004-p3.md)和[线协议](../docs/p3-wire.md)说明了传输格式、安全假设、轮换顺序与使用边界。新增[全局和分流 VPN](../docs/vpn.md)，下文的 init 和实验命令仍使用点对点模式。Linux 内核模块使用 GPL-2.0-only，Rust 部分遵循项目 Apache-2.0 许可。

## 本机验证

从项目根目录运行。第一条命令不需要管理员权限或虚拟网卡。它在回环地址上建立两端，使用临时测试证书，分别验证 AES-256-GCM 与 ChaCha20-Poly1305 的 1000 次往返。程序退出时删除本次生成的临时身份。

```sh
cargo run --locked --release -p aerop3 --example aerop3-probe
cargo test --locked -p aerop3
cargo build --locked --release -p aerop3
cargo tree --locked -p aerop3 --edges normal
```

Windows 可在 PowerShell 中直接运行交付目录内的 `./windows-x64/aerop3-probe.exe`。Windows TUN 模式另需管理员权限和经过来源校验的 Wintun DLL。仅测试探针和 SDK 时无需安装驱动。P3 是工作区唯一的生产包。

## 在 Linux 一次性虚拟机里运行

使用匹配内核头文件的 x86-64 环境，已验证 6.12 和 7.0 的特定构建。需要 make、编译器、iproute2、kmod、iputils、常规 shell 工具和 TUN。对照另需 WireGuard、wg、iperf3、Python 3。模块是虚拟机内核级代码，网络命名空间只隔离网络配置。不得在共享宿主、生产主机或未授权服务器上加载。若环境要求签名，请遵守其签名要求。

先把 `aerop3` 放在受信任的 PATH 下，在项目根目录操作。用 `make -C p3/kernel` 针对运行中的内核构建。交付包仅附内核源码，加载前请核对内核版本、配置、符号校验和及签名策略。以下命令仅限专用虚拟机的 root 终端。

```sh
make -C p3/kernel
modprobe tun
modprobe veth
modprobe udp_tunnel
modprobe ip6_udp_tunnel
modprobe gcm
modprobe chacha20poly1305
insmod p3/kernel/aerop3.ko
sh p3/lab/pair.sh
sh p3/lab/pair.sh narrow
modprobe sch_netem
sh p3/lab/pair.sh recovery
sh p3/lab/pair.sh dualstack
modprobe sch_cake
P3_TEST_MBPS=80 sh p3/lab/pair.sh resilience true false
sh p3/lab/pair.sh resilience true true
rmmod aerop3
```

`pair.sh` 自动创建、销毁专用命名空间、veth 与一次性身份。无参数测试两套算法下四种后端组合。单项可用 `sh p3/lab/pair.sh false true aes`，两个布尔值分别指定客户端和服务端是否走内核。纯用户态 `false false aes` 不需 P3 模块。`narrow` 验证 1340 字节外层链路协商至内层 1280。`recovery` 注入延迟、随机丢包和短暂断流，检查控制会话存活及恢复。

### 手工部署一对实验端点

以外层地址 192.0.2.1 和 192.0.2.2 为例。两地址必须在各自隔离环境内已配置且互相可达，内层地址不得和现有路由冲突。

```sh
aerop3 init labpair 192.0.2.1:42000 192.0.2.2:42000 --cipher aes
aerop3 check labpair/server/p3.toml
aerop3 check labpair/client/p3.toml
```

`init` 只接受不存在的新目录。每端只持有自己的子目录。配置中的身份路径相对于 TOML 文件解析。可将任一端的 `kernel` 改为 `true`，其余协商参数需一致。Linux 内核模式检查独立网络命名空间和默认路由。Windows 仅支持用户态，请在本端 TOML 添加 `wintun = 'C:\trusted\wintun.dll'` 并替换为实际可信路径。

先在服务端运行 `aerop3 run labpair/server/p3.toml`，再在客户端运行 `aerop3 run labpair/client/p3.toml`。默认在瞬时断线后退避重连，每次重连重新握手。用 `--once` 限定单次会话。认证与配置错误需要人工检查。默认内层客户端为 10.83.0.0 与 fd83::，服务端为 10.83.0.1 与 fd83::1，前缀分别为 /31、/127。该模式只允许双方点对点通信，不设置外部转发、DNS、默认路由或 NAT。

### 跨平台互通与恢复

要让 SDK 客户端经过真实内核网卡，可先在隔离 Linux 服务端以 `kernel = true` 运行 `aerop3 run labpair/server/p3.toml --once`，再在 Windows 以 `kernel = false` 运行 `kernel-ping.exe labpair/client/p3.toml`。源码构建使用 `cargo build --locked --release --example kernel-ping`。该探针交替发送 IPv4 与 IPv6 回显请求，校验 84、129、1280 及协商 MTU 四种内层长度的回复，各协议 32 次。Linux 端必须允许 ICMP 回显。客户端调用 SDK，无需本地虚拟网卡。两端地址必须匹配配置，测试结果只证明该路径互通。

先运行服务端 `aerop3-probe labpair/server/p3.toml`，再运行客户端 `aerop3-probe.exe labpair/client/p3.toml`。使用用户态配置。两端都应在 45 秒内报告 64/64，校验完整的 1280 字节测试包。该流程覆盖 SDK 会话。验证系统网卡还需运行两端 CLI，实测 IPv4、IPv6、换钥和中断恢复。

`resilience` 验证本地链路 MTU 变化、服务进程终止与恢复。Linux 定期查询路由 MTU，Windows 依赖配置值。超长发送错误可导致重连并回退至 1280，回退后重启进程可恢复原有上限。外层路径最低需要 1340 字节。静默丢包仍可能造成黑洞。

在本端 TOML 可设 `bandwidth_mbps = 80`，允许 1 至 100000。Linux CLI 使用 tc CAKE 做流量整形、按流排队与主动队列管理，缺少所需支持时启动失败。SDK 和 Windows CLI 按含外层开销的字节数限速，允许约 1 毫秒的突发。省略该项则沿用系统队列及内层拥塞控制。目前没有跨端带宽估计，UDP 应用需要自行控制拥塞。

### 实现与取舍

- [控制层](src/control.rs) 负责身份、固定地址与参数协商、路由 MTU 及 TLS Exporter。控制连接失败时会话关闭。
- [数据帧](src/lib.rs) 使用 16 字节认证包头、16 字节标签、分方向密钥与独立防重放窗口。嵌入时从 [with_channel](src/session.rs) 和[探针示例](examples/aerop3-probe.rs)开始，避免手动管理密钥和序号。
- [内核模块](kernel/aerop3.c) 通过原生 net_device 和 UDP tunnel 接口直接收发。使用每 CPU 路由缓存、原地认证加密、有限大小的请求缓冲、GRO 接收和内核分段。每个 IP 包单独认证。默认即到即发，小包走低延迟路径，连续大包根据本端是否也在大量发送动态选择接收核心。模块可选外层 UDP GSO。详见[参数与工作队列](kernel/README.md)。

## 性能复测

先在一次性虚拟机通过短测，再在明确授权、可恢复的专用 Linux 测试机上进行原生对照。测试只对同一台机器的两个网络命名空间使用 veth。每轮随机选择先后顺序，两者使用相同地址、内层 MTU、探针和 iperf3 参数。每轮新建接口，连接预热后测量。安装 ethtool 可记录分段和接收合并设置。Ubuntu 的 wg 安全配置可能仅允许访问 /etc/wireguard 下的密钥，遇到这种限制可在该目录使用临时私有子目录，保持系统安全策略开启。

```sh
modprobe wireguard
modprobe sch_netem
batch=$(mktemp -d)
export LC_ALL=C P3_INTERVAL=.01
# 在限制 wg 访问路径的 Ubuntu 系统上按需设置
# export TMPDIR=/etc/wireguard
sh p3/lab/pair.sh bench 30 2 100 aes > "$batch/main.log" 2>&1
P3_OFFER_MBPS=500 sh p3/lab/pair.sh bench 2 2 100 aes > "$batch/rate.log" 2>&1
P3_TEST_IMPAIRED=1 sh p3/lab/pair.sh bench 10 2 100 aes > "$batch/weak.log" 2>&1
python3 p3/lab/report.py "$batch/main.log"
python3 p3/lab/qualify.py "$batch/main.log"
```

`P3_INTERVAL` 是以秒计的探针间隔，可选 .005、.01 和默认 .02。每组探针要在负载结束前完成。WINDOW 行核对双向探测期间接口发送计数是否增长，只用于检查负载窗口。有效吞吐以 iperf3 接收端为准。独立保存同批次的 uname、CPU 数、SHA-256、iperf3 和 wg 版本，检查控制程序、模块、脚本及对应互通记录是否一致。等速实验设置每方向相同的 TCP 发送目标，饱和实验比较各自满载时的延迟，两者单独报告。

`qualify.py` 只计算完整正常批次的统计结果。要求至少 30 轮配对、每组至少 100 个探针、无额外限速且双方都是内核路径。对每对观测按[目标](../docs/adr/0004-p3.md)计算差值并做双侧符号检验，去掉平局，阈值为 0.05/14。同机相邻轮次可能相关。统计结果不包含环境来源、跨平台互通和安全复核结论。

有丢包时，`python3 p3/lab/report.py --observe-loss "$batch/main.log"` 可列出两侧丢包数、收到回复的 RTT 分布及所有接收端吞吐。该模式只用于排查，不能通过统计验收。原始额外 P95 可能为负，表示满载时的 P95 低于空载中位数，计算降幅时最低按零计。双向 CPU 开销受后台工作影响，不能据此估算公网性能。

`dualstack` 会在两个隔离命名空间内持续传输 IPv6 数据并跨越一次换钥，随后检查满 MTU IPv4 连通性，再在大流量收发期间终止一端并验证两端网卡回收。可分别使用模块默认配置和 `udp_batch=1` 执行。

参数依次为轮数、每个负载方向的秒数、每组 RTT 样本数及 P3 套件。可改用 `cha-cha`。报告给出接收端单向和双向各方向读数。额外 P95 按每轮双向负载 P95 减空载中位数计算。存在 `getconf CLK_TCK` 时，用双向负载前后的全机 CPU 忙时差与接收端速率、时长估算每有效字节耗时。该数值含后台进程与 iperf 开销，不能直接归因给隧道。报告同时保留原值及每轮 P3 减 WireGuard 的差值。缺轮、探针损失、方向缺失和负载超时拒绝汇总。仿真机中的调度、虚拟时钟和密码指令模拟都能影响结果。

设置 `P3_TEST_KERNEL=false` 可单独测 P3 用户态与内核 WireGuard。设置 `P3_TEST_IMPAIRED=1` 可给双方外层 veth 加相同的 15 毫秒时延、2 毫秒抖动和 100 Mbit/s 限速，需 sch_netem。短测报告仅供诊断。完整目标见[验收标准](../docs/adr/0004-p3.md)。长期稳定性留给使用者发布后验证。
