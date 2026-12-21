//! Test-only contract for admitting a dispatch on an already running App Server.

use super::*;

/// A warm child is never the source of fresh subscription admission. A real
/// adapter must separately verify its effective configuration and identity.
fn admit_warm_dispatch(
    bound: &ConversationIdentity,
    model: &str,
    effort: &str,
    read_fresh: impl FnOnce() -> Result<Diagnostic>,
) -> Result<()> {
    let current = chat_admission(&read_fresh()?, model, effort)?;
    if &current != bound {
        return Err(storage_identity_error());
    }
    Ok(())
}

#[test]
fn warm_dispatch_uses_the_guarded_exec_gate_for_each_attempt() {
    let selected = "fixture-model";
    let fixed = || synthetic_diagnostic(Some("account-a"), "harness-a", selected, None);
    let bound = chat_admission(&fixed(), selected, "low").unwrap();

    let mut probes = 0;
    let mut dispatch = |diagnostic| {
        admit_warm_dispatch(&bound, selected, "low", || {
            probes += 1;
            Ok(diagnostic)
        })
    };
    dispatch(fixed()).unwrap();
    for block in [
        BlockReason::AuthenticationRequired,
        BlockReason::AccountUnavailable,
        BlockReason::SubscriptionRouteRequired,
        BlockReason::ConfigurationUnsupported,
        BlockReason::UsageMissing,
        BlockReason::UsageStale,
        BlockReason::AllowanceLow,
        BlockReason::PurchasedCreditsAvailable,
    ] {
        let diagnostic =
            synthetic_diagnostic(Some("account-a"), "harness-a", selected, Some(block));
        assert_eq!(dispatch(diagnostic).unwrap_err().code, block.code());
    }
    let mut missing_catalog = fixed();
    missing_catalog.catalog_status = CatalogStatus::Unavailable;
    assert_eq!(
        dispatch(missing_catalog).unwrap_err().code,
        BlockReason::ModelCatalogUnavailable.code()
    );

    for (account, harness) in [
        (Some("account-b"), "harness-a"),
        (Some("account-a"), "harness-b"),
        (None, "harness-a"),
    ] {
        let diagnostic = synthetic_diagnostic(account, harness, selected, None);
        assert_eq!(
            dispatch(diagnostic).unwrap_err().code,
            "conversation_provider_identity"
        );
    }
    assert_eq!(probes, 13);

    assert_eq!(
        admit_warm_dispatch(&bound, selected, "low", || {
            Err(error(
                "fixture_unavailable",
                "The independent diagnostic failed.",
            ))
        })
        .unwrap_err()
        .code,
        "fixture_unavailable"
    );
    assert_eq!(
        admit_warm_dispatch(&bound, selected, "max", || Ok(fixed()))
            .unwrap_err()
            .code,
        "conversation_provider_model"
    );
    assert_eq!(
        admit_warm_dispatch(&bound, "unreported-model", "low", || Ok(fixed()))
            .unwrap_err()
            .code,
        "conversation_provider_model"
    );
}

#[cfg(windows)]
#[test]
#[ignore = "installed CLI and managed subscription metadata, no inference"]
fn installed_guarded_exec_admission_read_only() {
    // Both calls use the same fresh independent diagnostic as dispatched Chat.
    // Never print Diagnostic, ConversationIdentity, model catalog, or raw metadata.
    let first = probe().expect("first read-only production diagnostic");
    assert_eq!(first.version.as_deref(), Some("0.177.3"), "pilot CLI pin");
    let selection = first.models.iter().find_map(|model| {
        model
            .guarded_efforts
            .first()
            .map(|effort| (model.model.as_str(), effort.as_str()))
    });
    let second = probe().expect("second read-only production diagnostic");
    assert_eq!(second.version.as_deref(), Some("0.177.3"), "pilot CLI pin");
    for (index, diagnostic) in [&first, &second].into_iter().enumerate() {
        let (model, effort) = selection.unwrap_or(("", ""));
        let verdict = chat_admission(diagnostic, model, effort)
            .map(|_| "admitted")
            .unwrap_or_else(|app_error| app_error.code);
        println!("fresh guarded diagnostic {}: {verdict}", index + 1);
    }
}
