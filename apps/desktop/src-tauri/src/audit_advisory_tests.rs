use std::process::Command;

use super::*;
use crate::audit;

const SYNTHETIC_MODEL: &str = "fixture-model";

#[test]
fn review_override_is_persisted_locally_and_defaults_off() {
    let root = Scratch::new().unwrap();
    let config = root.0.join("preferences");
    assert!(!review_override(&config).unwrap());
    assert!(set_review_override(&config, true).unwrap());
    assert!(review_override(&config).unwrap());
    assert!(set_review_override(&config, true).unwrap());
    assert!(!set_review_override(&config, false).unwrap());
    assert!(!review_override(&config).unwrap());
    let marker = config.join(REVIEW_OVERRIDE_FILE);
    fs::write(&marker, "unexpected contents").unwrap();
    assert_eq!(review_override(&config).unwrap_err().code, "audit_review_override_storage");
    assert!(set_review_override(&config, false).is_err());
    assert_eq!(fs::read_to_string(marker).unwrap(), "unexpected contents");
}

struct Fixture {
    _root: Scratch,
    project: PathBuf,
    audit: String,
    target: String,
}

impl Fixture {
    fn new() -> Self {
        let (root, project, investigation, target, context) = audit::tests::fixture();
        let mut draft = audit::tests::input(&investigation, &target, &context);
        draft.objective = "Inspect NULL handling\n## Untrusted heading".into();
        let audit = audit::create(&project, draft).unwrap().id;
        audit::confirm_with_exclusions(&project, &audit, vec![]).unwrap();
        assert!(matches!(validation::run(&project, &audit, Default::default()).unwrap(), validation::RunStatus::Completed));
        Self { _root: Scratch(root), project, audit, target }
    }

    fn review(&self, mode: &str, progress: impl FnMut(Progress)) -> Attempt {
        let approved = prepare(&self.project, &self.audit).unwrap();
        run_with(&self.project, &self.audit, &approved.digest, progress, |input, cancelled, progress, diagnostics| {
            self.review_with_subprocess(mode, SYNTHETIC_MODEL, input, cancelled, progress, diagnostics)
        }).unwrap()
    }

    fn review_with_subprocess(&self, mode: &str, model: &str, input: &ReviewInput,
        cancelled: &mut dyn FnMut() -> Result<bool>, progress: &mut dyn FnMut(Progress),
        diagnostics: &mut stream::Diagnostics) -> Result<CompletedReview> {
        let cwd = Scratch::new().unwrap();
        fs::write(cwd.0.join("response-schema.json"), SCHEMA).unwrap();
        let probe = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../spikes/codex-audit-feasibility/probe.mjs");
        let mut command = Command::new("node.exe");
        command.current_dir(&cwd.0).arg(probe).arg("--synthetic-child").arg(mode)
            .arg(&input.disclosure.digest).arg(evidence_id("CELL", &self.target));
        let timeout = Duration::from_secs(if mode == "timeout" { 2 } else { 10 });
        stream::review(&mut command, input, model, timeout, cancelled, progress, diagnostics)
    }

    fn approve(&self, control: &ReviewControl) -> ReviewPreview {
        prepare_review_with(control, &self.project, &self.audit, Some(SYNTHETIC_MODEL), || Ok(healthy_provider())).unwrap()
    }
}

fn healthy_provider() -> Diagnostic {
    codex::synthetic_diagnostic(Some("fixture-a@example.invalid"), "fixture-harness", SYNTHETIC_MODEL, None)
}

