//! 按键状态机：跟踪正在输入的拼音，按 Tab 进入辅助码模式，逐个音节筛选选字，选完一次上屏。与平台无关。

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
    /// 取消输入法当前输入，再输入这些字
    Commit(String),
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// 吞掉按键，不交给输入法
    pub swallow: bool,
    pub effect: Option<Effect>,
}

const PAGE: usize = 9;

/// 辅助码模式：整串拼音切成的音节、已选的字（每个音节一个）、当前音节的辅助码，
/// 以及高亮候选在筛选结果中的位置（所在页即 `cursor / PAGE`）
struct Selection {
    syllables: Vec<String>,
    chosen: Vec<char>,
    aux: String,
    cursor: usize,
}

pub struct Engine {
    pub dict: Dict,
    /// 输入法候选窗出现后敲下的字母，即当前拼音串
    typed: String,
    selection: Option<Selection>,
    /// 按 Tab 临时收起浮窗（不清空已选的音节），再按 Tab 展开
    collapsed: bool,
}

impl Engine {
    pub fn new(dict: Dict) -> Engine {
        Engine { dict, typed: String::new(), selection: None, collapsed: false }
    }

    pub fn active(&self) -> bool {
        self.selection.is_some()
    }

    /// 当前跟踪到的拼音串，仅用于日志
    pub fn typed(&self) -> &str {
        &self.typed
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
        self.typed.clear();
        Effect::Hide
    }

