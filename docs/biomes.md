# 转换时，哪些群系会保留？

世界能打开，不代表每个群系、方块和实体都被无损保留。WorldPort 按**实际写入的版本**处理群系，不按来源版本的注册表直接照抄。选较高的目标版本也不会在原地图中凭空生成新群系。

| 源数据 | 目标 | 写入的群系（默认策略） |
| --- | --- | --- |
| 基岩版冰洞（196） | Java 26.4 | `minecraft:ice_caves` |
| 同一冰洞 | Java 1.21.8 | `minecraft:frozen_peaks`；保留寒冷环境，但不保留洞穴生物、气候等全部行为 |
| 基岩版斑驳森林（195） | Java 26.3 / 1.21.8 | 分别为 `dappled_forest` / `forest` |
| 基岩版苍白之园（193） | Java 1.21.4 / 1.21.3 | 分别为 `pale_garden` / `dark_forest` |
| Java 末地高地 | 基岩版 | `the_end`：基岩版没有同等的末地细分群系 |
| Java 26.4 冰洞 | 默认输出的基岩版 1.26.60，未启用实验 | `frozen_peaks`（183），**不会**偷偷打开实验或写入 196 |

**遇到不支持的群系时**，默认选择已知近似项；没有近似项，主世界、下界、末地分别使用平原、下界荒地和末地。选择 Drop 只剔除来源的群系身份：合法的群系容器每一格都必须有值，因此按维度填充，不会把地形改成空气。Error 则停止转换，拒绝已知的有损替代和无法识别的群系。自定义命名空间不会被当成同名原版群系。

报告按“来源 → 替代项”合并，次数为遇到该替代的调色板条目次数，不是丢失区块数或方块数。群系降级只处理群系；方块缺失、方向、容器内容和实体应看各自的检查。基岩版写出器目前只支持一个实际目标，不声称支持向所有历史基岩版写档。

## 如何复核

1. Rust 单测验证 7 个 Java 引入边界、近似/剔除/严格三种策略、维度和命名空间隔离以及 26.4 的 4³/16³ 编码差异：`cargo test -p worldport-core --lib biome`。
2. 用实际 Rust resolver 导出每个可写 Java 版本能写出的全部群系标识，再用官方目标版本 JAR 验证。示例（PowerShell，输出为新文件）：

   ```powershell
   $env:WORLDPORT_BIOME_AUDIT = Join-Path $env:TEMP ("worldport-biomes-" + [guid]::NewGuid() + ".json")
   cargo test -p worldport-core --lib export_java_biome_targets -- --ignored
   python scripts/check_biome_catalog.py --targets $env:WORLDPORT_BIOME_AUDIT --jar C:/test/server-26.4.jar
   ```

   验证器既查“会不会写目标不认识的 ID”，也检查是否漏掉整个原版群系。Java 独有的四种末地变体与虚空单列，不把基岩版本来没有的群系算作漏写。对于 1.18～1.19.2，在临时目录用 Java 17 执行 `java -DbundlerMainClass=net.minecraft.data.Main -jar server.jar --reports --output generated`（虚拟机参数在 PowerShell 中需加引号），再用本脚本的 `--report generated/reports --version 1.18` 等参数读取该版本的实际内置注册表；实验数据包、模组、用户添加的世界生成规则不算原版。
3. 真正的进游戏验收另见 `scripts/headless_biome_registry.py` 和 `scripts/headless_version_biomes.py`，它们在临时世界检查方块与群系，不修改玩家存档。

### 注册表覆盖（不是 33 次真人进游戏测试）

| Java 发行区间 | 注册的原版群系 | 可由基岩版直接或近似写出的不同群系 ID |
| --- | ---: | ---: |
| 1.18 至 1.18.2 | 61 | 56 |
| 1.19 至 1.19.4 | 63 | 58 |
| 1.20 至 1.21.3 | 64 | 59 |
| 1.21.4 至 26.1.2 | 65 | 60 |
| 26.2 | 66 | 61 |
| 26.3 | 67 | 62 |
| 26.4 | 68 | 63 |

表中只计启动器内置的正式版目录。相差的 5 个是 Java 独有群系，不是非法目标 ID 或缺失区块。这个验证不替代实际启动、游戏读档或其他数据类型的测试。

## 依据

群系名称优先核对发行 JAR 的 `data/minecraft/worldgen/biome`（或旧版 data generator 的注册表），而不是仅看转换器上游或翻译名称。版本断点结合 Mojang 的 [1.19](https://feedback.minecraft.net/hc/en-us/articles/6731464524941-Minecraft-Java-Edition-1-19)、[1.20](https://feedback.minecraft.net/hc/en-us/articles/16499677456781-Minecraft-Java-Edition-1-20-Trails-Tales)、[1.21.4](https://feedback.minecraft.net/hc/en-us/articles/32385811139085-Minecraft-Java-Edition-1-21-4-The-Garden-Awakens)、[26.2](https://www.minecraft.net/en-us/article/minecraft-java-edition-26-2)、[26.3](https://www.minecraft.net/en-us/article/minecraft-java-edition-26-3)、[26.4](https://www.minecraft.net/en-us/article/minecraft-java-edition-26-4) 发行说明；基岩版冰洞的实验与正式状态分别见 [26.60](https://www.minecraft.net/en-us/article/minecraft--bedrock-edition-26-60-changelog) 和 [26.70](https://www.minecraft.net/en-us/article/minecraft--bedrock-edition-26-70-changelog)。[Minecraft Wiki 的基岩版数值表](https://minecraft.wiki/w/Bedrock_Edition_data_values)和[历史群系](https://minecraft.wiki/w/Biome/Before_1.18)可交叉核对数值与别名。近似替代是 WorldPort 的策略，不是官方承诺的等价映射。
