//! Pure, explicit reconciliation against caller-supplied source inventory.
//! This module never opens or repairs an activity database.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum SourceDataset {
    Missing,
    IncompatibleSchema,
    Present {
        dataset_id: Option<String>,
        telemetry_revision: Option<String>,
        available_bounds: Option<DateBounds>,
    },
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum IdentityResolution {
    Present,
    Reclassified { current: ActivityRef },
    Missing,
}
#[derive(Debug, Clone)]
pub struct SourceContext {
    pub dataset: SourceDataset,
    pub supported_methods: BTreeSet<Method>,
    /// None means identity inventory unavailable, not that all activities vanished.
    pub identities: Option<BTreeMap<ActivityRef, IdentityResolution>>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceIssue {
    MissingDataset,
    IncompatibleSourceSchema,
    IncompatibleDataset,
    UnknownDatasetIdentity,
    ChangedTelemetryRevision,
    UnknownTelemetryRevision,
    UnavailableHistory,
    UnknownTimezoneComparison,
    UnsupportedMethod,
    UnknownIdentityInventory,
    MissingActivity,
    ReclassifiedActivity,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceCheck {
    pub revision_id: Id,
    pub issues: Vec<SourceIssue>,
}
impl SourceCheck {
    pub fn references_match(&self) -> bool {
        self.issues.is_empty()
    }
}
/// Checks compatibility, not analytical validity or a cross-database snapshot.
pub fn check_source(revision: &EvidenceRevision, current: &SourceContext) -> SourceCheck {
    let mut issues = Vec::new();
    let source = &revision.evidence.source;
    match &current.dataset {
        SourceDataset::Missing => issues.push(SourceIssue::MissingDataset),
        SourceDataset::IncompatibleSchema => issues.push(SourceIssue::IncompatibleSourceSchema),
        SourceDataset::Present {
            dataset_id,
            telemetry_revision,
            available_bounds,
        } => {
            match (&source.dataset_id, dataset_id) {
                (Some(a), Some(b)) if a != b => issues.push(SourceIssue::IncompatibleDataset),
                (Some(_), Some(_)) => {}
                _ => issues.push(SourceIssue::UnknownDatasetIdentity),
            }
            match (&source.telemetry_revision, telemetry_revision) {
                (Some(a), Some(b)) if a != b => issues.push(SourceIssue::ChangedTelemetryRevision),
                (Some(_), Some(_)) => {}
                _ => issues.push(SourceIssue::UnknownTelemetryRevision),
            }
            if let Some(bounds) = available_bounds {
                let original = &revision.evidence.original_bounds;
                if bounds.validate().is_err()
                    || bounds.from > original.from
                    || bounds.through < original.through
                {
                    issues.push(SourceIssue::UnavailableHistory);
                }
                if bounds.timezone.is_none()
                    || original.timezone.is_none()
                    || bounds.timezone != original.timezone
                {
                    issues.push(SourceIssue::UnknownTimezoneComparison);
                }
            } else {
                issues.push(SourceIssue::UnavailableHistory);
            }
        }
    }
    if !current
        .supported_methods
        .contains(&revision.evidence.method)
    {
        issues.push(SourceIssue::UnsupportedMethod);
    }
    if let Some(identities) = &current.identities {
        for subject in &revision.evidence.activity_references {
            let issue = match identities.get(&subject.activity) {
                Some(IdentityResolution::Present) => None,
                Some(IdentityResolution::Reclassified { .. }) => {
                    Some(SourceIssue::ReclassifiedActivity)
                }
                _ => Some(SourceIssue::MissingActivity),
            };
            if let Some(issue) = issue
                && !issues.contains(&issue)
            {
                issues.push(issue);
            }
        }
    } else {
        issues.push(SourceIssue::UnknownIdentityInventory);
    }
    SourceCheck {
        revision_id: revision.id.clone(),
        issues,
    }
}
