#![cfg(windows)]

use codex_app_server_pilot::{
    fresh_fixture_turn, Admission, Dispatch, Error, Evidence, Progress, Project, Scope, Status,
};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

const EXECUTABLE: &str = env!("CARGO_BIN_EXE_codex-app-server-pilot");
const NOW: u64 = 1000;
const ALLOWED: Admission = Admission {
    account: 1,
    policy: 2,
    native_subscription_allowed: true,
};

struct Fixture {
    project: Project,
    root: Scratch,
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

const PROJECT: &str = "project-a";

impl Fixture {
    fn new() -> Self {
        Self::for_project(PROJECT)
    }

    fn for_project(id: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "dataforge-codex-pilot-{}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        let project = Project::create(Path::new(EXECUTABLE), &root, id).unwrap();
        Self {
            root: Scratch(root),
            project,
        }
    }
}

fn scope(grant: u64) -> Scope {
    Scope {
        grant,
        history: true,
        history_revision: 1,
        expires_at: NOW + 60,
        evidence: [(
            "source".into(),
            Evidence {
                revision: 1,
                projection: "synthetic-A".repeat(512),
            },
        )]
        .into_iter()
        .collect(),
    }
}

fn start(project: &mut Project, conversation: &str, scope: Scope, question: &str) -> Dispatch {
    project
        .start(conversation, scope, NOW, question, || Ok(ALLOWED))
        .unwrap()
}

fn finish(project: &mut Project) {
    assert_eq!(project.next_event(), Ok(Progress::Started));
    assert_eq!(project.next_event(), Ok(Progress::Delta { bytes: 7 }));
    assert_eq!(project.next_event(), Ok(Progress::Delta { bytes: 6 }));
    assert_eq!(
        project.next_event(),
        Ok(Progress::Finished(Status::Completed))
    );
}

#[test]
fn warm_turns_share_a_project_child_without_sharing_threads_or_replaying_evidence() {
    let mut fixture = Fixture::new();
    let mut other = Fixture::new();
    assert!(Project::reopen(Path::new(EXECUTABLE), &fixture.root.0, PROJECT).is_err());
    let project = &mut fixture.project;
    let first = start(project, "alpha", scope(1), "same");
    assert_eq!(
        project
            .start("beta", scope(1), NOW, "same", || panic!("busy admission"))
            .unwrap_err(),
        Error::Busy
    );
    finish(project);
    let beta = start(project, "beta", scope(1), "same");
    finish(project);
    assert_ne!(first.thread_id, beta.thread_id);
    let next = start(project, "alpha", scope(1), "same");
    finish(project);
    assert_eq!(first.thread_id, next.thread_id);
    assert_ne!(first.turn_id, next.turn_id);
    assert!(first.request_bytes - next.request_bytes > 5000);
    let isolated = start(&mut other.project, "alpha", scope(1), "same");
    finish(&mut other.project);
    assert_eq!(isolated.turn_id, first.turn_id);
    assert_eq!(isolated.request_bytes, first.request_bytes);
    project.restart().unwrap();
    let resumed = start(project, "alpha", scope(1), "same");
    finish(project);
    assert_eq!(resumed.thread_id, first.thread_id);
    assert_ne!(resumed.turn_id, next.turn_id);
}

#[test]
fn stop_requires_terminal_and_retires_the_generation() {
    let mut fixture = Fixture::new();
    let project = &mut fixture.project;
    let old = start(project, "alpha", scope(1), "hold");
    assert_eq!(project.next_event(), Ok(Progress::Started));
    project.interrupt().unwrap();
    assert_eq!(
        project.next_event(),
        Ok(Progress::Finished(Status::Interrupted))
    );
    assert_eq!(
        project
            .start("alpha", scope(1), NOW, "same", || Ok(ALLOWED))
            .unwrap_err(),
        Error::ReviewRequired
    );
    let new = start(project, "alpha", scope(2), "same");
    finish(project);
    assert_ne!(old.thread_id, new.thread_id);
}

#[test]
fn crash_after_ack_reconciles_by_exact_ids_without_replay_or_reuse() {
    let mut fixture = Fixture::new();
    let project = &mut fixture.project;
    let old = start(project, "alpha", scope(1), "lost-terminal");
    assert_eq!(project.next_event(), Ok(Progress::Started));
    assert_eq!(project.next_event(), Ok(Progress::Delta { bytes: 7 }));
    assert_eq!(project.next_event(), Ok(Progress::Delta { bytes: 6 }));
    assert_eq!(project.next_event(), Err(Error::OutcomeUnknown));
    assert_eq!(
        project.reconcile("beta", &old.key(), || panic!(
            "foreign conversation admission"
        )),
        Ok(None)
    );
    assert_eq!(
        project.reconcile("alpha", &old.key(), || Ok(ALLOWED)),
        Ok(Some(Status::Completed))
    );
    assert_eq!(
        project
            .start("alpha", scope(1), NOW, "same", || Ok(ALLOWED))
            .unwrap_err(),
        Error::ReviewRequired
    );
    let new = start(project, "alpha", scope(2), "same");
    finish(project);
    assert_ne!(old.thread_id, new.thread_id);
}

#[test]
fn unknown_delivery_and_untrusted_streams_fail_closed() {
    let mut fixture = Fixture::new();
    let project = &mut fixture.project;
    assert_eq!(
        project
            .start("alpha", scope(1), NOW, "lost-ack", || Ok(ALLOWED))
            .unwrap_err(),
        Error::OutcomeUnknown
    );
    for (grant, question) in [
        (2, "foreign"),
        (3, "tool"),
        (4, "moderation"),
        (5, "mismatch"),
        (6, "timeout"),
        (7, "wrong-input"),
    ] {
        start(project, "alpha", scope(grant), question);
        loop {
            match project.next_event() {
                Ok(Progress::Started | Progress::Delta { .. }) => continue,
                result => {
                    assert_eq!(result, Err(Error::OutcomeUnknown));
                    break;
                }
            }
        }
    }
}

#[test]
fn fixture_recalls_only_the_explicit_thread_after_restart() {
    let mut fixture = Fixture::new();
    let mut other = Fixture::new();
    let project = &mut fixture.project;
    let remembered = start(project, "alpha", scope(1), "remember-marker");
    finish(project);
    start(project, "beta", scope(1), "assert-empty");
    finish(project);
    start(&mut other.project, "alpha", scope(1), "assert-empty");
    finish(&mut other.project);
    start(project, "alpha", scope(1), "recall");
    finish(project);
    project.restart().unwrap();
    let resumed = start(project, "alpha", scope(1), "recall");
    finish(project);
    assert_eq!(remembered.thread_id, resumed.thread_id);
    assert_eq!(
        project
            .start("alpha", scope(1), NOW, "duplicate-turn", || Ok(ALLOWED))
            .unwrap_err(),
        Error::OutcomeUnknown
    );
}

#[test]
fn persisted_goals_tools_and_active_state_block_warm_and_restarted_reuse() {
    for hazardous_state in ["persist-goal", "persist-tools", "persist-active"] {
        for restart in [false, true] {
            let mut fixture = Fixture::new();
            let project = &mut fixture.project;
            let old = start(project, "alpha", scope(1), hazardous_state);
            finish(project);
            if restart {
                project.restart().unwrap();
            }
            let before = std::fs::read(fixture.root.0.join("bindings.json")).unwrap();
            assert_eq!(
                project
                    .start("alpha", scope(1), NOW, "same", || Ok(ALLOWED))
                    .unwrap_err(),
                Error::ReviewRequired
            );
            assert_eq!(
                std::fs::read(fixture.root.0.join("bindings.json")).unwrap(),
                before
            );
            assert_eq!(project.next_event(), Err(Error::Denied));
            let fresh = start(project, "alpha", scope(2), "assert-empty");
            finish(project);
            assert_ne!(fresh.thread_id, old.thread_id);
        }
    }
}

#[test]
fn durable_reopen_does_not_reattach_and_requires_a_new_grant() {
    let Fixture { mut project, root } = Fixture::new();
    let old = start(&mut project, "alpha", scope(1), "lost-terminal");
    assert_eq!(project.next_event(), Ok(Progress::Started));
    assert_eq!(project.next_event(), Ok(Progress::Delta { bytes: 7 }));
    assert_eq!(project.next_event(), Ok(Progress::Delta { bytes: 6 }));
    assert_eq!(project.next_event(), Err(Error::OutcomeUnknown));
    // Leave a separate uncompleted claim for app reopen to quarantine.
    let unfinished = start(&mut project, "beta", scope(1), "hold");
    assert_eq!(project.next_event(), Ok(Progress::Started));
    drop(project);
    assert!(matches!(
        Project::reopen(Path::new(EXECUTABLE), &root.0, "foreign-project"),
        Err(Error::Denied)
    ));
    let mut reopened = Project::reopen(Path::new(EXECUTABLE), &root.0, PROJECT).unwrap();
    assert_eq!(reopened.next_event(), Err(Error::Denied));
    assert_eq!(reopened.recovery_keys(), vec![old.key(), unfinished.key()]);
    let changed = Admission {
        account: 3,
        ..ALLOWED
    };
    assert_eq!(
        reopened.reconcile("alpha", &old.key(), || Ok(changed)),
        Err(Error::Denied)
    );
    assert_eq!(
        reopened.reconcile("alpha", &old.key(), || Ok(ALLOWED)),
        Ok(Some(Status::Completed))
    );
    assert_eq!(
        reopened.reconcile("beta", &unfinished.key(), || Ok(ALLOWED)),
        Ok(None)
    );
    assert_eq!(
        reopened
            .start("alpha", scope(1), NOW, "same", || Ok(ALLOWED))
            .unwrap_err(),
        Error::ReviewRequired
    );
    assert_eq!(
        reopened
            .start("beta", scope(1), NOW, "same", || Ok(ALLOWED))
            .unwrap_err(),
        Error::ReviewRequired
    );
    let fresh = start(&mut reopened, "alpha", scope(2), "assert-empty");
    finish(&mut reopened);
    assert_ne!(fresh.thread_id, old.thread_id);
    let journal = std::fs::read_to_string(root.0.join("bindings.json")).unwrap();
    assert!(!journal.contains("assert-empty") && !journal.contains("synthetic-A"));
}

#[test]
fn foreign_keys_and_malformed_durable_ownership_fail_closed() {
    let Fixture { mut project, root } = Fixture::new();
    let mut other = Fixture::for_project("project-b");
    let owner = start(&mut project, "alpha", scope(1), "hold");
    let foreign = start(&mut other.project, "alpha", scope(1), "hold");
    project.revoke("alpha").unwrap();
    other.project.restart().unwrap();
    assert_eq!(owner.thread_id, foreign.thread_id);
    assert_eq!(owner.turn_id, foreign.turn_id);
    assert_eq!(
        project.reconcile("alpha", &foreign.key(), || panic!("foreign key admission")),
        Ok(None)
    );
    assert_eq!(
        project
            .start("alpha", scope(1), NOW, "same", || Ok(ALLOWED))
            .unwrap_err(),
        Error::ReviewRequired
    );
    drop(project);
    let owner = root.0.join("provider/project.id");
    std::fs::write(&owner, "project-b").unwrap();
    assert!(matches!(
        Project::reopen(Path::new(EXECUTABLE), &root.0, PROJECT),
        Err(Error::Denied)
    ));
    std::fs::write(&owner, PROJECT).unwrap();
    let journal_path = root.0.join("bindings.json");
    let mut content: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&journal_path).unwrap()).unwrap();
    let mut forged = content["claims"][0].clone();
    forged["conversation"] = serde_json::json!("beta");
    forged["turn"] = serde_json::json!("turn-other");
    content["claims"].as_array_mut().unwrap().push(forged);
    std::fs::write(journal_path, serde_json::to_vec(&content).unwrap()).unwrap();
    assert!(matches!(
        Project::reopen(Path::new(EXECUTABLE), &root.0, PROJECT),
        Err(Error::Protocol)
    ));
}

