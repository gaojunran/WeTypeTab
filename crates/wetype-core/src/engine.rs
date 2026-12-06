//! 按键状态机：跟踪正在输入的拼音，按 Tab 进入辅助码模式，筛选并上屏。与平台无关。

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
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    Show {
        aux: String,
        items: Vec<char>,
    },
    Hide,
    /// 取消输入法当前输入，再输入该字
    Commit(char),
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// 吞掉按键，不交给输入法
    pub swallow: bool,
    pub effect: Option<Effect>,
}

const PAGE: usize = 9;

pub struct Engine {
    pub dict: Dict,
    /// 输入法候选窗出现后敲下的字母，即当前拼音串
    typed: String,
    /// `Some` 表示处于辅助码模式
    aux: Option<String>,
}

impl Engine {
    pub fn new(dict: Dict) -> Engine {
        Engine { dict, typed: String::new(), aux: None }
    }

    pub fn active(&self) -> bool {
        self.aux.is_some()
    }

    fn matches(&self, aux: &str) -> Vec<char> {
        self.dict
            .candidates(&self.typed)
            .unwrap_or_default()
            .iter()
            .map(|&(char, _)| char)
            .filter(|&char| self.dict.matches(char, aux))
            .take(PAGE)
            .collect()
    }

    fn show(&mut self, aux: String) -> Outcome {
        let items = self.matches(&aux);
        self.aux = Some(aux.clone());
        Outcome { swallow: true, effect: Some(Effect::Show { aux, items }) }
    }

    /// 退出辅助码模式（候选窗被外部关闭时也调用）
    pub fn exit(&mut self) -> Effect {
        self.aux = None;
        self.typed.clear();
        Effect::Hide
    }

    /// `candidates_visible`：按下此键之前，输入法候选窗是否可见
    pub fn handle(&mut self, key: Key, candidates_visible: bool) -> Outcome {
        let Some(aux) = self.aux.clone() else { return self.track(key, candidates_visible) };
        match key {
            Key::Letter(letter) => self.show(format!("{aux}{letter}")),
            Key::Backspace if !aux.is_empty() => self.show(aux[..aux.len() - 1].to_owned()),
            Key::Backspace | Key::Tab | Key::Esc => Outcome { swallow: true, effect: Some(self.exit()) },
            Key::Space | Key::Digit(_) => {
                let index = if let Key::Digit(digit) = key { usize::from(digit) - 1 } else { 0 };
                match self.matches(&aux).get(index) {
                    Some(&char) => {
                        self.exit();
                        Outcome { swallow: true, effect: Some(Effect::Commit(char)) }
                    }
                    None => Outcome { swallow: true, effect: None },
                }
            }
            Key::Other => Outcome { swallow: false, effect: Some(self.exit()) },
        }
    }

    /// 非辅助码模式：只记录拼音串，按键都放行；只输入了一个音节时 Tab 进入辅助码模式
    fn track(&mut self, key: Key, candidates_visible: bool) -> Outcome {
        if !candidates_visible {
            self.typed.clear();
        }
        match key {
            Key::Letter(letter) => self.typed.push(letter),
            Key::Backspace => {
                self.typed.pop();
            }
            Key::Tab if candidates_visible && self.dict.candidates(&self.typed).is_some() => {
                return self.show(String::new());
            }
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

    fn shown(aux: &str, items: &str) -> Outcome {
        Outcome { swallow: true, effect: Some(Effect::Show { aux: aux.into(), items: items.chars().collect() }) }
    }

    #[test]
    fn filters_and_commits() {
        let mut engine = engine();
        typed(&mut engine, "xian");
        assert_eq!(engine.handle(Key::Tab, true), shown("", "先闲娴"));
        assert_eq!(engine.handle(Key::Letter('n'), true), shown("n", "娴"));
        assert_eq!(engine.handle(Key::Digit(1), true), Outcome { swallow: true, effect: Some(Effect::Commit('娴')) });
        assert!(!engine.active());
    }

    #[test]
    fn backspace_then_exit() {
        let mut engine = engine();
        typed(&mut engine, "jun");
        engine.handle(Key::Tab, true);
        engine.handle(Key::Letter('s'), true);
        assert_eq!(engine.handle(Key::Backspace, true), shown("", "俊浚"));
        assert_eq!(engine.handle(Key::Backspace, true), Outcome { swallow: true, effect: Some(Effect::Hide) });
    }

    #[test]
    fn tab_passes_through_unless_single_syllable() {
        let mut engine = engine();
        typed(&mut engine, "xianjun");
        assert_eq!(engine.handle(Key::Tab, true), Outcome::default());
        typed(&mut engine, "xian");
        assert_eq!(engine.handle(Key::Tab, false), Outcome::default(), "候选窗不可见时放行");
    }

    #[test]
    fn typing_restarts_after_candidates_close() {
        let mut engine = engine();
        typed(&mut engine, "ni");
        engine.handle(Key::Space, true);
        typed(&mut engine, "jun");
        assert_eq!(engine.handle(Key::Tab, true), shown("", "俊浚"));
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
