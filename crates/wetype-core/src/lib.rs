pub mod dict;
pub mod engine;

pub use dict::{Dict, Scheme};
pub use engine::{Effect, Engine, Key, Outcome};

/// rime-radical-pinyin 拆字表
pub const RADICAL_DICT: &str = include_str!("../../../Resources/radical_pinyin.dict.yaml");
/// rime-ice 《通用规范汉字表》8105 字表（含字频）
pub const PINYIN_DICT: &str = include_str!("../../../Resources/pinyin_8105.dict.yaml");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_dicts() {
        let dict = Dict::load(RADICAL_DICT, PINYIN_DICT, Scheme::Pinyin);
        let xian = dict.candidates("xian").unwrap();
        assert!(xian.len() > 30 && xian[0].0 == '先', "{:?}", &xian[..3]);
        assert!(dict.matches('娴', "nx") && dict.matches('浚', "sq"));
        let xiaohe = Dict::load(RADICAL_DICT, PINYIN_DICT, Scheme::Xiaohe);
        assert!(xiaohe.candidates("xm").unwrap().iter().any(|c| c.0 == '娴'));
        assert!(xiaohe.matches('浚', "uvqy"));
    }
}
