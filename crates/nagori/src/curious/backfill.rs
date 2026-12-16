//! Explicit import of trusted, locally evaluated historical discoveries.
//! Never moves the live continuity cursor, checkpoint, or existing conclusions backward.
use super::*;

const WITNESS_FAMILY: &str = HISTORY_WITNESS_FAMILY;

#[derive(Debug, Serialize)]
pub struct Imported {
    pub created: usize,
    pub existing_preserved: usize,
    pub revisions: usize,
}

/// Import at most 32 discoveries / 128 revisions / 16 distinct evidence windows.
/// Input is a trusted local analysis store, not an interchange format for arbitrary evidence.
pub fn import_history(
    destination: &Path,
    input: &Path,
    database: &Path,
    config_path: &Path,
    source: &str,
) -> Result<Imported> {
    crate::living::validate_source(source)?;
    ensure!(
        destination.canonicalize()? != input.canonicalize()?,
        "same discovery store"
    );
    let target = Reader::open(destination)?;
    let current = target
        .find_discovery(SOURCE_WITNESS_FAMILY, source)?
        .ok_or(ContinuityError::EnrollmentRequired)?;
    let current_revision = target
        .revision(
            current
                .current_revision
                .as_ref()
                .ok_or(RepositoryError::NotFound)?,
        )?
        .ok_or(RepositoryError::NotFound)?;
    let input = Reader::open(input)?;
    let (discoveries, witnesses) = input.snapshot(|reader| {
        let all = reader.discoveries(None, 100)?;
        ensure!(all.len() < 100, "input discovery budget exceeded");
        let mut discoveries = Vec::new();
        let mut witnesses = BTreeMap::new();
        let mut total = 0;
        let mut bytes = 0;
        for d in all.into_iter().filter(|d| {
            d.analytical_family == crate::living::FAMILY
                || FAMILIES.contains(&d.analytical_family.as_str())
        }) {
            ensure!(
                d.semantic_signature.starts_with(&format!("{source}|")),
                ContinuityError::NamespaceMismatch
            );
            let revisions = reader.revisions(&d.id, 0, 33)?;
            ensure!(
                !revisions.is_empty() && revisions.len() <= 32,
                "revision budget exceeded"
            );
            ensure!(
                revisions.last().map(|r| &r.id) == d.current_revision.as_ref(),
                "incomplete revision history"
            );
            for revision in &revisions {
                ensure!(
                    revision.evidence.method.parameters_version == 1
                        && revision.evidence.method.version <= METHOD
                        && revision.evidence.method.name == d.analytical_family,
                    "unsupported analytical method"
                );
                let id: Id = serde_json::from_value(
                    revision
                        .evidence
                        .source
                        .coverage
                        .get("source_witness_revision")
                        .cloned()
                        .ok_or(ContinuityError::EnrollmentRequired)?,
                )?;
                let witness = reader.revision(&id)?.ok_or(RepositoryError::NotFound)?;
                validate_interpretation(&witness, &current_revision)?;
                witnesses.insert(id, witness);
            }
            total += revisions.len();
            bytes += serde_json::to_vec(&revisions)?.len();
            ensure!(
                bytes <= 8_388_608,
                "historical evidence byte budget exceeded"
            );
            discoveries.push((d, revisions));
            ensure!(
                discoveries.len() <= 32 && total <= 128 && witnesses.len() <= 16,
                "historical import budget exceeded"
            );
        }
        Ok((discoveries, witnesses))
    })?;
    let config = Config::load(Some(config_path))?;
    let storage = Storage::open_read_only(Some(database), &config)?;
    storage.read_snapshot(|| {
        let domains = config.privacy.browser_domains;
        ensure!(
            current_revision.evidence.parameters["domain_policy"] == json!(domains),
            ContinuityError::InterpretationChanged
        );
        ensure!(
            current_revision.evidence.parameters["identity_method"]
                == json!("nagori-canonical-app-class+steam-resolver+configured-labels"),
            "unsupported identity policy"
        );
        validate_interpretation(&current_revision, &current_revision)?;
        verify_witness(&storage, &current_revision)?;
        for witness in witnesses.values() {
            verify_witness(&storage, witness)?;
        }
        Ok(())
    })?;
    drop(storage);
    drop(target);
    drop(input);
    let mut writer = Writer::open_existing(destination)?;
    writer.atomic(|writer| {
        let now = writer.read().discovery(&current.id)?.ok_or(RepositoryError::NotFound)?;
        ensure!(now.current_revision == current.current_revision, RepositoryError::Conflict);
        let mut result = Imported { created: 0, existing_preserved: 0, revisions: 0 };
        let mut remap = BTreeMap::<Id, Id>::new();
        let mut prepared = Vec::new();
        for (d, revisions) in discoveries {
            if let Some(existing) = writer.read().find_discovery(&d.analytical_family, &d.semantic_signature)? {
                ensure!(existing.subjects == d.subjects, "semantic identity subjects differ");
                result.existing_preserved += 1;
                continue;
            }
            for revision in &revisions { remap.insert(revision.id.clone(), Id::generate()?); }
            prepared.push((d, revisions));
        }
        ensure!(writer.read().discoveries(None,100)?.len() + prepared.len() + witnesses.len() < 92, "discovery store budget exceeded");
        let needed: BTreeSet<Id> = prepared.iter().flat_map(|(_,rs)|rs.iter()).map(|r|serde_json::from_value(r.evidence.source.coverage["source_witness_revision"].clone())).collect::<std::result::Result<_,_>>()?;
        for old_id in needed {
            let witness = &witnesses[&old_id];
            let id = Id::generate()?;
            let revision_id = Id::generate()?;
            write(writer, Operation::CreateDiscovery { discovery: NewDiscovery {
                id: id.clone(), analytical_family: WITNESS_FAMILY.into(), semantic_signature: format!("{source}|{}", old_id.as_str()), subjects: witness.evidence.activity_references.clone(),
            }})?;
            write(writer, Operation::AppendRevision { discovery_id: id, expected_current: None, revision_id: revision_id.clone(), state: DiscoveryState::Established, evidence: Box::new(witness.evidence.clone()) })?;
            remap.insert(old_id, revision_id);
        }
        for (d, revisions) in prepared {
            let id = Id::generate()?;
            write(writer, Operation::CreateDiscovery { discovery: NewDiscovery { id: id.clone(), analytical_family: d.analytical_family, semantic_signature: d.semantic_signature, subjects: d.subjects }})?;
            let mut previous = None;
            for r in revisions {
                let mut evidence = r.evidence;
                let witness: Id = serde_json::from_value(evidence.source.coverage["source_witness_revision"].clone())?;
                let mut encoded = serde_json::to_value(&evidence)?;
                remap_references(&mut encoded, &remap)?;
                evidence = serde_json::from_value(encoded)?;
                if let Some(citation) = &mut evidence.change_reference {
                    for (old,new) in &remap { *citation = citation.replace(old.as_str(), new.as_str()); }
                }
                evidence.source.coverage.insert("historical_import".into(), json!({"original_discovery":d.id,"original_revision":r.id,"original_witness":witness,"original_created_at_ts":r.created_at_ts,"mode":"new_identities_only"}));
                let revision_id = remap[&r.id].clone();
                writer.apply_historical_revision(&WriteRequest { id: Id::generate()?, operation: Operation::AppendRevision { discovery_id: id.clone(), expected_current: previous, revision_id: revision_id.clone(), state: r.state, evidence: Box::new(evidence) } }, &current_revision.id)?;
                previous = Some(revision_id);
                result.revisions += 1;
            }
            result.created += 1;
        }
        crate::analysis_control::checkpoint()?;
        Ok(result)
    })
}

