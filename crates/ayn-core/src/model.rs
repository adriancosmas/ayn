use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Hlc;

/// One syncable row. Deleting keeps the record as a tombstone (`deleted: true`)
/// so the deletion itself can sync to other devices.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub id: Uuid,
    pub hlc: Hlc,
    #[serde(default)]
    pub deleted: bool,
    pub item: Item,
}

impl Record {
    pub fn kind(&self) -> Kind {
        self.item.kind()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Note,
    Bookmark,
    Snippet,
    Prompt,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Note => "note",
            Kind::Bookmark => "bookmark",
            Kind::Snippet => "snippet",
            Kind::Prompt => "prompt",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Item {
    Note(Note),
    Bookmark(Bookmark),
    Snippet(Snippet),
    Prompt(Prompt),
}

impl Item {
    pub fn kind(&self) -> Kind {
        match self {
            Item::Note(_) => Kind::Note,
            Item::Bookmark(_) => Kind::Bookmark,
            Item::Snippet(_) => Kind::Snippet,
            Item::Prompt(_) => Kind::Prompt,
        }
    }

    pub fn title(&self) -> &str {
        match self {
            Item::Note(n) => &n.title,
            Item::Bookmark(b) => b.title.as_deref().unwrap_or(&b.url),
            Item::Snippet(s) => &s.title,
            Item::Prompt(p) => &p.title,
        }
    }
}

/// Markdown note. `body` is raw markdown.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

/// `title` and `favicon` stay `None` until metadata is fetched, so a bookmark
/// saved offline is still valid.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Bookmark {
    pub url: String,
    pub title: Option<String>,
    pub favicon: Option<String>,
    /// Page summary from its `og:description` / `<meta name=description>`.
    /// `None` until fetched; records from older versions have none.
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

/// A snippet holds one or more files so the same record can later be served
/// as a multi-file registry entry.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Snippet {
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub files: Vec<SnippetFile>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Registry slug, e.g. `button`. `None` means the snippet is not published.
    #[serde(default)]
    pub slug: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SnippetFile {
    /// Target path when installed, e.g. `components/ui/button.tsx`.
    pub path: String,
    /// Language id for highlighting, e.g. `tsx`, `rust`.
    pub language: String,
    pub content: String,
}

/// Prompt template. `body` may contain `{{name}}` or `{{name:default}}`;
/// see [`crate::prompt`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Prompt {
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub body: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_json_shape() {
        let r = Record {
            id: Uuid::nil(),
            hlc: Hlc { ms: 1, counter: 0, node: 7 },
            deleted: false,
            item: Item::Bookmark(Bookmark { url: "https://a.b".into(), ..Default::default() }),
        };
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["item"]["kind"], "bookmark");
        assert_eq!(v["hlc"], "0000000000001-000000-0000000000000007");
        let back: Record = serde_json::from_value(v).unwrap();
        assert_eq!(back, r);
    }
}
