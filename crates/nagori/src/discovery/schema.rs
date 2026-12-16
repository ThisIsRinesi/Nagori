use super::RepositoryError;
use anyhow::{Result, ensure};
use rusqlite::{Connection, TransactionBehavior};
pub const SCHEMA_VERSION: i64 = 1;
pub const APPLICATION_ID: i64 = 0x4e474453; // NGDS, deliberately different from telemetry.
pub(super) const V1: &str = r#"
CREATE TABLE discovery_schema_migrations(version INTEGER PRIMARY KEY,applied_at INTEGER NOT NULL);
CREATE TABLE discoveries(
 id TEXT PRIMARY KEY CHECK(length(id)=32 AND id NOT GLOB '*[^0-9a-f]*'),analytical_family TEXT NOT NULL,semantic_signature TEXT NOT NULL,
 subjects_json TEXT NOT NULL CHECK(json_valid(subjects_json) AND json_type(subjects_json)='array'),
 state TEXT NOT NULL CHECK(state IN ('tentative','established','unsupported','superseded')),
 current_revision TEXT,version INTEGER NOT NULL DEFAULT 0 CHECK(version>=0 AND typeof(version)='integer'),created_at INTEGER NOT NULL,
 UNIQUE(analytical_family,semantic_signature),
 CHECK((version=0 AND current_revision IS NULL AND state='tentative') OR (version>0 AND current_revision IS NOT NULL)),
 FOREIGN KEY(id,current_revision,version,state) REFERENCES evidence_revisions(discovery_id,id,sequence,state) DEFERRABLE INITIALLY DEFERRED
);
CREATE TABLE evidence_revisions(
 id TEXT PRIMARY KEY CHECK(length(id)=32 AND id NOT GLOB '*[^0-9a-f]*'),discovery_id TEXT NOT NULL REFERENCES discoveries(id),
 sequence INTEGER NOT NULL CHECK(sequence>0 AND typeof(sequence)='integer'),state TEXT NOT NULL CHECK(state IN ('tentative','established','unsupported','superseded')),
 evidence_json TEXT NOT NULL CHECK(json_valid(evidence_json) AND json_type(evidence_json)='object'),created_at INTEGER NOT NULL,
 UNIQUE(discovery_id,sequence),UNIQUE(discovery_id,id),UNIQUE(discovery_id,id,sequence,state)
);
CREATE TABLE discovery_subjects(
 discovery_id TEXT NOT NULL REFERENCES discoveries(id),position INTEGER NOT NULL CHECK(position>=0),
 kind TEXT NOT NULL CHECK(kind IN ('app','domain','activity')),activity_key TEXT NOT NULL,
 role TEXT NOT NULL CHECK(role IN ('subject','from','to','foreground','playback','related')),
 PRIMARY KEY(discovery_id,position),UNIQUE(discovery_id,kind,activity_key,role)
);
CREATE INDEX subjects_activity ON discovery_subjects(kind,activity_key,role);
CREATE TABLE discovery_user_state(
 discovery_id TEXT PRIMARY KEY REFERENCES discoveries(id),seen_revision TEXT,
 hidden INTEGER NOT NULL DEFAULT 0 CHECK(hidden IN (0,1)),dismissed INTEGER NOT NULL DEFAULT 0 CHECK(dismissed IN (0,1)),
 version INTEGER NOT NULL DEFAULT 0 CHECK(version>=0 AND typeof(version)='integer'),
 FOREIGN KEY(discovery_id,seen_revision) REFERENCES evidence_revisions(discovery_id,id)
);
CREATE TABLE chapters(
 id TEXT PRIMARY KEY CHECK(length(id)=32 AND id NOT GLOB '*[^0-9a-f]*'),origin TEXT NOT NULL CHECK(origin IN ('user','suggested')),
 user_title TEXT,user_description TEXT,generated_title TEXT,
 original_bounds TEXT CHECK(original_bounds IS NULL OR (json_valid(original_bounds) AND json_type(original_bounds)='object')),
 latest_bounds TEXT CHECK(latest_bounds IS NULL OR (json_valid(latest_bounds) AND json_type(latest_bounds)='object')),
 user_bounds TEXT CHECK(user_bounds IS NULL OR (json_valid(user_bounds) AND json_type(user_bounds)='object')),
 archived INTEGER NOT NULL DEFAULT 0 CHECK(archived IN (0,1)),dismissed INTEGER NOT NULL DEFAULT 0 CHECK(dismissed IN (0,1)),
 origin_discovery TEXT REFERENCES discoveries(id),original_revision TEXT,latest_revision TEXT,
 version INTEGER NOT NULL CHECK(version>0 AND typeof(version)='integer'),created_at INTEGER NOT NULL,
 CHECK((origin='user' AND user_title IS NOT NULL AND user_bounds IS NOT NULL AND original_bounds IS NULL AND latest_bounds IS NULL AND origin_discovery IS NULL AND original_revision IS NULL AND latest_revision IS NULL)
 OR (origin='suggested' AND generated_title IS NOT NULL AND original_bounds IS NOT NULL AND latest_bounds IS NOT NULL AND origin_discovery IS NOT NULL AND original_revision IS NOT NULL AND latest_revision IS NOT NULL)),
 FOREIGN KEY(origin_discovery,original_revision) REFERENCES evidence_revisions(discovery_id,id),
 FOREIGN KEY(origin_discovery,latest_revision) REFERENCES evidence_revisions(discovery_id,id)
);
CREATE INDEX chapters_status ON chapters(archived,dismissed,id);
CREATE TABLE chapter_discoveries(
 chapter_id TEXT NOT NULL REFERENCES chapters(id),discovery_id TEXT NOT NULL REFERENCES discoveries(id),revision_id TEXT,
 role TEXT NOT NULL CHECK(role IN ('supporting','nested')),
 PRIMARY KEY(chapter_id,discovery_id,role),FOREIGN KEY(discovery_id,revision_id) REFERENCES evidence_revisions(discovery_id,id)
);
CREATE INDEX chapter_discoveries_reverse ON chapter_discoveries(discovery_id,chapter_id);
CREATE TABLE write_requests(
 sequence INTEGER PRIMARY KEY AUTOINCREMENT,id TEXT NOT NULL UNIQUE CHECK(length(id)=32 AND id NOT GLOB '*[^0-9a-f]*'),operation_json TEXT NOT NULL CHECK(json_valid(operation_json)),
 receipt_json TEXT NOT NULL CHECK(json_valid(receipt_json)),created_at INTEGER NOT NULL
);
CREATE TRIGGER revisions_no_replace BEFORE INSERT ON evidence_revisions
 WHEN EXISTS(SELECT 1 FROM evidence_revisions WHERE id=NEW.id OR (discovery_id=NEW.discovery_id AND sequence=NEW.sequence))
 BEGIN SELECT RAISE(ABORT,'immutable evidence revision');END;