fn validate_interpretation(witness: &EvidenceRevision, current: &EvidenceRevision) -> Result<()> {
    ensure!(
        witness.evidence.method.name == SOURCE_WITNESS_FAMILY
            && matches!(witness.evidence.method.version, 1 | 2),
        "unsupported source witness"
    );
    for field in [
        "identity_method",
        "identity_method_version",
        "timezone",
        "domain_policy",
    ] {
        ensure!(
            witness.evidence.parameters.get(field).is_some()
                && witness.evidence.parameters.get(field) == current.evidence.parameters.get(field),
            ContinuityError::InterpretationChanged
        );
    }
    Ok(())
}
fn verify_witness(storage: &Storage, witness: &EvidenceRevision) -> Result<()> {
    let domains = witness.evidence.parameters["domain_policy"]
        .as_bool()
        .ok_or(ContinuityError::InterpretationChanged)?;
    for name in ["anchor", "current"] {
        let old = &witness.evidence.supporting[name];
        let a = old["from_ts"]
            .as_i64()
            .ok_or(ContinuityError::EvidenceChanged)?;
        let b = old["through_exclusive_ts"]
            .as_i64()
            .ok_or(ContinuityError::EvidenceChanged)?;
        ensure!(
            b > a && b - a <= 29 * 86400,
            "invalid source witness bounds"
        );
        ensure!(
            provenance::verified_content(
                storage,
                old,
                domains,
                witness.evidence.method.version == 1
            )? == *old,
            ContinuityError::EvidenceChanged
        );
    }
    Ok(())
}

fn remap_references(value: &mut Value, ids: &BTreeMap<Id, Id>) -> Result<()> {
    match value {
        Value::Object(fields) => {
            for (key, value) in fields {
                if [
                    "source_witness_revision",
                    "original_revision_id",
                    "attention_revision",
                ]
                .contains(&key.as_str())
                    && !value.is_null()
                {
                    let old: Id = serde_json::from_value(value.clone())?;
                    *value = json!(ids.get(&old).ok_or(RepositoryError::NotFound)?);
                } else {
                    remap_references(value, ids)?;
                }
            }
        }
        Value::Array(values) => {
            for value in values {
                remap_references(value, ids)?;
            }
        }
        _ => (),
    }
    Ok(())
}