#[test]
fn streams_pinned_markdown_and_atomically_publishes_a_valid_advisory() {
    let f = Fixture::new();
    let preview = prepare(&f.project, &f.audit).unwrap();
    assert_eq!(preview.digest, prepare(&f.project, &f.audit).unwrap().digest);
    assert!(preview.markdown.contains("\n> ## Untrusted heading\n"));
    assert!(preview.markdown.contains("\n> SELECT 1\n"));
    assert!(preview.markdown.contains("## Deterministic findings"));
    assert!(!preview.markdown.contains(f.project.to_string_lossy().as_ref()));
    assert_eq!(preview.markdown.len(), preview.conservative_token_budget);
    assert!(markdown_limit(&"x".repeat(MARKDOWN_BYTES + 1)).is_err());
    let mut events = vec![];
    let completed = f.review("pinned-warnings", |event| {
        events.push(event);
        let current = get(&f.project, &f.audit).unwrap().unwrap();
        assert_eq!(current.status, "running");
        assert!(current.publication.is_none());
    });
    assert_eq!(events, vec![Progress::Claimed, Progress::Connected, Progress::Reviewing, Progress::ResponseReceived, Progress::Finishing]);
    assert_eq!(completed.status, "completed");
    let publication = completed.publication.unwrap();
    let cell_ref = evidence_id("CELL", &f.target);
    assert_eq!(publication.advisory.findings[0].evidence_ids, [cell_ref.clone()]);
    assert!(matches!(&publication.evidence[&cell_ref], EvidenceReference::Cell { cell_id } if cell_id == &f.target));
    let reopened = get(&f.project, &f.audit).unwrap().unwrap();
    assert_eq!(reopened.id, completed.id);
    let technical = serde_json::to_value(reopened.publication.unwrap().technical.unwrap()).unwrap();
    assert_eq!(technical["provider"], "codex");
    assert_eq!(technical["model"], SYNTHETIC_MODEL);
    assert!(technical["duration_ms"].as_u64().is_some_and(|duration| duration > 0));
    assert_eq!(technical["token_usage"], serde_json::json!({
        "input_tokens": 20, "cached_input_tokens": 0, "cache_write_input_tokens": 0,
        "output_tokens": 10, "reasoning_output_tokens": 2
    }));
    assert!(validation::get(&f.project, &f.audit).unwrap().is_some());
    assert_eq!(run_with(&f.project, &f.audit, &preview.digest, |_| {}, |_, _, _, _| unreachable!()).unwrap_err().code,
        "audit_advisory_claimed");
    crate::notebook::update_block_inner(&f.project, &f.target, "SELECT 2", None).unwrap();
    let historical = get(&f.project, &f.audit).unwrap().unwrap();
    assert!(historical.outdated && historical.publication.is_some());
}

#[test]
fn older_publications_read_without_technical_metadata() {
    let f = Fixture::new();
    assert_eq!(f.review("success", |_| {}).status, "completed");
    db(&f.project).unwrap().execute(
        "UPDATE audit_advisory_attempts SET payload=json_remove(payload,'$.technical') WHERE audit_id=?1",
        [&f.audit],
    ).unwrap();
    let persisted = get(&f.project, &f.audit).unwrap().unwrap();
    assert_eq!(persisted.status, "completed");
    let publication = persisted.publication.unwrap();
    assert!(publication.technical.is_none());
    assert_eq!(publication.advisory.findings.len(), 1);
    assert!(!publication.evidence.is_empty());
}

#[test]
fn failed_subprocesses_never_publish() {
    for (mode, failure_code) in [
        ("unknown-citation", "audit_advisory_invalid_response"), ("edit-action", "audit_advisory_invalid_response"),
        ("missing-field", "audit_advisory_invalid_response"), ("no-completion", "audit_advisory_invalid_response"),
        ("late-event", "audit_advisory_invalid_response"), ("oversize", "audit_advisory_invalid_response"),
        ("tool", "audit_advisory_invalid_response"), ("nonzero", "audit_advisory_provider_failed"),
        ("timeout", "audit_advisory_timeout"),
        ("reroute", "audit_advisory_model_rerouted"), ("dropped-events", "audit_advisory_invalid_response"),
        ("malformed-warning", "audit_advisory_invalid_response"), ("turn-failed", "audit_advisory_provider_failed"),
        ("fatal-error", "audit_advisory_provider_failed"), ("premature-completion", "audit_advisory_invalid_response"),
        ("invalid-usage", "audit_advisory_invalid_response"), ("duplicate-completion", "audit_advisory_invalid_response"),
    ] {
        let f = Fixture::new();
        let failed = f.review(mode, |_| {});
        assert_eq!(failed.status, "failed", "{mode}");
        assert_eq!(failed.failure_code.as_deref(), Some(failure_code), "{mode}");
        assert!(failed.publication.is_none(), "{mode}");
    }
}

