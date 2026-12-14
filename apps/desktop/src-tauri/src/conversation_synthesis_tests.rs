use super::*;
use crate::investigation::plan;

fn fixture(complete: bool) -> (Grant, Value) {
    let (_,mut grant,_,_,citation,_) = synthetic_progress();
    let project = &grant.project;
    let pid = &grant.project_id;
    let chat = &grant.conversation_id;
    let owner = grant.progress_binding.as_ref().unwrap().investigation_id.clone();
    if complete {
        let state = serde_json::to_value(plan::get_for(project,pid,chat,&owner).unwrap()).unwrap();
        let revision = &state["revisions"][0];
        let first = &revision["steps"][0];
        let draft = serde_json::from_value(json!({
            "schema_version":1,"expected_plan_digest":revision["digest"],"reason":"Totals answer the question",
            "steps":[{"key":"totals","step_id":first["step_id"],"title":first["title"],
                "intended_outcome":first["intended_outcome"],"depends_on":[]}]
        })).unwrap();
        let state = serde_json::to_value(plan::propose_for(project,pid,chat,&owner,draft).unwrap()).unwrap();
        let id = state["drafts"].as_array().unwrap().last().unwrap()["id"].as_str().unwrap();
        plan::decide_for(project,pid,chat,&owner,id,true).unwrap();
    }
    let conn = connected(project,pid).unwrap();
    let binding = plan::progress_binding_for(&conn,pid,chat,&owner).unwrap();
    context::set(project,pid,chat,vec![context::Selection::AnalyticalResult {
        id:binding.completed[0].3.clone().unwrap()
    }]).unwrap();
    grant.mode = ReplyMode::Synthesis;
    grant.text = "Synthesize the saved totals.".into();
    let (markdown,history,evidence) = conversation_markdown_mode_for(Some(project),&conn,pid,chat,
        &grant.text,false,grant.mode,None,Some(&owner)).unwrap();
    assert!(!history && markdown.contains("18.0") && markdown.contains(&binding.revision_id));
    assert!(markdown.contains(&citation) && markdown.len() <= CONTEXT_BYTES);
    grant.markdown = markdown;
    grant.evidence = evidence;
    let claim = |text: &str| json!({"text":text,"evidence_ids":[citation]});
    let reply = json!({"schema_version":1,"purpose":"synthesis","investigation_id":owner,
        "plan_revision_id":binding.revision_id,"sufficient_evidence":true,
        "executive_summary":claim("A led the grouped totals."),
        "findings":[claim("A totaled 18.0 and B totaled 2.0.")],
        "interpretations":[claim("A may warrant closer review.")],
        "limitations":[claim("Only three source rows were analyzed.")],
        "recommendations":[claim("Review additional periods.")]});
    grant.progress_binding = Some(binding);
    (grant,reply)
}

fn response(reply: &Value) -> String {
    format!("```dataforge-investigation\n{reply}\n```")
}

fn state(grant: &Grant) -> Value {
    serde_json::to_value(plan::get_for(&grant.project,&grant.project_id,&grant.conversation_id,
        &grant.progress_binding.as_ref().unwrap().investigation_id).unwrap()).unwrap()
}

fn complete(grant: &Grant, id: &str) -> Result<plan::PlanState> {
    plan::complete_synthesis_for(&grant.project,&grant.project_id,&grant.conversation_id,
        &grant.progress_binding.as_ref().unwrap().investigation_id,id)
}

