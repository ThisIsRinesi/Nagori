use super::*;
use std::{
    io::{Read, Write},
    net::TcpListener,
    thread,
};
fn ident(n: u8) -> Id {
    id(&format!("{n:032x}")).unwrap()
}
fn sample() -> Input {
    Input {
        contract_version: 1,
        target_id: ident(1),
        revision_id: ident(2),
        chapter_version: None,
        family: "growing-interest".into(),
        state: DiscoveryState::Established,
        lens: "month".into(),
        activities: vec!["synthetic-editor".into()],
        dates: DateBounds {
            from: "2026-03-01".into(),
            through: "2026-03-28".into(),
            timezone: Some("UTC".into()),
        },
        measurements: json!({"before":0.1,"after":0.2,"unit":"share"}),
        trajectory: Some(json!({"state":"continuing","evidence_dates":null})),
        uncertainty: vec!["Coverage limited".into()],
        options: family_frames("growing-interest", false),
    }
}
fn server(provider: Provider, invalid: bool) -> (NarrationConfig, thread::JoinHandle<Vec<Value>>) {
    server_output(provider, invalid, false)
}
fn server_output(
    provider: Provider,
    invalid: bool,
    truncated: bool,
) -> (NarrationConfig, thread::JoinHandle<Vec<Value>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let task = thread::spawn(move || {
        let mut bodies = Vec::new();
        for index in 0..2 {
            let (mut s, _) = listener.accept().unwrap();
            s.set_read_timeout(Some(std::time::Duration::from_secs(2)))
                .unwrap();
            let mut raw = Vec::new();
            let mut buf = [0; 1024];
            loop {
                let n = s.read(&mut buf).unwrap();
                raw.extend_from_slice(&buf[..n]);
                if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    let h = std::str::from_utf8(&raw[..pos]).unwrap();
                    let len = h
                        .lines()
                        .find_map(|l| l.strip_prefix("Content-Length: "))
                        .unwrap()
                        .parse::<usize>()
                        .unwrap();
                    if raw.len() >= pos + 4 + len {
                        if len > 0 {
                            bodies.push(serde_json::from_slice(&raw[pos + 4..]).unwrap());
                        }
                        break;
                    }
                }
            }
            let output = if index == 0 {
                match provider {
                    Provider::Ollama => json!({"models":[{"name":"fixture"}]}),
                    Provider::OpenaiCompatible => json!({"data":[{"id":"fixture"}]}),
                }
            } else {
                let text = if invalid {
                    "I know you were sad, so you spent 99 hours gaming.".to_owned()
                } else {
                    serde_json::to_string(&Framing {
                        contract_version: 1,
                        target_id: ident(1),
                        revision_id: ident(2),
                        frame_id: "frame-1".into(),
                    })
                    .unwrap()
                };
                match provider {
                    Provider::Ollama => {
                        json!({"message":{"content":text},"done_reason":if truncated {"length"} else {"stop"}})
                    }
                    Provider::OpenaiCompatible => {
                        json!({"choices":[{"message":{"content":text},"finish_reason":if truncated {"length"} else {"stop"}}]})
                    }
                }
            };
            let data = serde_json::to_vec(&output).unwrap();
            write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
                data.len()
            )
            .unwrap();
            s.write_all(&data).unwrap();
        }
        bodies
    });
    (
        NarrationConfig {
            enabled: true,
            provider,
            endpoint: format!("http://{address}"),
            model: "fixture".into(),
            ..Default::default()
        },
        task,
    )
}
#[test]
fn endpoints_are_literal_loopback_without_credentials_or_remote_aliases() {
    for endpoint in [
        "http://example.com:80",
        "http://127.0.0.1.evil:80",
        "http://user:pass@127.0.0.1:80",
        "https://127.0.0.1:80",
        "http://192.168.1.1:80",
        "http://127.0.0.1:80/?token=secret",
        "http://[::ffff:127.0.0.1]:80",
        "http://127.0.0.1:80/redirect",
    ] {
        assert!(
            NarrationConfig {
                endpoint: endpoint.into(),
                ..Default::default()
            }
            .validate()
            .is_err(),
            "{endpoint}"
        );
    }
    for endpoint in [
        "http://127.0.0.1:11434",
        "http://localhost:11434/api",
        "http://[::1]:11434",
    ] {
        assert!(
            NarrationConfig {
                endpoint: endpoint.into(),
                ..Default::default()
            }
            .validate()
            .is_ok()
        );
    }
}
#[test]
fn both_protocols_cache_and_keep_every_model_word_untrusted() {
    for p in [Provider::Ollama, Provider::OpenaiCompatible] {
        let (c, s) = server(p, false);
        let d = tempfile::tempdir().unwrap();
        let i = sample();
        let r = narrate(&c, &i, d.path(), true, &|| true).unwrap();
        assert_eq!(r["state"], "generated");
        assert_eq!(r["ai"], i.options[1]);
        let bodies = s.join().unwrap();
        assert_eq!(bodies.len(), 1);
        assert!(
            !serde_json::to_string(&bodies)
                .unwrap()
                .contains("window_title")
        );
        assert_eq!(
            narrate(&c, &i, d.path(), false, &|| false).unwrap()["state"],
            "cached"
        );
        let mut changed = c.clone();
        changed.model = "another".into();
        assert_eq!(
            narrate(&changed, &i, d.path(), false, &|| false).unwrap()["state"],
            "not_generated"
        );
        let mut revised = sample();
        revised.revision_id = ident(3);
        assert_eq!(
            narrate(&c, &revised, d.path(), false, &|| false).unwrap()["state"],
            "not_generated"
        );
        assert_eq!(cache::clear(d.path()).unwrap(), 1);
    }
    let (c, s) = server(Provider::Ollama, true);
    let d = tempfile::tempdir().unwrap();
    let r = narrate(&c, &sample(), d.path(), true, &|| true).unwrap();
    s.join().unwrap();
    assert_eq!(r["state"], "fallback_unavailable_or_invalid");
    assert!(r["ai"].is_null());
    assert_eq!(r["deterministic"], deterministic(&sample()));
}
#[test]
fn schema_and_allowlist_prevent_hallucinations_and_stale_identity() {
    let i = sample();
    for value in [
        json!({"contract_version":1,"target_id":ident(1),"revision_id":ident(2),"frame_id":"frame-0","claim":"you are productive"}),
        json!({"contract_version":1,"target_id":ident(1),"revision_id":ident(3),"frame_id":"frame-0"}),
        json!({"contract_version":1,"target_id":ident(1),"revision_id":ident(2),"frame_id":"frame-99"}),
    ] {
        assert!(validated(&value.to_string(), &i).is_err());
    }
    assert!(
        family_frames("growing-interest", true)
            .iter()
            .all(|s| s.contains("possible") || s.contains("hint") || s.contains("revisit"))
    );
}
#[test]
fn disabled_or_busy_or_active_never_contacts_a_model() {
    let d = tempfile::tempdir().unwrap();
    let c = NarrationConfig {
        enabled: false,
        ..Default::default()
    };
    assert_eq!(
        narrate(&c, &sample(), d.path(), true, &|| panic!(
            "eligibility should not be used when disabled"
        ))
        .unwrap()["state"],
        "disabled"
    );
    assert!(std::fs::read_dir(d.path()).unwrap().next().is_none());
    let c = NarrationConfig {
        enabled: true,
        model: "fixture".into(),
        ..c
    };
    assert_eq!(
        narrate(&c, &sample(), d.path(), true, &|| false).unwrap()["state"],
        "deferred_until_idle"
    );
}
#[test]
fn http_rejects_redirects_truncation_and_ambiguous_framing() {
    assert!(
        http::decode(
            b"HTTP/1.1 302 Found\r\nLocation: http://example.com\r\nContent-Length: 2\r\n\r\n{}"
        )
        .is_err()
    );
    assert!(http::decode(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\n{}").is_err());
    assert!(
        http::decode(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Length: 2\r\n\r\n{}"
        )
        .is_err()
    );
    assert_eq!(
        http::decode(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\n\r\n")
            .unwrap(),
        json!({})
    );
}

fn one_reply(
    status: &str,
    body: Value,
    delay_ms: u64,
) -> (NarrationConfig, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let status = status.to_owned();
    let task = thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        let mut b = [0; 4096];
        let _ = s.read(&mut b);
        thread::sleep(std::time::Duration::from_millis(delay_ms));
        let bytes = serde_json::to_vec(&body).unwrap();
        let _ = write!(
            s,
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n",
            bytes.len()
        );
        let _ = s.write_all(&bytes);
    });
    (
        NarrationConfig {
            enabled: true,
            endpoint: format!("http://{addr}"),
            model: "fixture".into(),
            timeout_seconds: 1,
            ..Default::default()
        },
        task,
    )
}
#[test]
fn missing_cloud_models_timeouts_and_cancellation_are_safe() {
    for body in [
        json!({"models":[]}),
        json!({"models":[{"name":"fixture","remote_host":"cloud.example"}]}),
    ] {
        let (c, t) = one_reply("200 OK", body, 0);
        assert!(available(&c, &|| true).is_err());
        t.join().unwrap();
    }
    let (c, t) = one_reply("302 Found", json!({}), 0);
    assert!(available(&c, &|| true).is_err());
    t.join().unwrap();
    let (c, t) = one_reply("200 OK", json!({"models":[{"name":"fixture"}]}), 1200);
    let start = std::time::Instant::now();
    assert!(available(&c, &|| true).is_err());
    assert!(start.elapsed() < std::time::Duration::from_millis(1150));
    t.join().unwrap();
    let (c, t) = one_reply("200 OK", json!({"models":[{"name":"fixture"}]}), 300);
    let start = std::time::Instant::now();
    assert!(
        available(&c, &|| start.elapsed()
            < std::time::Duration::from_millis(30))
        .is_err()
    );
    assert!(start.elapsed() < std::time::Duration::from_millis(250));
    t.join().unwrap();
}
#[test]
fn empty_model_selects_first_installed_local_model() {
    for p in [Provider::Ollama, Provider::OpenaiCompatible] {
        let (mut c, s) = server(p, false);
        c.model = String::new();
        let d = tempfile::tempdir().unwrap();
        let i = sample();
        let r = narrate(&c, &i, d.path(), true, &|| true).unwrap();
        assert_eq!(r["state"], "generated");
        let bodies = s.join().unwrap();
        assert_eq!(bodies.len(), 1);
        assert_eq!(bodies[0]["model"], "fixture");
    }
}
#[test]
fn empty_model_without_local_models_reports_model_unavailable() {
    for body in [
        json!({"models":[]}),
        json!({"models":[{"name":"fixture","remote_host":"cloud.example"}]}),
    ] {
        let (mut c, t) = one_reply("200 OK", body, 0);
        c.model = String::new();
        let err = available(&c, &|| true).unwrap_err().to_string();
        assert!(err.contains("model unavailable"), "{err}");
        t.join().unwrap();
    }
}
#[test]
fn cache_writer_lock_bounds_concurrency_and_preserves_foreign_files() {
    let d = tempfile::tempdir().unwrap();
    let lock = cache::lock(d.path()).unwrap();
    assert!(cache::lock(d.path()).is_err());
    drop(lock);
    std::fs::write(d.path().join("private-note.txt"), "unrelated").unwrap();
    cache::clear(d.path()).unwrap();
    assert_eq!(
        std::fs::read_to_string(d.path().join("private-note.txt")).unwrap(),
        "unrelated"
    );
    let mut i = sample();
    i.state = DiscoveryState::Tentative;
    i.options = family_frames("growing-interest", true);
    assert!(
        validated(
            &serde_json::to_string(&Framing {
                contract_version: 1,
                target_id: i.target_id.clone(),
                revision_id: i.revision_id.clone(),
                frame_id: "frame-0".into()
            })
            .unwrap(),
            &i
        )
        .is_ok()
    );
}
#[test]
fn evidence_minimization_and_authored_chapters_are_immutable() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = Writer::create(&dir.path().join("discovery.db")).unwrap();
    let subject = Subject {
        activity: ActivityRef {
            kind: ActivityKind::App,
            key: "editor".into(),
        },
        role: SubjectRole::Subject,
    };
    let apply = |w: &mut Writer, operation| {
        w.apply(&WriteRequest {
            id: Id::generate().unwrap(),
            operation,
        })
        .unwrap()
    };
    apply(
        &mut w,
        Operation::CreateDiscovery {
            discovery: NewDiscovery {
                id: ident(1),
                analytical_family: "growing-interest".into(),
                semantic_signature: "fixture".into(),
                subjects: vec![subject.clone()],
            },
        },
    );
    let evidence=Evidence{original_bounds:sample().dates,method:Method{name:"growing-interest".into(),version:crate::curious::METHOD,parameters_version:1},parameters:serde_json::Map::new(),supporting:json!({"historical_validity":"valid","before":0.1,"after":0.2,"unit":"share","window_title":"PRIVATE WINDOW","full_url":"https://secret.example/page?q=secret"}).as_object().unwrap().clone(),denominators:serde_json::Map::new(),source:SourceProvenance{dataset_id:None,telemetry_revision:None,cutoff_ts:1,coverage:serde_json::Map::new(),capabilities:serde_json::Map::new(),limitations:vec!["/private/activity.db".into()]},activity_references:vec![subject],conclusion:"PRIVATE CONCLUSION is deliberately not sent".into(),reason:RevisionReason::UnknownOrigin,change_reference:None};
    apply(
        &mut w,
        Operation::AppendRevision {
            discovery_id: ident(1),
            expected_current: None,
            revision_id: ident(2),
            state: DiscoveryState::Established,
            evidence: Box::new(evidence.clone()),
        },
    );
    apply(
        &mut w,
        Operation::CreateUserChapter {
            id: ident(3),
            title: "PRIVATE TITLE".into(),
            description: Some("PRIVATE NOTE".into()),
            bounds: sample().dates,
        },
    );
    apply(
        &mut w,
        Operation::Associate {
            chapter_id: ident(3),
            expected_version: 1,
            discovery_id: ident(1),
            revision_id: Some(ident(2)),
            role: AssociationRole::Supporting,
        },
    );
    let before = w.read().actions(0, 100).unwrap().len();
    for kind in [Kind::Discovery, Kind::Chapter] {
        let target = if matches!(kind, Kind::Discovery) {
            ident(1)
        } else {
            ident(3)
        };
        let i = input(w.read(), kind, &target, &ident(2), "life", true).unwrap();
        let bytes = serde_json::to_string(&i).unwrap();
        assert!(
            !bytes.contains("PRIVATE") && !bytes.contains("secret") && !bytes.contains("/private")
        );
        assert!(bytes.contains("editor"));
        assert!(
            i.options.iter().all(|line| line.contains("10%")
                && line.contains("20%")
                && line.contains("editor"))
        );
        assert!(i.options.iter().all(|line| line.len() < 512));
    }
    assert!(
        input(
            w.read(),
            Kind::Discovery,
            &ident(99),
            &ident(2),
            "month",
            true
        )
        .is_err()
    );
    assert_eq!(
        w.read().revision(&ident(2)).unwrap().unwrap().evidence,
        evidence
    );
    assert_eq!(w.read().actions(0, 100).unwrap().len(), before);
    assert_eq!(
        w.read()
            .chapter(&ident(3))
            .unwrap()
            .unwrap()
            .user_title
            .as_deref(),
        Some("PRIVATE TITLE")
    );
}