#[test]
fn migrates_v14_and_records_only_bounded_redacted_failure_diagnostics() {
    let f = Fixture::new();
    let conn = db(&f.project).unwrap();
    conn.execute_batch("DROP TABLE audit_advisory_diagnostics; PRAGMA user_version=14;").unwrap();
    let failed = f.review("redacted-diagnostics", |_| {});
    assert_eq!(failed.status, "failed");
    assert!(failed.publication.is_none());
    let summary: String = conn.query_row("SELECT summary FROM audit_advisory_diagnostics WHERE attempt_id=?1",
        [&failed.id], |row| row.get(0)).unwrap();
    assert!(!summary.contains("fixture-private-marker"));
    assert!(summary.len() < 512);
    let persisted: Value = serde_json::from_str(&summary).unwrap();
    assert_eq!(persisted["stderr_bytes"], 16 * 1024);
    assert_eq!(persisted["stderr_truncated"], true);
    assert_eq!(persisted["rejected"]["phase"], "in_turn");
    assert_eq!(persisted["rejected"]["event"], "item.completed");
    assert_eq!(persisted["rejected"]["item"], "unknown");
    assert_eq!(serde_json::to_value(failed.diagnostics.unwrap()).unwrap(), persisted);
}

#[test]
fn cancellation_or_outdated_scope_wins_before_publication() {
    for cancel_at in [Progress::Reviewing, Progress::Finishing] {
        let f = Fixture::new();
        let cancelled = f.review("cancel", |event| {
            if event == cancel_at {
                assert_eq!(cancel(&f.project, &f.audit).unwrap().unwrap().status, "cancel_requested");
            }
        });
        assert_eq!(cancelled.status, "cancelled");
        assert!(cancelled.publication.is_none());
    }
    let f = Fixture::new();
    let outdated = f.review("success", |event| {
        if event == Progress::Finishing {
            crate::notebook::update_block_inner(&f.project, &f.target, "SELECT 2", None).unwrap();
        }
    });
    assert_eq!(outdated.status, "outdated");
    assert!(outdated.publication.is_none());
}

#[test]
fn public_launch_requires_host_consent_and_reload_confirmation_before_preflight() {
    let f = Fixture::new();
    let forged_consent = Uuid::new_v4().to_string();
    let run_missing_approval = |confirmed| run(|| Ok(f.project.clone()), &f.audit, &forged_consent,
        confirmed, &f._root.0, |_| panic!("an unapproved request must not reach provider preflight"))
        .unwrap_err().code;
    assert_eq!(run_missing_approval(false), "audit_provider_reload_confirmation_required");
    assert_eq!(run_missing_approval(true), "audit_advisory_consent_required");
    assert_eq!(run_with(&f.project, &f.audit, "wrong digest", |_| {}, |_, _, _, _| unreachable!()).unwrap_err().code,
        "audit_advisory_disclosure_mismatch");
    assert!(get(&f.project, &f.audit).unwrap().is_none());
}

#[test]
fn only_one_review_can_hold_the_process_slot() {
    let control = ReviewControl::new();
    let first = control.acquire().unwrap();
    assert_eq!(control.acquire().err().unwrap().code, "audit_provider_review_in_progress");
    drop(first);
    assert!(control.acquire().is_ok());
}

#[test]
fn explicit_consent_rechecks_provider_then_claims_and_publishes_once() {
    let f = Fixture::new();
    let control = ReviewControl::new();
    let preview = f.approve(&control);
    assert!(preview.blocking_reason.is_none());
    let consent = preview.consent_id.unwrap();
    let mut events = vec![];
    let complete = run_authorized(control.acquire().unwrap(), &f.project, &f.audit, &consent, true, |event| {
        events.push(event);
        if event == Progress::Preflight {
            assert!(get(&f.project, &f.audit).unwrap().is_none());
        } else {
            let attempt = get(&f.project, &f.audit).unwrap().unwrap();
            assert_eq!(attempt.status, "running");
            assert!(attempt.publication.is_none());
            assert_eq!(control.switch_project().err().unwrap().code, "audit_provider_review_in_progress");
        }
    }, || Ok(healthy_provider()), |_, model, input, cancelled, progress, diagnostics| {
        assert_eq!(model, SYNTHETIC_MODEL);
        assert_eq!(input.disclosure.markdown, preview.disclosure.markdown);
        f.review_with_subprocess("pinned-warnings", model, input, cancelled, progress, diagnostics)
    }).unwrap();
    assert_eq!(events, [Progress::Preflight, Progress::Claimed, Progress::Connected,
        Progress::Reviewing, Progress::ResponseReceived, Progress::Finishing]);
    assert_eq!(complete.status, "completed");
    assert_eq!(complete.publication.unwrap().advisory.findings.len(), 1);
    let replay = run_authorized(control.acquire().unwrap(), &f.project, &f.audit, &consent, true, |_| {},
        || unreachable!("consent replay must fail before preflight"), |_, _, _, _, _, _| unreachable!());
    assert_eq!(replay.unwrap_err().code, "audit_advisory_consent_required");
    let duplicate = f.approve(&control);
    assert_eq!(duplicate.blocking_reason, Some("audit_advisory_claimed"));
    assert!(duplicate.consent_id.is_none());
}

