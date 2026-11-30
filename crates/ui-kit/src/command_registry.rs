//! Command registry with bilingual (Japanese/English) search, MRU boost, and shortcut grouping.

use std::collections::{BTreeMap, VecDeque};

const MAX_MRU_ENTRIES: usize = 32;

/// Declarative metadata for an executable application command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandEntry {
    pub id: String,
    pub title: String,
    pub category: String,
    pub shortcut: String,
    pub keywords: Vec<String>,
    pub description: String,
}

impl CommandEntry {
    pub fn new(
        id: impl Into<String>,
        title: impl Into<String>,
        category: impl Into<String>,
        shortcut: impl Into<String>,
        keywords: impl IntoIterator<Item = impl Into<String>>,
        description: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            category: category.into(),
            shortcut: shortcut.into(),
            keywords: keywords.into_iter().map(Into::into).collect(),
            description: description.into(),
        }
    }
}

/// Search match result returned by [`CommandRegistry::search`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandMatch {
    pub id: String,
    pub title: String,
    pub category: String,
    pub shortcut: String,
    pub description: String,
    pub score: i32,
}

/// Central registry backing Command Palette (`Ctrl+K`) and Shortcut Overlay (`?`).
#[derive(Debug, Default, Clone)]
pub struct CommandRegistry {
    entries: Vec<CommandEntry>,
    mru: VecDeque<String>,
}

impl CommandRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, entry: CommandEntry) {
        if let Some(existing) = self.entries.iter_mut().find(|e| e.id == entry.id) {
            *existing = entry;
        } else {
            self.entries.push(entry);
        }
    }

    pub fn all(&self) -> &[CommandEntry] {
        &self.entries
    }

    pub fn record_used(&mut self, id: &str) {
        if !self.entries.iter().any(|e| e.id == id) {
            return;
        }
        self.mru.retain(|item| item != id);
        self.mru.push_front(id.to_string());
        while self.mru.len() > MAX_MRU_ENTRIES {
            self.mru.pop_back();
        }
    }

    fn mru_bonus(&self, id: &str) -> i32 {
        self.mru
            .iter()
            .position(|entry_id| entry_id == id)
            .map(|pos| (MAX_MRU_ENTRIES as i32 - pos as i32) * 8)
            .unwrap_or(0)
    }

    /// Filters and scores commands. Empty queries return MRU-prioritized commands.
    pub fn search(&self, query: &str) -> Vec<CommandMatch> {
        let tokens: Vec<String> = query
            .split_whitespace()
            .map(|t| t.to_lowercase())
            .filter(|t| !t.is_empty())
            .collect();

        let mut matches: Vec<(usize, CommandMatch)> = Vec::new();

        for (index, entry) in self.entries.iter().enumerate() {
            let mru_score = self.mru_bonus(&entry.id);
            if tokens.is_empty() {
                matches.push((
                    index,
                    CommandMatch {
                        id: entry.id.clone(),
                        title: entry.title.clone(),
                        category: entry.category.clone(),
                        shortcut: entry.shortcut.clone(),
                        description: entry.description.clone(),
                        score: mru_score,
                    },
                ));
                continue;
            }

            let title_lc = entry.title.to_lowercase();
            let category_lc = entry.category.to_lowercase();
            let desc_lc = entry.description.to_lowercase();
            let keywords_lc: Vec<String> =
                entry.keywords.iter().map(|k| k.to_lowercase()).collect();

            let mut total_score = mru_score;
            let mut all_matched = true;

            for token in &tokens {
                let mut token_score = 0;
                if title_lc == *token {
                    token_score = 120;
                } else if title_lc.starts_with(token) {
                    token_score = 95;
                } else if title_lc.contains(token) {
                    token_score = 70;
                } else if keywords_lc.iter().any(|k| k == token) {
                    token_score = 65;
                } else if keywords_lc.iter().any(|k| k.starts_with(token)) {
                    token_score = 55;
                } else if keywords_lc.iter().any(|k| k.contains(token)) {
                    token_score = 45;
                } else if category_lc.contains(token) {
                    token_score = 35;
                } else if desc_lc.contains(token) {
                    token_score = 25;
                }

                if token_score == 0 {
                    all_matched = false;
                    break;
                }
                total_score += token_score;
            }

            if all_matched {
                matches.push((
                    index,
                    CommandMatch {
                        id: entry.id.clone(),
                        title: entry.title.clone(),
                        category: entry.category.clone(),
                        shortcut: entry.shortcut.clone(),
                        description: entry.description.clone(),
                        score: total_score,
                    },
                ));
            }
        }

        matches.sort_by(|(idx_a, a), (idx_b, b)| {
            b.score.cmp(&a.score).then_with(|| idx_a.cmp(idx_b))
        });
        matches.into_iter().map(|(_, item)| item).collect()
    }

    /// Returns shortcut-bearing commands grouped by category for the `?` shortcut overlay.
    pub fn grouped_shortcuts(&self) -> Vec<(String, Vec<CommandEntry>)> {
        let mut grouped: BTreeMap<String, Vec<CommandEntry>> = BTreeMap::new();
        for entry in &self.entries {
            if !entry.shortcut.trim().is_empty() {
                grouped
                    .entry(entry.category.clone())
                    .or_default()
                    .push(entry.clone());
            }
        }
        grouped.into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_registry() -> CommandRegistry {
        let mut reg = CommandRegistry::new();
        reg.register(CommandEntry::new(
            "theme.dark",
            "テーマをダークに切替",
            "外観",
            "",
            ["dark", "theme", "ダーク", "外観"],
            "ダーク配色へ切り替えます",
        ));
        reg.register(CommandEntry::new(
            "panel.sidebar",
            "サイドバーの表示切替",
            "表示",
            "Ctrl+B",
            ["sidebar", "nav", "サイドバー"],
            "左サイドバーを開閉します",
        ));
        reg.register(CommandEntry::new(
            "tab.new",
            "新しいタブを開く",
            "タブ",
            "Ctrl+T",
            ["new", "tab", "新規"],
            "作業用タブを追加します",
        ));
        reg
    }

    #[test]
    fn empty_query_prioritizes_mru() {
        let mut reg = sample_registry();
        reg.record_used("tab.new");
        let results = reg.search("");
        assert_eq!(results.len(), 3);
        assert_eq!(results[0].id, "tab.new");
    }

    #[test]
    fn bilingual_and_case_insensitive_search() {
        let reg = sample_registry();
        let ja = reg.search("ダーク");
        assert_eq!(ja.len(), 1);
        assert_eq!(ja[0].id, "theme.dark");

        let en = reg.search("SIDEBAR");
        assert_eq!(en.len(), 1);
        assert_eq!(en[0].id, "panel.sidebar");

        let multi = reg.search("tab 新規");
        assert_eq!(multi.len(), 1);
        assert_eq!(multi[0].id, "tab.new");
    }

    #[test]
    fn grouped_shortcuts_excludes_empty_shortcuts() {
        let reg = sample_registry();
        let grouped = reg.grouped_shortcuts();
        assert_eq!(grouped.len(), 2);
        let total: usize = grouped.iter().map(|(_, items)| items.len()).sum();
        assert_eq!(total, 2);
    }
}
