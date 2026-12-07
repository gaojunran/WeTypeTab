//! 拆字表与字表：字 -> 各种拆法，音节 -> 按字频排序的单字。

use std::collections::HashMap;

/// 双拼方案：决定一个音节怎么输入、部件可接受哪些编码。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Scheme {
    #[default]
    Pinyin,
    Xiaohe,
}

/// 一个部件可接受的拼写：全拼，小鹤下另加双拼编码（shui -> uv）。首字母取自各拼写的首键。
type Part = Vec<String>;

pub struct Dict {
    scheme: Scheme,
    /// 字 -> 拆法列表，每种拆法是一串部件
    codes: HashMap<char, Vec<Vec<Part>>>,
    /// 输入码 -> 单字及字频。全拼下输入码即音节；小鹤下为两键编码，可能对应多个音节。
    chars: HashMap<String, Vec<(char, u64)>>,
}

/// Rime 词典正文：`...` 之后、非注释的 `字\t编码[\t权重]` 行
fn entries(yaml: &str) -> impl Iterator<Item = (char, &str, u64)> {
    let body = yaml.rsplit_once("\n...\n").map_or(yaml, |(_, body)| body);
    body.lines().filter_map(|line| {
        let mut fields = line.split('\t');
        let mut word = fields.next()?.chars();
        let (Some(char), None) = (word.next(), word.next()) else { return None };
        let code = fields.next()?;
        Some((char, code, fields.next().and_then(|w| w.parse().ok()).unwrap_or(0)))
    })
}

impl Dict {
    /// `radical`：rime-radical-pinyin 拆字表；`pinyin`：rime-ice 8105 字表
    pub fn load(radical: &str, pinyin: &str, scheme: Scheme) -> Dict {
        let spell = |syllable: &str| match scheme {
            Scheme::Pinyin => vec![syllable.to_owned()],
            Scheme::Xiaohe => vec![syllable.to_owned(), xiaohe(syllable)],
        };
        let mut codes: HashMap<char, Vec<Vec<Part>>> = HashMap::new();
        for (char, code, _) in entries(radical) {
            codes.entry(char).or_default().push(code.split('\'').map(spell).collect());
        }
        let mut chars: HashMap<String, Vec<(char, u64)>> = HashMap::new();
        for (char, syllable, weight) in entries(pinyin) {
            let key = match scheme {
                Scheme::Pinyin => syllable.to_owned(),
                Scheme::Xiaohe => xiaohe(syllable),
            };
            chars.entry(key).or_default().push((char, weight));
        }
        for list in chars.values_mut() {
            list.sort_by_key(|&(_, weight)| std::cmp::Reverse(weight));
            let mut seen = std::collections::HashSet::new();
            list.retain(|(char, _)| seen.insert(*char));
        }
        Dict { scheme, codes, chars }
    }

    pub fn scheme(&self) -> Scheme {
        self.scheme
    }

    /// 输入码恰好是一个音节时，返回该音节的单字（按字频降序）
    pub fn candidates(&self, typed: &str) -> Option<&[(char, u64)]> {
        self.chars.get(typed).map(Vec::as_slice)
    }

    /// 把输入码切成音节，取音节最少的切法（xian 不切成 xi'an）；切不开时返回 `None`
    pub fn syllables(&self, typed: &str) -> Option<Vec<String>> {
        let mut best: Vec<Option<Vec<&str>>> = vec![None; typed.len() + 1];
        best[0] = Some(Vec::new());
        for end in 1..=typed.len() {
            // 最长的音节 zhuang 为 6 个字母
            let next = (end.saturating_sub(6)..end)
                .filter(|&start| self.chars.contains_key(&typed[start..end]))
                .filter_map(|start| {
                    best[start].as_ref().map(|prefix| [prefix.as_slice(), &[&typed[start..end]]].concat())
                })
                .min_by_key(Vec::len);
            best[end] = next;
        }
        best.pop()
            .flatten()
            .filter(|split| !split.is_empty())
            .map(|split| split.into_iter().map(str::to_owned).collect())
    }

    /// 字是否有一种拆法与辅助码相符；没有拆法的字只在辅助码为空时命中
    pub fn matches(&self, char: char, aux: &str) -> bool {
        aux.is_empty() || self.codes.get(&char).is_some_and(|ways| ways.iter().any(|parts| aux_matches(aux, parts)))
    }
}

/// aux 是否为某种“每部件取首字母或完整拼写”拼接结果的前缀
fn aux_matches(aux: &str, parts: &[Part]) -> bool {
    if aux.is_empty() {
        return true;
    }
    let Some((part, rest)) = parts.split_first() else { return false };
    part.iter().any(|full| {
        full.starts_with(aux)
            || aux.strip_prefix(full.as_str()).is_some_and(|aux| aux_matches(aux, rest))
            || aux.strip_prefix(&full[..1]).is_some_and(|aux| aux_matches(aux, rest))
    })
}

