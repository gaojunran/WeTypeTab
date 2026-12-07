//! 辅助码模式的按键状态机：按 Tab 时由输入框里正在组字的拼音进入，逐个音节筛选选字，选完一次上屏。与平台无关。

use crate::dict::Dict;

/// 平台层翻译后的按键；带 ⌘ / Ctrl / Alt 的组合键不交给引擎
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Letter(char),
    /// 1-9
    Digit(u8),
    Space,
    Tab,
    Esc,
    Backspace,
    Left,
    Right,
    Up,
    Down,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    Show {
        /// 前面音节已选的字
        chosen: String,
        aux: String,
        /// 当前页的候选
        items: Vec<char>,
        /// 高亮的候选在 `items` 中的位置，空格选它
        highlight: usize,
    },
    Hide,
    /// 取消输入法当前输入，再输入这些字。`before` 是进入时光标前、拼音之前的文本，
    /// 用来找回取消时一并丢掉的、已在输入法里选好的字
    Commit {
        before: String,
        text: String,
    },
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// 吞掉按键，不交给输入法
    pub swallow: bool,
    pub effect: Option<Effect>,
}

const PAGE: usize = 9;

/// 把光标前的文本拆成「前文」与末尾正在组字的拼音（连续的小写字母与音节分隔符 `'`）。
/// 如 `前文辅助ma` -> (`前文辅助`, `ma`)，`fu'vu'ma` -> (``, `fu'vu'ma`)
pub fn split_composition(text: &str) -> (&str, &str) {
    let start = text.trim_end_matches(|c: char| c.is_ascii_lowercase() || c == '\'').len();
    text.split_at(start)
}

/// 辅助码模式：整串拼音切成的音节、已选的字（每个音节一个）、当前音节的辅助码，
/// 以及高亮候选在筛选结果中的位置（所在页即 `cursor / PAGE`）
struct Selection {
    before: String,
    syllables: Vec<String>,
    chosen: Vec<char>,
    aux: String,
    cursor: usize,
}

pub struct Engine {
    pub dict: Dict,
    selection: Option<Selection>,
    /// 按 Tab 临时收起浮窗（不清空已选的音节），再按 Tab 展开
    collapsed: bool,
}

impl Engine {
    pub fn new(dict: Dict) -> Engine {
        Engine { dict, selection: None, collapsed: false }
    }

    pub fn active(&self) -> bool {
        self.selection.is_some()
    }

    /// 输入法候选窗可见时按下 Tab：`text` 是焦点输入框里光标前的文本。
    /// 末尾的拼音能切成音节则进入辅助码模式，否则返回 `None`（Tab 交给输入法）
    pub fn enter(&mut self, text: &str) -> Option<Outcome> {
        let (before, pinyin) = split_composition(text);
        // 输入法用 `'` 分隔音节；没有分隔的片段（全拼连打、刚打的半个音节）再自行切分
        let syllables = pinyin
            .split('\'')
            .filter(|segment| !segment.is_empty())
            .map(|segment| self.dict.syllables(segment))
            .collect::<Option<Vec<_>>>()?
            .concat();
        if syllables.is_empty() {
            return None;
        }
        let selection =
            Selection { before: before.to_owned(), syllables, chosen: Vec::new(), aux: String::new(), cursor: 0 };
        Some(self.show(selection))
    }

    /// 当前音节经辅助码筛选后的全部候选
    fn matches(&self, selection: &Selection) -> Vec<char> {
        self.dict
            .candidates(&selection.syllables[selection.chosen.len()])
            .unwrap_or_default()
            .iter()
            .map(|&(char, _)| char)
            .filter(|&char| self.dict.matches(char, &selection.aux))
            .collect()
    }

    fn show(&mut self, mut selection: Selection) -> Outcome {
        let matches = self.matches(&selection);
        selection.cursor = selection.cursor.min(matches.len().saturating_sub(1));
        let page = selection.cursor / PAGE * PAGE;
        let effect = Effect::Show {
            chosen: selection.chosen.iter().collect(),
            aux: selection.aux.clone(),
            items: matches.into_iter().skip(page).take(PAGE).collect(),
            highlight: selection.cursor - page,
        };
        self.selection = Some(selection);
        self.collapsed = false;
        Outcome { swallow: true, effect: Some(effect) }
    }

    /// 退出辅助码模式（候选窗被外部关闭时也调用）
    pub fn exit(&mut self) -> Effect {
        self.selection = None;
        self.collapsed = false;
        Effect::Hide
    }

