//! Persistence records, not analytical rules or application UI models.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{collections::BTreeSet, io::Read};

/// Random 128-bit opaque identity; independent of dates, labels and evidence.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Id(String);
impl Id {
    pub fn generate() -> Result<Self> {
        let mut bytes = [0u8; 16];
        std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
        Ok(Self(bytes.iter().map(|v| format!("{v:02x}")).collect()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl TryFrom<String> for Id {
    type Error = &'static str;
    fn try_from(value: String) -> std::result::Result<Self, Self::Error> {
        if value.len() == 32
            && value
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            Ok(Self(value))
        } else {
            Err("identity must be 32 lowercase hexadecimal characters")
        }
    }
}
impl From<Id> for String {
    fn from(id: Id) -> Self {
        id.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DateBounds {
    pub from: String,
    pub through: String,
    pub timezone: Option<String>,
}
impl DateBounds {
    pub(crate) fn validate(&self) -> Result<()> {
        for s in [&self.from, &self.through] {
            let date = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")?;
            ensure!(
                s.len() == 10 && date.format("%Y-%m-%d").to_string() == *s,
                "invalid calendar date"
            );
        }
        ensure!(self.from <= self.through, "reversed bounds");
        if let Some(zone) = &self.timezone {
            text(zone, 256)?;
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityKind {
    App,
    Domain,
    Activity,
}
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivityRef {
    pub kind: ActivityKind,
    pub key: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubjectRole {
    Subject,
    From,
    To,
    Foreground,
    Playback,
    Related,
}
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Subject {
    pub activity: ActivityRef,
    pub role: SubjectRole,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryState {
    Tentative,
    Established,
    Unsupported,
    Superseded,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RevisionReason {
    NewlyObservedBehavior,
    HistoricalCorrection,
    MethodChange,
    IdentityReclassification,
    UnknownOrigin,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceProvenance {
    /// Caller-provided dataset identity, never an invented activity-store UUID.
    pub dataset_id: Option<String>,
    pub telemetry_revision: Option<String>,
    pub cutoff_ts: i64,
    pub coverage: Map<String, Value>,
    pub capabilities: Map<String, Value>,
    pub limitations: Vec<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Method {
    pub name: String,
    pub version: u32,
    pub parameters_version: u32,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub original_bounds: DateBounds,
    pub method: Method,
    pub parameters: Map<String, Value>,
    pub supporting: Map<String, Value>,
    pub denominators: Map<String, Value>,
    pub source: SourceProvenance,
    /// Revision-specific identity references; original discovery subjects stay intact.
    pub activity_references: Vec<Subject>,
    pub conclusion: String,
    pub reason: RevisionReason,
    /// Required for an asserted reason. The caller is responsible for its authority.
    /// The repository stores this citation; it cannot verify external telemetry events.
    pub change_reference: Option<String>,
}
impl Evidence {
    pub(crate) fn validate(&self) -> Result<()> {
        self.original_bounds.validate()?;
        text(&self.method.name, 256)?;
        ensure!(
            self.method.version > 0 && self.method.parameters_version > 0,
            "method versions must be positive"
        );
        text(&self.conclusion, 65536)?;
        subjects(&self.activity_references)?;
        if self.reason != RevisionReason::UnknownOrigin {
            text(self.change_reference.as_deref().unwrap_or(""), 4096)?;
        }
        for value in [&self.source.dataset_id, &self.source.telemetry_revision]
            .into_iter()
            .flatten()
        {
            text(value, 4096)?;
        }
        ensure!(
            self.source.limitations.len() <= 64,
            "too many provenance limitations"
        );
        for limitation in &self.source.limitations {
            text(limitation, 4096)?;
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewDiscovery {
    pub id: Id,
    pub analytical_family: String,
    pub semantic_signature: String,
    pub subjects: Vec<Subject>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Discovery {
    pub id: Id,
    pub analytical_family: String,
    pub semantic_signature: String,
    pub subjects: Vec<Subject>,
    pub state: DiscoveryState,
    pub current_revision: Option<Id>,
    pub version: i64,
    pub created_at_ts: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvidenceRevision {
    pub id: Id,
    pub discovery_id: Id,
    pub sequence: i64,
    pub state: DiscoveryState,
    pub evidence: Evidence,
    pub created_at_ts: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveryUserState {
    pub discovery_id: Id,
    pub seen_revision: Option<Id>,
    pub hidden: bool,
    pub dismissed: bool,
    pub version: i64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChapterOrigin {
    User,
    Suggested,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chapter {
    pub id: Id,
    pub origin: ChapterOrigin,
    pub user_title: Option<String>,
    pub user_description: Option<String>,
    pub generated_title: Option<String>,
    pub original_suggested_bounds: Option<DateBounds>,
    pub latest_suggested_bounds: Option<DateBounds>,
    pub user_bounds: Option<DateBounds>,
    pub archived: bool,
    pub dismissed: bool,
    pub origin_discovery: Option<Id>,
    pub original_revision: Option<Id>,
    pub latest_revision: Option<Id>,
    pub version: i64,
    pub created_at_ts: i64,
}
impl Chapter {
    pub fn effective_bounds(&self) -> Option<&DateBounds> {
        self.user_bounds
            .as_ref()
            .or(self.latest_suggested_bounds.as_ref())
    }
    pub fn effective_title(&self) -> Option<&str> {
        self.user_title
            .as_deref()
            .or(self.generated_title.as_deref())
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssociationRole {
    Supporting,
    Nested,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Association {
    pub chapter_id: Id,
    pub discovery_id: Id,
    pub revision_id: Option<Id>,
    pub role: AssociationRole,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssociationCursor {
    pub discovery_id: Id,
    pub role: AssociationRole,
}
impl From<&Association> for AssociationCursor {
    fn from(value: &Association) -> Self {
        Self {
            discovery_id: value.discovery_id.clone(),
            role: value.role,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ChapterEdit {
    Rename { title: String },
    Describe { description: Option<String> },
    SetBounds { bounds: DateBounds },
    ClearBounds,
    SetStatus { archived: bool, dismissed: bool },
    SetArchived { archived: bool },
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    CreateDiscovery {
        discovery: NewDiscovery,
    },
    AppendRevision {
        discovery_id: Id,
        expected_current: Option<Id>,
        revision_id: Id,
        state: DiscoveryState,
        evidence: Box<Evidence>,
    },
    CreateUserChapter {
        id: Id,
        title: String,
        description: Option<String>,
        bounds: DateBounds,
    },
    CreateSuggestedChapter {
        id: Id,
        generated_title: String,
        bounds: DateBounds,
        discovery_id: Id,
        revision_id: Id,
    },
    EditChapter {
        id: Id,
        expected_version: i64,
        edit: ChapterEdit,
    },
    UpdateSuggestion {
        id: Id,
        expected_version: i64,
        generated_title: String,
        bounds: DateBounds,
        revision_id: Id,
    },
    SetDiscoveryUserState {
        discovery_id: Id,
        expected_version: i64,
        seen_revision: Option<Id>,
        hidden: bool,
        dismissed: bool,
    },
    Associate {
        chapter_id: Id,
        expected_version: i64,
        discovery_id: Id,
        revision_id: Option<Id>,
        role: AssociationRole,
    },
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WriteRequest {
    pub id: Id,
    pub operation: Operation,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Receipt {
    pub entity_id: Id,
    pub version: i64,
    pub revision_id: Option<Id>,
    pub replayed: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Action {
    pub sequence: i64,
    pub request_id: Id,
    pub operation: Operation,
    pub created_at_ts: i64,
}

pub(crate) fn text(s: &str, limit: usize) -> Result<()> {
    ensure!(
        !s.trim().is_empty() && s.len() <= limit,
        "invalid or oversized text"
    );
    Ok(())
}
pub(crate) fn subjects(values: &[Subject]) -> Result<()> {
    ensure!(
        !values.is_empty() && values.len() <= 32,
        "need 1–32 subjects"
    );
    let mut unique = BTreeSet::new();
    for subject in values {
        text(&subject.activity.key, 4096)?;
        ensure!(unique.insert(subject), "duplicate subject");
    }
    Ok(())
}