/// 小鹤双拼的韵母键
fn xiaohe_final(rest: &str) -> &str {
    match rest {
        "iu" => "q",
        "ei" => "w",
        "uan" => "r",
        "ue" | "ve" => "t",
        "un" => "y",
        "uo" => "o",
        "ie" => "p",
        "ong" | "iong" => "s",
        "ai" => "d",
        "en" => "f",
        "eng" => "g",
        "ang" => "h",
        "an" => "j",
        "uai" | "ing" => "k",
        "uang" | "iang" => "l",
        "ou" => "z",
        "ua" | "ia" => "x",
        "ao" => "c",
        "ui" => "v",
        "in" => "b",
        "iao" => "n",
        "ian" => "m",
        _ => rest,
    }
}

/// 全拼音节 -> 小鹤双拼，如 shui -> uv、ang -> ah、nve -> nt
pub fn xiaohe(syllable: &str) -> String {
    if let Some((key, rest)) = [("zh", "v"), ("ch", "i"), ("sh", "u")]
        .into_iter()
        .find_map(|(spelling, key)| syllable.strip_prefix(spelling).map(|rest| (key, rest)))
    {
        return format!("{key}{}", xiaohe_final(rest));
    }
    match syllable.split_at_checked(1) {
        Some((initial, rest)) if "bpmfdtnlgkhjqxrzcsyw".contains(initial) => format!("{initial}{}", xiaohe_final(rest)),
        // 零声母：单字母双写，两字母保持原样，三字母及以上为首字母 + 韵母键
        _ if syllable.len() == 1 => syllable.repeat(2),
        _ if syllable.len() == 2 => syllable.to_owned(),
        _ => format!("{}{}", &syllable[..1], xiaohe_final(syllable)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RADICAL: &str =
        "---\nname: radical\n...\n娴\tnv'xian\t11\n浚\tshui'si'ba'wen\t1\n浚\tshui'qun\t1\n# 注释\n闲\tmen'mu\t5\n";
    const PINYIN: &str = "...\n闲\txian\t900\n娴\txian\t50\n先\txian\t5000\n浚\tjun\t10\n俊\tjun\t300\n女\tnv\t800\n西\txi\t700\n安\tan\t600\n";

    #[test]
    fn xiaohe_conversion() {
        let cases =
            [("shui", "uv"), ("ang", "ah"), ("nve", "nt"), ("a", "aa"), ("ai", "ai"), ("zhuang", "vl"), ("qun", "qy")];
        for (pinyin, expected) in cases {
            assert_eq!(xiaohe(pinyin), expected, "{pinyin}");
        }
    }

    #[test]
    fn candidates_sorted_by_frequency() {
        let dict = Dict::load(RADICAL, PINYIN, Scheme::Pinyin);
        let chars: String = dict.candidates("xian").unwrap().iter().map(|c| c.0).collect();
        assert_eq!(chars, "先闲娴");
        assert!(dict.candidates("xia").is_none());
        assert!(dict.candidates("nihao").is_none());
    }

    #[test]
    fn xiaohe_candidates_by_two_keys() {
        let dict = Dict::load(RADICAL, PINYIN, Scheme::Xiaohe);
        let chars: String = dict.candidates("xm").unwrap().iter().map(|c| c.0).collect();
        assert_eq!(chars, "先闲娴");
        assert!(dict.candidates("xian").is_none());
    }

    #[test]
    fn splits_into_fewest_syllables() {
        let dict = Dict::load(RADICAL, PINYIN, Scheme::Pinyin);
        assert_eq!(dict.syllables("xian").unwrap(), ["xian"]);
        assert_eq!(dict.syllables("xianjunxi").unwrap(), ["xian", "jun", "xi"]);
        assert!(dict.syllables("xianj").is_none());
        assert!(dict.syllables("").is_none());

        let dict = Dict::load(RADICAL, PINYIN, Scheme::Xiaohe);
        assert_eq!(dict.syllables("xmjy").unwrap(), ["xm", "jy"]);
        assert!(dict.syllables("xmj").is_none());
    }

    #[test]
    fn aux_by_initials_and_full_spellings() {
        let dict = Dict::load(RADICAL, PINYIN, Scheme::Pinyin);
        for aux in ["", "n", "nx", "nvx", "nvxian", "nvxi"] {
            assert!(dict.matches('娴', aux), "{aux}");
        }
        for aux in ["sq", "shuiqun", "ssbw", "shuisi"] {
            assert!(dict.matches('浚', aux), "{aux}");
        }
        assert!(!dict.matches('娴', "x"));
        assert!(!dict.matches('浚', "uq"));
        assert!(!dict.matches('先', "n"), "没有拆法的字只在辅助码为空时命中");
    }

    #[test]
    fn aux_with_xiaohe_codes() {
        let dict = Dict::load(RADICAL, PINYIN, Scheme::Xiaohe);
        for aux in ["uq", "uvqy", "sq", "shuiqun"] {
            assert!(dict.matches('浚', aux), "{aux}");
        }
    }
}