#[test]
fn account_rotation_seen_during_reconciliation_retires_other_warm_bindings() {
    let mut fixture = Fixture::new();
    let project = &mut fixture.project;
    start(project, "alpha", scope(1), "same");
    finish(project);
    let unknown = start(project, "beta", scope(1), "hold");
    project.restart().unwrap();
    let changed = Admission {
        account: 3,
        ..ALLOWED
    };
    assert_eq!(
        project.reconcile("beta", &unknown.key(), || Ok(changed)),
        Err(Error::Denied)
    );
    assert_eq!(
        project
            .start("alpha", scope(1), NOW, "same", || Ok(ALLOWED))
            .unwrap_err(),
        Error::ReviewRequired
    );
}

#[test]
fn admission_is_fresh_and_authority_changes_invalidate_retained_context() {
    let mut fixture = Fixture::new();
    let project = &mut fixture.project;
    let first = start(project, "alpha", scope(1), "same");
    finish(project);
    let denied = Admission {
        native_subscription_allowed: false,
        ..ALLOWED
    };
    assert_eq!(
        project
            .start("alpha", scope(1), NOW, "same", || Ok(denied))
            .unwrap_err(),
        Error::Denied
    );
    let changed = Admission {
        account: 3,
        ..ALLOWED
    };
    assert_eq!(
        project
            .start("alpha", scope(1), NOW, "same", || Ok(changed))
            .unwrap_err(),
        Error::ReviewRequired
    );
    let second = project
        .start("alpha", scope(2), NOW, "same", || Ok(changed))
        .unwrap();
    finish(project);
    assert_ne!(second.thread_id, first.thread_id);
    project.revoke("alpha").unwrap();
    assert_eq!(
        project
            .start("alpha", scope(2), NOW, "same", || Ok(changed))
            .unwrap_err(),
        Error::ReviewRequired
    );
    assert_eq!(
        project
            .start("alpha", scope(3), NOW + 60, "same", || panic!(
                "expired admission"
            ))
            .unwrap_err(),
        Error::Denied
    );
}