#[test]
fn explicit_queue_is_bounded_claimed_cancellable_and_recoverable() {
    let d = tempfile::tempdir().unwrap();
    let store = d.path().join("discovery.db");
    let _writer = Writer::create(&store).unwrap();
    let cfg = NarrationConfig::default();
    let a = queue::enqueue(&store, Kind::Discovery, &ident(1), &ident(2), "month", &cfg).unwrap();
    let b = queue::enqueue(&store, Kind::Discovery, &ident(3), &ident(4), "year", &cfg).unwrap();
    assert_eq!(queue::peek(&store).unwrap().nonce, b.nonce);
    assert!(queue::claim(&store, &a).is_err());
    queue::claim(&store, &b).unwrap();
    assert_eq!(queue::running(&store).unwrap().nonce, b.nonce);
    // Interrupted owner can reclaim exactly the same explicit request.
    queue::claim(&store, &b).unwrap();
    queue::cancel(&store, &ident(3), &ident(4)).unwrap();
    assert!(queue::cancelled(&store, &b));
    assert!(
        queue::peek(&store).is_none(),
        "canceled work must not reappear as pending"
    );
    queue::finish(&store, &b);
    assert!(queue::peek(&store).is_none());
    queue::enqueue(&store, Kind::Discovery, &ident(1), &ident(2), "month", &cfg).unwrap();
    queue::cancel_all(&store).unwrap();
    assert!(queue::peek(&store).is_none());
    let mut changed = cfg.clone();
    changed.model = "other".into();
    assert_ne!(
        queue::fingerprint(&cfg).unwrap(),
        queue::fingerprint(&changed).unwrap()
    );
}