#[test]
#[ignore = "creates a persistent disposable project for manual native acceptance"]
fn phase_87_native_synthetic_acceptance_fixture() {
    let (root, mut grant, dataset, revision, citation, next_step) = synthetic_progress();
    let sales = root.join("sales.csv");
    fs::write(&sales, "SaleDate,Region,Category,Product,Units,Revenue\n\
2026-01-01,East,Snacks,Chips,2,7\n2026-01-02,East,Drinks,Juice,1,11\n\
2026-01-03,West,Snacks,Chips,1,2\n2026-01-04,North,Drinks,Tea,2,5\n\
2026-01-05,South,Snacks,Nuts,3,9\n2026-01-06,West,Drinks,Water,4,8\n").unwrap();
    crate::register_csv_inner(&grant.project, sales.to_str().unwrap()).unwrap();

    let request = json!({"schema_version":1,"dataset_id":dataset,"request":{
        "kind":"group","filters":null,"sort":[],"group_by":["Category"],
        "aggregations":[{"op":"sum","column":"Amount","alias":"total"}],"limit":10,"offset":0}});
    claim(&grant).unwrap();
    finish(&grant, Ok(progress_response(&revision,&citation,"continue",Some(&next_step),Some(request),None))).unwrap();
    let owner = grant.progress_binding.as_ref().unwrap().investigation_id.clone();
    let saved = state(&grant);
    let recommendation = saved["recommendations"][0]["id"].as_str().unwrap();
    plan::decide_recommendation_for(&grant.project,&grant.project_id,&grant.conversation_id,
        &owner,recommendation,true).unwrap();
    let proposals = proposal::list(&grant.project,&grant.project_id,&grant.conversation_id).unwrap();
    let next = serde_json::to_value(&proposals[1]).unwrap();
    let id = next["id"].as_str().unwrap();
    let binding = next["binding"].as_str().unwrap();
    proposal::decide(&grant.project,&grant.project_id,&grant.conversation_id,
        &grant.token.to_string(),id,binding,true).unwrap();
    let run = serde_json::to_value(proposal::run(&grant.project,&grant.project_id,
        &grant.conversation_id,&grant.token.to_string(),id,binding,
        &crate::analytics::AnalyticsControl::default()).unwrap()).unwrap();
    assert_eq!(run["run_status"],"succeeded");
    let second = crate::evidence::publish_result(&grant.project,
        run["evidence_id"].as_str().unwrap(),"Synthetic_second_totals",
        &crate::analytics::AnalyticsControl::default()).unwrap();
    let second_id = serde_json::to_value(second).unwrap()["result_id"].as_str().unwrap().to_owned();

    let conn = connected(&grant.project,&grant.project_id).unwrap();
    let completed = plan::progress_binding_for(&conn,&grant.project_id,&grant.conversation_id,&owner).unwrap();
    assert_eq!(completed.completed.len(),2);
    let first_id = completed.completed[0].3.as_ref().unwrap().clone();
    context::set(&grant.project,&grant.project_id,&grant.conversation_id,vec![
        context::Selection::AnalyticalResult { id:first_id },
        context::Selection::AnalyticalResult { id:second_id },
    ]).unwrap();
    grant.token = Uuid::new_v4();
    grant.mode = ReplyMode::Synthesis;
    grant.text = "Synthesize the two saved steps.".into();
    grant.progress_binding = Some(completed.clone());
    (grant.markdown,_,grant.evidence) = conversation_markdown_mode_for(Some(&grant.project),&conn,
        &grant.project_id,&grant.conversation_id,&grant.text,false,grant.mode,None,Some(&owner)).unwrap();
    let citations: Vec<String> = grant.evidence.pins.iter().map(|pin|
        serde_json::to_value(pin).unwrap()["evidence_id"].as_str().unwrap().to_owned()).collect();
    assert_eq!(citations.len(),2);
    let reply = json!({"schema_version":1,"purpose":"synthesis","investigation_id":owner,
        "plan_revision_id":completed.revision_id,"sufficient_evidence":true,
        "executive_summary":{"text":"The two saved grouped analyses are available for review.","evidence_ids":citations},
        "findings":[
            {"text":"The first grouped execution completed.","evidence_ids":[citations[0]]},
            {"text":"The second grouped execution completed.","evidence_ids":[citations[1]]}],
        "interpretations":[{"text":"The grouped values warrant comparison.","evidence_ids":citations}],
        "limitations":[{"text":"This synthetic source has three rows.","evidence_ids":citations}],
        "recommendations":[{"text":"Review the registered sales source separately.","evidence_ids":citations}]});
    claim(&grant).unwrap();
    finish(&grant,Ok(response(&reply))).unwrap();
    assert_eq!(state(&grant)["syntheses"][0]["status"],"draft");
    println!("PHASE_87_PROJECT={}",grant.project.display());
}

