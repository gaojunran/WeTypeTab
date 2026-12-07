# 实现细节

WeTypeTab 是一个独立的后台程序，不注入微信输入法（WeType）进程。原因：macOS 版 WeType 启用了 hardened runtime 且无 `disable-library-validation`，进程内注入必须重签名其 app bundle，会破坏自动更新与签名相关能力；Windows 版的候选窗由 Direct2D 自绘，没有可读的无障碍树，也读不到候选内容。

因此 WeTypeTab 不读取 WeType 的候选，而是**自己根据拼音生成单字候选**，用拆字表筛选，选中后取消 WeType 的输入并直接输入该字。

## 代码结构

Rust workspace，界面用 [NSH](https://nsh.dev)（Native Shell）绘制：

| 位置 | 内容 |
|---|---|
| `crates/wetype-core` | 与平台无关：字表与拆字表加载、辅助码匹配、小鹤换算、辅助码模式的按键状态机。可在任意平台 `cargo test` |
| `crates/wetype/src/platform/mod.rs` | 平台层与引擎的约定：`Platform` trait（取候选窗位置、读光标前文本、取消组字、输入文本）和 `Driver`（加锁调用引擎、拼接上屏内容，把浮窗内容写入 `watch` 通道） |
| `crates/wetype/src/platform/macos.rs` | `CGEventTap` 拦截按键，AX 读候选窗位置与焦点输入框文本，读 WeType 设置 |
| `crates/wetype/src/platform/windows.rs` | `WH_KEYBOARD_LL` 拦截按键，按窗口类名取候选窗位置，UI Automation 读焦点输入框文本，`SendInput` 上屏 |
| `crates/wetype/src/ui.rs` | NSH 浮窗（`overlay` 类型窗口）与托盘菜单，两端共用 |

线程：按键钩子各自运行在独立线程（macOS 跑自己的 `CFRunLoop`，Windows 跑自己的消息循环），通过 `tokio::sync::watch` 把浮窗内容交给 NSH 的引擎线程；另有一个线程每 200ms 检查候选窗，被外部关闭时退出辅助码模式；上屏在临时线程中进行，不阻塞钩子。

## 流程

1. **读取组字**：不跟踪按键。WeType 把正在组字的内容直接写在应用的输入框里（如 `fu'vu'ma`，在 WeType 里选了「辅助」后为 `辅助ma`），因此按 `Tab` 时读一次焦点输入框里光标前的文本，取末尾连续的小写字母与 `'` 作为未选的拼音，其前的部分记为「前文」。未进入辅助码模式时，除 `Tab` 外的按键直接放行，不调用 AX / UIA。
2. **进入辅助码模式**：候选窗可见、拼音能切成音节时按 `Tab` 进入。先按 WeType 的分隔符 `'` 分段，每段再自行切分（全拼取音节最少的切法，小鹤每两键一个音节），因此全拼连打的 `xianjun` 也能处理。读不到文本或切不开（如末尾半个音节 `xian'j`）时 `Tab` 照常交给 WeType。
3. **生成候选**：查字表得到当前音节的所有单字，按字频降序。
4. **过滤与导航**：辅助码模式下字母键被吞掉并写入当前音节的辅助码，候选按拆字表筛选，每页 9 个显示在候选窗上方的浮窗中，浮窗前面显示前面音节已选的字。方向键也被吞掉（不交给 WeType 的候选窗）：`←` / `→` 移动高亮，可跨页；`↑` / `↓` 翻页并高亮页首。修改辅助码或换到下个音节时高亮回到第一个。
5. **选字与上屏**：空格选高亮的字，`1`–`9` 选当前页对应位置的字，然后进入下一个音节；最后一个音节选完后，先发送 `Esc` 取消 WeType 的输入并等待 30ms。取消会把已在 WeType 里选好的字（如「辅助」）一并丢掉，所以再读一次光标前文本，「前文」比它多出的部分就是这些字，与已选的字一起以 Unicode 按键事件输入（macOS：`CGEventKeyboardSetUnicodeString`；Windows：`KEYEVENTF_UNICODE`）。自己发出的按键带标记（macOS 写入 `eventSourceUserData`，Windows 写入 `dwExtraInfo`，值均为 `0x57545244`），钩子据此放行。
6. **回退与退出**：`Backspace` 先删辅助码，删空后退回上一个音节，都删空后退出；辅助码模式下 `Tab` 只收起浮窗（已选的音节保留），再按 `Tab` 重新展开；`Esc` / 其他键退出（其他键同时放行给应用）；浮窗收起时其他键也退出并放行；候选窗被外部关闭时自动收起浮窗。

带 ⌘ / Ctrl / Alt / Win 的组合键始终放行，且不改变状态（不收起浮窗，如截图快捷键）。Windows 上修饰键（Ctrl、Alt、Shift、Win）自身按下时也单独放行：低级钩子收到它时 `GetAsyncKeyState` 还未更新，若当作普通键会先让浮窗收起；macOS 的修饰键只产生 `flagsChanged` 事件，不经过 KeyDown 钩子。

## 拆字、字表与匹配

- 拆字表：`Resources/radical_pinyin.dict.yaml`，来自 [mirtlecn/rime-radical-pinyin](https://github.com/mirtlecn/rime-radical-pinyin)（commit `87e73d7`），每行一种拆法，如 `浚	shui'qun`，同一字可有多种拆法。
- 字表：`Resources/pinyin_8105.dict.yaml`，来自 [iDvel/rime-ice](https://github.com/iDvel/rime-ice) 的 `cn_dicts/8105.dict.yaml`（commit `75e6572`），《通用规范汉字表》8105 字，字频来自 25 亿字语料。多音字每个读音一行。
- 两份词典都在编译时嵌入程序。
- 每个部件可用的输入：拼音首字母、拼音全拼；小鹤双拼方案下另加双拼首键（`sh → u`）与双拼编码（`shui → uv`）。
- 匹配：对每种拆法逐部件递归，每个部件可消耗一个首字母或其完整拼写，辅助码是任一组合的前缀即命中。没有拆法的字只在辅助码为空时显示。
- 小鹤换算：声母 `zh/ch/sh → v/i/u`，韵母查表；零声母音节：单字母双写（`a → aa`）、两字母保持原样（`ai`）、三字母及以上为首字母 + 韵母键（`ang → ah`）。

## 读取光标前文本

- **macOS**：取前台应用（`NSWorkspace.frontmostApplication`）的 `AXFocusedUIElement`，读 `AXValue` 与 `AXSelectedTextRange`，按 UTF-16 截到光标位置。系统级的 `AXFocusedUIElement` 在部分应用里读不到；`AXMarkedTextRange` 通常为空，所以只能从光标往前取拼音。消息超时设为 0.1 秒，目标应用卡住时不拖慢打字。
- **Windows**：UI Automation 焦点元素的 `TextPattern`，把 `DocumentRange` 的终点移到选区起点，取其文本。COM 调用放在单独的工作线程，键盘钩子最多等待 150ms。

## 候选窗位置

- **macOS**：按 bundle id `com.tencent.inputmethod.wetype` 找到 WeType 进程，读其第一个 `AXWindow` 的 `AXPosition` / `AXSize`。窗口存在即视为候选窗可见。
- **Windows**：WeType（3.0.3.11）的候选窗是 `wetype_renderer.exe` 的顶层窗口，类名 `WeType.NativeCandidate.Direct2D.v2`，空闲时隐藏、输入时可见。用 `FindWindowW` + `IsWindowVisible` + `GetWindowRect` 取得，再按 `GetDpiForWindow` 把物理像素换算成逻辑点。混合 DPI 的多显示器下位置可能有偏差。

## 读取 WeType 设置

- **macOS**：设置保存在 MMKV 文件 `~/Library/Application Support/WeType/mmkv/wetype.settings`。文件前 4 字节为有效数据长度，之后为 `key 长度 + key + value 长度 + value` 序列，同名 key 以最后一次写入为准。
  - `InputScheme`：`1` 表示双拼。
  - `ShuangpinScheme`：`3` 表示小鹤。该映射由二进制中枚举名的声明顺序（`newCentury, naturecode, sougou, microsoft, xiaohe, …`）推断得出，未覆盖所有方案验证。
- **Windows**：设置位置未知（不在 `%APPDATA%\Tencent\WeType\MMKV`，可能在 `%USERPROFILE%\AppData\LocalLow\Tencent\WeType\ServerKvDir` 的 LevelDB 中，未验证），目前固定按全拼处理。

## 浮窗样式

仿 WeType 候选条：圆角底板 + 细边框，高亮项为绿色胶囊。左侧是描边键帽样式的 `Tab` 标记（替代原先的 `⇥` 字符，该字符在 Windows 字体里过小且偏移），其后依次是已选的字（正文色）和当前辅助码（绿色）。绿色取自 WeType `Assets.car` 的 `bg03`（浅色 `#00B176`，深色 `#00A86F`），跟随系统深浅色。窗口为 NSH 的 `overlay` 类型：透明、点击穿透、不抢焦点、位于任务栏 / Dock 之上，需要在 capabilities 中声明 `windows.overlay`。宽度随内容变化（`sizeToContent: width`）。

程序常驻托盘（macOS 菜单栏），菜单中可退出。日志写入系统临时目录的 `WeTypeTab.log`。

## 构建

- 工具链由 `rust-toolchain.toml` 固定（NSH 0.8.1 要求 Rust 1.97+）。
- macOS：`mise run build-macos`，产出 universal 的 `build/WeTypeTab.app`（需 macOS 14+，NSH 的要求）。
- Windows：在 Windows 上 `mise run build-windows`（MSVC）；或在 Linux 上安装 [llvm-mingw](https://github.com/mstorsjo/llvm-mingw) 后 `mise run cross-windows`（`x86_64-pc-windows-gnullvm`，NSH 官方的 Windows 发行版同样用此目标）。
- Linux 上只能编译和测试 `wetype-core`（workspace 的默认成员）。

## 已知限制

- 多音节时只能逐字选，没有词库。
- 上屏不经过 WeType，因此不会进入其词频学习。
- 依赖应用通过 AX / UIA 暴露输入框文本与光标位置；不暴露的应用里 `Tab` 交给 WeType。
- 拼音串中用方向键移动光标后，只取光标前的部分。
- 依赖 WeType 候选窗的 AX 结构（macOS）与窗口类名（Windows），WeType 改版后可能失效。
- 双拼仅支持小鹤，且仅 macOS 能自动识别。
- 程序未签名：Windows 开启「智能应用控制」时会被阻止运行。