    /// 辅助码模式下的按键；未进入时一律放行
    pub fn handle(&mut self, key: Key) -> Outcome {
        let Some(mut selection) = self.selection.take() else { return Outcome::default() };
        // 收起时只有 Tab 会重新展开；其他键交给输入法，本次辅助码作废
        if self.collapsed {
            return match key {
                Key::Tab => self.show(selection),
                _ => Outcome { swallow: false, effect: Some(self.exit()) },
            };
        }
        match key {
            Key::Letter(letter) => {
                selection.aux.push(letter);
                selection.cursor = 0;
                self.show(selection)
            }
            Key::Backspace if selection.aux.pop().is_some() || selection.chosen.pop().is_some() => {
                selection.cursor = 0;
                self.show(selection)
            }
            Key::Tab => {
                self.selection = Some(selection);
                self.collapsed = true;
                Outcome { swallow: true, effect: Some(Effect::Hide) }
            }
            Key::Backspace | Key::Esc => Outcome { swallow: true, effect: Some(self.exit()) },
            // 左右移动高亮（可跨页），上下翻页；越界由 show 收住
            Key::Left => {
                selection.cursor = selection.cursor.saturating_sub(1);
                self.show(selection)
            }
            Key::Right => {
                selection.cursor += 1;
                self.show(selection)
            }
            Key::Up => {
                selection.cursor = (selection.cursor / PAGE).saturating_sub(1) * PAGE;
                self.show(selection)
            }
            Key::Down => {
                let next = (selection.cursor / PAGE + 1) * PAGE;
                if next < self.matches(&selection).len() {
                    selection.cursor = next;
                }
                self.show(selection)
            }
            Key::Space | Key::Digit(_) => {
                let index = match key {
                    Key::Digit(digit) => selection.cursor / PAGE * PAGE + usize::from(digit) - 1,
                    _ => selection.cursor,
                };
                let Some(&char) = self.matches(&selection).get(index) else {
                    self.selection = Some(selection);
                    return Outcome { swallow: true, effect: None };
                };
                selection.chosen.push(char);
                selection.aux.clear();
                selection.cursor = 0;
                if selection.chosen.len() < selection.syllables.len() {
                    return self.show(selection);
                }
                self.exit();
                let text = selection.chosen.into_iter().collect();
                Outcome { swallow: true, effect: Some(Effect::Commit { before: selection.before, text }) }
            }
            Key::Other => Outcome { swallow: false, effect: Some(self.exit()) },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dict::Scheme;

    const RADICAL: &str = "...\n娴\tnv'xian\t11\n浚\tshui'qun\t1\n";
    const PINYIN: &str =
        "...\n先\txian\t5000\n闲\txian\t900\n娴\txian\t50\n浚\tjun\t10\n俊\tjun\t300\n妈\tma\t900\n马\tma\t800\n";

    fn engine() -> Engine {
        Engine::new(Dict::load(RADICAL, PINYIN, Scheme::Pinyin))
    }

    fn shown(chosen: &str, aux: &str, items: &str) -> Outcome {
        highlighted(chosen, aux, items, 0)
    }

    fn highlighted(chosen: &str, aux: &str, items: &str, highlight: usize) -> Outcome {
        let effect = Effect::Show { chosen: chosen.into(), aux: aux.into(), items: items.chars().collect(), highlight };
        Outcome { swallow: true, effect: Some(effect) }
    }

    fn committed(before: &str, text: &str) -> Outcome {
        Outcome { swallow: true, effect: Some(Effect::Commit { before: before.into(), text: text.into() }) }
    }

    #[test]
    fn splits_composition_from_text_before_caret() {
        assert_eq!(split_composition("前文辅助ma"), ("前文辅助", "ma"));
        assert_eq!(split_composition("fu'vu'ma"), ("", "fu'vu'ma"));
        assert_eq!(split_composition("Hello 你好"), ("Hello 你好", ""));
    }

    #[test]
    fn enters_from_composition() {
        let mut engine = engine();
        assert_eq!(engine.enter("xian"), Some(shown("", "", "先闲娴")));
        let mut engine = self::engine();
        assert_eq!(engine.enter("xian'jun"), Some(shown("", "", "先闲娴")), "按输入法的分隔符切音节");
        let mut engine = self::engine();
        assert_eq!(engine.enter("前文辅助ma"), Some(shown("", "", "妈马")), "只取末尾未选的拼音");
        let mut engine = self::engine();
        assert_eq!(engine.enter("xian'j"), None, "末尾半个音节切不开，Tab 交给输入法");
        assert_eq!(engine.enter("你好"), None);
        assert!(!engine.active());
    }

    #[test]
    fn filters_and_commits() {
        let mut engine = engine();
        engine.enter("前文辅助xian");
        assert_eq!(engine.handle(Key::Letter('n')), shown("", "n", "娴"));
        assert_eq!(engine.handle(Key::Digit(1)), committed("前文辅助", "娴"));
        assert!(!engine.active());
    }

    #[test]
    fn selects_each_syllable_then_commits_all() {
        let mut engine = engine();
        engine.enter("xianjun");
        assert_eq!(engine.handle(Key::Digit(2)), shown("闲", "", "俊浚"));
        assert_eq!(engine.handle(Key::Letter('s')), shown("闲", "s", "浚"));
        assert_eq!(engine.handle(Key::Backspace), shown("闲", "", "俊浚"));
        assert_eq!(engine.handle(Key::Backspace), shown("", "", "先闲娴"), "退回上一个音节");
        engine.handle(Key::Space);
        assert_eq!(engine.handle(Key::Space), committed("", "先俊"));
    }

    #[test]
    fn arrows_move_highlight_and_space_selects_it() {
        let mut engine = engine();
        engine.enter("xian");
        assert_eq!(engine.handle(Key::Left), shown("", "", "先闲娴"), "左边界不动");
        assert_eq!(engine.handle(Key::Right), highlighted("", "", "先闲娴", 1));
        engine.handle(Key::Right);
        assert_eq!(engine.handle(Key::Right), highlighted("", "", "先闲娴", 2), "右边界不动");
        assert_eq!(engine.handle(Key::Down), highlighted("", "", "先闲娴", 2), "没有下一页");
        assert_eq!(engine.handle(Key::Up), shown("", "", "先闲娴"), "上翻回到页首");
        engine.handle(Key::Right);
        assert_eq!(engine.handle(Key::Space), committed("", "闲"));
    }

    #[test]
    fn pages_through_long_candidate_lists() {
        let pinyin: String = "一二三四五六七八九十百"
            .chars()
            .enumerate()
            .map(|(i, char)| format!("{char}\tyi\t{}\n", 100 - i))
            .collect();
        let mut engine = Engine::new(Dict::load(RADICAL, &pinyin, Scheme::Pinyin));
        engine.enter("yi");
        assert_eq!(engine.handle(Key::Down), shown("", "", "十百"));
        assert_eq!(engine.handle(Key::Digit(2)), committed("", "百"), "数字按当前页选");

        engine.enter("yi");
        for _ in 0..8 {
            engine.handle(Key::Right);
        }
        assert_eq!(engine.handle(Key::Right), shown("", "", "十百"), "右移跨到下一页");
        assert_eq!(engine.handle(Key::Left), highlighted("", "", "一二三四五六七八九", 8));
    }

    #[test]
    fn tab_toggles_overlay_without_losing_selection() {
        let mut engine = engine();
        engine.enter("xianjun");
        engine.handle(Key::Digit(2));
        assert_eq!(engine.handle(Key::Tab), Outcome { swallow: true, effect: Some(Effect::Hide) });
        assert!(engine.active(), "收起时仍处于辅助码模式");
        assert_eq!(engine.handle(Key::Tab), shown("闲", "", "俊浚"), "再按 Tab 展开，已选的字保留");
        assert_eq!(engine.handle(Key::Letter('s')), shown("闲", "s", "浚"));
    }

    #[test]
    fn other_key_while_collapsed_exits_and_passes_through() {
        let mut engine = engine();
        engine.enter("xian");
        engine.handle(Key::Tab);
        assert_eq!(engine.handle(Key::Digit(1)), Outcome { swallow: false, effect: Some(Effect::Hide) });
        assert!(!engine.active());
    }

    #[test]
    fn backspace_then_exit() {
        let mut engine = engine();
        engine.enter("jun");
        engine.handle(Key::Letter('s'));
        assert_eq!(engine.handle(Key::Backspace), shown("", "", "俊浚"));
        assert_eq!(engine.handle(Key::Backspace), Outcome { swallow: true, effect: Some(Effect::Hide) });
        assert_eq!(engine.enter("jun"), Some(shown("", "", "俊浚")), "退出后可再次进入");
    }

    #[test]
    fn other_key_exits_and_passes_through() {
        let mut engine = engine();
        engine.enter("xian");
        assert_eq!(engine.handle(Key::Other), Outcome { swallow: false, effect: Some(Effect::Hide) });
        assert_eq!(engine.handle(Key::Digit(9)), Outcome::default(), "未进入时一律放行");
    }
}