    /// `candidates_visible`：按下此键之前，输入法候选窗是否可见
    pub fn handle(&mut self, key: Key, candidates_visible: bool) -> Outcome {
        let Some(mut selection) = self.selection.take() else { return self.track(key, candidates_visible) };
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
                Outcome { swallow: true, effect: Some(Effect::Commit(selection.chosen.into_iter().collect())) }
            }
            Key::Other => Outcome { swallow: false, effect: Some(self.exit()) },
        }
    }

    /// 非辅助码模式：只记录拼音串，按键都放行；拼音串能切成音节时 Tab 进入辅助码模式
    fn track(&mut self, key: Key, candidates_visible: bool) -> Outcome {
        if !candidates_visible {
            self.typed.clear();
        }
        match key {
            Key::Letter(letter) => self.typed.push(letter),
            Key::Backspace => {
                self.typed.pop();
            }
            Key::Tab if candidates_visible => {
                match self.dict.syllables(&self.typed) {
                    Some(syllables) => {
                        return self.show(Selection { syllables, chosen: Vec::new(), aux: String::new(), cursor: 0 });
                    }
                    // 跟踪到的拼音串与实际输入不符（输入法纠错、部分选字、候选窗淡出中），
                    // 清空以便下一串字母重新记录，而不是一直失效
                    None => self.typed.clear(),
                }
            }
            // 数字、空格让输入法选字，标点、回车、方向键结束组字；之后的字母是新的一串
            _ => self.typed.clear(),
        }
        Outcome::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dict::Scheme;

    const RADICAL: &str = "...\n娴\tnv'xian\t11\n浚\tshui'qun\t1\n";
    const PINYIN: &str = "...\n先\txian\t5000\n闲\txian\t900\n娴\txian\t50\n浚\tjun\t10\n俊\tjun\t300\n";

    fn engine() -> Engine {
        Engine::new(Dict::load(RADICAL, PINYIN, Scheme::Pinyin))
    }

    fn typed(engine: &mut Engine, letters: &str) {
        for (i, letter) in letters.chars().enumerate() {
            assert_eq!(engine.handle(Key::Letter(letter), i > 0), Outcome::default());
        }
    }

    fn shown(chosen: &str, aux: &str, items: &str) -> Outcome {
        highlighted(chosen, aux, items, 0)
    }

    fn highlighted(chosen: &str, aux: &str, items: &str, highlight: usize) -> Outcome {
        let effect = Effect::Show { chosen: chosen.into(), aux: aux.into(), items: items.chars().collect(), highlight };
        Outcome { swallow: true, effect: Some(effect) }
    }

    fn committed(text: &str) -> Outcome {
        Outcome { swallow: true, effect: Some(Effect::Commit(text.into())) }
    }

    #[test]
    fn filters_and_commits() {
        let mut engine = engine();
        typed(&mut engine, "xian");
        assert_eq!(engine.handle(Key::Tab, true), shown("", "", "先闲娴"));
        assert_eq!(engine.handle(Key::Letter('n'), true), shown("", "n", "娴"));
        assert_eq!(engine.handle(Key::Digit(1), true), committed("娴"));
        assert!(!engine.active());
    }

    #[test]
    fn selects_each_syllable_then_commits_all() {
        let mut engine = engine();
        typed(&mut engine, "xianjun");
        assert_eq!(engine.handle(Key::Tab, true), shown("", "", "先闲娴"));
        assert_eq!(engine.handle(Key::Digit(2), true), shown("闲", "", "俊浚"));
        assert_eq!(engine.handle(Key::Letter('s'), true), shown("闲", "s", "浚"));
        assert_eq!(engine.handle(Key::Backspace, true), shown("闲", "", "俊浚"));
        assert_eq!(engine.handle(Key::Backspace, true), shown("", "", "先闲娴"), "退回上一个音节");
        engine.handle(Key::Space, true);
        assert_eq!(engine.handle(Key::Space, true), committed("先俊"));
    }

    #[test]
    fn arrows_move_highlight_and_space_selects_it() {
        let mut engine = engine();
        typed(&mut engine, "xian");
        engine.handle(Key::Tab, true);
        assert_eq!(engine.handle(Key::Left, true), shown("", "", "先闲娴"), "左边界不动");
        assert_eq!(engine.handle(Key::Right, true), highlighted("", "", "先闲娴", 1));
        engine.handle(Key::Right, true);
        assert_eq!(engine.handle(Key::Right, true), highlighted("", "", "先闲娴", 2), "右边界不动");
        assert_eq!(engine.handle(Key::Down, true), highlighted("", "", "先闲娴", 2), "没有下一页");
        assert_eq!(engine.handle(Key::Up, true), shown("", "", "先闲娴"), "上翻回到页首");
        engine.handle(Key::Right, true);
        assert_eq!(engine.handle(Key::Space, true), committed("闲"));
    }

    #[test]
    fn pages_through_long_candidate_lists() {
        let pinyin: String = "一二三四五六七八九十百"
            .chars()
            .enumerate()
            .map(|(i, char)| format!("{char}\tyi\t{}\n", 100 - i))
            .collect();
        let mut engine = Engine::new(Dict::load(RADICAL, &pinyin, Scheme::Pinyin));
        typed(&mut engine, "yi");
        engine.handle(Key::Tab, true);
        assert_eq!(engine.handle(Key::Down, true), shown("", "", "十百"));
        assert_eq!(engine.handle(Key::Digit(2), true), committed("百"), "数字按当前页选");

        typed(&mut engine, "yi");
        engine.handle(Key::Tab, true);
        for _ in 0..8 {
            engine.handle(Key::Right, true);
        }
        assert_eq!(engine.handle(Key::Right, true), shown("", "", "十百"), "右移跨到下一页");
        assert_eq!(engine.handle(Key::Left, true), highlighted("", "", "一二三四五六七八九", 8));
    }

    #[test]
    fn tab_toggles_overlay_without_losing_selection() {
        let mut engine = engine();
        typed(&mut engine, "xianjun");
        engine.handle(Key::Tab, true);
        engine.handle(Key::Digit(2), true);
        assert_eq!(engine.handle(Key::Tab, true), Outcome { swallow: true, effect: Some(Effect::Hide) });
        assert!(engine.active(), "收起时仍处于辅助码模式");
        assert_eq!(engine.handle(Key::Tab, true), shown("闲", "", "俊浚"), "再按 Tab 展开，已选的字保留");
        assert_eq!(engine.handle(Key::Letter('s'), true), shown("闲", "s", "浚"));
    }

    #[test]
    fn other_key_while_collapsed_exits_and_passes_through() {
        let mut engine = engine();
        typed(&mut engine, "xian");
        engine.handle(Key::Tab, true);
        engine.handle(Key::Tab, true);
        assert_eq!(engine.handle(Key::Digit(1), true), Outcome { swallow: false, effect: Some(Effect::Hide) });
        assert!(!engine.active());
    }

    #[test]
    fn backspace_then_exit() {
        let mut engine = engine();
        typed(&mut engine, "jun");
        engine.handle(Key::Tab, true);
        engine.handle(Key::Letter('s'), true);
        assert_eq!(engine.handle(Key::Backspace, true), shown("", "", "俊浚"));
        assert_eq!(engine.handle(Key::Backspace, true), Outcome { swallow: true, effect: Some(Effect::Hide) });
    }

    #[test]
    fn tab_passes_through_when_pinyin_unknown() {
        let mut engine = engine();
        typed(&mut engine, "xianj");
        assert_eq!(engine.handle(Key::Tab, true), Outcome::default(), "切不成音节");
        assert_eq!(engine.typed(), "", "切不成音节时清空，下一串字母重新记录");
        typed(&mut engine, "xian");
        assert_eq!(engine.handle(Key::Tab, false), Outcome::default(), "候选窗不可见时放行");
    }

    #[test]
    fn typing_restarts_after_ime_selects_part_of_the_input() {
        let mut engine = engine();
        typed(&mut engine, "xianjun");
        engine.handle(Key::Digit(1), true);
        assert_eq!(engine.typed(), "", "输入法选字后拼音串重新开始");
        typed(&mut engine, "jun");
        assert_eq!(engine.handle(Key::Tab, true), shown("", "", "俊浚"));
    }

    #[test]
    fn typing_restarts_after_candidates_close() {
        let mut engine = engine();
        typed(&mut engine, "ni");
        engine.handle(Key::Space, true);
        typed(&mut engine, "jun");
        assert_eq!(engine.handle(Key::Tab, true), shown("", "", "俊浚"));
    }

    #[test]
    fn other_key_exits_and_passes_through() {
        let mut engine = engine();
        typed(&mut engine, "xian");
        engine.handle(Key::Tab, true);
        assert_eq!(engine.handle(Key::Other, true), Outcome { swallow: false, effect: Some(Effect::Hide) });
        assert_eq!(engine.handle(Key::Digit(9), true), Outcome::default());
    }
}
