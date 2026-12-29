# 转换后的世界设置

默认不覆盖源世界：界面显示从源文件实际读到的模式、难度和规则；“未记录”不是“关闭”。修改的是**输出世界的默认玩法**，不会改变原地图，也不会强迫已存在的玩家切换模式。

可覆盖的字段：

| 字段 | 值 |
| --- | --- |
| `game_mode` | `survival`、`creative`、`adventure`、`spectator` |
| `difficulty` | `peaceful`、`easy`、`normal`、`hard` |
| `keep_inventory` | 死亡保留物品，布尔值 |
| `mob_griefing`、`mob_spawning` | 生物破坏、生物生成，布尔值 |
| `daylight_cycle`、`weather_cycle` | 昼夜循环、天气循环，布尔值 |
| `spawn_radius` | 基岩版 0～128；Java 非负 32 位整数（方块） |

命令行示例：`worldport convert <源地图> <新目录> --to java --world-settings gameplay.json`。配置文件可仅填 `{"game_mode":"adventure","keep_inventory":true}`。省略或填 `null` 表示保留来源；`false` 明确表示关闭。非法枚举、错误类型、未知键和超范围覆盖不执行。原世界为极限模式时，拒绝不相容的默认模式或难度；极限模式不是可随手误触的普通下拉项。

## 版本差异与丢失提示

- Java 旧版：`level.dat → Data.GameRules` 保存旧键和字符串。自 Mojang 的 `GameRuleRegistryFix`（数据版本 4658，正式版 1.21.11 已生效）起，存储改为 `Data.game_rules`、命名空间键、Byte/Int 类型。26.1 及之后的正式版把规则拆到 `data/minecraft/game_rules.dat → data`。读取损坏的规则文件会报错，而不是按“全部默认”继续。
- 基岩版：游戏规则以小写键直接存入 `level.dat`，例如 `keepinventory` 为 Byte。观察者的世界/个人模式 ID 是 6，Java 是 3；不能直接复制数字。未知游戏模式会报告，不会把基岩版的数值 5（默认）误当作 Java 观察者。
- 区分同功能与同拼写。Java 独有规则和自定义命名空间规则不会转成伪造的基岩版键；基岩版独有的显示坐标等不能写入 Java 游戏规则。只在目标包含对应规则时转换；例如旧 Java 版本的 PVP 是服务端选项，不是该世界的数据。
- Java 火势蔓延半径与基岩版开关不是同一类值：0 对应关闭；非零对应开启。Java 特殊半径不能保留时会提示。Java 超过基岩版上限的出生半径或随机刻数会报告并限制到目标允许值。双方随机刻模拟算法仍然可能不同；相同值不保证相同游戏速度。
- 只覆盖已验证共有的设置，不保证跨版还原数据包、服务端配置、平台权限、成就历史、教学版或插件提供的规则。专用服务器可用自己的配置覆盖存档默认值。
- 内部协议第 2 版和第 1 版二进制包不混用。WASM/原生组件应从同一个插件包更新；核心计划 JSON 的旧文件缺少 `settings` 仍按“不覆盖”解释。

## 验证

`cargo test -p worldport-core --test world_settings` 验证写出 1.21.8、1.21.11、26.4 三种规则布局，区分显式关闭/未记录、验证上限、非法文件和观察者模式。另用 `scripts/headless_world_settings.py --help` 查看原版无头实验参数。脚本只在临时测试世界种入规则，依次转换 Java → 基岩 → Java，再启动原版通过实际 `/gamerule` 查询。模式和难度在原版重开**之前**独立读取，避免把 `server.properties` 当作转换准确的证据。传入自己的已接受 EULA 文件；脚本不会替你同意。

资料：[Mojang 1.21.11 规则改名/限制](https://www.minecraft.net/en-us/article/minecraft-java-edition-1-21-11) · [Mojang 26.1 存档目录调整](https://www.minecraft.net/en-us/article/minecraft-java-edition-26-1) · [Mojang 26.3 世界模式与玩家模式的区别](https://www.minecraft.net/en-us/article/minecraft-java-edition-26-3) · [Microsoft Learn 基岩版规则与范围](https://learn.microsoft.com/en-us/minecraft/creator/commands/commands/gamerule?view=minecraft-bedrock-stable) · [Minecraft Wiki 基岩版存档字段](https://minecraft.wiki/w/Bedrock_Edition_level_format)。