#[test]
fn preview_stays_readable_and_admission_rejects_changed_or_missing_approval_inputs() {
    use codex::BlockReason::{AllowanceLow, AuthenticationRequired, ConfigurationUnsupported, PurchasedCreditsAvailable,
        SubscriptionRouteRequired, UsageMissing, UsageStale};
    let f = Fixture::new();
    let control = ReviewControl::new();
    let preview = prepare_review_with(&control, &f.project, &f.audit, None, || unreachable!()).unwrap();
    assert!(preview.consent_id.is_none());
    assert_eq!(preview.blocking_reason, Some("audit_provider_model_selection_required"));
    let blocked = || Ok(codex::synthetic_diagnostic(Some("fixture-a@example.invalid"), "fixture-harness",
        SYNTHETIC_MODEL, Some(AllowanceLow)));
    let preview = prepare_review_with(&control, &f.project, &f.audit, Some(SYNTHETIC_MODEL), blocked).unwrap();
    assert!(preview.consent_id.is_none());
    assert_eq!(preview.blocking_reason, Some("audit_provider_allowance_low"));
    assert_eq!(preview.disclosure.digest, prepare(&f.project, &f.audit).unwrap().digest);

    let consent = f.approve(&control).consent_id.unwrap();
    let evaluate = |consent: &str, confirmed, diagnostic: Diagnostic| {
        run_authorized(control.acquire().unwrap(), &f.project, &f.audit, consent, confirmed, |_| {}, || Ok(diagnostic),
            |_, _, _, _, _, _| unreachable!("blocked submissions do not reach the subprocess")).unwrap_err().code
    };
    let forged = Uuid::new_v4().to_string();
    assert_eq!(evaluate(&forged, true, healthy_provider()), "audit_advisory_consent_required");
    assert_eq!(evaluate(&consent, false, healthy_provider()), "audit_provider_reload_confirmation_required");
    assert_eq!(evaluate(&consent, true, blocked().unwrap()), "audit_provider_allowance_low");
    assert_eq!(evaluate(&consent, true, healthy_provider()), "audit_advisory_consent_required");

    for reason in [AuthenticationRequired, ConfigurationUnsupported, PurchasedCreditsAvailable,
        SubscriptionRouteRequired, UsageMissing, UsageStale] {
        let consent = f.approve(&control).consent_id.unwrap();
        let blocked = codex::synthetic_diagnostic(Some("fixture-a@example.invalid"), "fixture-harness",
            SYNTHETIC_MODEL, Some(reason));
        assert_eq!(evaluate(&consent, true, blocked), reason.code());
    }

    for (account, harness, model, reason) in [
        (Some("other@example.invalid"), "fixture-harness", SYNTHETIC_MODEL, "audit_advisory_account_changed"),
        (None, "fixture-harness", SYNTHETIC_MODEL, "audit_provider_account_unavailable"),
        (Some("fixture-a@example.invalid"), "other-harness", SYNTHETIC_MODEL, "audit_advisory_disclosure_mismatch"),
        (Some("fixture-a@example.invalid"), "fixture-harness", "other-model", "audit_provider_model_selection_required"),
    ] {
        let consent = f.approve(&control).consent_id.unwrap();
        assert_eq!(evaluate(&consent, true, codex::synthetic_diagnostic(account, harness, model, None)), reason);
    }

    let consent = f.approve(&control).consent_id.unwrap();
    control.consent.lock().unwrap().as_mut().unwrap().review_override_enabled = true;
    assert_eq!(evaluate(&consent, true, healthy_provider()), "audit_advisory_review_override_changed");
    let consent = f.approve(&control).consent_id.unwrap();
    control.consent.lock().unwrap().as_mut().unwrap().expires = Instant::now();
    assert_eq!(evaluate(&consent, true, healthy_provider()), "audit_advisory_consent_required");
    let consent = f.approve(&control).consent_id.unwrap();
    drop(control.switch_project().unwrap());
    assert_eq!(evaluate(&consent, true, healthy_provider()), "audit_advisory_consent_required");
    assert!(get(&f.project, &f.audit).unwrap().is_none());
}