#[test]
fn resumed_activity_after_connect_prevents_sending_a_prompt() {
    let (c, t) = one_reply("200 OK", json!({"models":[{"name":"fixture"}]}), 0);
    let calls = std::cell::Cell::new(0);
    assert!(
        available(&c, &|| {
            let n = calls.get();
            calls.set(n + 1);
            n == 0
        })
        .is_err()
    );
    t.join().unwrap();
}

#[test]
fn output_budget_exhaustion_falls_back_even_if_content_looks_valid() {
    for provider in [Provider::Ollama, Provider::OpenaiCompatible] {
        let (config, worker) = server_output(provider, false, true);
        let dir = tempfile::tempdir().unwrap();
        let value = narrate(&config, &sample(), dir.path(), true, &|| true).unwrap();
        worker.join().unwrap();
        assert_eq!(value["reason"], "output_budget_exhausted");
        assert!(value["ai"].is_null());
        assert_eq!(value["source"], "deterministic");
        let cached = narrate(&config, &sample(), dir.path(), false, &|| true).unwrap();
        assert_eq!(cached["state"], "not_generated");
    }
}

#[test]
fn larger_response_budgets_are_explicit_bounded_and_cache_distinct() {
    let mut config = NarrationConfig {
        enabled: true,
        model: "fixture".into(),
        ..Default::default()
    };
    let original = cache::key(&config, &sample()).unwrap();
    for budget in [512, 1024, 2048] {
        config.max_tokens = budget;
        config.validate().unwrap();
        assert_ne!(cache::key(&config, &sample()).unwrap(), original);
    }
    config.max_tokens = 2049;
    assert!(config.validate().is_err());
    config.max_tokens = 63;
    assert!(config.validate().is_err());
    assert_eq!(NarrationConfig::default().max_tokens, 192);
}
