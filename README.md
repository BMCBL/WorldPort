# WorldPort

WorldPort 是 BMCBL 的**世界转换工具**：在《Minecraft》基岩版（Bedrock）与 Java 版之间
双向转换存档，包括方块状态、方块实体、已映射的实体与 NBT、生物群系、
`level.dat`/游戏规则、玩家、地图、tick 事件与种子。

它基于 [Chunker](https://github.com/HiveGamesOSS/Chunker)（MIT）的转换思路用 Rust
重写。支持实体、物品与方块实体的**已映射字段**；来源与目标版本不同，不能保证完整 NBT 或自定义玩法无损。

[转换保真度与验收](docs/conversion-fidelity.md)：哪些内容能保留、哪些会降级，以及如何用原版服务端验证。

[转换后的世界设置与规则](docs/world-settings.md)：保留来源或覆盖世界默认游戏模式、难度和死亡不掉落等设置；含版本差异及原版无头验证方法。

## 与 Chunker 的差异（目标）

| 能力 | Chunker 1.22 | WorldPort |
| --- | --- | --- |
| 方块 / 方块状态 | 支持 | 支持（内置映射，规则随版本数据生成） |
| 含水方块 | 支持 | 支持（第二层液体 storage） |
| 方块实体 | 支持 | 支持（目标 M3） |
| 实体 | **仅绘画/物品展示框** | **全部实体 + 完整 NBT（目标 M3）** |
| 本地玩家 | 支持 | 支持（目标 M3，含背包/末影箱/效果） |
| `playerdata/` 多人玩家 | 不支持 | 支持（目标 M3） |
| 版本升降级 + 剔除 | 支持 | 支持（目标 M4） |
| 村庄兴趣点（床/工作站/钟） | 不支持 | **支持**（BE→JE 写 `poi/`，按坐标去重） |
| 村民职业/类型/等级 | 不支持 | **支持**（`SkinID`/`MarkVariant`/`TradeTier` ↔ `VillagerData`） |
| 结构生成区（要塞/神殿/前哨/女巫小屋） | 不支持 | **部分**：Java 有 piece 边界时写 Bedrock `HardcodedSpawners`；反方向只统计、不伪造 `StructureStart` |
| 结构模板（`.nbt` ↔ `.mcstructure`） | 不支持 | 未做（v1 边界） |
| tick/scheduled events | 不支持 | 支持（目标 M3/M4） |

## 项目结构

```
core/      worldport-core     转换引擎（JE Anvil + BE LevelDB）
cli/       worldport-cli      无界面工具：inspect / convert / nbt / chunk
protocol/  worldport-protocol WASM UI ↔ 原生模块的命令/事件协议
native/    worldport-native   实现 BMCBL 原生插件 ABI 的 DLL（M6）
plugin/    worldport-plugin   注册到「工具」页的 .bmcblx 插件（M6）
mappings/  版本数据 + 生成的映射表（JE blocks.json / BE block_states.json 压缩存放）
vendor/    bedrock-nbt / bedrock-leveldb / bedrock-world（来自 BMCBL crates）
sdk/       bmcbl-plugin-api / bmcbl-plugin-macros（插件 ABI 1.0.0）
```

## 快速开始（CLI）

```powershell
cargo run -p worldport-cli -- inspect "C:\path\to\world"
cargo run -p worldport-cli -- inspect --deep --limit 2000 "C:\path\to\world"
cargo run -p worldport-cli -- convert "C:\je world" "C:\out\bedrock world" --report report.json
```

调试辅助：

```powershell
# 把任意 NBT（gzip）解成 SNBT
cargo run -p worldport-cli -- nbt "<world>/level.dat"
# 打印某个区块的 SNBT / 键
cargo run -p worldport-cli -- chunk "<world>" --dimension overworld --at 0,0
cargo run -p worldport-cli -- chunk "<world>" --search --keys
```

正式性能构建使用插件/CLI 共用的 profile：

```powershell
cargo build --profile native-release -p worldport-cli
```

Java 的完整转换最低支持 1.18。更早的存档可用 `inspect --deep` 或 `chunk`
读取区块及其 NBT。Region 读取支持 `.mca`、`.mcr`、外部 `.mcc`、gzip、zlib、
原始 NBT 和 Java LZ4 block stream。解压大小上限为 64 MiB。
JE 模块直接调用 `simd_cesu8` 和 `cesu8` 处理修订 UTF-8，使用 `flate2` 和
`lz4-java-wrc` 处理压缩。x86-64 与 AArch64 的原生构建使用 zlib-ng 运行时派发。

## 插件（工具页）

```powershell
./scripts/build-plugin.ps1
```

产物：

- `dist/worldport-0.1.0.bmcblx` —— 导入「下载 → 插件」后，「工具」页出现「世界转换」。
- `dist/native/windows-x86_64-msvc/worldport_native.dll` —— 在「设置 → 插件」批准。
- `dist/SHA256SUMS` —— 插件包和原生组件的 SHA-256。

插件按 BMCBL 返回的 OS、架构和 ABI 环境选择包内的 SHA-256，再由宿主加载已批准的库。
打包脚本默认构建当前宿主目标，可通过 `-Targets` 指定具备工具链的 Windows MSVC 或 Linux GNU 目标。
使用自行构建的动态库时，可以在页面的高级选项中填写摘要。重新导入正式插件包时使用该包附带的摘要。

Wasm 沙箱没有文件系统，转换在原生组件里执行：`submit_command` 提交命令，
`read_events` 长轮询事件，取消走 `cancel_command`（越过队列立即生效）。
`native/tests/abi.rs` 直接用导出的 C ABI 跑完「创建 → 检测 → 转换 → 快照 → 销毁」。

## 当前状态

- ✅ M0：JE 大端 NBT（modified UTF-8）、Anvil 读写、经典与 26.x 分离式布局
  （`dimensions/`、`data/minecraft/{world_gen_settings,game_rules,weather,world_clocks}.dat`）、
  `inspect`/`nbt`/`chunk` 工具。
- ✅ M1：JE→BE 地形、生物群系、`level.dat`（种子/出生点/时间/天气/游戏规则）、
  v9 子区块与含水液体层；在提供的调试世界上端到端跑通。
- ✅ 映射表在**编译期**烘焙成紧凑二进制（8.2 MB JSON → 99 KB 二进制 → 15.8 KB LZ4），
  运行时一次性解压进内存，不再解析 JSON（见 `core/build.rs`）。
- ✅ M2：BE→JE 地形、群系、`level.dat`（26.x 分离式数据回写）+ `compare` 语义对比工具；
  回环实测：群系 0 差异、方块状态 96.9% 完全一致（差异集中在 Bedrock 不存储的墙连接、
  方块实体槽位等已知项）。
- ✅ 朝向映射按官方 wiki 语义 + Chunker 的 `BedrockStateTypes` 取值表校正（门旋转 90°、
  活板门 weirdo_direction、活塞/末地烛水平翻转、楼梯 corner、拉杆/中继器旧版 direction）。
- ✅ M3（部分）：物品/背包（含附魔、自定义名、药水、1.20.5 components）、方块实体
  （容器/告示牌/刷怪笼/唱片机/蜂巢等）、实体（标识符、Pos/Motion/Rotation、装备、
  状态效果、骑乘/驯服等共享字段）、玩家（`~local_player` ↔ `playerdata/<uuid>.dat`，
  含副手槽 106↔-106）。
  `worldport fixtures` 生成的测试世界回环 **方块/群系/实体/方块实体差异全部为 0**。
- ✅ M3（地图与计划刻）：地图 `map_<id>` ↔ `data/minecraft/maps/map_<id>.dat`
  （Java 调色板索引 ↔ Bedrock RGBA，64 位 id 自动重编号）；计划刻走**统一模型**
  （位置/方块或流体/剩余延迟/优先级），Bedrock `PendingTicks`（真实存档已验证
  `currentTick` + `tickList` + `blockState` + `time`）与 Java `block_ticks`/`fluid_ticks`
  双向语义映射，非原版条目计数并报告。
- ✅ 自动剔除非原版内容：非 `minecraft:` 命名空间的方块/实体/方块实体/物品在转换时
  剔除并计入报告（mod / addon 不会把未知 id 写进目标存档）。
- ✅ M4 版本识别与升降级：
  - 源版本：JE 按 `DataVersion` 选最接近的内置方块表；BE 读取 `lastOpenedWithVersion`/存储版本。
  - 目标版本：`--target-version 1.21.4`（或 DataVersion）选择目标方块表并写回对应
    `DataVersion`；布局按版本切换（1.18–1.20.x 经典 `region/`+`playerdata/`，
    1.21+ `dimensions/minecraft/<dim>/`，26.1+ 分离式 `data/minecraft/*.dat` +
    `players/data` + `data/minecraft/maps`）；物品按 1.20.5 分界写 `components` 或旧版
    `Count/tag`，实体效果写 `active_effects` 或旧版 `ActiveEffects`，地图维度写字符串或字节。
  - 降版本剔除：目标方块表里不存在的方块（如 1.21.4 的 `creaking_heart` 转 1.20.6）
    会被剔除并计入报告；`UnknownDataPolicy::{Fallback,Drop,Error}` 可切换行为。
  - 内置目标表：1.20.6 / 1.21.4 / 1.21.8 / 26.1 / 26.2（来自 misode/mcmeta，编译期烘焙；
    加载时会校验完整性，缺失基础方块的表会被忽略）；低于 1.18 的目标直接拒绝。
  - 实测：默认 26.2 回环全 0 差异；降到 1.21.4 仍全 0；降到 1.20.6 只有被剔除的
    `creaking_heart` 1 个方块差异。
- ✅ M5/M8 性能与内存（同机 16 逻辑核 / 8 物理核，`[profile.native-release]`，
  用 `./scripts/bench.ps1` 同时记录时间与峰值 RSS）：

  | 方向 | 输入 | WorldPort | Chunker 1.21.0 |
  | --- | --- | --- | --- |
  | JE→BE | 调试 JE 世界 11,192 区块 | **3.3 s / 156 MiB / 2.7 MB** | 7.0 s / 1275 MiB / 3.5 MB |
  | BE→JE | 真实 1.20.12 存档 443 MB / 108,484 区块 | **38–40 s / 276 MiB / 708 MB** | 48 s / 3943 MiB / 745 MB |

  优化过程（每项都有前后测量，负收益的改动已回退）：

  - 区块转换按 `--jobs` 并行；结果按输入顺序提交，UID 用原子计数。
  - Bedrock 侧一次 `get_many` 取齐该区块固定 tag + 24 个 subchunk（新增
    `World::chunk_snapshot`），取代逐表前缀扫描；坐标列表只扫一次 DB。
  - 并行扫描的内存按表数收敛：每个表 lane 常驻一个已解码 run，443 MB 存档有 231 张
    SST 表，原来会把 1.4 GB 解码块常驻（只读 key 的扫描也一样）。改为按表数缩小
    run 目标 + 结果窗口限制在调度器在途预算内 → **峰值 2518 → 276 MiB，时间 49.8 → 39 s**
    （顺带消除了抖动）。
  - JE 侧区间文件句柄跨区块复用（`RegionCache`，每 worker 一份，无锁）：
    11,192 区块读取 **5.77 s → 0.63 s（9×）**。
  - Java 区间文件按区块流式写出（原来整个维度写完后才落盘，峰值 700 MB+）。
  - 调色板/高度图位打包改成「一次填满一个 word」（散列式逐方块读改写 → 分组写入，
    打包循环 **2.5–3.2×**）；解包侧对称改写。
  - 每 worker 复用 NBT 编码缓冲（`encode_into`），不再每区块分配几百 KiB。
  - JE→BE 结束时压缩 LevelDB：同一世界 **26 MB → 2.7 MB**（Chunker 3.5 MB），
    客户端首次打开不再合并几十张小 SST。
  - 负收益并回退：AVX2 位打包（每 word 横向归约使其只有分组标量的 0.07–0.09×）、
    高度图按列自顶向下提前退出（跨步访存，39.5 s → 47.1 s）、跨区块映射缓存
    （区块内调色板槽位已经足够，40.8 s vs 39.5 s）、JE 侧槽位缓存（4.69 → 4.65 s，
    属于噪声，不保留）。

  JE 侧读取路径、扫描策略与打包内核的对比数据在 `core/examples/`：
  `read_bench`、`chunk_read_bench`、`je_read_bench`、`pack_bench`、`batch_bench`。

  **逐阶段耗时**（`WORLDPORT_PROFILE=1`，真实 108k 区块存档，8,000 区块采样）：

  | 阶段 | ms/区块 | 占比 |
  | --- | ---: | ---: |
  | map（方块映射 + NBT 组装） | 1.83 | 46% |
  | read（LevelDB 读取） | 1.20 | 30% |
  | compress（zlib 级别 6） | 0.96 | 24% |
  | encode（NBT 序列化） | 0.05 | 1% |

  这修正了一个此前的假设：**映射组装是最大单项，不是磁盘读取**——批量读只作用于 30%
  的部分，所以收益有限。压缩级别的实测权衡：级别 1 = 0.22 ms/区块 / 产物 77 MB，
  级别 3 = 0.60 / 67 MB，级别 6（默认）= 0.98 / 64 MB；级别 3 省 40% 压缩时间、产物只大 5%。

  **第二轮审查修复的正确性问题**（均用真实存档验证）：

  | 问题 | 修复前 | 修复后 |
  | --- | --- | --- |
  | Java heightmap 编码 | 写绝对高度（顶部 y=60 写成 61） | 相对最低 Y（写成 125 = 60+1-(-64)），与真实 26.2 区块一致 |
  | `yPos` | 硬编码 -4 | 按维度最低 section（主世界 -4，下界/末地 0） |
  | 全空气但有实体的区块 | 整体丢弃 | 保留（判定改为「无方块 **且** 无可选记录/实体」） |
  | PendingTicks / 方块实体 / Actor 解码失败 | `if let Ok` 静默丢弃 | 报告警告；坏记录只跳过自身，不丢整个区块 |
  | JE→BE 结构提取 | 第二次完整读取整个世界（2712+3083 ms） | 在地形阶段一并提取（1368+0 ms） |
  | Palette 索引越界 | 直接索引 panic | 视为空气并计数报告 |
  | Anvil 声明长度 / 解压上限 | 无校验 | 不得超过 sector 分配；解压上限 64 MiB |
  | 只读源文件 | 要求写权限，只读介质打不开 | `open_read_only` 只请求读权限 |
  | 批量导入 Actor | 每个含实体的事务全库扫 `digp` | `import_transaction` 用导入内集合校验唯一性 |

  **JE 读取路径的实测分解**（`je_stage_bench` + `WORLDPORT_PROFILE=1`，真实世界 2,000 区块）：

  | 环节 | ms/区块 | 占读取路径 |
  | --- | ---: | ---: |
  | Java NBT 解析 | 0.036 | 44% |
  | Palette LongArray 解包 | 0.027 | 33% |
  | Region 读 + zlib 解压 | 0.019 | 23% |
  | **合计** | **0.082** | |

  而 JE→BE 的地形阶段约 1.2 ms/区块，因此**整个 Java 读取路径只占转换的 6.8%**：
  即使把 NBT 解析和 Palette 解包做到零成本，上限也只有 5.3% 提速，低于本机噪声。
  这是**不引入 simdnbt / 不融合解包循环**的依据——瓶颈在方块映射、NBT 树构建和
  LevelDB 写入，不在读取。

  已修的真实开销：`read_chunk_cached` 每区块调用 `path.is_file()`（一次 `stat`
  系统调用），移入 RegionCache 后 read 阶段 **0.74 → 0.26 ms/区块（−65%）**；
  端到端只快约 1%，因为 16 个 worker 掩盖了 I/O 等待。

  **zlib 后端说明**：`bedrock-leveldb` 在 x86_64/aarch64 上请求 flate2 的 `zlib-ng`
  （C 后端，自带运行时 CPU 派发），而 flate2 优先选 `any_c_zlib` 而非 `zlib-rs`，
  所以实际执行的是 zlib-ng。`flate2` 的 `runtime_detection` 特性已补上（它启用
  `zlib-rs/std`，否则 zlib-rs 的 `is_x86_feature_detected!` 编译成恒 false），
  在不用 zlib-ng 的平台上才生效。

  **测量口径（重要）**：上表是端到端耗时，两个转换器实际处理的区块数并不相同
  （JE→BE：WorldPort 只转 6,968 个完全生成区块，Chunker 记录 7,312 个；BE→JE：
  108,484 vs 111,744），因此应读作「同输入的实际耗时比」而不是「算法性能倍数」。
  `scripts/bench.ps1` 现在报中位数墙钟 + 多次运行的最大峰值工作集，并标注
  `PeakWorkingSet64` 是 Windows 工作集而非跨平台 RSS。做严格对比需要固定版本、
  输入、目标格式、实际区块数与功能范围，且同机同负载连续运行。
- ✅ M6 插件：
  - `native/` 实现 `bmcbl_native_entry` ABI（1.0）：单实例、64 KiB 命令 / 256 KiB 事件批次、
    事件环 + 序号 + gap 标记、`cancel_command` 直接置取消标志（不受命令队列阻塞）、
    销毁时 join 工作线程并静默回调。
  - `plugin/` 是独立 workspace 的 `.bmcblx`（`worldport`，工具页图标 `network`，order 10）：
    源/输出目录浏览与检测、方向与目标版本、转换内容开关、高级项（并行度/压缩/覆盖）、
    进度、警告与结果摘要、输出目录打开、原生摘要保存；离开页面任务继续，回来用
    `Snapshot` 恢复进度。
  - 打包：`./scripts/build-plugin.ps1` 生成 `dist/worldport-0.1.0.bmcblx` 与
    `dist/native/windows-x86_64-msvc/worldport_native.dll`（DLL 摘要烘进 Wasm）。
- ✅ M9 村庄 / POI / 结构（按能力分别标注，不统称 1:1）：
  - **POI（完整转换）**：Bedrock `VILLAGE_*_POI` 按村民存、Java `poi/r.X.Z.mca` 按坐标存，
    转换是「展平 + 按坐标去重」而不是复制。`free_tickets = Capacity - OwnerCount`（钳到 0，
    capacity 为 0 视为单人）；Java 的票据是「剩余可用」，与 Bedrock 的归属计数相反。
    真实 1.20.12 存档：1097 条 / 480 区块 / **0 重复坐标**，604 床与源数据完全一致；
    443 个集合点 listing 归并为 40 个钟（同一村庄每个村民都会列出它）。
    Bedrock 独有（蜂巢/磁石/避雷针/下界传送门）无 Java POI 类型，计数后丢弃，不写未知类型。
  - **村庄运行状态（语义重建）**：Bedrock 的村庄（边界/居民）无法从方块推导，也不伪造
    `VILLAGE_*` 记录；JE→BE 改为统计地形中的兴趣点并说明 Bedrock 会在区块加载时自行重建村庄。
  - **村民（完整转换）**：15 个职业、7 个类型、等级/层级（Bedrock 0 基、Java 1 基）双向映射；
    未知 `SkinID` 保持失业并报告，不猜职业。真实存档 784 个村民 0 个缺失 `VillagerData`。
  - **结构生成区（部分保留）**：`HardcodedSpawners`（tag 0x39）是二进制生成盒，不是 NBT，
    没有 piece 列表 / 战利品 / `/locate` 键。Java 有 `Children` 边界时写生成区
    （fixture：`[-8,40,-8]..[8,60,8]` 精确往返）；Bedrock→Java **不伪造** `StructureStart`
    ——伪造的 piece 会让 `/locate` 指向不存在的结构并干扰后续生成，改为统计并说明
    （真实存档 2422 个区，与独立 dump 的 276/49/5 一致）。
  - 结构模板（`.nbt` ↔ `.mcstructure`）未做，v1 边界不变。
  - 结构统计走**计数器**而非警告行：同一世界有 2049 条方块级警告，超过报告 2048 行上限。

## 数据与许可

- [Chunker](https://github.com/HiveGamesOSS/Chunker)（MIT)：转换流程参考、生物群系 ID 表、
  方块朝向/状态取值表（`BedrockStateTypes`/`BedrockStateGroups`，与官方 wiki 语义一致）。
- [Minecraft Wiki](https://minecraft.wiki)：Bedrock/Java 方块状态与 `weirdo_direction` 等语义校验。
- 地图颜色与计划刻格式同样以真实存档 + Chunker 解析器为准；计划刻采用统一模型而非
  直接搬运 NBT（两版调度规则不同，只能保留未执行事件及其时间关系）。

## 性能记录

- `scripts/bench.ps1` 在同一份存档副本上轮换执行引擎。每项预热一次，默认实测五次。
  `-Out` 指定一个新目录，各次转换有独立的输出路径。脚本记录墙钟时间、CPU 时间、
  Windows 峰值工作集和峰值提交内存，以及输出大小、版本和各维度区块数。
- 可选引擎是 `Cli`、`Baseline`、`Chunker`、`Dll` 和 `DllSingle`。
  `-Baseline` 传入改动前单独保留的 release 可执行文件。Chunker 固定使用本地
  1.21.0 JAR 和 Zulu 21。JE→BE 选 `-Format BEDROCK_R26_60`，BE→JE 选 `JAVA_26_2`。
  `-ExtraArgs @('--no-maps') -ChunkerSettings '{"mapConversion":false}'` 可对照双方关闭地图物品后的耗时。
  实际区块数或其他数据范围不同时，结果是同输入耗时比。
- 用实际打包的原生库进行无头基准时，先编译 ABI runner，再与 CLI 或 Chunker 对照。

  ~~~powershell
  cargo build --locked --release --manifest-path bench-runner/Cargo.toml
  ./scripts/bench.ps1 -World '<存档副本>' -Out '<新目录>' -Format JAVA_26_2 -Engines Cli,Dll,DllSingle -DllRunner bench-runner/target/release/worldport-bench-runner.exe -Dll dist/native/windows-x86_64-msvc/worldport_native.dll
  ~~~

- 内存定位：`World::open` 后 4.2 MiB，列 111,744 个区块坐标 32.4 MiB（并行扫描的
  run 缓冲已按表数收敛），整个 108k 区块转换峰值 276 MiB。Chunker 同任务 3943 MiB
  （JVM 堆上限 8 GB）。
- 映射表编译期烘焙：8.2 MB JSON → 99 KB 二进制 → 15.8 KB LZ4，运行时一次解压。
- 地图调色板匹配实测（真实存档 64 张地图、1,048,576 像素、79 种唯一颜色）：
  逐像素线性搜索 479.9 ms，按颜色 memo 后 **1.81 ms（264×）**。
  因此没有引入 SIMD 内核：memo 已经把这段降到可忽略，fearless_simd 再快也没有
  空间（避免负优化）。NBT 解析本身已通过 `bedrock-nbt` 的 `simd` feature 使用
  fearless_simd。
- Mojang `bedrock-samples`：Bedrock 方块状态清单（经 `bedrock-world` 内置 schema）。
- `misode/mcmeta`：Java 版方块注册表（`mappings/data/java/<version>/blocks.json`）。
- BMCBL `crates/`：Bedrock 存储实现（`vendor/`，见 `vendor/SYNC.md`）。

本项目自身以 GPL-3.0 发布。

转换安全边界与复验：[0.0.17 验收记录](docs/validation-0.0.17.md)（原版 1.21.8/1.21.11/26.4 与真实地图地形审计）。

原生组件性能与安全提交：[0.0.18 性能验收](docs/native-performance.md)。