#[test]
fn changed_scope_after_preview_cannot_claim_or_reuse_consent() {
    let f = Fixture::new();
    let control = ReviewControl::new();
    let consent = f.approve(&control).consent_id.unwrap();
    let wrong_audit = run_authorized(control.acquire().unwrap(), &f.project, "other-audit", &consent, true, |_| {},
        || unreachable!("approval never crosses audit boundaries"), |_, _, _, _, _, _| unreachable!());
    assert_eq!(wrong_audit.unwrap_err().code, "audit_advisory_consent_required");
    let changed = run_authorized(control.acquire().unwrap(), &f.project, &f.audit, &consent, true, |_| {}, || {
        crate::notebook::update_block_inner(&f.project, &f.target, "SELECT 2", None).unwrap();
        Ok(healthy_provider())
    }, |_, _, _, _, _, _| unreachable!("changed disclosures cannot reach the subprocess"));
    assert_eq!(changed.unwrap_err().code, "audit_advisory_outdated");
    assert!(get(&f.project, &f.audit).unwrap().is_none());
    let replay = run_authorized(control.acquire().unwrap(), &f.project, &f.audit, &consent, true, |_| {},
        || unreachable!("an admission failure consumes matching consent"), |_, _, _, _, _, _| unreachable!());
    assert_eq!(replay.unwrap_err().code, "audit_advisory_consent_required");
}

#[test]
fn authorized_review_cancels_after_claim_or_during_the_subprocess() {
    for cancel_at in [Progress::Claimed, Progress::Reviewing] {
        let f = Fixture::new();
        let control = ReviewControl::new();
        let consent = f.approve(&control).consent_id.unwrap();
        let cancelled = run_authorized(control.acquire().unwrap(), &f.project, &f.audit, &consent, true, |event| {
            if event == cancel_at {
                assert_eq!(cancel(&f.project, &f.audit).unwrap().unwrap().status, "cancel_requested");
            }
        }, || Ok(healthy_provider()), |_, model, input, cancelled, progress, diagnostics| {
            assert_eq!(cancel_at, Progress::Reviewing, "a cancelled claim must not launch the transport");
            f.review_with_subprocess("cancel", model, input, cancelled, progress, diagnostics)
        }).unwrap();
        assert_eq!(cancelled.status, "cancelled");
        assert!(cancelled.publication.is_none());
    }
}

#[test]
fn recovering_an_interrupted_attempt_rejects_a_late_subprocess_response() {
    let f = Fixture::new();
    let recovered = f.review("success", |event| {
        if event == Progress::Finishing { recover(&db(&f.project).unwrap()).unwrap(); }
    });
    assert_eq!(recovered.status, "interrupted");
    assert!(recovered.publication.is_none());
}

#[test]
fn migrates_v13_and_refuses_a_mismatched_deterministic_report() {
    let f = Fixture::new();
    let approved = prepare(&f.project, &f.audit).unwrap();
    let conn = db(&f.project).unwrap();
    conn.execute_batch("DROP TABLE audit_advisory_diagnostics; DROP TABLE audit_advisory_attempts; PRAGMA user_version=13;").unwrap();
    drop(conn);
    assert!(get(&f.project, &f.audit).unwrap().is_none());
    assert_eq!(prepare(&f.project, &f.audit).unwrap().digest, approved.digest);
    db(&f.project).unwrap().execute("UPDATE audit_validation_reports SET payload=json_set(payload,'$.package_hash','invalid')
        WHERE audit_id=?1", [&f.audit]).unwrap();
    assert_eq!(run_with(&f.project, &f.audit, &approved.digest, |_| {}, |_, _, _, _| unreachable!()).unwrap_err().code,
        "audit_advisory_scope_mismatch");
    assert!(get(&f.project, &f.audit).unwrap().is_none());
}

#[test]
fn storage_failure_rolls_back_advisory_publication() {
    let f = Fixture::new();
    let completed = f.review("success", |event| {
        if event == Progress::Finishing {
            db(&f.project).unwrap().execute_batch("CREATE TRIGGER reject_publication BEFORE UPDATE ON audit_advisory_attempts
                WHEN NEW.payload IS NOT NULL BEGIN SELECT RAISE(ABORT,'synthetic failure'); END;").unwrap();
        }
    });
    assert_eq!(completed.status, "failed");
    assert!(completed.publication.is_none());
    assert!(validation::get(&f.project, &f.audit).unwrap().is_some());
}
