use std::collections::BTreeMap;

use crate::{GithubStatsError, language_label};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CustomLanguage {
    pub name: &'static str,
    pub display_name: &'static str,
    pub extensions: &'static [&'static str],
    pub color: &'static str,
}

pub const CUSTOM_LANGUAGES: &[CustomLanguage] = &[
    CustomLanguage {
        name: "赋",
        display_name: "Fu",
        extensions: &["fu", "赋"],
        color: "#D4AF37",
    },
    CustomLanguage {
        name: "Eliscript",
        display_name: "Eliscript",
        extensions: &["eli"],
        color: "#EF6049",
    },
];

pub fn custom_language_by_extension(extension: &str) -> Option<&'static CustomLanguage> {
    let extension = extension.trim().trim_start_matches('.');
    CUSTOM_LANGUAGES.iter().find(|language| {
        language
            .extensions
            .iter()
            .any(|candidate| candidate.eq_ignore_ascii_case(extension))
    })
}

pub fn custom_language_by_name(name: &str) -> Option<&'static CustomLanguage> {
    CUSTOM_LANGUAGES.iter().find(|language| {
        language.name.eq_ignore_ascii_case(name) || language.display_name.eq_ignore_ascii_case(name)
    })
}
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LanguageAliases {
    names: BTreeMap<String, String>,
}

impl LanguageAliases {
    pub fn parse(values: Vec<String>) -> Result<Self, GithubStatsError> {
        let mut names = BTreeMap::new();
        for value in values {
            let (name, alias) = value.split_once('=').unwrap_or_default();
            let name = language_label(name.trim());
            let alias = alias.trim();
            if name == "unknown"
                || alias.is_empty()
                || name.eq_ignore_ascii_case("Other")
                || alias.eq_ignore_ascii_case("Other")
            {
                return Err(GithubStatsError::InvalidConfig {
                    field: "language_alias",
                    message: "expected a language and a display alias, such as Rust=Systems"
                        .to_owned(),
                });
            }
            names.insert(name.to_ascii_lowercase(), alias.to_owned());
        }
        Ok(Self { names })
    }

    pub fn label<'a>(&'a self, name: &'a str) -> &'a str {
        let name = language_label(name);
        self.names
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
            .unwrap_or(name)
    }
}
