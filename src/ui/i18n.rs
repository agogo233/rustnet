//! 轻量静态国际化：TUI 文案按语言静态选取，零依赖、零 IO。
//!
//! 默认英文；中文通过 `Lang::Zh` 提供。`Lang` 随 `UiState` 注入所有渲染路径，
//! 因此各渲染函数只需读取 `ui_state.lang` 即可选择文案，无需改动函数签名。

/// 界面语言。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    En,
    Zh,
}

impl Lang {
    /// 稳定标识，用于 CLI 参数与配置文件。
    pub fn as_str(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Zh => "zh",
        }
    }

    /// 在两种语言之间切换，供运行时热键使用。
    pub fn toggle(self) -> Self {
        match self {
            Lang::En => Lang::Zh,
            Lang::Zh => Lang::En,
        }
    }
}

/// 解析语言标识：`zh`、`zh-CN` 及大小写变体映射为 `Zh`，其余回退为 `En`。
impl From<&str> for Lang {
    fn from(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "zh" | "zh-cn" | "zh_hans" | "zh-hans" => Lang::Zh,
            _ => Lang::En,
        }
    }
}

/// 按语言选取文案。`en` 必须与原有字面量逐字节一致，保证英文渲染与快照零变化。
#[inline]
pub fn pick(lang: Lang, en: &'static str, zh: &'static str) -> &'static str {
    match lang {
        Lang::En => en,
        Lang::Zh => zh,
    }
}

/// 顶部标签栏标题（完整）。
pub const fn tab_titles(lang: Lang) -> [&'static str; 5] {
    match lang {
        Lang::En => ["Overview", "Details", "Activity", "Graph", "Health & Host"],
        Lang::Zh => ["总览", "详情", "活动", "流量图", "健康与主机"],
    }
}

/// 窄终端下的短标签。
pub const fn tab_titles_short(lang: Lang) -> [&'static str; 5] {
    match lang {
        Lang::En => ["Ovr", "Dtl", "Act", "Graph", "Health"],
        Lang::Zh => ["总览", "详情", "活动", "图表", "健康"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lang_parses_aliases_and_defaults_to_en() {
        assert_eq!(Lang::from("en"), Lang::En);
        assert_eq!(Lang::from("EN"), Lang::En);
        assert_eq!(Lang::from("zh"), Lang::Zh);
        assert_eq!(Lang::from("zh-CN"), Lang::Zh);
        assert_eq!(Lang::from("ZH-hans"), Lang::Zh);
        assert_eq!(Lang::from("fr"), Lang::En);
        assert_eq!(Lang::default(), Lang::En);
        assert_eq!(Lang::En.as_str(), "en");
        assert_eq!(Lang::Zh.as_str(), "zh");
    }

    #[test]
    fn pick_returns_requested_language() {
        assert_eq!(pick(Lang::En, "Overview", "总览"), "Overview");
        assert_eq!(pick(Lang::Zh, "Overview", "总览"), "总览");
    }

    #[test]
    fn toggle_swaps_the_language_and_round_trips() {
        assert_eq!(Lang::En.toggle(), Lang::Zh);
        assert_eq!(Lang::Zh.toggle(), Lang::En);
        assert_eq!(Lang::En.toggle().toggle(), Lang::En);
    }
}
