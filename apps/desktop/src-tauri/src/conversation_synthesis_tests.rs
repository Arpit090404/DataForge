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
fn synthesis_disclosure_rechecks_discuss_preview_and_rejects_unrelated_attachments() {
    let (grant,_) = fixture(false);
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
    context::set(&grant.project,&grant.project_id,&grant.conversation_id,
        vec![preview,context::Selection::Dataset { id:dataset }]).unwrap();
    assert_eq!(disclose().unwrap_err().code,"synthesis_evidence");
    assert_eq!(state(&grant)["model_requests_used"],1);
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
