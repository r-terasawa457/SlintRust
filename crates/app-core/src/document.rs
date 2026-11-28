use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DocumentStats {
    pub chars: usize,
    pub lines: usize,
    pub bytes: usize,
    pub words: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedDocument {
    pub path: PathBuf,
    pub content: String,
    pub stats: DocumentStats,
}

pub fn analyze_text(text: &str) -> DocumentStats {
    let chars = text.chars().count();
    let lines = if text.is_empty() {
        0
    } else {
        text.lines().count().max(1)
    };
    let bytes = text.len();
    let words = text.split_whitespace().count();
    DocumentStats {
        chars,
        lines,
        bytes,
        words,
    }
}

pub async fn load_text_file(path: PathBuf) -> Result<LoadedDocument, String> {
    let content = tokio::fs::read_to_string(&path)
        .await
        .map_err(|e| format!("ファイル読み込みに失敗しました ({}): {e}", path.display()))?;
    let stats = analyze_text(&content);
    Ok(LoadedDocument {
        path,
        content,
        stats,
    })
}

pub async fn save_text_file(path: PathBuf, content: String) -> Result<DocumentStats, String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| format!("保存先ディレクトリの作成に失敗しました: {e}"))?;
    }
    tokio::fs::write(&path, content.as_bytes())
        .await
        .map_err(|e| format!("ファイル保存に失敗しました ({}): {e}", path.display()))?;
    Ok(analyze_text(&content))
}