CREATE TRIGGER subjects_no_replace BEFORE INSERT ON discovery_subjects
 WHEN EXISTS(SELECT 1 FROM discovery_subjects WHERE discovery_id=NEW.discovery_id AND (position=NEW.position OR (kind=NEW.kind AND activity_key=NEW.activity_key AND role=NEW.role)))
 BEGIN SELECT RAISE(ABORT,'immutable discovery subjects');END;
CREATE TRIGGER discovery_no_replace BEFORE INSERT ON discoveries
 WHEN EXISTS(SELECT 1 FROM discoveries WHERE id=NEW.id OR (analytical_family=NEW.analytical_family AND semantic_signature=NEW.semantic_signature))
 BEGIN SELECT RAISE(ABORT,'immutable discovery identity');END;
CREATE TRIGGER chapter_no_replace BEFORE INSERT ON chapters WHEN EXISTS(SELECT 1 FROM chapters WHERE id=NEW.id)
 BEGIN SELECT RAISE(ABORT,'chapter identity already exists');END;
CREATE TRIGGER user_state_no_replace BEFORE INSERT ON discovery_user_state WHEN EXISTS(SELECT 1 FROM discovery_user_state WHERE discovery_id=NEW.discovery_id)
 BEGIN SELECT RAISE(ABORT,'user state already exists');END;
CREATE TRIGGER requests_no_replace BEFORE INSERT ON write_requests
 WHEN EXISTS(SELECT 1 FROM write_requests WHERE id=NEW.id OR sequence=NEW.sequence)
 BEGIN SELECT RAISE(ABORT,'immutable request');END;
CREATE TRIGGER revisions_no_update BEFORE UPDATE ON evidence_revisions BEGIN SELECT RAISE(ABORT,'immutable evidence revision');END;
CREATE TRIGGER revisions_no_delete BEFORE DELETE ON evidence_revisions BEGIN SELECT RAISE(ABORT,'immutable evidence revision');END;
CREATE TRIGGER subjects_no_update BEFORE UPDATE ON discovery_subjects BEGIN SELECT RAISE(ABORT,'immutable discovery subjects');END;
CREATE TRIGGER subjects_no_delete BEFORE DELETE ON discovery_subjects BEGIN SELECT RAISE(ABORT,'immutable discovery subjects');END;
CREATE TRIGGER discovery_identity_immutable BEFORE UPDATE ON discoveries
 WHEN NEW.id IS NOT OLD.id OR NEW.analytical_family IS NOT OLD.analytical_family OR NEW.semantic_signature IS NOT OLD.semantic_signature OR NEW.subjects_json IS NOT OLD.subjects_json OR NEW.created_at IS NOT OLD.created_at
 BEGIN SELECT RAISE(ABORT,'immutable discovery identity');END;
