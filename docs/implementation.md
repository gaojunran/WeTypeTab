# 实现细节

WeTypeTab 是一个独立的后台程序（`LSUIElement`），不注入微信输入法（WeType）进程。原因：WeType 启用了 hardened runtime 且无 `disable-library-validation`，进程内注入必须重签名其 app bundle，会破坏自动更新与签名相关能力。

## 流程

1. **按键拦截**：`CGEventTap`（session 级）监听 `keyDown`。WeType 候选窗可见时按 `Tab` 进入辅助码模式，此后字母键被吞掉并写入辅助码缓冲区。自己模拟出的按键用 `eventSourceUserData` 打标记，避免被再次拦截。带 ⌘ / ⌃ / ⌥ 的组合键直接放行（如截图快捷键）。
2. **读取候选**：通过 Accessibility API 读取 WeType 候选窗。
   - 单行态：`AXWindow` 下交替排列的 `AXStaticText`（序号、候选）。
   - 展开态（按 `=`）：`AXTable > AXRow > AXCell > [序号, 候选, …]`，约 9 行 × 6 列。只有高亮行带 `1`–`6` 序号，据此确定当前高亮行。
   - 进入模式时若尚未展开，自动发送一次 `=`。展开有动画，需等窗口 frame 连续两次（间隔 30ms）一致后再读取，否则浮窗会定位到动画中途的位置并被候选窗遮住。
3. **过滤**：只保留单字候选，按辅助码匹配（见下文），结果显示在候选窗上方的浮窗中。
4. **上屏**：选中后，按目标所在行与当前高亮行的差值发送 `=` / `-` 移动高亮行，再发送对应列的数字键，由 WeType 自己完成上屏（保留其词频学习等逻辑）。
5. **退出**：`Esc` / `Tab` / 删空辅助码 / 非字母键；另每 200ms 检查候选窗，候选窗被外部关闭时自动收起浮窗。

## 拆字与匹配

- 拆字表：`Resources/radical_pinyin.dict.yaml`，来自 [mirtlecn/rime-radical-pinyin](https://github.com/mirtlecn/rime-radical-pinyin)（commit `87e73d7`），每行一种拆法，如 `浚	shui'qun`，同一字可有多种拆法。
- 每个部件可用的输入：拼音首字母、拼音全拼；小鹤双拼方案下另加双拼首键（`sh → u`）与双拼编码（`shui → uv`）。
- 匹配：对每种拆法逐部件递归，每个部件可消耗一个首字母或其完整拼写，辅助码是任一组合的前缀即命中。
- 小鹤换算：声母 `zh/ch/sh → v/i/u`，韵母查表；零声母音节：单字母双写（`a → aa`）、两字母保持原样（`ai`）、三字母及以上为首字母 + 韵母键（`ang → ah`）。

## 读取 WeType 设置

WeType 的设置保存在 MMKV 文件 `~/Library/Application Support/WeType/mmkv/wetype.settings`。文件前 4 字节为有效数据长度，之后为 `key 长度 + key + value 长度 + value` 序列，同名 key 以最后一次写入为准。

- `InputScheme`：`1` 表示双拼。
- `ShuangpinScheme`：`3` 表示小鹤。该映射由二进制中枚举名的声明顺序（`newCentury, naturecode, sougou, microsoft, xiaohe, …`）推断得出，未覆盖所有方案验证。

## 浮窗样式

仿 WeType 候选条：圆角底板 + 细边框，首选项为绿色胶囊。绿色取自 WeType `Assets.car` 的 `bg03`（浅色 `#00B176`，深色 `#00A86F`），跟随系统深浅色。窗口层级为 `popUpMenu`，并设置 `hidesOnDeactivate = false`，截图时不消失。

## 已知限制

- 只能筛选展开网格中可见的候选（约 50 个），更靠后的字暂不支持。
- 依赖 WeType 候选窗的 AX 结构与 `=` / `-` 行移动行为，WeType 改版后可能失效。
- 双拼仅支持小鹤。
