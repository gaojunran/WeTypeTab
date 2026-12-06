# WeTypeTab

给 macOS [微信输入法](https://z.weixin.qq.com/)加上「Tab 拆字辅助码」：候选窗出现后按 `Tab`，输入部件的拼音即可筛出单字，类似搜狗输入法的拆字辅助码。

![screenshot](docs/screenshot.png)

不修改、不注入微信输入法，云输入、微信联动与自动更新均不受影响。

## 用法

打出拼音后按 `Tab`，再输入各部件的**首字母或全拼**（可混用）：

| 字 | 拼音 | 辅助码示例 |
|---|---|---|
| 娴（女 + 闲） | `xian` | `nx` / `nvx` / `nvxian` |
| 浚（氵 + 夋） | `jun` | `sq` / `shuiqun`；小鹤双拼下还可用 `uq` / `uvqy` |

- `1`–`9` / 空格：上屏
- `Backspace`：删除辅助码，删空后退出
- `Esc` / `Tab`：退出

使用小鹤双拼时会自动读取微信输入法设置，额外支持双拼编码。

## 安装

1. 从 [Releases](https://github.com/gaojunran/WeTypeTab/releases) 下载 `WeTypeTab.zip`，解压后放入「应用程序」。
2. 首次打开前执行 `xattr -dr com.apple.quarantine /Applications/WeTypeTab.app`（应用未经公证）。
3. 在「系统设置 → 隐私与安全性 → 辅助功能」中允许 WeTypeTab。

从源码构建：`mise run build`，产物位于 `build/WeTypeTab.app`。

## 说明

- 实现细节见 [docs/implementation.md](docs/implementation.md)。
- 代码以 [MIT](LICENSE) 许可发布；拆字表来自 [mirtlecn/rime-radical-pinyin](https://github.com/mirtlecn/rime-radical-pinyin)，以 [GPL-3.0](Resources/LICENSE.radical-pinyin) 许可分发。