CREATE TRIGGER discovery_revision_forward BEFORE UPDATE ON discoveries
 WHEN NEW.version!=OLD.version+1 OR NEW.current_revision IS OLD.current_revision
 BEGIN SELECT RAISE(ABORT,'revision must advance');END;
CREATE TRIGGER chapter_origin_immutable BEFORE UPDATE ON chapters
 WHEN NEW.id IS NOT OLD.id OR NEW.origin IS NOT OLD.origin OR NEW.original_bounds IS NOT OLD.original_bounds OR NEW.origin_discovery IS NOT OLD.origin_discovery OR NEW.original_revision IS NOT OLD.original_revision OR NEW.created_at IS NOT OLD.created_at
 BEGIN SELECT RAISE(ABORT,'immutable chapter origin');END;
CREATE TRIGGER chapter_edit_version BEFORE UPDATE ON chapters WHEN NEW.version!=OLD.version+1
 BEGIN SELECT RAISE(ABORT,'chapter version must advance');END;
CREATE TRIGGER user_state_version BEFORE UPDATE ON discovery_user_state WHEN NEW.version!=OLD.version+1
 BEGIN SELECT RAISE(ABORT,'user state version must advance');END;
CREATE TRIGGER requests_no_update BEFORE UPDATE ON write_requests BEGIN SELECT RAISE(ABORT,'immutable request');END;
CREATE TRIGGER requests_no_delete BEFORE DELETE ON write_requests BEGIN SELECT RAISE(ABORT,'immutable request');END;
"#;

pub(super) fn migrate_initial(conn: &mut Connection, sql: &str) -> Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(sql)?;
    tx.pragma_update(None, "application_id", APPLICATION_ID)?;
    tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    tx.execute(
        "INSERT INTO discovery_schema_migrations VALUES(?1,?2)",
        (SCHEMA_VERSION, chrono::Utc::now().timestamp()),
    )?;
    tx.commit()?;
    Ok(())
}
pub(super) fn validate(conn: &Connection) -> Result<()> {
    let app: i64 = conn.pragma_query_value(None, "application_id", |r| r.get(0))?;
    ensure!(app == APPLICATION_ID, RepositoryError::ForeignStore);
    let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    ensure!(
        version == SCHEMA_VERSION,
        RepositoryError::IncompatibleSchema
    );
    let versions = conn
        .prepare("SELECT version FROM discovery_schema_migrations ORDER BY version")?
        .query_map([], |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    ensure!(
        versions == [SCHEMA_VERSION],
        RepositoryError::IncompatibleSchema
    );
    for sql in [
        "SELECT id,analytical_family,semantic_signature,subjects_json,state,current_revision,version,created_at FROM discoveries LIMIT 0",
        "SELECT id,discovery_id,sequence,state,evidence_json,created_at FROM evidence_revisions LIMIT 0",
        "SELECT discovery_id,seen_revision,hidden,dismissed,version FROM discovery_user_state LIMIT 0",
        "SELECT id,origin,user_title,user_description,generated_title,original_bounds,latest_bounds,user_bounds,archived,dismissed,origin_discovery,original_revision,latest_revision,version,created_at FROM chapters LIMIT 0",
        "SELECT chapter_id,discovery_id,revision_id,role FROM chapter_discoveries LIMIT 0",
        "SELECT sequence,id,operation_json,receipt_json,created_at FROM write_requests LIMIT 0",
        "SELECT discovery_id,position,kind,activity_key,role FROM discovery_subjects LIMIT 0",
    ] {
        conn.prepare(sql)?;
    }
    for trigger in [
        "revisions_no_replace",
        "subjects_no_replace",
        "discovery_no_replace",
        "chapter_no_replace",
        "user_state_no_replace",
        "requests_no_replace",
        "revisions_no_update",
        "revisions_no_delete",
        "subjects_no_update",
        "subjects_no_delete",
        "discovery_identity_immutable",
        "discovery_revision_forward",
        "chapter_origin_immutable",
        "chapter_edit_version",
        "user_state_version",
        "requests_no_update",
        "requests_no_delete",
    ] {
        let found: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='trigger' AND name=?1)",
            [trigger],
            |r| r.get(0),
        )?;
        ensure!(found, RepositoryError::IncompatibleSchema);
    }
    Ok(())
}
