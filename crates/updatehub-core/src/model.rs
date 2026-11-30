use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChangeKind {
    Patch,
    Minor,
    Major,
    /// Version scheme not understood. Policy treats it like Major (safer side).
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Package {
    pub adapter: String,
    pub id: String,
    pub name: String,
    pub version: String,
    pub source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outdated {
    pub adapter: String,
    pub id: String,
    pub name: String,
    pub current: String,
    pub available: String,
    pub source: Option<String>,
    pub change: ChangeKind,
    /// Sub-kind inside an adapter, e.g. "formula" / "cask" for Homebrew.
    pub kind: Option<String>,
    /// Information only (e.g. Microsoft Store apps): the app never upgrades it.
    pub informational: bool,
}

impl Outdated {
    pub fn key(&self) -> String {
        format!("{}:{}", self.adapter, self.id)
    }
}
