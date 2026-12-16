//! Short-lived explicit repository commands. Only Evaluate reads explicit telemetry/configuration.
use crate::discovery::*;
use anyhow::{Result, ensure};
use clap::{Args, Subcommand};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::Read,
    path::PathBuf,
};

pub const CONTRACT_VERSION: u32 = 1;
pub const MAX_OUTPUT_BYTES: usize = 1_048_576;

#[derive(Debug, Args)]
pub struct Command {
    /// Explicit discovery store. No production default and no implicit initialization.
    #[arg(long)]
    pub store: PathBuf,
    #[command(subcommand)]
    pub action: Action,
}
#[derive(Debug, Subcommand)]
pub enum Action {
    /// Import trusted local historical evaluations without replacing existing conclusions.
    ImportHistory {
        #[arg(long)]
        from_store: PathBuf,
        #[arg(long)]
        activity_database: PathBuf,
        #[arg(long)]
        activity_config: PathBuf,
        #[arg(long)]
        source_label: String,
    },
    /// Exclusively create a new private discovery store; refuses existing files.
    Init,
    /// Read ownership/schema status without migration.
    Status,
    Chapter {
        #[command(subcommand)]
        action: ChapterCommand,
    },
    /// Explicitly evaluate bounded deterministic discovery families; never initializes storage.
    Evaluate {
        #[arg(long)]
        activity_database: PathBuf,
        #[arg(long)]
        activity_config: PathBuf,
        #[arg(long)]
        through: String,
        /// Caller-asserted namespace, not an authoritative dataset identity.
        #[arg(long)]
        source_label: String,
        /// Pin bounded historical content before trusting cross-run comparisons.
        #[arg(long)]
        enroll_source: bool,
    },
    /// One short-lived, stdin-cancelable maintenance job; never enrolls or creates stores.
    Maintain {
        #[arg(long)]
        activity_database: PathBuf,
        #[arg(long)]
        activity_config: PathBuf,
        #[arg(long)]
        through: String,
        #[arg(long)]
        source_label: String,
        #[arg(long)]
        force: bool,
    },
    /// Cached checkpoint and advisory owner state, without activity access.
    AnalysisStatus,
    /// Cached Digital Seasons review; never evaluates telemetry or creates storage.
    Seasons,
    /// Explicitly queue one coalesced request for the next safe idle session.
    RequestAnalysis {
        /// Start promptly without idle/playback waiting; gaming/load limits remain.
        #[arg(long)]
        now: bool,
    },
    /// Bounded library, including hidden/dismissed observations for recovery.
    Browse {
        #[arg(long,default_value_t=0,value_parser=clap::value_parser!(u16).range(0..=100))]
        offset: u16,
        #[arg(long,default_value_t=20,value_parser=clap::value_parser!(u16).range(1..=20))]
        limit: u16,
    },
    /// Read bounded persisted observations overlapping the displayed period.
    Findings {
        #[command(flatten)]
        bounds: Bounds,
    },
    /// Read an immutable evidence revision, including provenance and limitations.
    Evidence {
        #[arg(long)]
        revision: String,
    },
    /// Bounded immutable revision summaries; no telemetry access.
    History {
        #[arg(long)]
        id: String,
        #[arg(long, default_value_t = 0)]
        after_sequence: i64,
        #[arg(long,default_value_t=20,value_parser=clap::value_parser!(u16).range(1..=20))]
        limit: u16,
    },
    /// Explicit user action; retries use the same request ID and expected version.
    UserState {
        #[command(flatten)]
        edit: Edit,
        #[arg(long, action=clap::ArgAction::Set)]
        hidden: bool,
        #[arg(long, action=clap::ArgAction::Set)]
        dismissed: bool,
        #[arg(long)]
        seen_revision: Option<String>,
    },
    /// Compare a retained revision to an explicit, caller-asserted source inventory.
    SourceCheck {
        #[arg(long)]
        revision: String,
        #[arg(long)]
        inventory: PathBuf,
    },
}
#[derive(Debug, Args)]
#[group(id = "DateBoundsArgs")]
pub struct Bounds {
    #[arg(long)]
    pub from: String,
    #[arg(long)]
    pub through: String,
    #[arg(long)]
    pub timezone: Option<String>,
}
impl Bounds {
    fn validated(&self) -> Result<DateBounds> {
        let bounds = DateBounds {
            from: self.from.clone(),
            through: self.through.clone(),
            timezone: self.timezone.clone(),
        };
        bounds.validate()?;
        Ok(bounds)
    }
}
#[derive(Debug, Args)]
pub struct Edit {
    #[arg(long)]
    pub id: String,
    #[arg(long)]
    pub request_id: String,
    #[arg(long)]
    pub expected_version: i64,
}
#[derive(Debug, Subcommand)]
pub enum ChapterCommand {
    Accept {
        #[arg(long)]
        id: String,
        #[arg(long)]
        request_id: String,
        #[arg(long)]
        discovery: String,
        #[arg(long)]
        revision: String,
    },
    Decline {
        #[arg(long)]
        id: String,
        #[arg(long)]
        request_id: String,
        #[arg(long)]
        discovery: String,
        #[arg(long)]
        revision: String,
    },
    UpdateEvidence {
        #[command(flatten)]
        edit: Edit,
        #[arg(long)]
        revision: String,
    },
    Describe {
        #[command(flatten)]
        edit: Edit,
        #[arg(long)]
        description: String,
    },
    Create {
        /// Caller-generated 128-bit opaque ID: 32 lowercase hex characters.
        #[arg(long)]
        id: String,
        #[arg(long)]
        request_id: String,
        #[arg(long)]
        title: String,
        #[arg(long)]
        description: Option<String>,
        #[command(flatten)]
        bounds: Bounds,
    },
    List {
        #[arg(long)]
        after: Option<String>,
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u16).range(1..=100))]
        limit: u16,
    },
    Get {
        #[arg(long)]
        id: String,
    },
    Rename {
        #[command(flatten)]
        edit: Edit,
        #[arg(long)]
        title: String,
    },
    Bounds {
        #[command(flatten)]
        edit: Edit,
        #[command(flatten)]
        bounds: Bounds,
    },
    Archive {
        #[command(flatten)]
        edit: Edit,
    },
    Restore {
        #[command(flatten)]
        edit: Edit,
    },
}
#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Response {
    Ok { schema_version: u32, data: Value },
    Error { schema_version: u32, error: Failure },
}
#[derive(Debug, Serialize)]
pub struct Failure {
    pub code: &'static str,
    pub message: &'static str,
    pub retryable: bool,
    /// A failed response must not be interpreted as proof of rollback after I/O failure.
    pub commit_state: &'static str,
}
fn ok(data: Value) -> Response {
    Response::Ok {
        schema_version: CONTRACT_VERSION,
        data,
    }
}
fn id(value: &str) -> Result<Id> {
    Id::try_from(value.to_owned()).map_err(anyhow::Error::msg)
}
fn failure(error: &anyhow::Error) -> Failure {
    if error.is::<crate::analysis_control::Cancelled>() {
        return Failure {
            code: "cancelled",
            message: "Analysis stopped; read its checkpoint before retrying.",
            retryable: false,
            commit_state: "check_checkpoint",
        };
    }
    if let Some(source) = error.downcast_ref::<crate::curious::ContinuityError>() {
        use crate::curious::ContinuityError::*;
        let (code, message) = match source {
            InputRowBudget => (
                "source_input_row_limit",
                "The bounded source window exceeds 131072 input records. No evaluation writes started.",
            ),
            InputByteBudget => (
                "source_input_byte_limit",
                "The bounded source witness exceeds 16 MiB of input. No evaluation writes started.",
            ),
            RangeRegression => (
                "analysis_range_regression",
                "An older evaluation cannot replace a newer conclusion. Read historical evidence instead.",
            ),
            NamespaceMismatch => (
                "source_namespace_conflict",
                "This repository is already bound to a different source namespace. Writes were blocked.",
            ),
            EnrollmentRequired => (
                "source_enrollment_required",
                "Explicit source enrollment is required before comparing evaluations.",
            ),
            AnchorMismatch => (
                "source_anchor_mismatch",
                "Historical source evidence is missing or different. Writes were blocked; review the source.",
            ),
            EvidenceChanged => (
                "source_evidence_changed",
                "The previous evidence window changed. Writes were blocked for explicit reconciliation.",
            ),
            InterpretationChanged => (
                "source_interpretation_changed",
                "Timezone or identity interpretation changed. Review before continuing.",
            ),
        };
        return Failure {
            code,
            message,
            retryable: false,
            commit_state: "not_started",
        };
    }
    let (code, message, retryable) = match error.downcast_ref::<RepositoryError>() {
        Some(RepositoryError::Conflict) => (
            "conflict",
            "Expected version does not match; reload before editing.",
            false,
        ),
        Some(RepositoryError::IdempotencyConflict) => (
            "idempotency_conflict",
            "Request ID already belongs to a different operation.",
            false,
        ),
        Some(RepositoryError::RecoveryRequired) => (
            "recovery_required",
            "WAL sidecars are missing; explicit repository recovery is required.",
            false,
        ),
        Some(RepositoryError::NotFound) => ("not_found", "Requested entity was not found.", false),
        Some(RepositoryError::ForeignStore) => {
            ("foreign_store", "Not a recognized discovery store.", false)
        }
        Some(RepositoryError::IncompatibleSchema) => (
            "incompatible_schema",
            "Discovery schema is unsupported.",
            false,
        ),
        _ => match error.downcast_ref::<rusqlite::Error>() {
            Some(rusqlite::Error::SqliteFailure(e, _)) => match e.code {
                rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked => {
                    ("busy", "Store is busy; retry the identical request.", true)
                }
                rusqlite::ErrorCode::CannotOpen => {
                    ("cannot_open", "Cannot open the selected store.", false)
                }
                rusqlite::ErrorCode::ReadOnly | rusqlite::ErrorCode::PermissionDenied => {
                    ("permission_denied", "Store is not writable.", false)
                }
                rusqlite::ErrorCode::ConstraintViolation => (
                    "constraint",
                    "Operation violates repository constraints.",
                    false,
                ),
                _ => (
                    "storage_error",
                    "Store operation failed; inspect status before retrying.",
                    false,
                ),
            },
            _ if error.downcast_ref::<std::io::Error>().is_some() => {
                ("io_error", "Cannot access the selected file.", false)
            }
            _ => (
                "invalid_input_or_store",
                "Input or stored data failed validation.",
                false,
            ),
        },
    };
    Failure {
        code,
        message,
        retryable,
        commit_state: "unknown_if_mutation_retry_same_request",
    }
}
/// Operational errors are safe structured output. Clap syntax errors use its usual exit 2.
pub fn execute(command: &Command) -> Response {
    match run(command) {
        Ok(data) => {
            let response = ok(data);
            if serde_json::to_vec_pretty(&response).is_ok_and(|v| v.len() < MAX_OUTPUT_BYTES) {
                response
            } else {
                Response::Error {
                    schema_version: CONTRACT_VERSION,
                    error: Failure {
                        code: "output_limit",
                        message: "Response exceeds the bounded contract.",
                        retryable: false,
                        commit_state: "read_only",
                    },
                }
            }
        }
        Err(error) => Response::Error {
            schema_version: CONTRACT_VERSION,
            error: failure(&error),
        },
    }
}
fn apply(command: &Command, request_id: &str, operation: Operation) -> Result<Value> {
    let request = WriteRequest {
        id: id(request_id)?,
        operation,
    };
    // Full input validation still belongs to the repository, inside its transaction.
    Ok(json!({"receipt": Writer::open_existing(&command.store)?.apply(&request)?}))
}
fn edit(command: &Command, input: &Edit, edit: ChapterEdit) -> Result<Value> {
    ensure!(input.expected_version > 0, "invalid expected version");
    apply(
        command,
        &input.request_id,
        Operation::EditChapter {
            id: id(&input.id)?,
            expected_version: input.expected_version,
            edit,
        },
    )
}
fn run(command: &Command) -> Result<Value> {
    match &command.action {
        Action::ImportHistory {
            from_store,
            activity_database,
            activity_config,
            source_label,
        } => Ok(
            json!({"import": crate::curious::backfill::import_history(&command.store, from_store, activity_database, activity_config, source_label)?}),
        ),
        Action::Evaluate {
            activity_database,
            activity_config,
            through,
            source_label,
            enroll_source,
        } => Ok(
            json!({"evaluation":crate::curious::evaluate(&command.store,activity_database,activity_config,through,source_label,*enroll_source)?}),
        ),
        Action::Maintain {
            activity_database,
            activity_config,
            through,
            source_label,
            force,
        } => Ok(
            json!({"maintenance":crate::discovery_lifecycle::maintain(&command.store,activity_database,activity_config,through,source_label,*force,crate::discovery_lifecycle::stdin_cancellation())?}),
        ),
        Action::AnalysisStatus => crate::discovery_lifecycle::status(&command.store),
        Action::RequestAnalysis { now } => {
            if *now {
                crate::discovery_lifecycle::request_now(&command.store)
            } else {
                crate::discovery_lifecycle::request(&command.store)
            }
        }
        Action::Browse { offset, limit } => crate::living::browse(
            &Reader::open(&command.store)?,
            usize::from(*offset),
            usize::from(*limit),
        ),
        Action::Findings { bounds } => {
            crate::living::findings(&Reader::open(&command.store)?, &bounds.validated()?)
        }
        Action::Evidence { revision } => Ok(
            json!({"revision":Reader::open(&command.store)?.revision(&id(revision)?)?.ok_or(RepositoryError::NotFound)?}),
        ),
        Action::History {
            id: entity,
            after_sequence,
            limit,
        } => {
            let reader = Reader::open(&command.store)?;
            reader.snapshot(|reader| {
                let records=reader.revisions(&id(entity)?,*after_sequence,usize::from(*limit))?;
                let summaries:Vec<_>=records.iter().map(|r|json!({"id":r.id,"sequence":r.sequence,"state":r.state,"conclusion":r.evidence.conclusion,"created_at_ts":r.created_at_ts,"method":r.evidence.method,"reason":r.evidence.reason,"update_kind":r.evidence.parameters.get("attention"),"bounds":r.evidence.original_bounds})).collect();
                Ok(json!({"revisions":summaries,"next_after_sequence":records.last().map(|r|r.sequence),"limit":limit}))
            })
        }
        Action::UserState {
            edit,
            hidden,
            dismissed,
            seen_revision,
        } => apply(
            command,
            &edit.request_id,
            Operation::SetDiscoveryUserState {
                discovery_id: id(&edit.id)?,
                expected_version: edit.expected_version,
                seen_revision: seen_revision.as_deref().map(id).transpose()?,
                hidden: *hidden,
                dismissed: *dismissed,
            },
        ),
        Action::Init => {
            drop(Writer::create(&command.store)?);
            Ok(json!({"repository_schema_version": SCHEMA_VERSION, "created": true}))
        }
        Action::Status => {
            let _reader = Reader::open(&command.store)?;
            Ok(
                json!({"repository_schema_version": SCHEMA_VERSION, "ownership": "nagori_discovery", "source_identity": "not_bound", "migrations_run": false, "busy_timeout_ms": 250}),
            )
        }
        Action::Seasons => Reader::open(&command.store)?.snapshot(crate::seasons::review),
        Action::Chapter { action } => match action {
            ChapterCommand::UpdateEvidence {
                edit: input,
                revision,
            } => Ok(
                json!({"receipt":crate::seasons::update(&mut Writer::open_existing(&command.store)?,id(&input.request_id)?,id(&input.id)?,input.expected_version,id(revision)?)?}),
            ),
            ChapterCommand::Decline {
                id: chapter,
                request_id,
                discovery,
                revision,
            } => Ok(
                json!({"receipt":crate::seasons::decide(&mut Writer::open_existing(&command.store)?,id(request_id)?,id(chapter)?,&id(discovery)?,&id(revision)?,true)?}),
            ),
            ChapterCommand::Accept {
                id: chapter,
                request_id,
                discovery,
                revision,
            } => Ok(
                json!({"receipt":crate::seasons::accept(&mut Writer::open_existing(&command.store)?,id(request_id)?,id(chapter)?,&id(discovery)?,&id(revision)?)?}),
            ),
            ChapterCommand::Describe {
                edit: input,
                description,
            } => edit(
                command,
                input,
                ChapterEdit::Describe {
                    description: if description.is_empty() {
                        None
                    } else {
                        Some(description.clone())
                    },
                },
            ),
            ChapterCommand::Create {
                id: entity,
                request_id,
                title,
                description,
                bounds,
            } => apply(
                command,
                request_id,
                Operation::CreateUserChapter {
                    id: id(entity)?,
                    title: title.clone(),
                    description: description.clone(),
                    bounds: bounds.validated()?,
                },
            ),
            ChapterCommand::Get { id: entity } => {
                let chapter = Reader::open(&command.store)?
                    .chapter(&id(entity)?)?
                    .ok_or(RepositoryError::NotFound)?;
                Ok(json!({"chapter": chapter}))
            }
            ChapterCommand::List { after, limit } => {
                let after = after.as_deref().map(id).transpose()?;
                let reader = Reader::open(&command.store)?;
                reader.snapshot(|reader| {
                    let mut chapters = reader.chapters(after.as_ref(), usize::from(*limit))?;
                    // A bounded prefix preserves cursor progress, including large authored titles.
                    loop {
                        let cursor = chapters.last().map(|c| c.id.clone());
                        let data = json!({"chapters": chapters, "next_after": cursor, "limit": limit, "pagination": "continue_until_empty"});
                        if serde_json::to_vec_pretty(&ok(data.clone()))?.len() < MAX_OUTPUT_BYTES { return Ok(data); }
                        ensure!(chapters.len() > 1, "stored chapter exceeds output bound");
                        chapters.pop();
                    }
                })
            }
            ChapterCommand::Rename { edit: input, title } => edit(
                command,
                input,
                ChapterEdit::Rename {
                    title: title.clone(),
                },
            ),
            ChapterCommand::Bounds {
                edit: input,
                bounds,
            } => edit(
                command,
                input,
                ChapterEdit::SetBounds {
                    bounds: bounds.validated()?,
                },
            ),
            ChapterCommand::Archive { edit: input } => {
                edit(command, input, ChapterEdit::SetArchived { archived: true })
            }
            ChapterCommand::Restore { edit: input } => edit(
                command,
                input,
                ChapterEdit::SetStatus {
                    archived: false,
                    dismissed: false,
                },
            ),
        },
        Action::SourceCheck {
            revision,
            inventory,
        } => {
            let revision = Reader::open(&command.store)?
                .revision(&id(revision)?)?
                .ok_or(RepositoryError::NotFound)?;
            let mut bytes = Vec::new();
            ensure!(
                std::fs::metadata(inventory)?.is_file(),
                "inventory must be a regular file"
            );
            File::open(inventory)?
                .take((MAX_REQUEST_BYTES + 1) as u64)
                .read_to_end(&mut bytes)?;
            ensure!(bytes.len() <= MAX_REQUEST_BYTES, "inventory too large");
            let inventory: Inventory = serde_json::from_slice(&bytes)?;
            let context = inventory.context()?;
            Ok(
                json!({"check": check_source(&revision, &context), "authority": "caller_asserted_inventory", "limitations": ["No activity dataset identity is established by this command.", "Coverage and capability maps are retained evidence, not compared by this compatibility check.", "No evidence, chapter, or activity record is rewritten."]}),
            )
        }
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Inventory {
    schema_version: u32,
    dataset: SourceDataset,
    supported_methods: BTreeSet<Method>,
    identities: Option<Vec<IdentityEntry>>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IdentityEntry {
    activity: ActivityRef,
    resolution: IdentityResolution,
}
impl Inventory {
    fn context(self) -> Result<SourceContext> {
        ensure!(self.schema_version == 1, "unsupported inventory version");
        if let SourceDataset::Present {
            dataset_id,
            telemetry_revision,
            available_bounds,
        } = &self.dataset
        {
            for value in [dataset_id, telemetry_revision].into_iter().flatten() {
                ensure!(
                    !value.is_empty() && value.len() <= 4096,
                    "invalid provenance"
                );
            }
            if let Some(bounds) = available_bounds {
                bounds.validate()?;
            }
        }
        for method in &self.supported_methods {
            ensure!(
                !method.name.is_empty()
                    && method.name.len() <= 256
                    && method.version > 0
                    && method.parameters_version > 0,
                "invalid method"
            );
        }
        let identities = self
            .identities
            .map(|entries| -> Result<_> {
                ensure!(entries.len() <= 4096, "too many identities");
                let mut map = BTreeMap::new();
                for entry in entries {
                    ensure!(
                        map.insert(entry.activity, entry.resolution).is_none(),
                        "duplicate identity"
                    );
                }
                Ok(map)
            })
            .transpose()?;
        ensure!(self.supported_methods.len() <= 128, "too many methods");
        Ok(SourceContext {
            dataset: self.dataset,
            supported_methods: self.supported_methods,
            identities,
        })
    }
}

#[cfg(test)]
mod source_budget_tests {
    use super::*;
    #[test]
    fn source_budgets_have_explicit_nonmutating_errors() {
        for (kind, code) in [
            (
                crate::curious::ContinuityError::InputRowBudget,
                "source_input_row_limit",
            ),
            (
                crate::curious::ContinuityError::InputByteBudget,
                "source_input_byte_limit",
            ),
        ] {
            let value = failure(&anyhow::Error::new(kind));
            assert_eq!(value.code, code);
            assert_eq!(value.commit_state, "not_started");
            assert!(!value.retryable);
        }
    }
}
