//! Test-only contract for admitting a dispatch on an already running App Server.

use super::*;

#[cfg(windows)]
fn redacted_credit_state(credits: Option<&Value>) -> Value {
    let balance = match credits.and_then(|value| value.get("balance")) {
        None => "missing",
        Some(Value::Null) => "null",
        Some(Value::String(value))
            if value.bytes().any(|byte| byte.is_ascii_digit())
                && value.bytes().filter(|byte| *byte == b'.').count() <= 1
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || byte == b'.') =>
        {
            if value.bytes().any(|byte| matches!(byte, b'1'..=b'9')) {
                "positive"
            } else {
                "zero"
            }
        }
        Some(_) => "malformed",
    };
    json!({
        "hasCredits": credits.and_then(|value| value["hasCredits"].as_bool()),
        "unlimited": credits.and_then(|value| value["unlimited"].as_bool()),
        "balanceState": balance,
        "creditGate": credits.and_then(credit_block).map(BlockReason::code),
    })
}

#[cfg(windows)]
fn redacted_allowance_state(snapshot: &Value) -> Value {
    let below_reserve: Vec<_> = ["primary", "secondary"]
        .into_iter()
        .filter(|key| {
            snapshot[key]["usedPercent"]
                .as_f64()
                .is_some_and(|used| used > 100.0 - MIN_REMAINING_PERCENT)
        })
        .collect();
    json!({
        "windowsBelowReserve": below_reserve,
        "rateLimitReachedReported": snapshot["rateLimitReachedType"].is_string(),
        "spendControlReached": snapshot["spendControlReached"] == true,
    })
}

#[cfg(windows)]
#[test]
#[ignore = "installed CLI read-only account and allowance investigation, no inference"]
fn installed_credit_allowance_trace() {
    let path = trusted_path();
    let environment = environment(&path);
    let binary = locate(&path).expect("installed Codex");
    let scratch = ProbeDirectory::create().expect("scratch directory");
    let launch = || command(&binary, &environment, &scratch.0);
    assert_eq!(cli_version(launch()).as_deref(), Some("0.177.3"));
    let (account, config, requirements, usage, _) =
        app_server_status(launch()).expect("production read-only RPC responses");
    let usage = usage.expect("account/rateLimits/read result");
    let requirements = requirements
        .get("requirements")
        .expect("requirements field");
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock")
        .as_secs() as i64;
    let root = usage["rateLimits"].get("credits");
    let buckets = usage["rateLimitsByLimitId"].as_object();
    let codex = buckets
        .and_then(|rows| rows.get("codex"))
        .and_then(|row| row.get("credits"));
    let other_credit_states: Vec<_> = buckets
        .into_iter()
        .flat_map(|rows| rows.iter())
        .filter(|(name, _)| name.as_str() != "codex")
        .map(|(_, row)| redacted_credit_state(row.get("credits")))
        .collect();
    let associated = usage["accountId"].as_str();
    let account_id = account["account"]["id"].as_str();
    let verdict = usage_block(&usage, &account, now);
    let route = classify(&account, &config["config"], requirements);
    let proof = json!({
        "managedChatgpt": route.0 == Authentication::Chatgpt,
        "nativeRoute": route.1 == Route::NativeChatgpt,
        "restrictionsVerified": restrictive_options_verified(&config, requirements),
        "accountIdentityAvailable": account_identity(&account, Some(&usage)).is_some(),
        "accountIdReported": account_id.is_some(),
        "usageAccountIdReported": associated.is_some(),
        "accountIdsAgreeWhenBothPresent": account_id.zip(associated).map(|(left, right)| left == right),
        "ordinaryUsageAllowed": usage["ordinaryUsageAllowed"].as_bool(),
        "root": redacted_credit_state(root),
        "codexBucket": redacted_credit_state(codex),
        "rootAllowance": redacted_allowance_state(&usage["rateLimits"]),
        "codexBucketAllowance": buckets.and_then(|rows| rows.get("codex")).map(redacted_allowance_state),
        "rootAndCodexCreditMetadataAgree": root.zip(codex).map(|(left, right)| left == right),
        "otherBuckets": other_credit_states,
        "allowanceGate": verdict.map(BlockReason::code),
    });
    println!("guarded exec preflight allowance trace: {proof}");

    // Mutate in memory only. Prove whether these credit fields alone explain
    // the denial and whether the remaining checks would still block.
    let mut control = usage.clone();
    let no_credit = json!({"hasCredits":false,"unlimited":false,"balance":"0"});
    control["rateLimits"]["credits"] = no_credit.clone();
    if let Some(buckets) = control["rateLimitsByLimitId"].as_object_mut() {
        for row in buckets.values_mut() {
            if row.is_object() && !row["credits"].is_null() {
                row["credits"] = no_credit.clone();
            }
        }
    }
    println!(
        "guarded preflight with no-credit fixture substituted in memory: {}",
        usage_block(&control, &account, now)
            .map(BlockReason::code)
            .unwrap_or("allowance checks passed")
    );
}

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