#[test]
#[ignore = "creates a persistent proposed operation for manual native approval"]
fn phase_87_native_pending_operation_fixture() {
    let (_, grant, dataset, revision) = synthetic_step();
    claim(&grant).unwrap();
    finish(&grant,Ok(step_response(&grant,&dataset,&revision))).unwrap();
    let item = serde_json::to_value(&proposal::list(&grant.project,&grant.project_id,
        &grant.conversation_id).unwrap()[0]).unwrap();
    assert_eq!(item["status"],"pending");
    println!("PHASE_87_PENDING_PROJECT={}",grant.project.display());
}

#[test]
fn synthesis_requires_review_and_preserves_history() {
    let (grant,reply) = fixture(true);
    claim(&grant).unwrap();
    let detail = finish(&grant,Ok(response(&reply))).unwrap();
    let message = detail.messages.last().unwrap();
    assert!(message.text.contains("18.0") && message.text.contains("AI interpretations"));
    let saved = state(&grant);
    let draft = &saved["syntheses"][0];
    assert_eq!(draft["status"],"draft");
    assert_ne!(saved["investigation_status"],"completed");
    assert_eq!(saved["model_requests_used"],2);
    assert_eq!(proposal::list(&grant.project,&grant.project_id,&grant.conversation_id).unwrap().len(),1);
    let id = draft["id"].as_str().unwrap();
    complete(&grant,id).unwrap();
    assert!(complete(&grant,id).is_err());
    let next = plan::create_in_conversation(&grant.project,&grant.project_id,&grant.conversation_id,
        "Next investigation","Compare later periods").unwrap();
    assert!(plan::complete_synthesis_for(&grant.project,&grant.project_id,&grant.conversation_id,
        &next,id).is_err());
    crate::open_project_inner(grant.project.to_str().unwrap()).unwrap();
    let reopened = state(&grant);
    assert_eq!(reopened["investigation_status"],"completed");
    assert_eq!(reopened["syntheses"][0]["status"],"accepted");
    assert_eq!(reopened["syntheses"][0]["id"],id);
    assert_eq!(reopened["revisions"],saved["revisions"]);
    let history = open(&grant.project,&grant.project_id,&grant.conversation_id).unwrap();
    assert_eq!(history.messages.last().unwrap().text,message.text);
    let pins = context::get_evidence_views(&grant.project,&grant.project_id,&grant.conversation_id,
        &grant.token.to_string()).unwrap();
    assert_eq!(pins.len(),1);
}

#[test]
fn synthesis_incomplete_or_insufficient_stays_a_draft() {
    for done in [false,true] {
        let (grant,mut reply) = fixture(done);
        reply["sufficient_evidence"] = json!(!done);
        claim(&grant).unwrap();
        finish(&grant,Ok(response(&reply))).unwrap();
        let saved = state(&grant);
        let draft = &saved["syntheses"][0];
        assert_eq!(draft["complete"],done);
        assert_eq!(draft["sufficient"],!done);
        assert_eq!(complete(&grant,draft["id"].as_str().unwrap()).unwrap_err().code,"synthesis_incomplete");
    }
}

#[test]
fn synthesis_rejects_invalid_citations_operations_and_wrong_owner() {
    for case in 0..5 {
        let (grant,mut reply) = fixture(false);
        match case {
            0 => reply["findings"][0]["evidence_ids"] = json!(["EV-chat-foreign"]),
            1 => reply["interpretations"][0]["evidence_ids"] = json!([]),
            2 => reply["proposals"] = json!([]),
            3 => reply["investigation_id"] = json!("foreign"),
            _ => reply["plan_revision_id"] = json!("old"),
        }
        claim(&grant).unwrap();
        assert_eq!(finish(&grant,Ok(response(&reply))).unwrap_err().code,"synthesis_invalid");
        assert_eq!(state(&grant)["syntheses"],json!([]));
    }
}