#[test]
fn revisions_and_history_opt_out_require_a_reviewed_generation() {
    let mut fixture = Fixture::new();
    let project = &mut fixture.project;
    let first = start(project, "alpha", scope(1), "same");
    finish(project);
    let mut changed = scope(1);
    changed.evidence.get_mut("source").unwrap().revision += 1;
    assert_eq!(
        project
            .start("alpha", changed.clone(), NOW, "same", || Ok(ALLOWED))
            .unwrap_err(),
        Error::ReviewRequired
    );
    changed.grant = 2;
    let second = start(project, "alpha", changed.clone(), "same");
    finish(project);
    assert_ne!(first.thread_id, second.thread_id);
    changed.history = false;
    assert_eq!(
        project
            .start("alpha", changed.clone(), NOW, "same", || Ok(ALLOWED))
            .unwrap_err(),
        Error::ReviewRequired
    );
    changed.grant = 3;
    let fresh = start(project, "alpha", changed, "same");
    finish(project);
    assert_ne!(fresh.thread_id, second.thread_id);
}

#[test]
fn retained_history_requires_the_reviewed_transcript_revision() {
    let mut fixture = Fixture::new();
    let project = &mut fixture.project;
    let previous = start(project, "alpha", scope(1), "remember-marker");
    finish(project);
    let mut narrowed = scope(1);
    narrowed.history_revision = 2;
    assert_eq!(
        project
            .start("alpha", narrowed.clone(), NOW, "same", || Ok(ALLOWED))
            .unwrap_err(),
        Error::ReviewRequired
    );
    narrowed.grant = 2;
    let fresh = start(project, "alpha", narrowed, "assert-empty");
    finish(project);
    assert_ne!(fresh.thread_id, previous.thread_id);
}

