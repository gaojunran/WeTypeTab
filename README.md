# WeTypeTab

给[微信输入法](https://z.weixin.qq.com/)加上「Tab 拆字辅助码」：打出一个字的拼音后按 `Tab`，输入部件的拼音即可筛出单字，类似搜狗输入法的拆字辅助码。支持 macOS 与 Windows。

![screenshot](docs/screenshot.png)

不修改、不注入微信输入法，云输入、微信联动与自动更新均不受影响。

## 用法

打出一个字的拼音后按 `Tab`，再输入各部件的**首字母或全拼**（可混用）：

| 字 | 拼音 | 辅助码示例 |
|---|---|---|
| 娴（女 + 闲） | `xian` | `nx` / `nvx` / `nvxian` |
| 浚（氵 + 夋） | `jun` | `sq` / `shuiqun`；小鹤双拼下还可用 `uq` / `uvqy` |

- `1`–`9` / 空格：选字（空格选高亮项）；多个音节时依次为每个音节选字，选完一起上屏
- `←` / `→`：移动高亮；`↑` / `↓`：翻页
- `Backspace`：删除辅助码，删空后退回上一个字，都删空后退出
- `Tab`：临时收起 / 展开浮窗
- `Esc`：退出

在微信输入法里已经选过部分字后（如「辅助ma」），`Tab` 只筛选剩下的拼音。使用小鹤双拼时会自动读取微信输入法设置，额外支持双拼编码。

## 安装

从 [Releases](https://github.com/gaojunran/WeTypeTab/releases) 下载对应平台的压缩包。

**macOS**（14 及以上）

1. 解压后将 `WeTypeTab.app` 放入「应用程序」。
2. 首次打开前执行 `xattr -dr com.apple.quarantine /Applications/WeTypeTab.app`（应用未经公证）。
3. 在「系统设置 → 隐私与安全性 → 辅助功能」中允许 WeTypeTab。

**Windows**

解压后运行 `WeTypeTab.exe`，程序常驻托盘。程序未签名，开启「智能应用控制」的系统会阻止运行。

从源码构建：`mise run build-macos` / `mise run build-windows`，产物位于 `build/`。

## 说明

- 实现细节见 [docs/implementation.md](docs/implementation.md)。
- 代码以 [MIT](LICENSE) 许可发布；拆字表来自 [mirtlecn/rime-radical-pinyin](https://github.com/mirtlecn/rime-radical-pinyin)，以 [GPL-3.0](Resources/LICENSE.radical-pinyin) 许可分发；字表来自 [iDvel/rime-ice](https://github.com/iDvel/rime-ice)，以 [GPL-3.0](Resources/LICENSE.rime-ice) 许可分发。