#[test]
fn synthesis_rechecks_results_at_publication_and_completion() {
    for published in [false,true] {
        let (grant,reply) = fixture(true);
        claim(&grant).unwrap();
        if published { finish(&grant,Ok(response(&reply))).unwrap(); }
        let result = grant.progress_binding.as_ref().unwrap().completed[0].3.as_ref().unwrap();
        crate::named_results::release(&grant.project,result).unwrap();
        if published {
            let saved = state(&grant);
            assert!(complete(&grant,saved["syntheses"][0]["id"].as_str().unwrap()).is_err());
            assert_eq!(state(&grant)["syntheses"][0]["status"],"draft");
        } else {
            assert!(finish(&grant,Ok(response(&reply))).is_err());
            assert_eq!(state(&grant)["syntheses"],json!([]));
        }
    }
}

#[test]
fn cp8_synthesis_pins_only_selected_completed_results_and_preserves_other_context() {
    let (mut grant,reply) = fixture(false);
    let binding = grant.progress_binding.as_ref().unwrap();
    let conn = connected(&grant.project,&grant.project_id).unwrap();
    let preview = context::Selection::AnalyticalResult { id:binding.completed[0].1.clone() };
    let disclose = || conversation_markdown_mode_for(Some(&grant.project),&conn,&grant.project_id,
        &grant.conversation_id,&grant.text,false,grant.mode,None,Some(&binding.investigation_id));
    context::set(&grant.project,&grant.project_id,&grant.conversation_id,vec![preview.clone()]).unwrap();
    assert!(disclose().unwrap().0.contains("18.0"));
    assert!(claim(&grant).is_err());
    let dataset: String = conn.query_row("SELECT dataset_id FROM conversation_proposals WHERE execution_id=?1",
        [&binding.completed[0].1],|row|row.get(0)).unwrap();
    let source = context::Selection::Dataset { id:dataset };
    let saved = context::persistent::add(&grant.project,&grant.project_id,&grant.conversation_id,source.clone(),0).unwrap();
    let unrelated = context::Selection::AnalyticalResult { id:Uuid::new_v4().to_string() };
    let preserved = vec![source, unrelated];
    context::set(&grant.project,&grant.project_id,&grant.conversation_id,preserved.clone()).unwrap();
    assert_eq!(disclose().unwrap_err().code,"synthesis_evidence");
    assert_eq!(state(&grant)["model_requests_used"],1);

    let selected = context::Selection::AnalyticalResult { id:binding.completed[0].3.clone().unwrap() };
    let mut attachments = preserved.clone();
    attachments.push(selected.clone());
    context::set(&grant.project,&grant.project_id,&grant.conversation_id,attachments).unwrap();
    let (markdown, _, evidence) = disclose().unwrap();
    assert_eq!(evidence.pins.len(), 1);
    assert_eq!(serde_json::to_value(&evidence.pins[0]).unwrap()["selection"], json!(selected));
    grant.markdown = markdown;
    grant.evidence = evidence;
    claim(&grant).unwrap();
    finish(&grant,Ok(response(&reply))).unwrap();
    assert_eq!(state(&grant)["syntheses"][0]["status"],"draft");
    assert_eq!(context::get(&grant.project,&grant.project_id,&grant.conversation_id).unwrap(),preserved);
    let current = context::persistent::list(&grant.project,&grant.project_id,&grant.conversation_id).unwrap();
    assert_eq!(serde_json::to_value(current).unwrap(),serde_json::to_value(saved).unwrap());
}

#[test]
fn synthesis_cancelled_last_request_cannot_publish_or_retry() {
    let (grant,reply) = fixture(false);
    let conn = connected(&grant.project,&grant.project_id).unwrap();
    for index in 2..8 {
        let id = Uuid::new_v4().to_string();
        conn.execute("INSERT INTO conversation_turns(id,conversation_id,sequence,status,created_at,updated_at)
            VALUES(?1,?2,?3,'failed',?4,?4)",params![id,grant.conversation_id,index,now()]).unwrap();
        plan::claim_request(&conn,&grant.conversation_id,&id).unwrap();
    }
    claim(&grant).unwrap();
    conn.execute("UPDATE conversation_turns SET status='cancel_requested' WHERE id=?1",
        [grant.token.to_string()]).unwrap();
    finish(&grant,Ok(response(&reply))).unwrap();
    assert_eq!(state(&grant)["syntheses"],json!([]));
    assert_eq!(claim(&grant).unwrap_err().code,"plan_request_limit");
}