#[test]
#[ignore = "local fixture benchmark, run explicitly with --ignored --nocapture"]
fn fixture_benchmark() {
    fn summary(label: &str, mut samples: Vec<f64>) {
        samples.sort_by(f64::total_cmp);
        let p95 = (samples.len() * 95).div_ceil(100) - 1;
        println!(
            "{label}: n={} p50={:.3} ms p95={:.3} ms",
            samples.len(),
            samples[samples.len() / 2],
            samples[p95]
        );
    }
    let mut cold = Vec::new();
    let mut fresh = Vec::new();
    let mut warm = Vec::new();
    let mut admission = Vec::new();
    let full_scope = scope(1);
    let replay = format!(
        "same {} {}",
        "history ".repeat(500),
        full_scope.evidence["source"].projection
    );
    let mut request_bytes = 0;
    for _ in 0..21 {
        let mut fixture = Fixture::new();
        let project = &mut fixture.project;
        let begun = Instant::now();
        project.warm_up().unwrap();
        cold.push(begun.elapsed().as_secs_f64() * 1000.0);
        start(project, "alpha", full_scope.clone(), "same");
        finish(project);
        let begun = Instant::now();
        let turn = project
            .start("alpha", full_scope.clone(), NOW, "same", || {
                let check = Instant::now();
                let result = std::hint::black_box(ALLOWED);
                admission.push(check.elapsed().as_secs_f64() * 1000.0);
                Ok(result)
            })
            .unwrap();
        finish(project);
        warm.push(begun.elapsed().as_secs_f64() * 1000.0);
        request_bytes = turn.request_bytes;
        let begun = Instant::now();
        fresh_fixture_turn(Path::new(EXECUTABLE), &replay).unwrap();
        fresh.push(begun.elapsed().as_secs_f64() * 1000.0);
    }
    summary("fixture cold spawn + initialize", cold);
    summary(
        "fixture warm validated turn (including fake admission)",
        warm,
    );
    summary("fixture fresh exec-shaped stdin to terminal", fresh);
    summary("fixture fake admission (timing floor)", admission);
    println!(
        "repr bytes incl newline: warm={request_bytes} replay={}",
        replay.len() + 1
    );
}
