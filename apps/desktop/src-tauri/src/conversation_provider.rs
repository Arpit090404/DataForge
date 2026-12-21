use std::{
    fs,
    path::{Path, PathBuf},
    sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex},
    time::{Duration, Instant},
};

use rusqlite::Transaction;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::*;
use super::trace::TraceActivity;
use crate::{
    audit::advisory::{self, codex::{self, ConversationIdentity}, stream},
};

const GRANT_TTL: Duration = Duration::from_secs(300);
#[path = "conversation_synthesis.rs"]
mod synthesis;
#[path = "conversation_native.rs"]
mod native;
pub(crate) use native::create_native_tables;
pub(crate) fn native_transport_selected() -> bool { native::selected() }
pub(crate) fn retire_native(project: &Path, conversation: &str) -> Result<()> { native::retire(project, conversation) }
const RECIPIENT: &str = "OpenAI ChatGPT through the installed Codex CLI";
const CONTEXT_BYTES: usize = 48 * 1024;
const MAX_ANSWER_BYTES: usize = 64 * 1024;
const INTRO: &str = "# DataForge conversation\nReply to the latest user message. Earlier messages are conversation context. Do not use tools.\n\n";
const ACTION_INTRO: &str = "# DataForge conversation\nReply to the requested investigation action. Earlier messages are conversation context. Do not use tools.\n\n";
const PROPOSAL_INSTRUCTIONS: &str = "## Optional analytical proposals\n\nOnly propose an operation for a selected dataset record whose status is current and whose cached_schema lists the columns. Use that record's dataset_id and exact column names. The host will validate the source and every parameter; a proposal never runs automatically. Supported request kinds: rows (filtered/sorted row view) and group (group_by columns with count, sum, average, min, max, or distinct_count aggregations). Filters use {\"op\":\"eq|ne|gt|lt|ge|le|contains\",\"column\":\"name\",\"value\":\"text\"}, {\"op\":\"is_null|is_not_null\",\"column\":\"name\"}, or and/or conditions. Sort entries have column, direction asc/desc, and nulls first/last. Use a bounded limit and offset. Never emit SQL or Python.\n\nIf proposing, return only a fenced dataforge-response JSON object with schema_version 1, answer (ordinary Markdown), and proposals (up to eight objects, each with schema_version 1, dataset_id, and request). A request has kind, filters (or null), sort, group_by, aggregations, limit, and offset (or null). Example JSON body: {\"schema_version\":1,\"answer\":\"I can inspect the rows.\",\"proposals\":[{\"schema_version\":1,\"dataset_id\":\"<selected dataset_id>\",\"request\":{\"kind\":\"rows\",\"filters\":null,\"sort\":[],\"group_by\":[],\"aggregations\":[],\"limit\":50,\"offset\":0}}]}. Replace the placeholder dataset ID. Answer directly from verified evidence when possible. Use the same frame with proposals: [] for a direct answer, and cite selected evidence IDs for data claims. If calculation is required and no valid typed proposal is warranted, use proposals: [] and include analysis_needed: {\"reason\":\"A short plain-text reason under 320 bytes\"}. Keep answer nonempty; the app presents the Analyze action. Never promise future execution or imply a calculation ran without a disclosed result. If adequate evidence is unavailable, say so. Never invent numerical results.\n\n";
const ANALYZE_INSTRUCTIONS: &str = "## Analyst-requested typed analysis\n\nThe analyst selected Analyze. For a supported calculation, return one or more valid typed proposals instead of directions for how the analyst could perform it. Use only a selected current dataset and its exact cached_schema column names and dataset_id. For revenue by a category, group by the category column and sum the numeric revenue column. Do not invent columns, SQL, Python, or numeric results. A proposal does not execute; the analyst separately approves and runs it. Return only a fenced dataforge-response JSON object with schema_version 1, a concise Markdown answer, and a nonempty proposals array. Each proposal has schema_version 1, dataset_id, and request. The request uses kind group or rows, filters (or null), sort, group_by, aggregations, limit, and offset (or null). Group aggregations support count, sum, average, min, max, and distinct_count. Example: {\"schema_version\":1,\"answer\":\"I prepared a grouped revenue summary for your approval.\",\"proposals\":[{\"schema_version\":1,\"dataset_id\":\"<selected dataset_id>\",\"request\":{\"kind\":\"group\",\"filters\":null,\"sort\":[],\"group_by\":[\"<exact category column>\"],\"aggregations\":[{\"op\":\"sum\",\"column\":\"<exact numeric revenue column>\",\"alias\":\"total_revenue\"}],\"limit\":50,\"offset\":0}}]}. Cite selected evidence IDs for claims about the source.\n\n";
const PLAN_INSTRUCTIONS: &str = "## Investigation plan request\n\nPropose an inert, ordered analytical plan for the objective below. Use only explicitly selected evidence. Current selected dataset records include exact cached_schema columns. Supported step capabilities are rows, group, and evidence_review. rows and group require the exact dataset_id of a selected current dataset with cached_schema. evidence_review needs no dataset_id. Do not claim an operation ran, invent results, or emit SQL or Python. Dependencies may refer only to earlier step keys. Return only a fenced dataforge-investigation JSON object with schema_version 1, purpose \"plan\", answer (concise Markdown), and plan_draft. plan_draft has schema_version 1, expected_plan_digest (exact value below or null), reason, and 1–12 steps. Each step has key, step_id (null for a new plan), title, intended_outcome, depends_on (earlier keys), capability (rows, group, or evidence_review), and dataset_id (exact selected ID for rows/group, null for evidence_review). This proposes a draft only; the analyst separately reviews and accepts it. Cite selected evidence IDs for claims about the source.\n\n";

const STEP_INSTRUCTIONS: &str = "## Investigation step operation request\n\nSuggest one typed rows or group analytical operation for the accepted plan step below. Use only a current selected dataset and exact cached_schema column names. Do not emit SQL, Python, numeric results, or execution claims. Earlier dependency evidence IDs identify completed steps but their result data is not disclosed unless explicitly selected below. Return only a fenced dataforge-investigation JSON object with schema_version 1, purpose \"step_proposal\", the exact plan_revision_id and step_id below, answer (concise Markdown), and proposals (exactly one version 1 dataset_id/request object). A request has kind rows or group, filters (or null), sort, group_by, aggregations, limit, and offset. Filters support eq, ne, gt, lt, ge, le, contains, is_null, is_not_null, and/or; sorting supports asc/desc and nulls first/last; group aggregations support count, sum, average, min, max, distinct_count. Example JSON body: {\"schema_version\":1,\"purpose\":\"step_proposal\",\"plan_revision_id\":\"<exact revision ID>\",\"step_id\":\"<exact step ID>\",\"answer\":\"I prepared a grouped summary for review.\",\"proposals\":[{\"schema_version\":1,\"dataset_id\":\"<selected dataset ID>\",\"request\":{\"kind\":\"group\",\"filters\":null,\"sort\":[],\"group_by\":[\"<exact category column>\"],\"aggregations\":[{\"op\":\"sum\",\"column\":\"<exact numeric column>\",\"alias\":\"total\"}],\"limit\":50,\"offset\":0}}]}. Replace all placeholders with disclosed IDs and column names. Approval and Run are separate analyst actions. Cite only selected evidence IDs for source claims.\n\n";
const PROGRESS_INSTRUCTIONS: &str = "## Investigation progress recommendation\n\nEvaluate the accepted plan using only the explicitly selected current analytical results below. Explain how the recommendation serves the bound investigation objective. Any continuation or revision must keep that objective, and conclusion must address it directly. Return only a fenced dataforge-investigation JSON object with schema_version 1, purpose \"progress\", the exact plan_revision_id below, answer (concise Markdown), and recommendation. Recommendation has kind continue, revise, or conclude; rationale (concise Markdown with exact selected result citations); evidence_ids (one or more exact cited selected result IDs); target_step_id (eligible accepted step ID for continue, null otherwise); proposal (optional version 1 dataset_id/request object for continue only); and plan_draft (version 1 revision draft for revise only, null otherwise). An optional next proposal uses kind rows/group, filters, sort, group_by, aggregations, limit, and offset and only a selected current dataset and cached_schema columns. A revision draft uses the same steps contract as a plan suggestion, with exact expected_plan_digest. Do not invent data, cite unselected evidence, emit SQL/Python, approve a proposal, run analysis, or complete the investigation. A recommendation is inert until the analyst reviews it.\n\n";

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ReplyMode { Ask, Analyze, Plan, StepProposal, Progress, Synthesis }

impl ReplyMode {
    fn purpose(self) -> &'static str {
        self.planned_purpose().unwrap_or(match self { Self::Analyze => "analyze", _ => "ask" })
    }
    fn planned_purpose(self) -> Option<&'static str> {
        match self { Self::Plan=>Some("plan"), Self::StepProposal=>Some("step_proposal"),
            Self::Progress=>Some("progress"), Self::Synthesis=>Some("synthesis"), Self::Ask|Self::Analyze=>None }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProgressReply { schema_version:u32, purpose:String, plan_revision_id:String, answer:String,
    recommendation: ProgressRecommendation }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProgressRecommendation { kind:crate::investigation::plan::RecommendationKind, rationale:String,
    evidence_ids:Vec<String>, target_step_id:Option<String>, proposal:Option<Value>, plan_draft:Option<Value> }

fn parse_progress_reply(raw: &str, evidence: &context::EvidenceContext,
    binding: &crate::investigation::plan::ProgressBinding, conn: &rusqlite::Connection, project_id: &str)
    -> Result<(String,ProgressRecommendation)> {
    let normalized = raw.replace("\r\n","\n");
    let body = normalized.trim().strip_prefix("```dataforge-investigation\n")
        .and_then(|value| value.strip_suffix("\n```"))
        .ok_or_else(|| error("conversation_progress_response","The model did not return a typed recommendation."))?;
    let reply: ProgressReply = serde_json::from_str(body)
        .map_err(|_| error("conversation_progress_response","The model returned a malformed recommendation."))?;
    if reply.schema_version != 1 || reply.purpose != "progress" || reply.plan_revision_id != binding.revision_id ||
        reply.answer.trim().is_empty() || reply.recommendation.rationale.trim().is_empty() ||
        reply.recommendation.evidence_ids.is_empty() || reply.recommendation.evidence_ids.len() > 8 ||
        !evidence.citations_are_selected(&reply.answer) || !evidence.citations_are_selected(&reply.recommendation.rationale) {
        return Err(error("conversation_progress_response","The recommendation is unsupported or cites undisclosed evidence."));
    }
    let mut seen = std::collections::HashSet::new();
    for id in &reply.recommendation.evidence_ids {
        let mut grounded = false;
        for (_,execution,_,_) in &binding.completed {
            if evidence.current_result_for_execution(conn,project_id,execution)?.as_deref() == Some(id) { grounded = true; break; }
        }
        if !seen.insert(id) || !reply.recommendation.rationale.contains(&format!("[{id}]")) || !grounded {
            return Err(error("conversation_progress_evidence","Cite a current, selected result from a completed step."));
        }
    }
    if reply.recommendation.kind != crate::investigation::plan::RecommendationKind::Continue &&
        reply.recommendation.proposal.is_some() ||
        reply.recommendation.kind != crate::investigation::plan::RecommendationKind::Revise &&
        reply.recommendation.plan_draft.is_some() {
        return Err(error("conversation_progress_response","The recommendation includes an incompatible action."));
    }
    Ok((reply.answer,reply.recommendation))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StepReply {
    schema_version: u32,
    purpose: String,
    plan_revision_id: String,
    step_id: String,
    answer: String,
    proposals: Vec<Value>,
}

fn parse_step_reply(raw: &str, evidence: &context::EvidenceContext,
    binding: &crate::investigation::plan::StepBinding) -> Result<(String, Value)> {
    let normalized = raw.replace("\r\n", "\n");
    let body = normalized.trim().strip_prefix("```dataforge-investigation\n")
        .and_then(|body| body.strip_suffix("\n```"))
        .ok_or_else(|| error("conversation_step_response", "The model returned advice without a typed step proposal."))?;
    let reply: StepReply = serde_json::from_str(body)
        .map_err(|_| error("conversation_step_response", "The model returned a malformed step proposal."))?;
    if reply.schema_version != 1 || reply.purpose != "step_proposal" ||
        reply.plan_revision_id != binding.revision_id || reply.step_id != binding.step_id ||
        reply.answer.trim().is_empty() || reply.proposals.len() != 1 ||
        !evidence.citations_are_selected(&reply.answer) {
        return Err(error("conversation_step_response", "The model returned a mismatched, unsupported, or ungrounded step proposal."));
    }
    Ok((reply.answer, reply.proposals.into_iter().next().ok_or_else(storage_error)?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanReply {
    schema_version: u32,
    purpose: String,
    answer: String,
    plan_draft: PlanDraftReply,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanDraftReply {
    schema_version: u32,
    expected_plan_digest: Option<String>,
    reason: String,
    steps: Vec<PlanStepReply>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanStepReply {
    key: String,
    step_id: Option<String>,
    title: String,
    intended_outcome: String,
    depends_on: Vec<String>,
    capability: PlanCapability,
    dataset_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum PlanCapability { Rows, Group, EvidenceReview }

fn parse_plan_reply(raw: &str, evidence: &context::EvidenceContext) -> Result<(String, crate::investigation::plan::DraftInput)> {
    let normalized = raw.replace("\r\n", "\n");
    let body = normalized.trim().strip_prefix("```dataforge-investigation\n")
        .and_then(|body| body.strip_suffix("\n```"))
        .ok_or_else(|| error("conversation_plan_response", "The model did not return a structured investigation plan. No draft was saved."))?;
    let reply: PlanReply = serde_json::from_str(body)
        .map_err(|_| error("conversation_plan_response", "The model returned a malformed investigation plan. No draft was saved."))?;
    if reply.schema_version != 1 || reply.purpose != "plan" || reply.answer.trim().is_empty() ||
        reply.answer.len() > MAX_ANSWER_BYTES || reply.plan_draft.steps.is_empty() || reply.plan_draft.steps.len() > 12 {
        return Err(error("conversation_plan_response", "The model returned an unsupported or oversized investigation plan. No draft was saved."));
    }
    if !evidence.citations_are_selected(&reply.answer) || !evidence.citations_are_selected(&reply.plan_draft.reason) {
        return Err(error("conversation_plan_citation", "The plan cited evidence outside this disclosed turn. No draft was saved."));
    }
    let mut steps = Vec::with_capacity(reply.plan_draft.steps.len());
    for step in reply.plan_draft.steps {
        if !evidence.citations_are_selected(&step.title) || !evidence.citations_are_selected(&step.intended_outcome) {
            return Err(error("conversation_plan_citation", "The plan cited evidence outside this disclosed turn. No draft was saved."));
        }
        match step.capability {
            PlanCapability::Rows | PlanCapability::Group if !step.dataset_id.as_deref()
                .is_some_and(|id| evidence.has_plan_dataset(id)) =>
                return Err(error("conversation_plan_capability", "A plan step referred to a dataset outside the selected current schema context. No draft was saved.")),
            PlanCapability::EvidenceReview if step.dataset_id.is_some() =>
                return Err(error("conversation_plan_capability", "An evidence review step cannot claim a dataset operation. No draft was saved.")),
            _ => (),
        }
        steps.push(serde_json::json!({"key":step.key,"step_id":step.step_id,"title":step.title,
            "intended_outcome":step.intended_outcome,"depends_on":step.depends_on}));
    }
    let draft = serde_json::from_value(serde_json::json!({"schema_version":reply.plan_draft.schema_version,
        "expected_plan_digest":reply.plan_draft.expected_plan_digest,"reason":reply.plan_draft.reason,"steps":steps}))
        .map_err(|_| error("conversation_plan_response", "The model returned invalid plan steps. No draft was saved."))?;
    Ok((reply.answer, draft))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StructuredReply {
    schema_version: u32,
    answer: String,
    proposals: Vec<Value>,
    analysis_needed: Option<super::handoff::AnalysisNeeded>,
}

fn parse_reply(raw: &str, mode: ReplyMode) -> Result<(String, Vec<Value>, bool, Option<String>)> {
    let normalized = raw.replace("\r\n", "\n");
    let framed = normalized.trim();
    let Some(body) = framed.strip_prefix("```dataforge-response\n").and_then(|body| body.strip_suffix("\n```")) else {
        return if mode == ReplyMode::Ask { Ok((raw.to_owned(), Vec::new(), false, None)) }
            else { Err(error("conversation_analyze_response", "Analyze returned advice without a structured analytical proposal. No operation was saved.")) };
    };
    let Ok(reply) = serde_json::from_str::<StructuredReply>(body) else {
        return if mode == ReplyMode::Ask { Ok((raw.to_owned(), Vec::new(), false, None)) }
            else { Err(error("conversation_analyze_response", "Analyze returned a malformed proposal response. No operation was saved.")) };
    };
    if reply.schema_version != 1 || reply.proposals.len() > 8 || reply.answer.trim().is_empty() {
        return if mode == ReplyMode::Ask { Ok((raw.to_owned(), Vec::new(), false, None)) }
            else { Err(error("conversation_analyze_response", "Analyze returned an unsupported proposal response. No operation was saved.")) };
    }
    if let Some(needed) = reply.analysis_needed {
        if mode != ReplyMode::Ask {
            return Err(error("conversation_analyze_response", "Analyze returned a handoff instead of a typed proposal."));
        }
        if !reply.proposals.is_empty() { return Ok((raw.to_owned(), Vec::new(), false, None)); }
        let Some(reason) = needed.reason() else { return Ok((reply.answer, Vec::new(), false, None)); };
        return Ok(("This question needs a calculation.".into(), Vec::new(), true, Some(reason)));
    }
    if mode == ReplyMode::Analyze && reply.proposals.is_empty() {
        return Err(error("conversation_analyze_response", "Analyze returned no analytical proposal. No operation was saved."));
    }
    Ok((reply.answer, reply.proposals, true, None))
}

struct Grant {
    token: Uuid,
    project: PathBuf,
    project_id: String,
    conversation_id: String,
    expires: Instant,
    text: String,
    handoff_turn_id: Option<String>,
    model: String,
    effort: String,
    identity: Option<ConversationIdentity>,
    markdown: String,
    evidence: context::EvidenceContext,
    replace: bool,
    mode: ReplyMode,
    request_origin: RequestOrigin,
    plan_binding: Option<crate::investigation::plan::RequestBinding>,
    step_binding: Option<crate::investigation::plan::StepBinding>,
    progress_binding: Option<crate::investigation::plan::ProgressBinding>,
    scoped: Option<ScopedPrepared>,
}

struct ScopedPrepared {
    session: super::grants::ProjectSession,
    grant_id: String,
    provider: super::grants::ProviderBinding,
    resources: Vec<super::grants::ResourceScope>,
    history_policy: &'static str,
    evidence_digest: String,
}

impl Grant {
    fn planned_identity(&self) -> Result<Option<(String,Option<String>,Option<String>)>> {
        let found = match self.mode {
            ReplyMode::Plan => self.plan_binding.as_ref().map(|b|
                (b.investigation_id.clone(),b.plan_revision_id.clone(),b.plan_digest.clone())),
            ReplyMode::StepProposal => self.step_binding.as_ref().map(|b|
                (b.investigation_id.clone(),Some(b.revision_id.clone()),Some(b.revision_digest.clone()))),
            ReplyMode::Progress | ReplyMode::Synthesis => self.progress_binding.as_ref().map(|b|
                (b.investigation_id.clone(),Some(b.revision_id.clone()),Some(b.revision_digest.clone()))),
            ReplyMode::Ask | ReplyMode::Analyze => None,
        };
        let count = usize::from(self.plan_binding.is_some()) + usize::from(self.step_binding.is_some())
            + usize::from(self.progress_binding.is_some());
        if count != usize::from(self.mode.planned_purpose().is_some()) ||
            (self.mode.planned_purpose().is_some() && found.is_none()) {
            return Err(error("plan_binding_invalid", "This turn has an inconsistent investigation binding."));
        }
        Ok(found)
    }
}

#[derive(Serialize)]
pub(crate) struct Preview {
    token: Uuid,
    model: String,
    effort: String,
    text: String,
    recipient: &'static str,
    includes_history: bool,
    evidence: Vec<context::EvidenceNotice>,
    preparation_ms: u64,
    evidence_preparation_ms: u64,
}

#[derive(Serialize, Clone)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Progress {
    Waiting,
    Stage { stage: &'static str },
    Activity { activity: TraceActivity },
    Timing { phase: &'static str, elapsed_ms: u64 },
    Progress { text: String },
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

struct Running {
    token: Uuid,
    project: PathBuf,
    project_id: String,
    conversation_id: String,
    cancel: Arc<AtomicBool>,
}

#[derive(Default)]
struct Control {
    grant: Option<Grant>,
    running: Option<Running>,
    closing: bool,
}

static CONTROL: Mutex<Control> = Mutex::new(Control { grant: None, running: None, closing: false });

struct Active<'a>(&'a Mutex<Control>);

impl Drop for Active<'_> {
    fn drop(&mut self) {
        if let Ok(mut state) = self.0.lock() {
            state.running = None;
        }
    }
}

fn production_gate() -> Result<()> {
    if !cfg!(windows) {
        return Err(error("conversation_provider_unverified", "Codex Chat is verified on Windows. You can still save messages locally."));
    }
    Ok(())
}

fn consent_required() -> crate::AppError {
    error("conversation_consent_required", "Review and approve a fresh disclosure for this exact message.")
}

fn provider_error() -> crate::AppError {
    error("conversation_provider_error", "The Codex CLI connection or protocol check failed.")
}

pub(crate) fn create_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS conversation_provider_threads (
            conversation_id TEXT PRIMARY KEY REFERENCES conversations(id) ON DELETE CASCADE,
            thread_id TEXT NOT NULL UNIQUE,
            harness TEXT NOT NULL,
            account_digest BLOB NOT NULL CHECK(length(account_digest)=32),
            model TEXT NOT NULL,
            history_digest BLOB NOT NULL CHECK(length(history_digest)=32),
            reusable INTEGER NOT NULL CHECK(reusable IN (0,1))
        );"
    ).map_err(|_| storage_error())
}

pub(crate) fn recover(conn: &Connection) -> Result<()> {
    // App Server bindings are retained for existing projects and unused by exec.
    conn.execute(
        "UPDATE conversation_turns
         SET status=CASE WHEN status='prepared' THEN 'interrupted' ELSE 'outcome_unknown' END,updated_at=?1
         WHERE status IN ('prepared','running','cancel_requested')",
        [now()],
    ).map_err(|_| storage_error())?;
    Ok(())
}

fn ensure_capacity(conn: &Connection, id: &str) -> Result<()> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM conversation_messages WHERE conversation_id=?1",
        [id], |row| row.get(0),
    ).map_err(|_| storage_error())?;
    if count > MAX_MESSAGES - 2 {
        return Err(error("conversation_message_limit", "This conversation needs room for a question and answer. Start a new conversation."));
    }
    Ok(())
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(project: &Path) -> Result<Self> {
        let root = fs::canonicalize(std::env::temp_dir()).map_err(|_| storage_error())?;
        if root.starts_with(fs::canonicalize(project).map_err(|_| storage_error())?) {
            return Err(error("conversation_provider_scratch", "The Codex scratch directory must be outside the project."));
        }
        let path = root.join(format!("dataforge-chat-{}", Uuid::new_v4()));
        fs::create_dir(&path).map_err(|_| storage_error())?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}

fn conversation_markdown(conn: &Connection, project_id: &str, id: &str, question: &str, omit_history: bool)
    -> Result<(String, bool, context::EvidenceContext)>
{
    conversation_markdown_mode(None, conn, project_id, id, question, omit_history, ReplyMode::Ask, None)
}

fn conversation_markdown_mode(project: Option<&Path>, conn: &Connection, project_id: &str, id: &str,
    question: &str, omit_history: bool, mode: ReplyMode, target_step_id: Option<&str>)
    -> Result<(String, bool, context::EvidenceContext)>
{
    conversation_markdown_mode_for(project,conn,project_id,id,question,omit_history,mode,target_step_id,None)
}

fn conversation_markdown_mode_for(project: Option<&Path>, conn: &Connection, project_id: &str, id: &str,
    question: &str, omit_history: bool, mode: ReplyMode, target_step_id: Option<&str>,
    investigation_id: Option<&str>) -> Result<(String, bool, context::EvidenceContext)>
{
    conversation_markdown_mode_for_origin(project,conn,project_id,id,question,omit_history,mode,target_step_id,
        investigation_id,RequestOrigin::Analyst,None)
}

fn conversation_markdown_mode_for_origin(project: Option<&Path>, conn: &Connection, project_id: &str, id: &str,
    question: &str, omit_history: bool, mode: ReplyMode, target_step_id: Option<&str>,
    investigation_id: Option<&str>, request_origin: RequestOrigin, handoff_turn_id: Option<&str>) -> Result<(String, bool, context::EvidenceContext)>
{
    let (markdown, history, evidence, _) = compose_disclosure(project, conn, project_id, id,
        question, omit_history, mode, target_step_id, investigation_id, request_origin, handoff_turn_id)?;
    Ok((markdown, history, evidence))
}

fn quoted_section(role: &str, text: &str) -> String {
    let mut block = format!("## {role}\n\n");
    for line in text.split('\n') {
        block.push_str("    ");
        block.push_str(line);
        block.push('\n');
    }
    block.push('\n');
    block
}

fn compose_disclosure(project: Option<&Path>, conn: &Connection, project_id: &str, id: &str,
    question: &str, omit_history: bool, mode: ReplyMode, target_step_id: Option<&str>,
    investigation_id: Option<&str>, request_origin: RequestOrigin, handoff_turn_id: Option<&str>)
    -> Result<(String, bool, context::EvidenceContext, native::Disclosure)>
{
    let intro = if request_origin == RequestOrigin::PlanTool { ACTION_INTRO } else { INTRO };
    let handoff_instructions = handoff_turn_id.map(|_| "## Analyze an earlier Ask question\n\nInterpret the original analyst question using any earlier messages below and the current disclosed evidence.\n\n").unwrap_or("");
    const HISTORY_LIMITATION: &str = "Older conversation messages were omitted to fit the context limit.\n\n";

    let omit_history = omit_history || matches!(mode, ReplyMode::Plan | ReplyMode::Progress | ReplyMode::Synthesis);
    let (display_question, mut mentioned) = super::mentions::resolve(conn, project_id, question)?;
    let latest = quoted_section(if request_origin == RequestOrigin::PlanTool { "Requested investigation action" }
        else { "Latest user message" }, &display_question);
    let mut synthesis_binding = None;
    let plan_context = if mode == ReplyMode::Plan {
        let binding = if let Some(investigation_id) = investigation_id {
            crate::investigation::plan::request_binding_for(conn,project_id,id,investigation_id)?
        } else { crate::investigation::plan::request_binding(conn, project_id, id)? };
        let (objective, resources) = super::mentions::resolve(conn, project_id, &binding.objective)?;
        mentioned.extend(resources);
        format!("## Current investigation objective\n\nInvestigation ID: {}\n    {}\n\nObjective revision: {}\nAccepted plan revision ID: {}\nAccepted plan digest: {}\nAccepted steps: {}\n\n",
            binding.investigation_id,objective.replace('\n', "\n    "), binding.objective_revision_id,
            binding.plan_revision_id.as_deref().unwrap_or("null"),
            binding.plan_digest.as_deref().unwrap_or("null"), binding.accepted_steps_json.as_deref().unwrap_or("[]"))
    } else if matches!(mode, ReplyMode::Progress | ReplyMode::Synthesis) {
        let binding = if let Some(investigation_id) = investigation_id {
            crate::investigation::plan::progress_binding_for(conn,project_id,id,investigation_id)?
        } else { crate::investigation::plan::progress_binding(conn,project_id,id)? };
        let (objective, resources) = super::mentions::resolve(conn, project_id, &binding.objective)?;
        if mode == ReplyMode::Progress { mentioned.extend(resources); }
        let mut description = format!("## Accepted investigation progress\n\nInvestigation ID: {}\nObjective: {}\nObjective revision: {}\nPlan revision ID: {}\nPlan digest: {}\nAccepted steps: {}\nCompleted steps (step ID, execution ID, evidence ID, saved result ID): {}\n\n",
            binding.investigation_id,objective,binding.objective_revision_id,binding.revision_id,binding.revision_digest,
            binding.steps_json,serde_json::to_string(&binding.completed).map_err(|_| storage_error())?);
        if mode == ReplyMode::Synthesis {
            if investigation_id.is_none() { return Err(error("plan_binding_invalid","Select the active investigation.")); }
            let steps: Vec<Value> = serde_json::from_str(&binding.steps_json).map_err(|_| storage_error())?;
            description.push_str(&format!("Completed {} of {} accepted steps. Only selected results below are disclosed.\n\n",
                binding.completed.len(),steps.len()));
            synthesis_binding = Some(binding);
        }
        description
    } else if mode == ReplyMode::StepProposal {
        let step = target_step_id.ok_or_else(|| error("plan_step_missing", "Select an accepted plan step."))?;
        let binding = if let Some(investigation_id) = investigation_id {
            crate::investigation::plan::step_binding_for(conn,project_id,id,investigation_id,step)?
        } else { crate::investigation::plan::step_binding(conn,project_id,id,step)? };
        let (objective, resources) = super::mentions::resolve(conn, project_id, &binding.objective)?;
        mentioned.extend(resources);
        format!("## Accepted investigation step\n\nInvestigation ID: {}\nObjective: {}\nObjective revision: {}\nPlan revision ID: {}\nPlan digest: {}\nStep ID: {}\nStep title: {}\nIntended outcome: {}\nCompleted dependencies (step ID, evidence ID): {}\n\n",
            binding.investigation_id,objective, binding.objective_revision_id, binding.revision_id, binding.revision_digest,
            binding.step_id, binding.title, binding.outcome,
            serde_json::to_string(&binding.dependencies).map_err(|_| storage_error())?)
    } else { String::new() };
    let instructions = match mode { ReplyMode::Ask => PROPOSAL_INSTRUCTIONS,
        ReplyMode::Analyze => ANALYZE_INSTRUCTIONS, ReplyMode::Plan => PLAN_INSTRUCTIONS,
        ReplyMode::StepProposal => STEP_INSTRUCTIONS, ReplyMode::Progress => PROGRESS_INSTRUCTIONS,
        ReplyMode::Synthesis => synthesis::INSTRUCTIONS };
    let title_instructions = if title::pending(conn, id)? { title::INSTRUCTIONS } else { "" };
    let mut size = intro.len() + handoff_instructions.len() + title_instructions.len() + instructions.len() + plan_context.len() + latest.len();
    if size > CONTEXT_BYTES {
        return Err(error("conversation_context_limit", "The message exceeds the Codex disclosure limit."));
    }
    let history_notice_bytes = if omit_history { 0 } else { HISTORY_LIMITATION.len() };
    let available = (CONTEXT_BYTES - size).saturating_sub(history_notice_bytes);
    let evidence = match mode {
        ReplyMode::Analyze | ReplyMode::StepProposal => context::assemble_mentioned(conn, Some(project.ok_or_else(storage_error)?), project_id, id, available, true, &mentioned)?,
        ReplyMode::Plan | ReplyMode::Progress => context::assemble_mentioned(conn, Some(project.ok_or_else(storage_error)?), project_id, id, available, false, &mentioned)?,
        ReplyMode::Synthesis => {
            let binding = synthesis_binding.as_ref().ok_or_else(storage_error)?;
            let completed = binding.completed.iter().flat_map(|(_, execution, _, result)|
                std::iter::once(execution.as_str()).chain(result.as_deref())).collect();
            let evidence = context::assemble_for_synthesis(conn,project_id,id,available,&completed)?;
            synthesis::result_ids(conn,project_id,binding,&evidence)?;
            evidence
        }
        ReplyMode::Ask => context::assemble_mentioned(conn,None,project_id,id,available,false,&mentioned)?,
    };
    size += evidence.markdown.len();
    let mut retained = Vec::new();
    let mut truncated = false;
    if !omit_history {
        let handoff_cutoff = handoff_turn_id.map(|origin| conn.query_row(
            "SELECT sequence FROM conversation_messages WHERE conversation_id=?1 AND turn_id=?2
             AND role='user' ORDER BY sequence LIMIT 1",
            params![id, origin], |row| row.get::<_, i64>(0),
        ).optional().map_err(|_| storage_error())?.ok_or_else(consent_required)).transpose()?;
        // The shortest possible history block is an empty User section. Include one
        // extra row to distinguish omitted history from an exact fit.
        let row_limit = (CONTEXT_BYTES.saturating_sub(size + history_notice_bytes) / quoted_section("User", "").len() + 1) as i64;
        let mut statement = conn.prepare(if handoff_cutoff.is_some() {
            "SELECT role,body FROM conversation_messages WHERE conversation_id=?1 AND sequence<?2
             ORDER BY sequence DESC LIMIT ?3"
        } else {
            "SELECT role,body FROM conversation_messages WHERE conversation_id=?1
             ORDER BY sequence DESC LIMIT ?3"
        }).map_err(|_| storage_error())?;
        let mut rows = statement.query(params![id, handoff_cutoff, row_limit]).map_err(|_| storage_error())?;
        while let Some(row) = rows.next().map_err(|_| storage_error())? {
            let role = match row.get_ref(0).map_err(|_| storage_error())?.as_str().map_err(|_| storage_error())? {
                "user" => "User", "assistant" => "Assistant", _ => return Err(storage_error()),
            };
            let text = row.get_ref(1).map_err(|_| storage_error())?.as_str().map_err(|_| storage_error())?;
            let block = quoted_section(role, &super::mentions::display_history(text));
            if size + block.len() + history_notice_bytes > CONTEXT_BYTES {
                truncated = true;
                break;
            }
            size += block.len();
            retained.push(block);
        }
    }
    let mut markdown = String::with_capacity(size);
    markdown.push_str(intro);
    markdown.push_str(title_instructions);
    markdown.push_str(handoff_instructions);
    markdown.push_str(instructions);
    markdown.push_str(&plan_context);
    if truncated {
        if size + HISTORY_LIMITATION.len() > CONTEXT_BYTES {
            return Err(error("conversation_context_limit", "Shorten the message or omit conversation history."));
        }
        markdown.push_str(HISTORY_LIMITATION);
    }
    let history_start = markdown.len();
    for block in retained.iter().rev() { markdown.push_str(block); }
    let history_end = markdown.len();
    markdown.push_str(&evidence.markdown);
    markdown.push_str(&latest);
    let disclosure = native::Disclosure {
        history: history_start..history_end, latest,
        complete_history: !omit_history && !truncated && handoff_turn_id.is_none(),
    };
    Ok((markdown, !retained.is_empty(), evidence, disclosure))
}

pub(crate) fn clear_grant() -> Result<()> {
    CONTROL.lock().map_err(|_| storage_error())?.grant = None;
    native::retire_all()?;
    Ok(())
}

pub(crate) fn prepare(
    active_project: impl FnOnce() -> Result<PathBuf>, project_id: &str, id: &str,
    text: String, model: String, effort: String, replace: bool, mode: ReplyMode, target_step_id: Option<String>, request_origin: RequestOrigin, handoff_turn_id: Option<String>,
) -> Result<Preview> {
    production_gate()?;
    prepare_guarded_mode(active_project, project_id, id, text, model, effort, replace, mode, target_step_id,None,None,request_origin,handoff_turn_id)
}

pub(crate) fn prepare_for(
    active_project: impl FnOnce() -> Result<PathBuf>, project_id: &str, id: &str,
    investigation_id: String, text: String, model: String, effort: String, replace: bool,
    mode: ReplyMode, target_step_id: Option<String>, request_origin: RequestOrigin,
) -> Result<Preview> {
    production_gate()?;
    prepare_guarded_mode(active_project,project_id,id,text,model,effort,replace,mode,target_step_id,Some(investigation_id),None,request_origin,None)
}

fn prepare_guarded(
    active_project: impl FnOnce() -> Result<PathBuf>, project_id: &str, id: &str,
    text: String, model: String, replace: bool,
) -> Result<Preview> {
    prepare_guarded_mode(active_project, project_id, id, text, model, "low".into(), replace, ReplyMode::Ask, None,None,None,RequestOrigin::Analyst,None)
}

/// Scoped preparation reuses the exact bounded payload and evidence assembly path.
pub(crate) fn prepare_scoped(session: super::grants::ProjectSession, grant_id: String,
    conversation_id: &str, text: String, model: String, effort: String, replace: bool, mode: ReplyMode,
    target_step_id: Option<String>, investigation_id: Option<String>, request_origin: RequestOrigin, handoff_turn_id: Option<String>) -> Result<Preview> {
    production_gate()?;
    let project = session.path().to_path_buf();
    let project_id = session.project_id().to_owned();
    prepare_guarded_mode(|| Ok(project), &project_id,conversation_id,
        text,model,effort,replace,mode,target_step_id,investigation_id,Some((session,grant_id)),request_origin,handoff_turn_id)
}

fn prepare_guarded_mode(
    active_project: impl FnOnce() -> Result<PathBuf>, project_id: &str, id: &str,
    text: String, model: String, effort: String, replace: bool, mode: ReplyMode, target_step_id: Option<String>,
    investigation_id: Option<String>, scoped_request: Option<(super::grants::ProjectSession,String)>,
    request_origin: RequestOrigin, handoff_turn_id: Option<String>,
) -> Result<Preview> {
    let started = Instant::now();
    let _slot = advisory::acquire_provider()?;
    let project = active_project()?;
    validate_message(&text)?;
    if !codex::valid_chat_effort(&effort) { return Err(error("conversation_provider_model", "Select a supported reasoning effort.")); }
    if model.is_empty() || model.len() > 80 || !model.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-._".contains(&byte)) {
        return Err(error("conversation_provider_model", "Select an available Codex model."));
    }
    let mut conn = connected(&project, project_id)?;
    let tx = conn.transaction().map_err(|_| storage_error())?;
    summary(&tx, project_id, id)?;
    ensure_capacity(&tx, id)?;
    check_handoff(&tx, project_id, id, handoff_turn_id.as_deref(), mode, request_origin, &text)?;
    if (mode == ReplyMode::StepProposal) != target_step_id.is_some() {
        return Err(error("plan_step_missing", "Select an accepted plan step for an operation request."));
    }
    if investigation_id.is_some() && mode.planned_purpose().is_none() {
        return Err(error("plan_binding_invalid","Ask and Analyze cannot inherit a planned investigation."));
    }
    if request_origin == RequestOrigin::PlanTool && (investigation_id.is_none() || mode.planned_purpose().is_none()) {
        return Err(error("plan_binding_invalid","Plan activity requires an explicit planned investigation request."));
    }
    let plan_binding = if mode == ReplyMode::Plan { Some(if let Some(investigation_id) = &investigation_id {
        crate::investigation::plan::request_binding_for(&tx,project_id,id,investigation_id)?
    } else { crate::investigation::plan::request_binding(&tx, project_id, id)? }) } else { None };
    let progress_binding = if matches!(mode, ReplyMode::Progress | ReplyMode::Synthesis) { Some(if let Some(investigation_id) = &investigation_id {
        crate::investigation::plan::progress_binding_for(&tx,project_id,id,investigation_id)?
    } else { crate::investigation::plan::progress_binding(&tx,project_id,id)? }) } else { None };
    let step_binding = if mode == ReplyMode::StepProposal { Some(if let Some(investigation_id) = &investigation_id {
        crate::investigation::plan::step_binding_for(&tx,project_id,id,investigation_id,
            target_step_id.as_deref().ok_or_else(storage_error)?)?
    } else { crate::investigation::plan::step_binding(&tx, project_id, id,
        target_step_id.as_deref().ok_or_else(storage_error)?)? }) } else { None };
    let evidence_started = Instant::now();
    let (markdown, includes_history, evidence) = conversation_markdown_mode_for_origin(Some(&project), &tx, project_id, id, &text,
        replace, mode, target_step_id.as_deref(),investigation_id.as_deref(),request_origin,handoff_turn_id.as_deref())?;
    let evidence_preparation_ms = elapsed_ms(evidence_started);
    if let Some(binding) = &progress_binding {
        let mut selected_result = false;
        for (_,execution,_,_) in &binding.completed {
            if evidence.current_result_for_execution(&tx,project_id,execution)?.is_some() { selected_result = true; break; }
        }
        if !selected_result {
            return Err(error("plan_progress_evidence","Select a current saved result from a completed step before requesting progression."));
        }
    }
    let scoped_manifest = if let Some((session,grant_id)) = scoped_request {
        if session.path() != project { return Err(consent_required()); }
        let (resources,digest) = evidence.scoped_manifest(&tx,id)?;
        let resources = resources.into_iter().map(|(selection,source_revision,projection)|
            super::grants::ResourceScope { selection,source_revision,projection }).collect::<Vec<_>>();
        let history_policy = if includes_history { "bounded_conversation" } else { "none" };
        Some((session,grant_id,resources,history_policy,digest))
    } else { None };
    tx.commit().map_err(|_| storage_error())?;
    let (identity, scoped) = if let Some((session,grant_id,resources,history_policy,digest))=scoped_manifest {
        let standing = super::grants::prepare_bound(&session,id,&grant_id,&model,&effort)?;
        let provider = standing.scope.provider.clone();
        super::grants::check_prepared(&standing,&provider,mode.purpose(),investigation_id.as_deref(),history_policy,&resources)?;
        (None, Some(ScopedPrepared { session,grant_id,provider,resources,history_policy,evidence_digest:digest }))
    } else {
        let diagnostic = advisory::probe()?;
        (Some(codex::chat_admission(&diagnostic, &model, &effort)?), None)
    };
    let token = Uuid::new_v4();
    let preview = Preview { token, model: model.clone(), effort: effort.clone(), text: markdown.clone(), recipient: RECIPIENT,
        includes_history, evidence: evidence.notices(), preparation_ms: elapsed_ms(started), evidence_preparation_ms };
    let mut state = CONTROL.lock().map_err(|_| storage_error())?;
    if state.closing { return Err(provider_error()); }
    state.grant = Some(Grant { token, project, project_id: project_id.into(), conversation_id: id.into(),
        expires: Instant::now() + GRANT_TTL, text, model, effort, identity, markdown, evidence, replace, mode,
        plan_binding, step_binding, progress_binding, scoped, request_origin, handoff_turn_id });
    Ok(preview)
}

fn consume<'a>(
    control: &'a Mutex<Control>, project: &Path, project_id: &str, id: &str,
    token: &str, consent: bool, reload_disabled: bool,
) -> Result<(Grant, Arc<AtomicBool>, Active<'a>)> {
    let token = Uuid::parse_str(token).map_err(|_| consent_required())?;
    let mut state = control.lock().map_err(|_| storage_error())?;
    if state.closing || state.running.is_some() { return Err(provider_error()); }
    if !state.grant.as_ref().is_some_and(|grant| {
        grant.token == token && grant.project == project && grant.project_id == project_id &&
        grant.conversation_id == id && Instant::now() < grant.expires
    }) { return Err(consent_required()); }
    if state.grant.as_ref().is_some_and(|grant| grant.scoped.is_none()) && (!consent || !reload_disabled) {
        return Err(consent_required());
    }
    let grant = state.grant.take().ok_or_else(consent_required)?;
    let cancel = Arc::new(AtomicBool::new(false));
    state.running = Some(Running { token, project: project.into(), project_id: project_id.into(),
        conversation_id: id.into(), cancel: cancel.clone() });
    Ok((grant, cancel, Active(control)))
}

fn insert_message(tx: &Transaction<'_>, conversation: &str, turn: &str, role: &str, body: &str) -> Result<()> {
    tx.execute(
        "INSERT INTO conversation_messages(id,conversation_id,turn_id,sequence,role,status,body,created_at)
         SELECT ?1,?2,?3,COALESCE(MAX(sequence),0)+1,?4,'saved',?5,?6
         FROM conversation_messages WHERE conversation_id=?2",
        params![Uuid::new_v4().to_string(), conversation, turn, role, body, now()],
    ).map_err(|_| storage_error())?;
    Ok(())
}

fn check_handoff(conn: &Connection, project_id: &str, id: &str, origin: Option<&str>,
    mode: ReplyMode, request_origin: RequestOrigin, question: &str) -> Result<()> {
    let Some(origin) = origin else { return Ok(()) };
    if mode != ReplyMode::Analyze || request_origin != RequestOrigin::Analyst {
        return Err(error("conversation_handoff_unavailable", "The original Ask question must be continued in Analyze."));
    }
    let preview = super::handoff::checked(conn, project_id, id, origin)?;
    if preview.question != question {
        return Err(error("conversation_handoff_changed", "The original Ask question changed. Open the handoff again."));
    }
    if let Some(message) = preview.notice {
        return Err(error("conversation_handoff_context", message));
    }
    Ok(())
}

fn claim(grant: &Grant) -> Result<native::Disclosure> {
    let _session_guard = grant.scoped.as_ref().map(|scoped| scoped.session.guard()).transpose()?;
    let mut conn = connected(&grant.project, &grant.project_id)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    let id = &grant.conversation_id;
    summary(&tx, &grant.project_id, id)?;
    check_handoff(&tx, &grant.project_id, id, grant.handoff_turn_id.as_deref(), grant.mode, grant.request_origin, &grant.text)?;
    let planned = grant.planned_identity()?;
    if grant.request_origin == RequestOrigin::PlanTool && planned.is_none() {
        return Err(error("plan_binding_invalid","Plan activity requires an explicit planned investigation request."));
    }
    let (markdown, _, evidence, disclosure) = compose_disclosure(Some(&grant.project), &tx, &grant.project_id, id,
        &grant.text, grant.replace, grant.mode, grant.step_binding.as_ref().map(|step| step.step_id.as_str()),
        planned.as_ref().map(|(investigation,_,_)| investigation.as_str()),grant.request_origin,grant.handoff_turn_id.as_deref())?;
    if markdown != grant.markdown || evidence != grant.evidence {
        return Err(consent_required());
    }
    if let Some(binding) = &grant.plan_binding {
        if crate::investigation::plan::request_binding_for(&tx, &grant.project_id, id,
            &binding.investigation_id)? != *binding { return Err(consent_required()); }
    }
    if let Some(binding) = &grant.step_binding {
        if crate::investigation::plan::step_binding_for(&tx, &grant.project_id, id,
            &binding.investigation_id,&binding.step_id)? != *binding { return Err(consent_required()); }
    }
    if let Some(binding) = &grant.progress_binding {
        let mut selected_result = false;
        for (_,execution,_,_) in &binding.completed {
            if evidence.current_result_for_execution(&tx,&grant.project_id,execution)?.is_some() { selected_result = true; break; }
        }
        if crate::investigation::plan::progress_binding_for(&tx,&grant.project_id,id,
            &binding.investigation_id)? != *binding || !selected_result {
            return Err(consent_required());
        }
    }
    if Instant::now() >= grant.expires { return Err(consent_required()); }
    ensure_capacity(&tx, id)?;
    let turn = grant.token.to_string();
    tx.execute(
        "INSERT INTO conversation_turns(id,conversation_id,sequence,status,created_at,updated_at,request_origin,purpose,request_text,payload_snapshot,trace_json,provider_model,reasoning_effort)
         SELECT ?1,?2,COALESCE(MAX(sequence),0)+1,'running',?3,?3,?4,?5,?6,?7,?8,?9,?10
         FROM conversation_turns WHERE conversation_id=?2",
        params![turn,id,now(),grant.request_origin.as_str(),grant.mode.purpose(),grant.text,grant.markdown,
            trace::encode(&[TraceActivity::ContextPinned { records: evidence.pins.len() }])?,grant.model,grant.effort],
    ).map_err(|_| storage_error())?;
    if let Some((investigation,revision,digest)) = &planned {
        let payload_hash = format!("{:x}",Sha256::digest(grant.markdown.as_bytes()));
        crate::investigation::plan::claim_bound_request(&tx,&grant.project_id,id,&turn,investigation,
            grant.mode.planned_purpose().ok_or_else(storage_error)?,revision.as_deref(),digest.as_deref(),&payload_hash)?;
    }
    if let Some(scoped) = &grant.scoped {
        super::grants::claim_in_tx(&tx,&scoped.session,id,&scoped.grant_id,&scoped.provider,
            super::grants::Claim { request_id:&turn,purpose:grant.mode.purpose(),
                investigation_id:planned.as_ref().map(|(i,_,_)| i.as_str()),
                revision_id:planned.as_ref().and_then(|(_,r,_)| r.as_deref()),
                revision_digest:planned.as_ref().and_then(|(_,_,d)| d.as_deref()),
                history_policy:scoped.history_policy,resources:&scoped.resources,
                payload:&grant.markdown,evidence_digest:&scoped.evidence_digest })?;
    }
    context::pin(&tx, &turn, &evidence)?;
    if grant.request_origin == RequestOrigin::Analyst {
        insert_message(&tx, id, &turn, "user", &grant.text)?;
    }
    if grant.mode == ReplyMode::Synthesis {
        context::consume_pinned_temporary(&tx, id, &evidence)?;
    } else {
        context::clear_after_pin(&tx, id)?;
    }
    tx.execute("UPDATE conversations SET updated_at=?1 WHERE id=?2", params![now(),id])
        .map_err(|_| storage_error())?;
    tx.commit().map_err(|_| storage_error())?;
    Ok(disclosure)
}

#[cfg(test)]
fn finish(grant: &Grant, outcome: Result<String>) -> Result<ConversationDetail> {
    finish_observed(grant, outcome, None, &[])
}

fn finish_observed(grant: &Grant, outcome: Result<String>, summary_text: Option<String>,
    observed: &[TraceActivity]) -> Result<ConversationDetail> {
    let mut conn = connected(&grant.project, &grant.project_id)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
    let id = &grant.conversation_id;
    let turn = grant.token.to_string();
    let requested_title = grant.markdown.strip_prefix(INTRO).or_else(|| grant.markdown.strip_prefix(ACTION_INTRO))
        .is_some_and(|body| body.starts_with(title::INSTRUCTIONS));
    let reply = outcome.as_ref().map(|raw| {
        if requested_title && raw.len() <= MAX_ANSWER_BYTES { title::split_reply(raw) }
        else { (raw.as_str(), None) }
    });
    let (old, mut activity): (String, Vec<TraceActivity>) = tx.query_row(
        "SELECT status,trace_json FROM conversation_turns WHERE conversation_id=?1 AND id=?2",
        params![id, turn], |row| Ok((row.get(0)?, trace::decode(&row.get::<_, String>(1)?)?)),
    ).map_err(|_| storage_error())?;
    for event in observed {
        if !activity.contains(event) { activity.push(event.clone()); }
    }
    if !matches!(old.as_str(), "running" | "cancel_requested") {
        return Err(error("conversation_turn_ended", "This conversation turn has already ended."));
    }
    let mut rejected = None;
    let mut validated = Vec::new();
    let status = match reply {
        Ok((text, suggested_title)) if old == "running" && !text.trim().is_empty() && text.len() <= MAX_ANSWER_BYTES
            && text.chars().all(|ch| !ch.is_control() || matches!(ch, '\r' | '\n' | '\t')) => {
            let publish = (|| -> Result<()> {
                if let Some((investigation,revision,digest)) = grant.planned_identity()? {
                    crate::investigation::plan::require_bound_request(&tx,&grant.project_id,id,&turn,&investigation,
                        grant.mode.planned_purpose().ok_or_else(storage_error)?,revision.as_deref(),digest.as_deref())?;
                    let claimed_hash: String = tx.query_row("SELECT payload_hash FROM investigation_plan_requests
                        WHERE turn_id=?1 AND investigation_id=?2",params![turn,investigation],|r|r.get(0))
                        .map_err(|_| storage_error())?;
                    if claimed_hash != format!("{:x}",Sha256::digest(grant.markdown.as_bytes())) {
                        return Err(error("plan_turn_unbound","The disclosed planned request payload changed."));
                    }
                }
                if grant.mode == ReplyMode::Synthesis {
                    synthesis::publish(&tx,grant,&turn,text)?;
                    validated.push(TraceActivity::SynthesisValidated);
                    return Ok(());
                }
                if grant.mode == ReplyMode::Progress {
                    let binding = grant.progress_binding.as_ref().ok_or_else(storage_error)?;
                    let current = crate::investigation::plan::check_progress_binding_for(&tx,&grant.project_id,id,
                        &binding.investigation_id)?;
                    if current != *binding { return Err(error("plan_changed","The accepted plan or completed results changed.")); }
                    let (answer,recommendation) = parse_progress_reply(text,&grant.evidence,binding,&tx,&grant.project_id)?;
                    let cited_answer = format!("{answer}\n\n**Rationale:** {}",recommendation.rationale);
                    context::citations(&tx,id,&turn,&cited_answer)?;
                    let mut proposal_id = None;
                    let mut draft_id = None;
                    if recommendation.kind == crate::investigation::plan::RecommendationKind::Continue {
                        let step_id = recommendation.target_step_id.as_deref().ok_or_else(||
                            error("plan_recommendation_invalid","Choose an eligible next step."))?;
                        let step = crate::investigation::plan::check_step_binding_for(&tx,&grant.project_id,id,
                            &binding.investigation_id,step_id)?;
                        if let Some(proposal) = &recommendation.proposal {
                            proposal_id = Some(proposal::propose_bound_in_tx(&tx,&grant.project,&grant.project_id,
                                id,&turn,&proposal.to_string(),Some(&step))?.id);
                        }
                    } else if recommendation.kind == crate::investigation::plan::RecommendationKind::Revise {
                        let draft = recommendation.plan_draft.as_ref().ok_or_else(||
                            error("plan_recommendation_invalid","A plan revision needs a typed draft."))?;
                        let wrapped = format!("```dataforge-investigation\n{}\n```",serde_json::json!({
                            "schema_version":1,"purpose":"plan","answer":answer,"plan_draft":draft }));
                        let (_,input) = parse_plan_reply(&wrapped,&grant.evidence)?;
                        let plan_binding = crate::investigation::plan::RequestBinding {
                            investigation_id:binding.investigation_id.clone(),
                            objective:binding.objective.clone(),objective_revision_id:binding.objective_revision_id.clone(),
                            plan_revision_id:Some(binding.revision_id.clone()),
                            plan_digest:Some(binding.revision_digest.clone()),accepted_steps_json:Some(binding.steps_json.clone()) };
                        draft_id = Some(crate::investigation::plan::propose_model_in_tx(&tx,&grant.project_id,id,&turn,&plan_binding,input)?);
                    }
                    crate::investigation::plan::save_recommendation(&tx,&grant.project_id,id,&turn,binding,
                        recommendation.kind,&recommendation.rationale,&recommendation.evidence_ids,
                        recommendation.target_step_id.as_deref(),proposal_id.as_deref(),draft_id.as_deref())?;
                    insert_message(&tx,id,&turn,"assistant",&cited_answer)?;
                    validated.push(TraceActivity::RecommendationValidated);
                    if proposal_id.is_some() { validated.push(TraceActivity::ProposalValidated { count: 1 }); }
                    if draft_id.is_some() { validated.push(TraceActivity::PlanDraftValidated); }
                    return Ok(());
                }
                let (answer, proposals, draft, explicit_answer, analysis_needed) = if grant.mode == ReplyMode::Plan {
                    let (answer, draft) = parse_plan_reply(text, &grant.evidence)?;
                    (answer, Vec::new(), Some(draft), false, None)
                } else if grant.mode == ReplyMode::StepProposal {
                    let (answer, proposal) = parse_step_reply(text, &grant.evidence,
                        grant.step_binding.as_ref().ok_or_else(storage_error)?)?;
                    (answer, vec![proposal], None, false, None)
                } else {
                    let (answer, proposals, structured, analysis_needed) = parse_reply(text, grant.mode)?;
                    let explicit_answer = structured && proposals.is_empty() && analysis_needed.is_none();
                    (answer, proposals, None, explicit_answer, analysis_needed)
                };
                // Resolve links against this turn's saved disclosure before publishing the answer.
                let answer = if analysis_needed.is_some() && crate::investigation::plan::is_managed(
                    &tx, &summary(&tx, &grant.project_id, id)?.investigation_id)? {
                    "This question needs a calculation. Use Plan to request an operation for an accepted step.".to_owned()
                } else { answer };
                let citations = context::citations(&tx, id, &turn, &answer)?;
                if let Some(draft) = draft {
                    crate::investigation::plan::propose_model_in_tx(&tx, &grant.project_id, id, &turn,
                        grant.plan_binding.as_ref().ok_or_else(storage_error)?, draft)?;
                    validated.push(TraceActivity::PlanDraftValidated);
                }
                let mut valid_count = 0;
                for proposal in proposals {
                    let response = proposal.to_string();
                    match proposal::propose_bound_in_tx(&tx, &grant.project, &grant.project_id,
                        id, &turn, &response, grant.step_binding.as_ref()) {
                        Ok(_) => valid_count += 1,
                        Err(cause) if grant.mode != ReplyMode::Ask || cause.code == "storage_error" => return Err(cause),
                        Err(_) => {}
                    }
                }
                insert_message(&tx, id, &turn, "assistant", &answer)?;
                let verified_answer = explicit_answer && grant.evidence.citations_are_selected(&answer)
                    && (grant.evidence.pins.is_empty() || citations.iter().any(|citation|
                        citation.verified && citation.status.as_deref() == Some("current")));
                if grant.mode == ReplyMode::Ask && (analysis_needed.is_some() || verified_answer) {
                    super::handoff::save(&tx, &turn, analysis_needed.as_deref())?;
                }
                if valid_count > 0 { validated.push(TraceActivity::ProposalValidated { count: valid_count }); }
                Ok(())
            })();
            if let Err(cause) = publish {
                if grant.mode != ReplyMode::Ask && cause.code != "storage_error" {
                    rejected = Some(cause);
                    "failed"
                } else { return Err(cause); }
            } else {
                if requested_title {
                    let subject = grant.plan_binding.as_ref().map(|binding| binding.objective.as_str())
                        .or_else(|| grant.step_binding.as_ref().map(|binding| binding.objective.as_str()))
                        .or_else(|| grant.progress_binding.as_ref().map(|binding| binding.objective.as_str()))
                        .unwrap_or(&grant.text);
                    title::assign_after_reply(&tx, id, &turn, suggested_title, subject)?;
                }
                if let Some(text) = summary_text { activity.push(TraceActivity::ReasoningSummary { text }); }
                activity.extend(validated);
                "completed"
            }
        }
        Ok(_) if old == "cancel_requested" => "interrupted",
        Err(cause) if cause.code == "audit_advisory_cancelled" && old == "cancel_requested" => "cancelled",
        Err(cause) => {
            activity.push(trace::issue(cause.code));
            if cause.code == "audit_advisory_provider_failed" { "failed" } else { "outcome_unknown" }
        }
        Ok(_) => {
            activity.push(trace::issue("conversation_invalid_reply"));
            "outcome_unknown"
        }
    };
    if let Some(cause) = rejected {
        tx.rollback().map_err(|_| storage_error())?;
        activity.push(trace::issue(cause.code));
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| storage_error())?;
        tx.execute("UPDATE conversation_turns SET status='failed',updated_at=?1,trace_json=?2 WHERE id=?3 AND conversation_id=?4",
            params![now(),trace::encode(&activity)?,turn,id]).map_err(|_| storage_error())?;
        tx.execute("UPDATE conversations SET updated_at=?1 WHERE id=?2", params![now(),id])
            .map_err(|_| storage_error())?;
        tx.commit().map_err(|_| storage_error())?;
        return Err(cause);
    }
    let timestamp = now();
    tx.execute("UPDATE conversation_turns SET status=?1,updated_at=?2,trace_json=?3 WHERE id=?4 AND conversation_id=?5",
        params![status,timestamp,trace::encode(&activity)?,turn,id])
        .map_err(|_| storage_error())?;
    tx.execute("UPDATE conversations SET updated_at=?1 WHERE id=?2", params![timestamp,id])
        .map_err(|_| storage_error())?;
    let result = detail(&tx, summary(&tx, &grant.project_id, id)?)?;
    tx.commit().map_err(|_| storage_error())?;
    Ok(result)
}

pub(crate) fn start(
    active_project: impl FnOnce() -> Result<PathBuf>, project_id: &str, id: &str, token: &str,
    consent: bool, reload_disabled: bool, emit: impl FnMut(Progress),
) -> Result<ConversationDetail> {
    production_gate()?;
    start_guarded(active_project, project_id, id, token, consent, reload_disabled, emit, #[cfg(test)] false)
}

fn start_guarded(
    active_project: impl FnOnce() -> Result<PathBuf>, project_id: &str, id: &str, token: &str,
    consent: bool, reload_disabled: bool, mut emit: impl FnMut(Progress),
    #[cfg(test)] live_diagnostics: bool,
) -> Result<ConversationDetail> {
    let _slot = advisory::acquire_provider()?;
    let project = active_project()?;
    let (grant, cancel, _active) = consume(&CONTROL, &project, project_id, id, token, consent, reload_disabled)?;
    emit(Progress::Waiting);
    let cancelled = || cancel.load(Ordering::Acquire);
    let admission_started = Instant::now();
    let diagnostic = advisory::probe();
    emit(Progress::Timing { phase: "admission", elapsed_ms: elapsed_ms(admission_started) });
    if cancelled() { return open(&project, project_id, id); }
    let diagnostic = diagnostic.map_err(|cause| {
        if native::selected() { let _ = native::retire_all(); }
        cause
    })?;
    if native::selected() {
        let identity = codex::chat_admission(&diagnostic, &grant.model, &grant.effort).map_err(|cause| {
            let _ = native::retire_all();
            cause
        })?;
        native::retain_identity(&identity)?;
        native::home(&project)?;
    }
    if let Some(scoped) = &grant.scoped {
        let current = super::grants::ProviderBinding::verified(&diagnostic,&grant.model,&grant.effort,"auto")?;
        let standing = super::grants::validate(&scoped.session,id,&scoped.grant_id,&current)?;
        if current != scoped.provider {
            return Err(consent_required());
        }
        super::grants::check_prepared(&standing,&current,grant.mode.purpose(),
            grant.planned_identity()?.as_ref().map(|(i,_,_)|i.as_str()),scoped.history_policy,&scoped.resources)?;
    } else if Some(codex::chat_admission(&diagnostic, &grant.model, &grant.effort)?) != grant.identity {
        return Err(error("conversation_provider_identity", "The Codex harness or ChatGPT account changed. Review a fresh disclosure."));
    }
    emit(Progress::Stage { stage: "subscription_admitted" });
    #[cfg(test)]
    if live_diagnostics {
        println!("pre-turn allowance: {}", serde_json::to_value(&diagnostic).unwrap()["usage_windows"]);
    }
    let scratch = Scratch::new(&project)?;
    if native::selected() {
        let mut keep = None;
        let outcome = dispatch_turn(&grant, cancelled, &mut emit, |disclosure, progress| {
            let (answer, binding) = native::run(&grant, &diagnostic, scratch, disclosure, &cancel, progress)?;
            keep = binding;
            Ok((answer, None))
        });
        let token = grant.token.to_string();
        if outcome.as_ref().is_ok_and(|detail| detail.turns.iter().any(|turn|
            turn.id == token && matches!(turn.status, TurnStatus::Completed))) {
            native::remember(keep)?;
        }
        return outcome;
    }
    let mut command = codex::chat_command(&diagnostic, &grant.model, &grant.effort, &scratch.0)?;
    dispatch(&grant, &mut command, cancelled, &mut emit, codex::supports_chat_reasoning_summary(&diagnostic),
        #[cfg(test)] live_diagnostics)
}

fn dispatch(grant: &Grant, command: &mut std::process::Command, cancelled: impl Fn() -> bool,
    emit: &mut impl FnMut(Progress), verified_summary_stream: bool, #[cfg(test)] live_diagnostics: bool,
) -> Result<ConversationDetail> {
    dispatch_turn(grant, &cancelled, emit, |_, progress| {
        let mut diagnostics = stream::Diagnostics::default();
        let completed = stream::chat_text(command, grant.markdown.clone(), &mut || Ok(cancelled()),
            &mut |event| progress(event), &mut diagnostics, verified_summary_stream);
        #[cfg(test)]
        if live_diagnostics {
            match &completed {
                Ok((_, usage, _)) => println!("exec token usage: {}", serde_json::to_value(usage).unwrap()),
                Err(cause) => println!("{}; diagnostics: {}", cause.code, serde_json::to_value(&diagnostics).unwrap()),
            }
        }
        completed.map(|(text, _, summary)| (text, summary))
    })
}

fn dispatch_turn(grant: &Grant, cancelled: impl Fn() -> bool, emit: &mut impl FnMut(Progress),
    send: impl FnOnce(native::Disclosure, &mut dyn FnMut(stream::Progress)) -> Result<(String, Option<String>)>,
) -> Result<ConversationDetail> {
    let claim_started = Instant::now();
    let disclosure = {
        let state = CONTROL.lock().map_err(|_| storage_error())?;
        if state.closing || cancelled() {
            return open(&grant.project, &grant.project_id, &grant.conversation_id);
        }
        claim(grant)?
    };
    emit(Progress::Timing { phase: "claim", elapsed_ms: elapsed_ms(claim_started) });
    let mut activity = vec![TraceActivity::ContextPinned { records: grant.evidence.pins.len() }];
    emit(Progress::Stage { stage: "context_saved" });
    emit(Progress::Activity { activity: activity[0].clone() });
    let token = grant.token.to_string();
    if let Some(scoped) = &grant.scoped {
        if let Err(cause) = super::grants::prelaunch_check(&scoped.session,&grant.conversation_id,
            &scoped.grant_id,&token,&grant.markdown) {
            activity.push(trace::issue(cause.code));
            let conn = connected(&grant.project,&grant.project_id)?;
            conn.execute("UPDATE conversation_turns SET status='interrupted',updated_at=?1,trace_json=?2
                WHERE id=?3 AND conversation_id=?4 AND status='running'",
                params![now(),trace::encode(&activity)?,token,grant.conversation_id]).map_err(|_| storage_error())?;
            return Err(cause);
        }
    }
    emit(Progress::Stage { stage: "provider_starting" });
    let started = Instant::now();
    let completed = send(disclosure, &mut |event| {
        let milestone = match event {
            stream::Progress::Connected => {
                emit(Progress::Timing { phase: "first_provider_event", elapsed_ms: elapsed_ms(started) });
                return;
            }
            stream::Progress::Reviewing => {
                emit(Progress::Timing { phase: "provider_startup", elapsed_ms: elapsed_ms(started) });
                TraceActivity::ProviderStarted
            }
            stream::Progress::ResponseReceived => TraceActivity::ResponseReceived,
            _ => return,
        };
        if activity.contains(&milestone) { return; }
        activity.push(milestone.clone());
        // A transient storage error here cannot make the display or turn result authoritative.
        // Normal terminal publication retries the observed checkpoints in its transaction.
        if let Ok(conn) = connected(&grant.project, &grant.project_id) {
            let _ = trace::save_active(&conn, &grant.conversation_id, &token, &activity);
        }
        emit(Progress::Activity { activity: milestone });
    });
    let (outcome, summary_text) = match completed {
        Ok((text, summary)) => (Ok(text), summary),
        Err(cause) => (Err(cause), None),
    };
    let state = CONTROL.lock().map_err(|_| storage_error())?;
    if state.closing { mark_stop(&grant.project, &grant.project_id, &grant.conversation_id, &token)?; }
    let detail = finish_observed(grant, outcome, summary_text, &activity)?;
    drop(state);
    if let Some(message) = detail.messages.last().filter(|message| {
        message.turn_id == token && matches!(message.role, MessageRole::Assistant)
    }) {
        emit(Progress::Progress { text: message.text.clone() });
    }
    Ok(detail)
}

fn mark_stop(project: &Path, project_id: &str, id: &str, token: &str) -> Result<()> {
    let conn = connected(project, project_id)?;
    conn.execute(
        "UPDATE conversation_turns SET status='cancel_requested',updated_at=?1
         WHERE conversation_id=?2 AND id=?3 AND status='running'",
        params![now(),id,token],
    ).map_err(|_| storage_error())?;
    Ok(())
}

pub(crate) fn stop(project: &Path, project_id: &str, id: &str, token: &str) -> Result<()> {
    let mut state = CONTROL.lock().map_err(|_| storage_error())?;
    let token = Uuid::parse_str(token).ok();
    if state.grant.as_ref().is_some_and(|grant|
        grant.project == project && grant.project_id == project_id && grant.conversation_id == id && token == Some(grant.token)) {
        state.grant = None;
        return Ok(());
    }
    let Some(run) = state.running.as_ref().filter(|run| {
        run.project == project && run.project_id == project_id && run.conversation_id == id &&
        token == Some(run.token)
    }) else { return Err(error("conversation_turn_inactive", "This Codex turn is no longer active.")); };
    mark_stop(project, project_id, id, &run.token.to_string())?;
    run.cancel.store(true, Ordering::Release);
    Ok(())
}

pub(crate) fn request_shutdown() -> bool {
    let Ok(mut state) = CONTROL.lock() else { return false };
    state.grant = None;
    state.closing = true;
    let _ = native::retire_all();
    if let Some(run) = &state.running {
        run.cancel.store(true, Ordering::Release);
        true
    } else {
        false
    }
}

pub(crate) fn is_running() -> bool {
    CONTROL.lock().is_ok_and(|state| state.running.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    mod synthesis_tests { include!("conversation_synthesis_tests.rs"); }

    #[cfg(windows)]
    #[test]
    fn cp7_trace_records_observed_checkpoints_and_publishes_only_verified_terminal_summary() {
        use std::cell::Cell;

        for (case, trusted_summary) in [("success", true), ("success", false), ("provider-failed", true),
            ("invalid-plan", true), ("cancelled", true)] {
            let (root, grant, _) = synthetic_plan(true);
            let answer = if case == "invalid-plan" { "No structured reply".to_owned() } else { plan_response(None) };
            let mut command = std::process::Command::new("node.exe");
            command.args(["-e", r#"
                require('node:fs').readFileSync(0);
                const [testCase, answer] = process.argv.slice(1);
                const emit = event => console.log(JSON.stringify(event));
                emit({type:'thread.started',thread_id:'fixture'});
                emit({type:'turn.started'});
                emit({type:'item.updated',item:{type:'reasoning',id:'delta',text:'UNPUBLISHED-DELTA'}});
                emit({type:'item.completed',item:{type:'reasoning',id:'raw',text:'OUT-OF-SCHEMA',content:['PRIVATE-RAW']}});
                emit({type:'item.completed',item:{type:'reasoning',id:'oversized',text:'X'.repeat(5000)}});
                emit({type:'item.completed',item:{type:'reasoning',id:'summary',text:'I compared the selected inputs.'}});
                emit({type:'item.completed',item:{type:'reasoning',id:'summary',text:'DUPLICATED-SUMMARY'}});
                emit({type:'item.completed',item:{type:'agent_message',id:'reply',text:answer}});
                if (testCase === 'provider-failed') {
                  emit({type:'turn.failed',error:{message:'PROVIDER-DETAIL'}});
                } else {
                  emit({type:'turn.completed',usage:{input_tokens:5,cached_input_tokens:0,output_tokens:2,reasoning_output_tokens:1}});
                }
            "#, case, &answer]);
            let cancelled = Cell::new(false);
            let mut updates = Vec::new();
            let result = dispatch(&grant, &mut command, || cancelled.get(), &mut |event| {
                if let Progress::Activity { activity } = event {
                    let current = open(&grant.project, &grant.project_id, &grant.conversation_id).unwrap();
                    assert!(current.turns[0].trace.contains(&activity), "Live checkpoint should survive reopen");
                    assert!(current.messages.iter().all(|message| matches!(message.role, MessageRole::User)));
                    assert!(!current.turns[0].trace.iter().any(|item| matches!(item, TraceActivity::ReasoningSummary { .. })));
                    if case == "cancelled" && activity == TraceActivity::ResponseReceived {
                        mark_stop(&grant.project, &grant.project_id, &grant.conversation_id, &grant.token.to_string()).unwrap();
                        cancelled.set(true);
                    }
                    updates.push(activity);
                }
            }, trusted_summary, false);
            assert_eq!(updates, [TraceActivity::ContextPinned { records: 1 }, TraceActivity::ProviderStarted, TraceActivity::ResponseReceived]);
            assert_eq!(result.is_err(), case == "invalid-plan");
            crate::open_project_inner(grant.project.to_str().unwrap()).unwrap();
            let saved = open(&grant.project, &grant.project_id, &grant.conversation_id).unwrap();
            let activities = &saved.turns[0].trace;
            assert!(activities.starts_with(&updates));
            let summary = activities.iter().find_map(|event| match event {
                TraceActivity::ReasoningSummary { text } => Some(text.as_str()),
                _ => None,
            });
            assert_eq!(summary, (case == "success" && trusted_summary).then_some("I compared the selected inputs."));
            assert_eq!(activities.contains(&TraceActivity::PlanDraftValidated), case == "success");
            let status = serde_json::to_value(&saved.turns[0]).unwrap()["status"].clone();
            assert_eq!(status, match case { "success" => "completed", "cancelled" => "cancelled", _ => "failed" });
            if case == "provider-failed" || case == "invalid-plan" {
                assert!(matches!(activities.last(), Some(TraceActivity::Issue { .. })));
            }
            let serialized = serde_json::to_string(activities).unwrap();
            for sentinel in ["UNPUBLISHED-DELTA", "OUT-OF-SCHEMA", "PRIVATE-RAW", "DUPLICATED-SUMMARY", "PROVIDER-DETAIL"] {
                assert!(!serialized.contains(sentinel));
            }
            let _ = fs::remove_dir_all(root);
        }
    }

    #[test]
    fn cp7_schema33_migration_adds_empty_trace_without_reconstructing_history() {
        let (root, grant) = setup();
        claim(&grant).unwrap();
        finish(&grant, Ok("Historical reply".into())).unwrap();
        let conn = connected(&grant.project, &grant.project_id).unwrap();
        conn.execute_batch("ALTER TABLE conversation_turns DROP COLUMN trace_json; PRAGMA user_version=33;").unwrap();
        drop(conn);
        let saved = open(&grant.project, &grant.project_id, &grant.conversation_id).unwrap();
        assert!(saved.turns[0].trace.is_empty());
        assert_eq!(saved.messages.last().unwrap().text, "Historical reply");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn cp6_inline_objective_saves_exact_message_snapshot_and_idempotent_identity() {
        let (root,grant) = setup();
        let csv = root.join("objective.csv");
        fs::write(&csv,"category,amount\nA,7\n").unwrap();
        let dataset = crate::register_csv_inner(&grant.project,csv.to_str().unwrap()).unwrap();
        let selection = context::Selection::Dataset { id:dataset.id.clone() };
        context::set(&grant.project,&grant.project_id,&grant.conversation_id,vec![selection.clone()]).unwrap();
        context::persistent::add(&grant.project,&grant.project_id,&grant.conversation_id,selection,0).unwrap();
        let message = format!("  Compare @{{dataset:{}|6f626a6563746976652e637376}}\nKeep this exact objective.  ",dataset.id);
        let message_id = Uuid::new_v4().to_string();
        let plan = crate::investigation::plan::create_in_conversation_with_message(&grant.project,&grant.project_id,
            &grant.conversation_id,"Objective",&message,Some(&message_id)).unwrap();
        let same = crate::investigation::plan::create_in_conversation_with_message(&grant.project,&grant.project_id,
            &grant.conversation_id,"Objective",&message,Some(&message_id)).unwrap();
        assert_eq!(same,plan);
        assert_eq!(crate::investigation::plan::create_in_conversation_with_message(&grant.project,&grant.project_id,
            &grant.conversation_id,"Objective","Changed body",Some(&message_id)).unwrap_err().code,"conversation_message_conflict");
        let saved = open(&grant.project,&grant.project_id,&grant.conversation_id).unwrap();
        assert_eq!(saved.messages.len(),1);
        assert_eq!(saved.messages[0].text,message);
        assert_eq!(saved.messages[0].id,message_id);
        assert_eq!(saved.messages[0].turn_id,message_id);
        assert_eq!(saved.turns[0].purpose,"investigation_objective");
        assert_eq!(saved.turns[0].request_origin,RequestOrigin::Analyst);
        let pins = serde_json::to_value(context::get_pins(&grant.project,&grant.project_id,&grant.conversation_id,&message_id).unwrap()).unwrap();
        assert_eq!(pins.as_array().unwrap().len(),1);
        assert_eq!(context::get(&grant.project,&grant.project_id,&grant.conversation_id).unwrap().len(),1);
        fs::write(&csv,"category,amount\nA,99\n").unwrap();
        crate::open_project_inner(grant.project.to_str().unwrap()).unwrap();
        assert_eq!(open(&grant.project,&grant.project_id,&grant.conversation_id).unwrap().messages[0].text,message);
        assert_eq!(serde_json::to_value(context::get_pins(&grant.project,&grant.project_id,&grant.conversation_id,&message_id).unwrap()).unwrap(),pins);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn cp6_objective_validation_rolls_back_investigation_and_message_together() {
        let (root,grant) = setup();
        assert_eq!(crate::investigation::plan::create_in_conversation_with_message(&grant.project,&grant.project_id,
            &grant.conversation_id,"Objective","A valid objective",Some("not-a-uuid")).unwrap_err().code,"invalid_message_id");
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        assert_eq!(conn.query_row::<i64,_,_>("SELECT COUNT(*) FROM investigation_plans WHERE conversation_id=?1",
            [&grant.conversation_id],|r|r.get(0)).unwrap(),0);
        assert!(open(&grant.project,&grant.project_id,&grant.conversation_id).unwrap().messages.is_empty());
        drop(conn);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn cp6_plan_tool_activity_has_durable_origin_without_fabricated_message() {
        for terminal in ["completed","failed","cancelled"] {
            let (root,mut grant,_) = synthetic_plan(true);
            grant.request_origin = RequestOrigin::PlanTool;
            assert_eq!(claim(&grant).unwrap_err().code,"conversation_consent_required");
            let conn = connected(&grant.project,&grant.project_id).unwrap();
            (grant.markdown,_,grant.evidence) = conversation_markdown_mode_for_origin(Some(&grant.project),&conn,
                &grant.project_id,&grant.conversation_id,&grant.text,grant.replace,grant.mode,None,
                Some(&grant.plan_binding.as_ref().unwrap().investigation_id),grant.request_origin,None).unwrap();
            assert!(grant.markdown.contains("## Requested investigation action"));
            assert!(!grant.markdown.contains("## Latest user message"));
            drop(conn);
            claim(&grant).unwrap();
            let pending = open(&grant.project,&grant.project_id,&grant.conversation_id).unwrap();
            assert!(pending.messages.is_empty());
            assert_eq!(pending.turns[0].request_origin,RequestOrigin::PlanTool);
            assert_eq!(pending.turns[0].purpose,"plan");
            let snapshot = |conn: &Connection| conn.query_row::<(String,String),_,_>(
                "SELECT request_text,payload_snapshot FROM conversation_turns WHERE id=?1 AND conversation_id=?2",
                params![grant.token.to_string(),grant.conversation_id],|r|Ok((r.get(0)?,r.get(1)?))).unwrap();
            let conn = connected(&grant.project,&grant.project_id).unwrap();
            assert_eq!(snapshot(&conn),(grant.text.clone(),grant.markdown.clone()));
            drop(conn);
            let saved = match terminal {
                "completed" => finish(&grant,Ok(plan_response(None))).unwrap(),
                "failed" => finish(&grant,Err(error("audit_advisory_provider_failed","Synthetic failure"))).unwrap(),
                _ => {
                    mark_stop(&grant.project,&grant.project_id,&grant.conversation_id,&grant.token.to_string()).unwrap();
                    finish(&grant,Err(error("audit_advisory_cancelled","Synthetic cancellation"))).unwrap()
                }
            };
            assert!(saved.messages.iter().all(|m| matches!(m.role,MessageRole::Assistant)));
            assert_eq!(serde_json::to_value(&saved.turns[0]).unwrap()["status"],terminal);
            crate::open_project_inner(grant.project.to_str().unwrap()).unwrap();
            let reopened = open(&grant.project,&grant.project_id,&grant.conversation_id).unwrap();
            assert_eq!(reopened.turns[0].request_origin,RequestOrigin::PlanTool);
            assert_eq!(serde_json::to_value(&reopened.turns[0]).unwrap()["status"],terminal);
            let conn = connected(&grant.project,&grant.project_id).unwrap();
            assert_eq!(snapshot(&conn),(grant.text.clone(),grant.markdown.clone()));
            drop(conn);
            let _ = fs::remove_dir_all(root);
        }
        let (root,mut ordinary) = setup();
        ordinary.request_origin = RequestOrigin::PlanTool;
        assert_eq!(claim(&ordinary).unwrap_err().code,"plan_binding_invalid");
        assert!(open(&ordinary.project,&ordinary.project_id,&ordinary.conversation_id).unwrap().turns.is_empty());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn cp6_schema32_migration_preserves_existing_messages_and_evidence() {
        let (root,grant) = setup();
        claim(&grant).unwrap();
        finish(&grant,Ok("Saved answer".into())).unwrap();
        let before = open(&grant.project,&grant.project_id,&grant.conversation_id).unwrap();
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        conn.execute_batch("DROP INDEX investigation_plan_origin_turn;
            ALTER TABLE investigation_plans DROP COLUMN origin_turn_id;
            ALTER TABLE conversation_turns DROP COLUMN request_origin;
            ALTER TABLE conversation_turns DROP COLUMN purpose;
            ALTER TABLE conversation_turns DROP COLUMN payload_snapshot;
            ALTER TABLE conversation_turns DROP COLUMN request_text;
            PRAGMA user_version=32;").unwrap();
        drop(conn);
        crate::open_project_inner(grant.project.to_str().unwrap()).unwrap();
        let after = open(&grant.project,&grant.project_id,&grant.conversation_id).unwrap();
        assert_eq!(serde_json::to_value(before.messages).unwrap(),serde_json::to_value(after.messages).unwrap());
        assert_eq!(after.turns[0].request_origin,RequestOrigin::Analyst);
        assert_eq!(after.turns[0].purpose,"ask");
        assert!(matches!(after.turns[0].status,TurnStatus::Completed));
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        assert_eq!(conn.query_row::<(Option<String>,Option<String>),_,_>(
            "SELECT request_text,payload_snapshot FROM conversation_turns WHERE id=?1",[grant.token.to_string()],
            |r|Ok((r.get(0)?,r.get(1)?))).unwrap(),(None,None));
        drop(conn);
        let _ = fs::remove_dir_all(root);
    }

    fn attach_scoped(grant: &mut Grant, claim_limit: i64) -> super::super::grants::ProjectSession {
        let session = super::super::grants::ProjectSession::new(grant.project.clone(),grant.project_id.clone());
        let diagnostic = codex::synthetic_diagnostic(Some("scoped@example.test"),"synthetic-harness",&grant.model,None);
        let provider = super::super::grants::ProviderBinding::verified(&diagnostic,&grant.model,&grant.effort,"auto").unwrap();
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        let (revision,selected) = context::persistent::grant_scope(&conn,&grant.project_id,&grant.conversation_id).unwrap();
        let (manifest,evidence_digest) = grant.evidence.scoped_manifest(&conn,&grant.conversation_id).unwrap();
        let resources = selected.into_iter().map(|(selection,source_revision)| {
            let projection = match selection {
                context::Selection::Dataset { .. } | context::Selection::NotebookCell { .. } => "bounded_preview",
                _ => "bounded_result",
            };
            super::super::grants::ResourceScope { selection,source_revision,projection:projection.into() }
        }).collect();
        let history_policy = if grant.markdown.contains("## Earlier ") { "bounded_conversation" } else { "none" };
        let planned = grant.planned_identity().unwrap();
        let scope = super::super::grants::Scope { provider:provider.clone(),
            purposes:vec![grant.mode.purpose().into()],investigation_id:planned.as_ref().map(|(id,_,_)|id.clone()),
            history_policy:history_policy.into(),context_revision:revision,resources };
        let standing = super::super::grants::issue(&session,&grant.conversation_id,&scope,8,claim_limit,true).unwrap();
        super::super::grants::check_prepared(&standing,&provider,grant.mode.purpose(),
            planned.as_ref().map(|(id,_,_)|id.as_str()),history_policy,&manifest.iter().map(|(selection,source_revision,projection)|
                super::super::grants::ResourceScope { selection:selection.clone(),source_revision:source_revision.clone(),projection:projection.clone() }).collect::<Vec<_>>()).unwrap();
        grant.scoped=Some(ScopedPrepared { session:session.clone(),grant_id:standing.id,provider,
            resources:manifest.into_iter().map(|(selection,source_revision,projection)|
                super::super::grants::ResourceScope {selection,source_revision,projection}).collect(),
            history_policy,evidence_digest });
        session
    }

    #[test]
    fn scoped_ask_claim_saves_exact_snapshot_and_survives_provider_failure() {
        let (_root,mut grant)=setup();
        let session=attach_scoped(&mut grant,1);
        claim(&grant).unwrap();
        let scoped=grant.scoped.as_ref().unwrap();
        let conn=connected(&grant.project,&grant.project_id).unwrap();
        let (snapshot,claims):(String,i64)=conn.query_row("SELECT c.payload_snapshot,g.claim_count
            FROM conversation_scoped_grant_claims c JOIN conversation_scoped_grants g ON g.id=c.grant_id
            WHERE c.request_id=?1",[grant.token.to_string()],|r|Ok((r.get(0)?,r.get(1)?))).unwrap();
        assert_eq!(snapshot,grant.markdown); assert_eq!(claims,1);
        assert!(claim(&grant).is_err());
        finish(&grant,Err(error("audit_advisory_provider_failed","Synthetic failure"))).unwrap();
        super::super::grants::revoke(&session,&grant.conversation_id,&scoped.grant_id,"explicit").unwrap();
        assert!(super::super::grants::prelaunch_check(&session,&grant.conversation_id,
            &scoped.grant_id,&grant.token.to_string(),&grant.markdown).is_err());
        let saved:String=conn.query_row("SELECT payload_snapshot FROM conversation_scoped_grant_claims WHERE request_id=?1",
            [grant.token.to_string()],|r|r.get(0)).unwrap();
        assert_eq!(saved,snapshot);
    }

    #[test]
    fn scoped_plan_claim_and_investigation_budget_commit_together() {
        let (_root,mut grant,_)=synthetic_plan(false);
        attach_scoped(&mut grant,20);
        claim(&grant).unwrap();
        let conn=connected(&grant.project,&grant.project_id).unwrap();
        let (scoped,planned):(i64,i64)=conn.query_row("SELECT
            (SELECT COUNT(*) FROM conversation_scoped_grant_claims WHERE request_id=?1),
            (SELECT COUNT(*) FROM investigation_plan_requests WHERE turn_id=?1)",
            [grant.token.to_string()],|r|Ok((r.get(0)?,r.get(1)?))).unwrap();
        assert_eq!((scoped,planned),(1,1));
        assert!(claim(&grant).is_err());
        conn.execute("UPDATE conversation_turns SET status='completed' WHERE id=?1",
            [grant.token.to_string()]).unwrap();
        let investigation=grant.plan_binding.as_ref().unwrap().investigation_id.clone();
        for sequence in 2..=8 {
            let turn=Uuid::new_v4().to_string();
            conn.execute("INSERT INTO conversation_turns(id,conversation_id,sequence,status,created_at,updated_at)
                VALUES(?1,?2,?3,'completed',?4,?4)",params![turn,grant.conversation_id,sequence,now()]).unwrap();
            conn.execute("INSERT INTO investigation_plan_requests(turn_id,investigation_id,conversation_id,created_at,purpose,payload_hash)
                VALUES(?1,?2,?3,?4,'plan',?5)",params![turn,investigation,grant.conversation_id,now(),"a".repeat(64)]).unwrap();
        }
        grant.token=Uuid::new_v4();
        assert_eq!(claim(&grant).unwrap_err().code,"plan_request_limit");
        let count:i64=conn.query_row("SELECT claim_count FROM conversation_scoped_grants WHERE id=?1",
            [&grant.scoped.as_ref().unwrap().grant_id],|r|r.get(0)).unwrap();
        assert_eq!(count,1);
    }

    #[test]
    fn scoped_prelaunch_rejects_changed_source_without_rewriting_pins() {
        let (root,mut grant)=setup();
        let csv=root.join("scoped.csv");
        fs::write(&csv,"category,amount\nA,18\n").unwrap();
        let dataset=crate::register_csv_inner(&grant.project,csv.to_str().unwrap()).unwrap();
        context::persistent::add(&grant.project,&grant.project_id,&grant.conversation_id,
            context::Selection::Dataset { id:dataset.id },0).unwrap();
        let conn=connected(&grant.project,&grant.project_id).unwrap();
        (grant.markdown,_,grant.evidence)=conversation_markdown_mode_for(Some(&grant.project),&conn,
            &grant.project_id,&grant.conversation_id,&grant.text,false,ReplyMode::Ask,None,None).unwrap();
        drop(conn);
        let session=attach_scoped(&mut grant,2);
        claim(&grant).unwrap();
        let before=context::get_evidence_views(&grant.project,&grant.project_id,&grant.conversation_id,
            &grant.token.to_string()).unwrap();
        fs::write(&csv,"category,amount\nA,19\n").unwrap();
        let scoped=grant.scoped.as_ref().unwrap();
        assert!(super::super::grants::prelaunch_check(&session,&grant.conversation_id,
            &scoped.grant_id,&grant.token.to_string(),&grant.markdown).is_err());
        let after=context::get_evidence_views(&grant.project,&grant.project_id,&grant.conversation_id,
            &grant.token.to_string()).unwrap();
        assert_eq!(serde_json::to_value(&before).unwrap()[0]["snapshot"],serde_json::to_value(&after).unwrap()[0]["snapshot"]);
    }

    #[test]
    fn scoped_cancellation_before_claim_does_not_spend_grant_or_dispatch() {
        let (_root,mut grant)=setup();
        attach_scoped(&mut grant,2);
        let project=grant.project.clone(); let project_id=grant.project_id.clone();
        let conversation=grant.conversation_id.clone(); let token=grant.token.to_string();
        CONTROL.lock().unwrap().grant=Some(grant);
        let (prepared,cancel,_active)=consume(&CONTROL,&project,&project_id,&conversation,&token,false,false).unwrap();
        cancel.store(true,Ordering::Release);
        let mut command=std::process::Command::new("never-launched-synthetic-command");
        dispatch(&prepared,&mut command,||cancel.load(Ordering::Acquire),&mut |_|{},false,false).unwrap();
        let conn=connected(&project,&project_id).unwrap();
        let count:i64=conn.query_row("SELECT count(*) FROM conversation_scoped_grant_claims",[],|r|r.get(0)).unwrap();
        assert_eq!(count,0);
    }

    fn synthetic_plan(with_dataset: bool) -> (PathBuf, Grant, Option<String>) {
        let (root, mut grant) = setup();
        let state = crate::investigation::plan::create(&grant.project, &grant.project_id,
            "Synthetic investigation", "Compare the category totals").unwrap();
        grant.conversation_id = state.conversation_id;
        grant.text = "Suggest a plan for the objective.".into();
        grant.mode = ReplyMode::Plan;
        let dataset_id = if with_dataset {
            let source = root.join("Synthetic.csv");
            fs::write(&source, "Category,Amount\nA,7\nB,11\n").unwrap();
            let dataset = crate::register_csv_inner(&grant.project, source.to_str().unwrap()).unwrap();
            context::set(&grant.project, &grant.project_id, &grant.conversation_id,
                vec![context::Selection::Dataset { id: dataset.id.clone() }]).unwrap();
            Some(dataset.id)
        } else { None };
        let conn = connected(&grant.project, &grant.project_id).unwrap();
        grant.plan_binding = Some(crate::investigation::plan::request_binding(&conn, &grant.project_id, &grant.conversation_id).unwrap());
        (grant.markdown, _, grant.evidence) = conversation_markdown_mode(Some(&grant.project), &conn,
            &grant.project_id, &grant.conversation_id, &grant.text, false, ReplyMode::Plan, None).unwrap();
        (root, grant, dataset_id)
    }

    #[test]
    fn planned_objective_mention_is_resolved_into_exact_evidence() {
        let (root, grant) = setup();
        let source = root.join("objective.csv");
        fs::write(&source, "category,amount\nA,7\n").unwrap();
        let dataset = crate::register_csv_inner(&grant.project, source.to_str().unwrap()).unwrap();
        let label = "objective.csv".as_bytes().iter().map(|byte| format!("{byte:02x}")).collect::<String>();
        let objective = format!("Inspect @{{dataset:{}|{label}}}",dataset.id);
        let plan = crate::investigation::plan::create_in_conversation(&grant.project,&grant.project_id,
            &grant.conversation_id,"Mentioned objective",&objective).unwrap();
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        let (markdown,_,evidence) = conversation_markdown_mode_for(Some(&grant.project),&conn,
            &grant.project_id,&grant.conversation_id,"Suggest a plan.",false,ReplyMode::Plan,None,
            Some(&plan)).unwrap();
        assert!(markdown.contains("Objective revision:"));
        assert!(markdown.contains("Inspect @objective.csv"));
        assert!(!markdown.contains("@{dataset:"));
        assert_eq!(evidence.pins.len(),1);
        assert_eq!(serde_json::to_value(&evidence.pins[0]).unwrap()["selection"]["id"],dataset.id);
        assert_eq!(evidence.scoped_manifest(&conn,&grant.conversation_id).unwrap_err().code,
            "conversation_grant_consent_required");
        drop(conn);
        let _ = fs::remove_dir_all(root);
    }

    fn plan_response(dataset_id: Option<&str>) -> String {
        let (capability, id) = if let Some(id) = dataset_id { ("group", json!(id)) } else { ("evidence_review", Value::Null) };
        format!("```dataforge-investigation\n{}\n```", json!({"schema_version":1,"purpose":"plan",
            "answer":"I prepared an ordered plan for review.","plan_draft":{"schema_version":1,
            "expected_plan_digest":null,"reason":"Initial objective","steps":[{"key":"compare",
            "step_id":null,"title":"Compare categories","intended_outcome":"Category totals",
            "depends_on":[],"capability":capability,"dataset_id":id},{"key":"review",
            "step_id":null,"title":"Review evidence","intended_outcome":"Check limitations",
            "depends_on":["compare"],"capability":"evidence_review","dataset_id":null}]}}))
    }

    #[test]
    fn plan_disclosure_excludes_prior_turn_citations_without_hiding_ordinary_chat_history() {
        let (_, grant, _) = synthetic_plan(false);
        let prior = format!("Earlier result [EV-chat-{}]", "a".repeat(64));
        save_message(&grant.project, &grant.project_id, &grant.conversation_id,
            &Uuid::new_v4().to_string(), &prior).unwrap();
        let conn = connected(&grant.project, &grant.project_id).unwrap();
        let (plan, includes_history, evidence) = conversation_markdown_mode(Some(&grant.project), &conn,
            &grant.project_id, &grant.conversation_id, "Suggest a plan.", false, ReplyMode::Plan, None).unwrap();
        assert!(!includes_history, "Plan disclosed a prior citation that cannot be cited by this turn");
        assert!(!plan.contains(&prior));
        assert!(evidence.pins.is_empty());
        let (ask, includes_history, _) = conversation_markdown_mode(Some(&grant.project), &conn,
            &grant.project_id, &grant.conversation_id, "What happened?", false, ReplyMode::Ask, None).unwrap();
        assert!(includes_history && ask.contains(&prior));
        let invalid = plan_response(None).replace("Initial objective", &format!("Initial objective {}", &prior[15..]));
        assert_eq!(parse_plan_reply(&invalid, &evidence).unwrap_err().code, "conversation_plan_citation");
    }

    #[test]
    fn model_plan_is_persisted_as_inert_conversation_scoped_draft() {
        let (_, grant, dataset_id) = synthetic_plan(true);
        assert!(grant.markdown.contains("Compare the category totals"));
        assert!(grant.markdown.contains("cached_schema"));
        claim(&grant).unwrap();
        let detail = finish(&grant, Ok(plan_response(dataset_id.as_deref()))).unwrap();
        assert_eq!(detail.messages.last().unwrap().text, "I prepared an ordered plan for review.");
        let state = crate::investigation::plan::get(&grant.project, &grant.project_id, &grant.conversation_id).unwrap();
        let value = serde_json::to_value(state).unwrap();
        assert_eq!(value["drafts"][0]["source"], "model");
        assert_eq!(value["drafts"][0]["origin_turn_id"], grant.token.to_string());
        assert_eq!(value["drafts"][0]["status"], "proposed");
        assert_eq!(value["drafts"][0]["input"]["steps"][1]["depends_on"][0], "compare");
        assert!(value["revisions"].as_array().unwrap().is_empty());
        let conn = connected(&grant.project, &grant.project_id).unwrap();
        let counts: (i64,i64) = conn.query_row("SELECT (SELECT COUNT(*) FROM plan_steps),(SELECT COUNT(*) FROM executions)", [],
            |r| Ok((r.get(0)?,r.get(1)?))).unwrap();
        assert_eq!(counts, (0,0));
    }

    #[test]
    fn changed_claimed_disclosure_cannot_publish_a_planned_reply() {
        let (_, grant, dataset_id) = synthetic_plan(true);
        claim(&grant).unwrap();
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        conn.execute("UPDATE investigation_plan_requests SET payload_hash=?1 WHERE turn_id=?2",
            params!["0".repeat(64),grant.token.to_string()]).unwrap();
        drop(conn);
        assert_eq!(finish(&grant,Ok(plan_response(dataset_id.as_deref()))).unwrap_err().code,
            "plan_turn_unbound");
        let state = crate::investigation::plan::get(&grant.project,&grant.project_id,&grant.conversation_id).unwrap();
        assert!(serde_json::to_value(state).unwrap()["drafts"].as_array().unwrap().is_empty());
    }

    #[test]
    fn ordinary_follow_up_in_planned_conversation_does_not_spend_plan_budget() {
        let (_,mut grant,_) = synthetic_plan(false);
        claim(&grant).unwrap();
        finish(&grant,Ok(plan_response(None))).unwrap();
        grant.token = Uuid::new_v4();
        grant.mode = ReplyMode::Ask;
        grant.plan_binding = None;
        grant.text = "A local follow-up question".into();
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        (grant.markdown,_,grant.evidence) = conversation_markdown_mode(Some(&grant.project),&conn,
            &grant.project_id,&grant.conversation_id,&grant.text,false,ReplyMode::Ask,None).unwrap();
        drop(conn);
        claim(&grant).unwrap();
        finish(&grant,Ok("Ordinary answer.".into())).unwrap();
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        let used: i64 = conn.query_row("SELECT COUNT(*) FROM investigation_plan_requests r
            JOIN investigation_plans p ON p.investigation_id=r.investigation_id
            WHERE p.conversation_id=?1",[&grant.conversation_id],|r|r.get(0)).unwrap();
        assert_eq!(used,1);
    }

    #[test]
    fn scoped_disclosure_claim_and_history_stay_with_the_selected_investigation() {
        let (_,mut grant) = setup();
        let conversation = grant.conversation_id.clone();
        let first = crate::investigation::plan::create_in_conversation(&grant.project,&grant.project_id,
            &conversation,"First","Measure A").unwrap();
        grant.mode = ReplyMode::Plan;
        grant.text = "Suggest the first plan".into();
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        grant.plan_binding = Some(crate::investigation::plan::request_binding_for(&conn,
            &grant.project_id,&conversation,&first).unwrap());
        (grant.markdown,_,grant.evidence) = conversation_markdown_mode_for(Some(&grant.project),&conn,
            &grant.project_id,&conversation,&grant.text,false,grant.mode,None,Some(&first)).unwrap();
        assert!(grant.markdown.contains(&format!("Investigation ID: {first}")));
        drop(conn);
        claim(&grant).unwrap();
        finish(&grant,Ok(plan_response(None))).unwrap();
        crate::investigation::plan::archive_in_conversation(&grant.project,&grant.project_id,
            &conversation,&first).unwrap();
        grant.token = Uuid::new_v4();
        assert_eq!(claim(&grant).unwrap_err().code,"plan_inactive");
        let second = crate::investigation::plan::create_in_conversation(&grant.project,&grant.project_id,
            &conversation,"Second","Measure B").unwrap();
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        grant.plan_binding = Some(crate::investigation::plan::request_binding_for(&conn,
            &grant.project_id,&conversation,&second).unwrap());
        (grant.markdown,_,grant.evidence) = conversation_markdown_mode_for(Some(&grant.project),&conn,
            &grant.project_id,&conversation,&grant.text,false,grant.mode,None,Some(&second)).unwrap();
        drop(conn);
        claim(&grant).unwrap();
        finish(&grant,Ok(plan_response(None))).unwrap();
        let old = crate::investigation::plan::get_for(&grant.project,&grant.project_id,&conversation,&first).unwrap();
        let new = crate::investigation::plan::get_for(&grant.project,&grant.project_id,&conversation,&second).unwrap();
        let old = serde_json::to_value(old).unwrap();
        let new = serde_json::to_value(new).unwrap();
        assert_eq!(old["drafts"].as_array().unwrap().len(),1);
        assert_eq!(new["drafts"].as_array().unwrap().len(),1);
        assert_ne!(old["drafts"][0]["id"],new["drafts"][0]["id"]);
        grant.token = Uuid::new_v4();
        grant.mode = ReplyMode::Ask;
        grant.plan_binding = None;
        grant.text = "Ordinary follow-up".into();
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        (grant.markdown,_,grant.evidence) = conversation_markdown_mode_for(Some(&grant.project),&conn,
            &grant.project_id,&conversation,&grant.text,false,grant.mode,None,None).unwrap();
        drop(conn);
        claim(&grant).unwrap();
        finish(&grant,Ok("Ordinary answer".into())).unwrap();
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        for investigation_id in [first,second] {
            let used: i64 = conn.query_row("SELECT COUNT(*) FROM investigation_plan_requests
                WHERE investigation_id=?1",[investigation_id],|r|r.get(0)).unwrap();
            assert_eq!(used,1);
        }
    }

    #[test]
    fn hybrid_conversation_runs_interleaved_ask_analyze_and_multi_step_investigations() {
        let (root,mut grant) = setup();
        let conversation = grant.conversation_id.clone();
        let ordinary_owner = open(&grant.project,&grant.project_id,&conversation).unwrap().summary.investigation_id;
        let source = root.join("Hybrid.csv");
        fs::write(&source,"Category,Amount\nA,7\nA,11\nB,2\n").unwrap();
        let dataset = crate::register_csv_inner(&grant.project,source.to_str().unwrap()).unwrap();
        select_context(&mut grant,vec![context::Selection::Dataset { id:dataset.id.clone() }]);

        // Prior ordinary Analyze turn and execution in the conversation.
        grant.mode = ReplyMode::Analyze;
        grant.text = "Inspect initial rows".into();
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        (grant.markdown,_,grant.evidence) = conversation_markdown_mode_for(Some(&grant.project),&conn,
            &grant.project_id,&conversation,&grant.text,false,grant.mode,None,None).unwrap();
        drop(conn);
        claim(&grant).unwrap();
        let analyze_reply = framed("I prepared a row inspection.",vec![json!({
            "schema_version":1,"dataset_id":dataset.id,"request":{
                "kind":"rows","filters":null,"sort":[],"group_by":[],"aggregations":[],"limit":5,"offset":0}
        })]);
        finish(&grant,Ok(analyze_reply)).unwrap();
        let ordinary_prop = serde_json::to_value(&proposal::list(&grant.project,&grant.project_id,&conversation).unwrap()[0]).unwrap();
        assert_eq!(ordinary_prop["investigation_id"],ordinary_owner);
        proposal::decide(&grant.project,&grant.project_id,&conversation,&grant.token.to_string(),
            ordinary_prop["id"].as_str().unwrap(),ordinary_prop["binding"].as_str().unwrap(),true).unwrap();
        let ordinary_done = proposal::run(&grant.project,&grant.project_id,&conversation,&grant.token.to_string(),
            ordinary_prop["id"].as_str().unwrap(),ordinary_prop["binding"].as_str().unwrap(),
            &crate::analytics::AnalyticsControl::default()).unwrap();
        assert_eq!(serde_json::to_value(&ordinary_done).unwrap()["run_status"],"succeeded");

        // Start first planned investigation in the existing conversation; prepare_for rejects Ask/Analyze.
        let first = crate::investigation::plan::create_in_conversation(&grant.project,&grant.project_id,
            &conversation,"First","Compare category totals").unwrap();
        assert_ne!(first,ordinary_owner);
        for blocked in [ReplyMode::Ask, ReplyMode::Analyze] {
            let err = prepare_for(|| Ok(grant.project.clone()),&grant.project_id,&conversation,
                first.clone(),"Check".into(),"gpt-5.4".into(),"low".into(),false,blocked,None,RequestOrigin::Analyst).err().unwrap();
            assert_eq!(err.code,"plan_binding_invalid");
        }
        assert_eq!(open(&grant.project,&grant.project_id,&conversation).unwrap().summary.investigation_id,ordinary_owner);

        // Suggest and accept a 2-step dependent plan for `first`.
        select_context(&mut grant,vec![context::Selection::Dataset { id:dataset.id.clone() }]);
        grant.token = Uuid::new_v4();
        grant.mode = ReplyMode::Plan;
        grant.text = "Suggest a two-step plan".into();
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        grant.plan_binding = Some(crate::investigation::plan::request_binding_for(&conn,
            &grant.project_id,&conversation,&first).unwrap());
        (grant.markdown,_,grant.evidence) = conversation_markdown_mode_for(Some(&grant.project),&conn,
            &grant.project_id,&conversation,&grant.text,false,grant.mode,None,Some(&first)).unwrap();
        drop(conn);
        claim(&grant).unwrap();
        finish(&grant,Ok(plan_response(Some(&dataset.id)))).unwrap();
        let state = serde_json::to_value(crate::investigation::plan::get_for(
            &grant.project,&grant.project_id,&conversation,&first).unwrap()).unwrap();
        let draft_id = state["drafts"][0]["id"].as_str().unwrap().to_owned();
        let accepted = serde_json::to_value(crate::investigation::plan::decide_for(
            &grant.project,&grant.project_id,&conversation,&first,&draft_id,true).unwrap()).unwrap();
        let revision_id = accepted["revisions"][0]["id"].as_str().unwrap().to_owned();
        let step1 = accepted["revisions"][0]["steps"][0]["step_id"].as_str().unwrap().to_owned();
        let step2 = accepted["revisions"][0]["steps"][1]["step_id"].as_str().unwrap().to_owned();

        // Interleave an ordinary Analyze turn while `first` is active: must use ordinary owner and not consume plan budget.
        select_context(&mut grant,vec![context::Selection::Dataset { id:dataset.id.clone() }]);
        grant.token = Uuid::new_v4();
        grant.mode = ReplyMode::Analyze;
        grant.plan_binding = None;
        grant.text = "Interleaved ordinary rows".into();
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        (grant.markdown,_,grant.evidence) = conversation_markdown_mode_for(Some(&grant.project),&conn,
            &grant.project_id,&conversation,&grant.text,false,grant.mode,None,None).unwrap();
        drop(conn);
        claim(&grant).unwrap();
        finish(&grant,Ok(framed("Interleaved rows.",vec![json!({
            "schema_version":1,"dataset_id":dataset.id,"request":{
                "kind":"rows","filters":null,"sort":[],"group_by":[],"aggregations":[],"limit":3,"offset":0}
        })]))).unwrap();
        let interleaved = serde_json::to_value(&proposal::list(&grant.project,&grant.project_id,&conversation).unwrap()[1]).unwrap();
        assert_eq!(interleaved["investigation_id"],ordinary_owner);
        assert!(interleaved["planned_step_id"].is_null());
        assert_eq!(serde_json::to_value(crate::investigation::plan::get_for(
            &grant.project,&grant.project_id,&conversation,&first).unwrap()).unwrap()["model_requests_used"],1);

        // Planned StepProposal for step 1, approve and run (triggers update_ready_steps_for), unlocking step 2.
        select_context(&mut grant,vec![context::Selection::Dataset { id:dataset.id.clone() }]);
        grant.token = Uuid::new_v4();
        grant.mode = ReplyMode::StepProposal;
        grant.text = "Propose category totals".into();
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        grant.step_binding = Some(crate::investigation::plan::step_binding_for(&conn,
            &grant.project_id,&conversation,&first,&step1).unwrap());
        (grant.markdown,_,grant.evidence) = conversation_markdown_mode_for(Some(&grant.project),&conn,
            &grant.project_id,&conversation,&grant.text,false,grant.mode,Some(&step1),Some(&first)).unwrap();
        drop(conn);
        claim(&grant).unwrap();
        finish(&grant,Ok(step_response(&grant,&dataset.id,&revision_id))).unwrap();
        let planned_prop = serde_json::to_value(&proposal::list(&grant.project,&grant.project_id,&conversation).unwrap()[2]).unwrap();
        assert_eq!(planned_prop["investigation_id"],first);
        assert_eq!(planned_prop["planned_step_id"],step1);
        proposal::decide(&grant.project,&grant.project_id,&conversation,&grant.token.to_string(),
            planned_prop["id"].as_str().unwrap(),planned_prop["binding"].as_str().unwrap(),true).unwrap();
        let ran = proposal::run(&grant.project,&grant.project_id,&conversation,&grant.token.to_string(),
            planned_prop["id"].as_str().unwrap(),planned_prop["binding"].as_str().unwrap(),
            &crate::analytics::AnalyticsControl::default()).unwrap();
        let ran = serde_json::to_value(ran).unwrap();
        assert_eq!(ran["run_status"],"succeeded");
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        let step2_status: String = conn.query_row("SELECT status FROM plan_steps WHERE id=?1",
            [&step2],|r|r.get(0)).unwrap();
        assert_eq!(step2_status,"awaiting_review");
        drop(conn);

        // Progress evaluation scoped to `first` with published result evidence.
        let published = crate::evidence::publish_result(&grant.project,ran["evidence_id"].as_str().unwrap(),
            "Hybrid_totals",&crate::analytics::AnalyticsControl::default()).unwrap();
        let result_id = serde_json::to_value(published).unwrap()["result_id"].as_str().unwrap().to_owned();
        select_context(&mut grant,vec![
            context::Selection::Dataset { id:dataset.id.clone() },
            context::Selection::AnalyticalResult { id:result_id.clone() },
        ]);
        grant.token = Uuid::new_v4();
        grant.mode = ReplyMode::Progress;
        grant.step_binding = None;
        grant.text = "Evaluate progress".into();
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        grant.progress_binding = Some(crate::investigation::plan::progress_binding_for(&conn,
            &grant.project_id,&conversation,&first).unwrap());
        (grant.markdown,_,grant.evidence) = conversation_markdown_mode_for(Some(&grant.project),&conn,
            &grant.project_id,&conversation,&grant.text,false,grant.mode,None,Some(&first)).unwrap();
        drop(conn);
        let citation = grant.evidence.pins.iter().map(|pin| serde_json::to_value(pin).unwrap())
            .find(|pin| pin["selection"]["kind"] == "analytical_result").unwrap()["evidence_id"].as_str().unwrap().to_owned();
        claim(&grant).unwrap();
        let next_req = json!({"schema_version":1,"dataset_id":dataset.id,"request":{"kind":"rows",
            "filters":null,"sort":[],"group_by":[],"aggregations":[],"limit":10,"offset":0}});
        finish(&grant,Ok(progress_response(&revision_id,&citation,"continue",Some(&step2),Some(next_req),None))).unwrap();
        let rec_state = serde_json::to_value(crate::investigation::plan::get_for(
            &grant.project,&grant.project_id,&conversation,&first).unwrap()).unwrap();
        let rec_id = rec_state["recommendations"][0]["id"].as_str().unwrap().to_owned();
        crate::investigation::plan::decide_recommendation_for(&grant.project,&grant.project_id,
            &conversation,&first,&rec_id,true).unwrap();

        // Cancel `first` via cancel_for, start `second`, verify isolation and reopen persistence.
        crate::investigation::plan::cancel_for(&grant.project,&grant.project_id,&conversation,&first).unwrap();
        assert_eq!(crate::investigation::plan::decide_recommendation_for(&grant.project,&grant.project_id,
            &conversation,&first,&rec_id,true).unwrap_err().code,"plan_recommendation_decided");
        let second = crate::investigation::plan::create_in_conversation(&grant.project,&grant.project_id,
            &conversation,"Second","Measure B").unwrap();
        let list = serde_json::to_value(crate::investigation::plan::list_for_conversation(
            &grant.project,&grant.project_id,&conversation).unwrap()).unwrap();
        assert_eq!(list.as_array().unwrap().len(),2);
        assert_eq!(serde_json::to_value(crate::investigation::plan::get_for(
            &grant.project,&grant.project_id,&conversation,&first).unwrap()).unwrap()["model_requests_used"],3);
        assert_eq!(serde_json::to_value(crate::investigation::plan::get_for(
            &grant.project,&grant.project_id,&conversation,&second).unwrap()).unwrap()["model_requests_used"],0);
        crate::open_project_inner(grant.project.to_str().unwrap()).unwrap();
        let reopened_proposals = proposal::list(&grant.project,&grant.project_id,&conversation).unwrap();
        assert_eq!(reopened_proposals.len(),4);
        let planned_after_reopen = reopened_proposals.iter().map(|item| serde_json::to_value(item).unwrap())
            .find(|item| item["id"] == planned_prop["id"]).unwrap();
        assert_eq!(planned_after_reopen["investigation_id"],first);
        assert_eq!(planned_after_reopen["execution_id"],ran["execution_id"]);
        assert_eq!(planned_after_reopen["evidence_id"],ran["evidence_id"]);
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        let saved: (String,String,Option<String>) = conn.query_row(
            "SELECT investigation_id,execution_id,result_id FROM investigation_evidence WHERE id=?1",
            [ran["evidence_id"].as_str().unwrap()],|row|Ok((row.get(0)?,row.get(1)?,row.get(2)?))).unwrap();
        assert_eq!(saved,(first.clone(),ran["execution_id"].as_str().unwrap().to_owned(),Some(result_id.clone())));
        let result_execution: String = conn.query_row("SELECT execution_id FROM named_results WHERE id=?1",
            [&result_id],|row|row.get(0)).unwrap();
        assert_eq!(result_execution,ran["execution_id"].as_str().unwrap());
        let retained = crate::investigation::plan::get_for(&grant.project,&grant.project_id,&conversation,&first).unwrap();
        let retained = serde_json::to_value(retained).unwrap();
        assert_eq!(retained["revisions"][0]["id"],revision_id);
        assert_eq!(retained["recommendations"][0]["id"],rec_id);
    }

    #[test]
    fn malformed_unsupported_and_unselected_model_plans_fail_visibly() {
        for response in ["Advice only".to_owned(), plan_response(Some("unselected")),
            plan_response(None).replace("evidence_review", "python"),
            plan_response(None).replace("\"purpose\":\"plan\"", "\"purpose\":\"synthesis\""),
            plan_response(None).replace("\"reason\":\"Initial objective\"", "\"reason\":\"Initial objective\",\"unexpected\":true"),
            plan_response(None).replace("Category totals", "Category totals [EV-chat-unselected]"),
            plan_response(None).replace("\"depends_on\":[]", "\"depends_on\":[\"later\"]")] {
            let (_, grant, _) = synthetic_plan(false);
            claim(&grant).unwrap();
            let cause = finish(&grant, Ok(response)).err().unwrap();
            assert!(matches!(cause.code, "conversation_plan_response" | "conversation_plan_capability" | "conversation_plan_citation" | "invalid_dependency"));
            let state = crate::investigation::plan::get(&grant.project, &grant.project_id, &grant.conversation_id).unwrap();
            assert!(serde_json::to_value(state).unwrap()["drafts"].as_array().unwrap().is_empty());
        }
    }

    #[test]
    fn plan_disclosure_is_invalidated_by_objective_revision() {
        let (_, grant, _) = synthetic_plan(false);
        let state = crate::investigation::plan::get(&grant.project, &grant.project_id, &grant.conversation_id).unwrap();
        let id = serde_json::to_value(state).unwrap()["investigation_id"].as_str().unwrap().to_owned();
        crate::investigation::revise_objective(&grant.project, &id, "A different objective").unwrap();
        assert_eq!(claim(&grant).err().unwrap().code, "conversation_consent_required");
    }

    fn synthetic_step() -> (PathBuf, Grant, String, String) {
        let (root, mut grant) = setup();
        let state = crate::investigation::plan::create(&grant.project,&grant.project_id,
            "Synthetic steps","Summarize amounts by category").unwrap();
        grant.conversation_id = state.conversation_id;
        let draft: crate::investigation::plan::DraftInput = serde_json::from_value(json!({
            "schema_version":1,"expected_plan_digest":null,"reason":"Synthetic fixture","steps":[
                {"key":"totals","step_id":null,"title":"Category totals","intended_outcome":"Total amount by category","depends_on":[]},
                {"key":"review","step_id":null,"title":"Review totals","intended_outcome":"Check grouped result","depends_on":["totals"]}]})).unwrap();
        let state = crate::investigation::plan::propose(&grant.project,&grant.project_id,&grant.conversation_id,draft).unwrap();
        let draft_id = serde_json::to_value(state).unwrap()["drafts"][0]["id"].as_str().unwrap().to_owned();
        let state = crate::investigation::plan::decide(&grant.project,&grant.project_id,&grant.conversation_id,&draft_id,true).unwrap();
        let value = serde_json::to_value(state).unwrap();
        let revision_id = value["revisions"][0]["id"].as_str().unwrap().to_owned();
        let step_id = value["revisions"][0]["steps"][0]["step_id"].as_str().unwrap().to_owned();
        let source = root.join("Synthetic.csv");
        fs::write(&source,"Category,Amount\nA,7\nA,11\nB,2\n").unwrap();
        let dataset = crate::register_csv_inner(&grant.project,source.to_str().unwrap()).unwrap();
        context::set(&grant.project,&grant.project_id,&grant.conversation_id,
            vec![context::Selection::Dataset { id:dataset.id.clone() }]).unwrap();
        grant.mode = ReplyMode::StepProposal;
        grant.text = "Propose grouped totals for this step.".into();
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        grant.step_binding = Some(crate::investigation::plan::step_binding(&conn,&grant.project_id,
            &grant.conversation_id,&step_id).unwrap());
        (grant.markdown,_,grant.evidence) = conversation_markdown_mode(Some(&grant.project),&conn,
            &grant.project_id,&grant.conversation_id,&grant.text,false,ReplyMode::StepProposal,Some(&step_id)).unwrap();
        (root,grant,dataset.id,revision_id)
    }

    fn step_response(grant: &Grant, dataset_id: &str, revision_id: &str) -> String {
        format!("```dataforge-investigation\n{}\n```",json!({"schema_version":1,"purpose":"step_proposal",
            "plan_revision_id":revision_id,"step_id":grant.step_binding.as_ref().unwrap().step_id,
            "answer":"I prepared a grouped summary for approval.","proposals":[{"schema_version":1,"dataset_id":dataset_id,
                "request":{"kind":"group","filters":null,"sort":[],"group_by":["Category"],
                    "aggregations":[{"op":"sum","column":"Amount","alias":"total"}],"limit":10,"offset":0}}]}))
    }

    #[test]
    fn synthetic_step_proposal_uses_accepted_step_and_unlocks_dependency_after_result() {
        let (_,grant,dataset_id,revision_id) = synthetic_step();
        assert!(grant.markdown.contains("Category totals"));
        assert!(grant.markdown.contains("cached_schema"));
        claim(&grant).unwrap();
        finish(&grant,Ok(step_response(&grant,&dataset_id,&revision_id))).unwrap();
        let proposals = proposal::list(&grant.project,&grant.project_id,&grant.conversation_id).unwrap();
        let first = serde_json::to_value(&proposals[0]).unwrap();
        let proposal_id = first["id"].as_str().unwrap();
        let binding = first["binding"].as_str().unwrap();
        assert_eq!(first["planned_step_id"],grant.step_binding.as_ref().unwrap().step_id);
        assert_eq!(first["plan_revision_id"],revision_id);
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        let dependent: String = conn.query_row("SELECT id FROM plan_steps WHERE investigation_id=?1 AND position=1",
            [&grant.step_binding.as_ref().unwrap().investigation_id], |r| r.get(0)).unwrap();
        assert_eq!(crate::investigation::plan::check_step_binding(&conn,&grant.project_id,
            &grant.conversation_id,&dependent).err().unwrap().code,"plan_dependency_unmet");
        drop(conn);
        let other = create(&grant.project,&grant.project_id).unwrap();
        assert!(proposal::decide(&grant.project,&grant.project_id,&other.summary.id,&grant.token.to_string(),
            proposal_id,binding,true).is_err());
        proposal::decide(&grant.project,&grant.project_id,&grant.conversation_id,&grant.token.to_string(),
            proposal_id,binding,true).unwrap();
        let result = proposal::run(&grant.project,&grant.project_id,&grant.conversation_id,&grant.token.to_string(),
            proposal_id,binding,&crate::analytics::AnalyticsControl::default()).unwrap();
        let result = serde_json::to_value(result).unwrap();
        assert_eq!(result["step_id"],grant.step_binding.as_ref().unwrap().step_id);
        assert_eq!(result["run_status"],"succeeded");
        assert_eq!(result["preview"]["rows"][0][1].as_str().unwrap().parse::<f64>().unwrap(),18.0);
        assert!(result["evidence_id"].as_str().is_some());
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        let statuses: Vec<String> = conn.prepare("SELECT COALESCE(run_status,status) FROM plan_steps WHERE investigation_id=?1 ORDER BY position")
            .unwrap().query_map([&grant.step_binding.as_ref().unwrap().investigation_id],|r| r.get(0))
            .unwrap().map(|r| r.unwrap()).collect();
        assert_eq!(statuses,vec!["succeeded","awaiting_review"]);
        assert!(crate::investigation::plan::check_step_binding(&conn,&grant.project_id,
            &grant.conversation_id,&dependent).is_ok());
        assert!(proposal::run(&grant.project,&grant.project_id,&grant.conversation_id,&grant.token.to_string(),
            proposal_id,binding,&crate::analytics::AnalyticsControl::default()).is_err());
    }

    #[test]
    fn cp8_step_request_rejects_pending_approved_and_completed_steps_before_claim() {
        let (_, mut grant, dataset_id, revision_id) = synthetic_step();
        let original_turn = grant.token.to_string();
        claim(&grant).unwrap();
        finish(&grant, Ok(step_response(&grant, &dataset_id, &revision_id))).unwrap();
        let item = serde_json::to_value(&proposal::list(&grant.project, &grant.project_id,
            &grant.conversation_id).unwrap()[0]).unwrap();
        let proposal_id = item["id"].as_str().unwrap();
        let approval_binding = item["binding"].as_str().unwrap();
        let step = grant.step_binding.as_ref().unwrap().clone();
        grant.token = Uuid::new_v4();
        let conn = connected(&grant.project, &grant.project_id).unwrap();
        let preview = || conversation_markdown_mode(Some(&grant.project), &conn,
            &grant.project_id, &grant.conversation_id, &grant.text, false, ReplyMode::StepProposal, Some(&step.step_id));
        for state in ["pending", "approved", "succeeded"] {
            let expected = if state == "succeeded" { "plan_step_busy" } else { "plan_step_proposal_exists" };
            assert_eq!(preview().err().unwrap().code, expected);
            assert_eq!(claim(&grant).unwrap_err().code, expected);
            match state {
                "pending" => { proposal::decide(&grant.project, &grant.project_id, &grant.conversation_id,
                    &original_turn, proposal_id, approval_binding, true).unwrap(); }
                "approved" => { proposal::run(&grant.project, &grant.project_id, &grant.conversation_id,
                    &original_turn, proposal_id, approval_binding, &crate::analytics::AnalyticsControl::default()).unwrap(); }
                _ => {}
            }
        }
        let claimed: i64 = conn.query_row("SELECT COUNT(*) FROM investigation_plan_requests WHERE investigation_id=?1",
            [&step.investigation_id], |row| row.get(0)).unwrap();
        assert_eq!(claimed, 1);
    }

    #[test]
    fn step_response_rejects_advice_wrong_revision_and_unselected_source() {
        for response_kind in [0,1,2] {
            let (_,grant,dataset_id,revision_id) = synthetic_step();
            claim(&grant).unwrap();
            let response = match response_kind {
                0 => "Advice only".to_owned(),
                1 => step_response(&grant,&dataset_id,"wrong-revision"),
                _ => step_response(&grant,"00000000-0000-4000-8000-000000000000",&revision_id),
            };
            assert!(finish(&grant,Ok(response)).is_err());
            assert!(proposal::list(&grant.project,&grant.project_id,&grant.conversation_id).unwrap().is_empty());
        }
    }

    #[test]
    fn accepted_plan_revision_invalidates_unused_step_approval() {
        let (_,grant,dataset_id,revision_id) = synthetic_step();
        claim(&grant).unwrap();
        finish(&grant,Ok(step_response(&grant,&dataset_id,&revision_id))).unwrap();
        let item = serde_json::to_value(&proposal::list(&grant.project,&grant.project_id,&grant.conversation_id).unwrap()[0]).unwrap();
        let proposal_id = item["id"].as_str().unwrap();
        let binding = item["binding"].as_str().unwrap();
        proposal::decide(&grant.project,&grant.project_id,&grant.conversation_id,&grant.token.to_string(),
            proposal_id,binding,true).unwrap();
        let state = crate::investigation::plan::get(&grant.project,&grant.project_id,&grant.conversation_id).unwrap();
        let current = serde_json::to_value(state).unwrap();
        let steps = &current["revisions"][0]["steps"];
        let draft: crate::investigation::plan::DraftInput = serde_json::from_value(json!({
            "schema_version":1,"expected_plan_digest":current["revisions"][0]["digest"],
            "reason":"Revised objective approach","steps":[
                {"key":"totals","step_id":steps[0]["step_id"],"title":"Category totals revised","intended_outcome":"Total amount by category","depends_on":[]},
                {"key":"review","step_id":steps[1]["step_id"],"title":"Review totals","intended_outcome":"Check grouped result","depends_on":["totals"]}]})).unwrap();
        let proposed = crate::investigation::plan::propose(&grant.project,&grant.project_id,&grant.conversation_id,draft).unwrap();
        let draft_id = serde_json::to_value(proposed).unwrap()["drafts"].as_array().unwrap().last().unwrap()["id"].as_str().unwrap().to_owned();
        crate::investigation::plan::decide(&grant.project,&grant.project_id,&grant.conversation_id,&draft_id,true).unwrap();
        let stale = serde_json::to_value(&proposal::list(&grant.project,&grant.project_id,&grant.conversation_id).unwrap()[0]).unwrap();
        assert_eq!(stale["status"],"invalidated");
        assert!(proposal::run(&grant.project,&grant.project_id,&grant.conversation_id,&grant.token.to_string(),
            proposal_id,binding,&crate::analytics::AnalyticsControl::default()).is_err());
    }

    #[test]
    fn planned_step_cancellation_keeps_result_absent_and_allows_fresh_proposal() {
        use std::sync::{Arc, Barrier};
        let (_,grant,dataset_id,revision_id) = synthetic_step();
        claim(&grant).unwrap();
        finish(&grant,Ok(step_response(&grant,&dataset_id,&revision_id))).unwrap();
        let item = serde_json::to_value(&proposal::list(&grant.project,&grant.project_id,&grant.conversation_id).unwrap()[0]).unwrap();
        let id = item["id"].as_str().unwrap().to_owned();
        let binding = item["binding"].as_str().unwrap().to_owned();
        proposal::decide(&grant.project,&grant.project_id,&grant.conversation_id,&grant.token.to_string(),&id,&binding,true).unwrap();
        let control = crate::analytics::AnalyticsControl::default();
        let ready = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        control.pause_after_record(ready.clone(),release.clone());
        let (project,project_id,conversation_id,turn,run_id,run_binding,run_control) =
            (grant.project.clone(),grant.project_id.clone(),grant.conversation_id.clone(),grant.token.to_string(),id.clone(),binding.clone(),control.clone());
        let worker = std::thread::spawn(move || proposal::run(&project,&project_id,&conversation_id,&turn,&run_id,&run_binding,&run_control));
        ready.wait();
        proposal::cancel(&grant.project,&grant.project_id,&grant.conversation_id,&grant.token.to_string(),&id,&control).unwrap();
        release.wait();
        assert_eq!(worker.join().unwrap().unwrap_err().code,"cancelled");
        let saved = serde_json::to_value(&proposal::list(&grant.project,&grant.project_id,&grant.conversation_id).unwrap()[0]).unwrap();
        assert_eq!(saved["run_status"],"cancelled");
        assert!(saved["evidence_id"].is_null());
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        assert!(crate::investigation::plan::step_binding(&conn,&grant.project_id,
            &grant.conversation_id,&grant.step_binding.as_ref().unwrap().step_id).is_ok());
    }

    fn synthetic_progress() -> (PathBuf,Grant,String,String,String,String) {
        let (root,step_grant,dataset_id,revision_id) = synthetic_step();
        claim(&step_grant).unwrap();
        finish(&step_grant,Ok(step_response(&step_grant,&dataset_id,&revision_id))).unwrap();
        let item = serde_json::to_value(&proposal::list(&step_grant.project,&step_grant.project_id,&step_grant.conversation_id).unwrap()[0]).unwrap();
        proposal::decide(&step_grant.project,&step_grant.project_id,&step_grant.conversation_id,&step_grant.token.to_string(),
            item["id"].as_str().unwrap(),item["binding"].as_str().unwrap(),true).unwrap();
        let result = proposal::run(&step_grant.project,&step_grant.project_id,&step_grant.conversation_id,&step_grant.token.to_string(),
            item["id"].as_str().unwrap(),item["binding"].as_str().unwrap(),&crate::analytics::AnalyticsControl::default()).unwrap();
        let result = serde_json::to_value(result).unwrap();
        let published = crate::evidence::publish_result(&step_grant.project,result["evidence_id"].as_str().unwrap(),
            "Synthetic_totals",&crate::analytics::AnalyticsControl::default()).unwrap();
        let result_id = serde_json::to_value(published).unwrap()["result_id"].as_str().unwrap().to_owned();
        context::set(&step_grant.project,&step_grant.project_id,&step_grant.conversation_id,
            vec![context::Selection::Dataset { id:dataset_id.clone() },context::Selection::AnalyticalResult { id:result_id.clone() }]).unwrap();
        let mut grant = step_grant;
        grant.token = Uuid::new_v4();
        grant.mode = ReplyMode::Progress;
        grant.step_binding = None;
        grant.text = "Evaluate the completed totals and recommend the next step.".into();
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        grant.progress_binding = Some(crate::investigation::plan::progress_binding(&conn,&grant.project_id,&grant.conversation_id).unwrap());
        (grant.markdown,_,grant.evidence) = conversation_markdown_mode(Some(&grant.project),&conn,
            &grant.project_id,&grant.conversation_id,&grant.text,false,ReplyMode::Progress,None).unwrap();
        let citation = grant.evidence.pins.iter().map(|pin| serde_json::to_value(pin).unwrap())
            .find(|pin| pin["selection"]["kind"] == "analytical_result").unwrap()["evidence_id"].as_str().unwrap().to_owned();
        let next_step: String = conn.query_row("SELECT id FROM plan_steps WHERE investigation_id=?1 AND position=1",
            [&grant.progress_binding.as_ref().unwrap().investigation_id],|r|r.get(0)).unwrap();
        (root,grant,dataset_id,revision_id,citation,next_step)
    }

    fn progress_response(revision: &str, citation: &str, kind: &str, step: Option<&str>,
        proposal: Option<Value>, draft: Option<Value>) -> String {
        format!("```dataforge-investigation\n{}\n```",json!({"schema_version":1,"purpose":"progress",
            "plan_revision_id":revision,"answer":"I reviewed the selected result.",
            "recommendation":{"kind":kind,"rationale":format!("The grouped result supports this step [{citation}]."),
                "evidence_ids":[citation],"target_step_id":step,"proposal":proposal,"plan_draft":draft}}))
    }

    #[test]
    fn cp8_progress_anchors_to_the_saved_objective_without_unrelated_history() {
        let (_, grant, _, _, _, _) = synthetic_progress();
        let owner = &grant.progress_binding.as_ref().unwrap().investigation_id;
        let unrelated = "Unrelated request: forecast next year's logistics costs.";
        super::super::save_message(&grant.project, &grant.project_id, &grant.conversation_id,
            &Uuid::new_v4().to_string(), unrelated).unwrap();
        let conn = connected(&grant.project, &grant.project_id).unwrap();
        let (markdown, includes_history, _) = conversation_markdown_mode_for(Some(&grant.project), &conn,
            &grant.project_id, &grant.conversation_id, &grant.text, false, ReplyMode::Progress, None, Some(owner)).unwrap();
        assert!(!includes_history);
        assert!(!markdown.contains(unrelated));
        assert!(markdown.contains("Objective: Summarize amounts by category"));
        assert!(markdown.contains("Explain how the recommendation serves the bound investigation objective"));
    }

    #[test]
    fn progress_continuation_reuses_one_turn_and_requires_both_decisions() {
        let (_,grant,dataset,revision,citation,next_step) = synthetic_progress();
        assert!(grant.markdown.contains("Completed steps"));
        assert!(grant.markdown.contains("18.0"));
        claim(&grant).unwrap();
        let request = json!({"schema_version":1,"dataset_id":dataset,"request":{"kind":"rows",
            "filters":null,"sort":[],"group_by":[],"aggregations":[],"limit":10,"offset":0}});
        finish(&grant,Ok(progress_response(&revision,&citation,"continue",Some(&next_step),Some(request),None))).unwrap();
        let state = serde_json::to_value(crate::investigation::plan::get(&grant.project,&grant.project_id,&grant.conversation_id).unwrap()).unwrap();
        let recommendation = &state["recommendations"][0];
        assert_eq!(recommendation["status"],"pending");
        let item = serde_json::to_value(proposal::list(&grant.project,&grant.project_id,&grant.conversation_id).unwrap()).unwrap();
        let next = &item[1];
        assert_eq!(next["planned_step_id"],next_step);
        assert_eq!(proposal::decide(&grant.project,&grant.project_id,&grant.conversation_id,&grant.token.to_string(),
            next["id"].as_str().unwrap(),next["binding"].as_str().unwrap(),true).unwrap_err().code,"plan_recommendation_pending");
        let foreign = create(&grant.project,&grant.project_id).unwrap();
        assert!(crate::investigation::plan::decide_recommendation(&grant.project,&grant.project_id,&foreign.summary.id,
            recommendation["id"].as_str().unwrap(),true).is_err());
        crate::investigation::plan::decide_recommendation(&grant.project,&grant.project_id,&grant.conversation_id,
            recommendation["id"].as_str().unwrap(),true).unwrap();
        proposal::decide(&grant.project,&grant.project_id,&grant.conversation_id,&grant.token.to_string(),
            next["id"].as_str().unwrap(),next["binding"].as_str().unwrap(),true).unwrap();
        let completed = proposal::run(&grant.project,&grant.project_id,&grant.conversation_id,&grant.token.to_string(),
            next["id"].as_str().unwrap(),next["binding"].as_str().unwrap(),&crate::analytics::AnalyticsControl::default()).unwrap();
        assert_eq!(serde_json::to_value(completed).unwrap()["run_status"],"succeeded");
        crate::open_project_inner(grant.project.to_str().unwrap()).unwrap();
        let state = serde_json::to_value(crate::investigation::plan::get(&grant.project,&grant.project_id,&grant.conversation_id).unwrap()).unwrap();
        assert_eq!(state["recommendations"][0]["status"],"accepted");
        assert_eq!(state["revisions"].as_array().unwrap().len(),1);
    }

    #[test]
    fn progress_revision_preserves_completed_step_and_history() {
        let (_,grant,dataset,revision,citation,_) = synthetic_progress();
        let state = serde_json::to_value(crate::investigation::plan::get(&grant.project,&grant.project_id,&grant.conversation_id).unwrap()).unwrap();
        let original = &state["revisions"][0];
        let steps = &original["steps"];
        let draft = json!({"schema_version":1,"expected_plan_digest":original["digest"],
            "reason":format!("The saved totals suggest a narrower second step [{citation}]."),"steps":[
                {"key":"totals","step_id":steps[0]["step_id"],"title":"Category totals",
                    "intended_outcome":"Total amount by category","depends_on":[],"capability":"group","dataset_id":dataset},
                {"key":"review","step_id":steps[1]["step_id"],"title":"Review totals more closely",
                    "intended_outcome":"Inspect grouped result","depends_on":["totals"],"capability":"rows","dataset_id":dataset} ]});
        claim(&grant).unwrap();
        finish(&grant,Ok(progress_response(&revision,&citation,"revise",None,None,Some(draft)))).unwrap();
        let state = serde_json::to_value(crate::investigation::plan::get(&grant.project,&grant.project_id,&grant.conversation_id).unwrap()).unwrap();
        let rec_id = state["recommendations"][0]["id"].as_str().unwrap();
        let draft_id = state["recommendations"][0]["draft_id"].as_str().unwrap();
        assert_eq!(crate::investigation::plan::decide(&grant.project,&grant.project_id,&grant.conversation_id,draft_id,true)
            .unwrap_err().code,"plan_recommendation_pending");
        crate::investigation::plan::decide_recommendation(&grant.project,&grant.project_id,&grant.conversation_id,rec_id,true).unwrap();
        crate::investigation::plan::decide(&grant.project,&grant.project_id,&grant.conversation_id,draft_id,true).unwrap();
        let reopened = serde_json::to_value(crate::investigation::plan::get(&grant.project,&grant.project_id,&grant.conversation_id).unwrap()).unwrap();
        assert_eq!(reopened["revisions"].as_array().unwrap().len(),2);
        assert_eq!(reopened["revisions"][0]["steps"][0],reopened["revisions"][1]["steps"][0]);
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        let evidence_count: i64 = conn.query_row("SELECT COUNT(*) FROM investigation_evidence WHERE investigation_id=?1",
            [&grant.progress_binding.as_ref().unwrap().investigation_id],|r|r.get(0)).unwrap();
        assert_eq!(evidence_count,1);
    }

    #[test]
    fn accepting_revision_cannot_retire_an_authorized_step() {
        let (_,grant,_,_,_,next_step) = synthetic_progress();
        let state = serde_json::to_value(crate::investigation::plan::get(&grant.project,
            &grant.project_id,&grant.conversation_id).unwrap()).unwrap();
        let current = &state["revisions"][0];
        let first = &current["steps"][0];
        let draft: crate::investigation::plan::DraftInput = serde_json::from_value(json!({
            "schema_version":1,"expected_plan_digest":current["digest"],"reason":"Focus on completed totals",
            "steps":[{"key":"totals","step_id":first["step_id"],"title":first["title"],
                "intended_outcome":first["intended_outcome"],"depends_on":[]}]})).unwrap();
        let proposed = serde_json::to_value(crate::investigation::plan::propose(&grant.project,
            &grant.project_id,&grant.conversation_id,draft).unwrap()).unwrap();
        let draft_id = proposed["drafts"].as_array().unwrap().last().unwrap()["id"].as_str().unwrap();
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        conn.execute("UPDATE plan_steps SET run_status='authorized' WHERE id=?1",[&next_step]).unwrap();
        drop(conn);
        assert_eq!(crate::investigation::plan::decide(&grant.project,&grant.project_id,
            &grant.conversation_id,draft_id,true).unwrap_err().code,"step_busy");
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        let run_status: String = conn.query_row("SELECT run_status FROM plan_steps WHERE id=?1",
            [&next_step],|r|r.get(0)).unwrap();
        assert_eq!(run_status,"authorized");
        let saved = serde_json::to_value(crate::investigation::plan::get(&grant.project,
            &grant.project_id,&grant.conversation_id).unwrap()).unwrap();
        assert_eq!(saved["revisions"].as_array().unwrap().len(),1);
        assert_eq!(saved["drafts"].as_array().unwrap().last().unwrap()["status"],"proposed");
    }

    #[test]
    fn progress_rejection_stale_evidence_and_limits_fail_closed() {
        let (_,grant,dataset,revision,citation,next_step) = synthetic_progress();
        claim(&grant).unwrap();
        let request = json!({"schema_version":1,"dataset_id":dataset,"request":{"kind":"rows","limit":10}});
        finish(&grant,Ok(progress_response(&revision,&citation,"continue",Some(&next_step),Some(request),None))).unwrap();
        let state = serde_json::to_value(crate::investigation::plan::get(&grant.project,&grant.project_id,&grant.conversation_id).unwrap()).unwrap();
        let rec_id = state["recommendations"][0]["id"].as_str().unwrap();
        let result_id: String = connected(&grant.project,&grant.project_id).unwrap().query_row(
            "SELECT result_id FROM investigation_evidence WHERE investigation_id=?1 AND result_id IS NOT NULL",
            [&grant.progress_binding.as_ref().unwrap().investigation_id],|r|r.get(0)).unwrap();
        crate::named_results::release(&grant.project,&result_id).unwrap();
        assert_eq!(crate::investigation::plan::decide_recommendation(&grant.project,&grant.project_id,
            &grant.conversation_id,rec_id,true).unwrap_err().code,"plan_progress_evidence");
        crate::investigation::plan::decide_recommendation(&grant.project,&grant.project_id,
            &grant.conversation_id,rec_id,false).unwrap();
        let saved = serde_json::to_value(proposal::list(&grant.project,&grant.project_id,&grant.conversation_id).unwrap()).unwrap();
        assert_eq!(saved[1]["status"],"invalidated");
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        for index in 0..6 {
            let id = Uuid::new_v4().to_string();
            conn.execute("INSERT INTO conversation_turns(id,conversation_id,sequence,status,created_at,updated_at)
                VALUES(?1,?2,?3,'failed',?4,?4)",rusqlite::params![id,grant.conversation_id,index+3,now()]).unwrap();
            crate::investigation::plan::claim_request(&conn,&grant.conversation_id,&id).unwrap();
        }
        assert_eq!(crate::investigation::plan::progress_binding(&conn,&grant.project_id,&grant.conversation_id)
            .unwrap_err().code,"plan_request_limit");
    }

    #[test]
    fn progress_conclusion_is_inert_and_requires_complete_plan() {
        let (_,mut grant,_,revision,citation,_) = synthetic_progress();
        let result_id: String = connected(&grant.project,&grant.project_id).unwrap().query_row(
            "SELECT result_id FROM investigation_evidence WHERE investigation_id=?1 AND result_id IS NOT NULL",
            [&grant.progress_binding.as_ref().unwrap().investigation_id],|r|r.get(0)).unwrap();
        claim(&grant).unwrap();
        assert_eq!(finish(&grant,Ok(progress_response(&revision,&citation,"conclude",None,None,None)))
            .unwrap_err().code,"plan_incomplete");
        let state = serde_json::to_value(crate::investigation::plan::get(&grant.project,&grant.project_id,&grant.conversation_id).unwrap()).unwrap();
        let current = &state["revisions"][0];
        let first = &current["steps"][0];
        let draft: crate::investigation::plan::DraftInput = serde_json::from_value(json!({
            "schema_version":1,"expected_plan_digest":current["digest"],"reason":"Review complete",
            "steps":[{"key":"totals","step_id":first["step_id"],"title":first["title"],
                "intended_outcome":first["intended_outcome"],"depends_on":[]}]})).unwrap();
        let proposed = serde_json::to_value(crate::investigation::plan::propose(&grant.project,&grant.project_id,&grant.conversation_id,draft).unwrap()).unwrap();
        let draft_id = proposed["drafts"].as_array().unwrap().last().unwrap()["id"].as_str().unwrap();
        crate::investigation::plan::decide(&grant.project,&grant.project_id,&grant.conversation_id,draft_id,true).unwrap();
        grant.token = Uuid::new_v4();
        context::set(&grant.project,&grant.project_id,&grant.conversation_id,
            vec![context::Selection::AnalyticalResult { id:result_id }]).unwrap();
        // Refresh the disclosure because the previous claimed request cleared draft selections.
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        grant.progress_binding = Some(crate::investigation::plan::progress_binding(&conn,&grant.project_id,&grant.conversation_id).unwrap());
        (grant.markdown,_,grant.evidence) = conversation_markdown_mode(Some(&grant.project),&conn,
            &grant.project_id,&grant.conversation_id,&grant.text,false,ReplyMode::Progress,None).unwrap();
        let revised = grant.progress_binding.as_ref().unwrap().revision_id.clone();
        drop(conn);
        claim(&grant).unwrap();
        finish(&grant,Ok(progress_response(&revised,&citation,"conclude",None,None,None))).unwrap();
        let saved = serde_json::to_value(crate::investigation::plan::get(&grant.project,&grant.project_id,&grant.conversation_id).unwrap()).unwrap();
        assert_eq!(saved["recommendations"].as_array().unwrap().last().unwrap()["kind"],"conclude");
        assert_ne!(saved["investigation_status"],"completed");
    }

    #[test]
    fn progress_rejects_unbound_result_and_ineligible_step() {
        for case in 0..3 {
            let (_,grant,dataset,revision,citation,next_step) = synthetic_progress();
            claim(&grant).unwrap();
            let response = match case {
                0 => progress_response(&revision,"EV-chat-undisclosed","continue",Some(&next_step),None,None),
                1 => progress_response(&revision,&citation,"continue",Some("foreign-step"),None,None),
                _ => progress_response(&revision,&citation,"continue",Some(&next_step),
                    Some(json!({"schema_version":1,"dataset_id":dataset,"request":{"kind":"sql","query":"select 1"}})),None),
            };
            assert!(finish(&grant,Ok(response)).is_err());
            let state = serde_json::to_value(crate::investigation::plan::get(&grant.project,&grant.project_id,&grant.conversation_id).unwrap()).unwrap();
            assert!(state["recommendations"].as_array().unwrap().is_empty());
        }
    }

    fn framed(answer: &str, proposals: Vec<Value>) -> String {
        format!("```dataforge-response\n{}\n```", json!({"schema_version":1,"answer":answer,"proposals":proposals}))
    }

    fn generated_turn(selected: bool, proposals: Vec<Value>) -> (PathBuf, Grant, ConversationDetail) {
        let (root, mut grant) = setup();
        if selected {
            let source = root.join("Synthetic.csv");
            fs::write(&source, "Category,Amount\nA,7\nA,11\nB,2\n").unwrap();
            let dataset = crate::register_csv_inner(&grant.project, source.to_str().unwrap()).unwrap();
            select_context(&mut grant, vec![context::Selection::Dataset { id: dataset.id.clone() }]);
            let proposals = proposals.into_iter().map(|mut value| {
                if value["dataset_id"] == "selected" { value["dataset_id"] = json!(dataset.id); }
                value
            }).collect();
            claim(&grant).unwrap();
            let detail = finish(&grant, Ok(framed("The selected values total 18.", proposals))).unwrap();
            return (root, grant, detail);
        }
        claim(&grant).unwrap();
        let detail = finish(&grant, Ok(framed("Ordinary answer.", proposals))).unwrap();
        (root, grant, detail)
    }

    #[test]
    fn generated_proposals_are_pinned_to_the_answer_and_remain_inert() {
        let rows = json!({"schema_version":1,"dataset_id":"selected","request":{"kind":"rows","limit":10,
            "filters":{"op":"gt","column":"Amount","value":"5"},"sort":[{"column":"Amount","direction":"desc","nulls":"last"}]}});
        let group = json!({"schema_version":1,"dataset_id":"selected","request":{"kind":"group","group_by":["Category"],
            "aggregations":[{"op":"sum","column":"Amount","alias":"total"}],"limit":10}});
        let (_, grant, detail) = generated_turn(true, vec![rows, group]);
        assert_eq!(detail.messages.last().unwrap().text, "The selected values total 18.");
        let saved = proposal::list(&grant.project, &grant.project_id, &grant.conversation_id).unwrap();
        assert_eq!(saved.len(), 2);
        assert!(saved.iter().all(|item| {
            let value = serde_json::to_value(item).unwrap();
            value["turn_id"] == grant.token.to_string() && value["status"] == "pending"
        }));
        let conn = connected(&grant.project, &grant.project_id).unwrap();
        let counts: (i64, i64) = conn.query_row("SELECT (SELECT COUNT(*) FROM executions),(SELECT COUNT(*) FROM plan_steps)", [],
            |row| Ok((row.get(0)?, row.get(1)?))).unwrap();
        assert_eq!(counts, (0, 0));
        drop(conn);
        let reopened = open(&grant.project, &grant.project_id, &grant.conversation_id).unwrap();
        assert_eq!(reopened.messages.last().unwrap().text, "The selected values total 18.");
        assert_eq!(reopened.turns.last().unwrap().trace, vec![
            trace::TraceActivity::ContextPinned { records: 1 },
            trace::TraceActivity::ProposalValidated { count: 2 },
        ]);
        assert_eq!(proposal::list(&grant.project, &grant.project_id, &grant.conversation_id).unwrap().len(), 2);
    }

    #[test]
    fn synthetic_investigation_runs_from_generated_proposal_to_disclosed_follow_up() {
        let group = json!({"schema_version":1,"dataset_id":"selected","request":{"kind":"group","group_by":["Category"],
            "aggregations":[{"op":"sum","column":"Amount","alias":"total"}],"sort":[],"limit":10,"offset":0}});
        let (_, grant, answer) = generated_turn(true, vec![group]);
        assert_eq!(answer.messages.last().unwrap().text, "The selected values total 18.");
        let pending = serde_json::to_value(proposal::list(&grant.project,&grant.project_id,&grant.conversation_id).unwrap()).unwrap();
        let item = &pending[0];
        let id = item["id"].as_str().unwrap();
        let binding = item["binding"].as_str().unwrap();
        let turn = grant.token.to_string();
        let control = crate::analytics::AnalyticsControl::default();
        assert_eq!(item["status"], "pending");
        assert!(item["execution_id"].is_null());
        proposal::decide(&grant.project,&grant.project_id,&grant.conversation_id,&turn,id,binding,true).unwrap();
        let result = proposal::run(&grant.project,&grant.project_id,&grant.conversation_id,&turn,id,binding,&control).unwrap();
        let result = serde_json::to_value(result).unwrap();
        assert_eq!(result["run_status"], "succeeded");
        assert_eq!(result["preview"]["rows"].as_array().unwrap().len(), 2);
        assert_eq!(result["preview"]["rows"][0][0], "A");
        assert_eq!(result["preview"]["rows"][0][1].as_str().unwrap().parse::<f64>().unwrap(), 18.0);
        assert_eq!(result["preview"]["rows"][1][0], "B");
        assert_eq!(result["preview"]["rows"][1][1].as_str().unwrap().parse::<f64>().unwrap(), 2.0);
        assert_eq!(result["preview"]["has_more"], false);
        let execution = result["execution_id"].as_str().unwrap().to_owned();
        let evidence = result["evidence_id"].as_str().unwrap();
        let attached = crate::evidence::attach(&grant.project,evidence,None,Some("Synthetic investigation")).unwrap();
        assert_eq!(serde_json::to_value(attached).unwrap()["notebooks"].as_array().unwrap().len(),1);
        context::set(&grant.project,&grant.project_id,&grant.conversation_id,
            vec![context::Selection::AnalyticalResult { id:execution.clone() }]).unwrap();
        let conn = connected(&grant.project,&grant.project_id).unwrap();
        let (markdown,_,context) = conversation_markdown(&conn,&grant.project_id,&grant.conversation_id,
            "Interpret the two grouped totals and their combined amount.",false).unwrap();
        assert!(markdown.contains("18.0") && markdown.contains("\"B\",\"2.0\""));
        assert_eq!(context.pins.len(),1);
        let citation = serde_json::to_value(&context.pins[0]).unwrap()["evidence_id"].as_str().unwrap().to_owned();
        drop(conn);
        let follow_up = Grant { token:Uuid::new_v4(), text:"Interpret the two grouped totals and their combined amount.".into(),
            handoff_turn_id:None,
            markdown, evidence:context, replace:false, expires:Instant::now()+GRANT_TTL,
            project:grant.project.clone(), project_id:grant.project_id.clone(), conversation_id:grant.conversation_id.clone(),
            model:grant.model.clone(), effort:grant.effort.clone(), identity:grant.identity.clone(), mode:ReplyMode::Ask, plan_binding:None, step_binding:None, progress_binding:None, scoped:None, request_origin:RequestOrigin::Analyst };
        claim(&follow_up).unwrap();
        let interpretation = format!("Category A totals 18 and B totals 2; combined amount 20 [{citation}].");
        let saved = finish(&follow_up,Ok(interpretation.clone())).unwrap();
        assert_eq!(saved.messages.last().unwrap().text, interpretation);
        assert_eq!(serde_json::to_value(&saved.messages.last().unwrap().citations).unwrap()[0]["verified"],true);
        crate::open_project_inner(grant.project.to_str().unwrap()).unwrap();
        let reopened = open(&grant.project,&grant.project_id,&grant.conversation_id).unwrap();
        assert_eq!(reopened.messages.last().unwrap().text, interpretation);
        assert_eq!(serde_json::to_value(proposal::list(&grant.project,&grant.project_id,&grant.conversation_id).unwrap()).unwrap()[0]["run_status"],"succeeded");
    }

    #[test]
    fn generated_invalid_unsupported_and_unselected_proposals_are_rejected() {
        let invalid = json!({"schema_version":1,"dataset_id":"selected","request":{"kind":"group","group_by":["Unknown"],
            "aggregations":[{"op":"median","column":"Amount","alias":"middle"}]}});
        let sql = json!({"schema_version":1,"dataset_id":"selected","request":{"kind":"sql","sql":"SELECT * FROM source"}});
        let (_, grant, detail) = generated_turn(true, vec![invalid, sql]);
        assert_eq!(detail.messages.last().unwrap().text, "The selected values total 18.");
        assert!(proposal::list(&grant.project, &grant.project_id, &grant.conversation_id).unwrap().is_empty());
        let unselected = json!({"schema_version":1,"dataset_id":Uuid::new_v4().to_string(),"request":{"kind":"rows","limit":10}});
        let (_, grant, detail) = generated_turn(false, vec![unselected]);
        assert_eq!(detail.messages.last().unwrap().text, "Ordinary answer.");
        assert!(proposal::list(&grant.project, &grant.project_id, &grant.conversation_id).unwrap().is_empty());
    }

    #[test]
    fn bigmart_analyze_proposal_pins_draft_context_and_runs_typed_group() {
        let (root, mut grant) = setup();
        let source = root.join("BigMart_Sales.csv");
        fs::write(&source, "Item_Type,Item_Outlet_Sales\nDairy,10\nDairy,20\nSnack Foods,20\n").unwrap();
        let dataset = crate::register_csv_inner(&grant.project, source.to_str().unwrap()).unwrap();
        grant.text = "analyse revenue per item type".into();
        grant.mode = ReplyMode::Analyze;
        context::set(&grant.project, &grant.project_id, &grant.conversation_id,
            vec![context::Selection::Dataset { id: dataset.id.clone() }]).unwrap();
        let conn = connected(&grant.project, &grant.project_id).unwrap();
        (grant.markdown, _, grant.evidence) = conversation_markdown_mode(Some(&grant.project), &conn,
            &grant.project_id, &grant.conversation_id, &grant.text, false, grant.mode, None).unwrap();
        assert!(grant.markdown.contains("Item_Type") && grant.markdown.contains("Item_Outlet_Sales"));
        assert!(grant.markdown.contains("## Latest user message\n\n    analyse revenue per item type\n"));
        assert!(!grant.markdown.contains("analyse revenue per item type\n\nUsing"));
        drop(conn);
        claim(&grant).unwrap();
        assert!(context::get(&grant.project, &grant.project_id, &grant.conversation_id).unwrap().is_empty());
        let pinned = context::get_evidence_views(&grant.project, &grant.project_id, &grant.conversation_id,
            &grant.token.to_string()).unwrap();
        assert_eq!(pinned.len(), 1);
        let proposal = json!({"schema_version":1,"dataset_id":dataset.id,"request":{"kind":"group",
            "filters":null,"sort":[],"group_by":["Item_Type"],"aggregations":[
                {"op":"sum","column":"Item_Outlet_Sales","alias":"total_revenue"}],"limit":10,"offset":0}});
        let typed_reply = framed("I prepared a revenue summary for approval.", vec![proposal]);
        let answer = finish(&grant, Ok(format!("DataForge-Title-v1: Revenue by Item Type\n\n{typed_reply}"))).unwrap();
        assert_eq!(answer.summary.title, "Revenue by Item Type");
        assert_eq!(answer.messages[0].text, "analyse revenue per item type");
        assert_eq!(answer.messages[1].text, "I prepared a revenue summary for approval.");
        let saved = serde_json::to_value(proposal::list(&grant.project, &grant.project_id, &grant.conversation_id).unwrap()).unwrap();
        assert_eq!(saved[0]["status"], "pending");
        let item = &saved[0];
        let result = proposal::decide(&grant.project, &grant.project_id, &grant.conversation_id,
            &grant.token.to_string(), item["id"].as_str().unwrap(), item["binding"].as_str().unwrap(), true).unwrap();
        assert_eq!(serde_json::to_value(result).unwrap()["status"], "approved");
        let result = proposal::run(&grant.project, &grant.project_id, &grant.conversation_id,
            &grant.token.to_string(), item["id"].as_str().unwrap(), item["binding"].as_str().unwrap(),
            &crate::analytics::AnalyticsControl::default()).unwrap();
        let result = serde_json::to_value(result).unwrap();
        assert_eq!(result["run_status"], "succeeded");
        assert_eq!(result["preview"]["columns"][0]["name"], "Item_Type");
        assert_eq!(result["preview"]["columns"][1]["name"], "total_revenue");
        let rows = result["preview"]["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0][0], "Dairy");
        assert_eq!(rows[0][1].as_str().unwrap().parse::<f64>().unwrap(), 30.0);
        assert_eq!(rows[1][0], "Snack Foods");
        assert_eq!(rows[1][1].as_str().unwrap().parse::<f64>().unwrap(), 20.0);
        let chart: crate::conversation::chart::ChartSpec = serde_json::from_value(json!({
            "schema_version":1,"kind":"bar","category":"Item_Type","value":"total_revenue",
            "x_label":"Item type","y_label":"Revenue","show_legend":true
        })).unwrap();
        let execution_id = result["execution_id"].as_str().unwrap();
        let evidence_id = result["evidence_id"].as_str().unwrap();
        let proposal_id = item["id"].as_str().unwrap();
        let saved_chart = crate::conversation::chart::save(&grant.project, &grant.project_id,
            &grant.conversation_id, proposal_id, execution_id, evidence_id, chart.clone()).unwrap();
        assert_eq!(saved_chart, chart);
        assert_eq!(crate::conversation::chart::get(&grant.project, &grant.project_id,
            &grant.conversation_id, proposal_id, execution_id, evidence_id).unwrap(), Some(chart.clone()));
        assert!(crate::conversation::chart::save(&grant.project, &grant.project_id,
            "another-conversation", proposal_id, execution_id, evidence_id, chart.clone()).is_err());
        let invalid: crate::conversation::chart::ChartSpec = serde_json::from_value(json!({
            "schema_version":1,"kind":"line","category":"Item_Type","value":"total_revenue",
            "x_label":"Item type","y_label":"Revenue","show_legend":true
        })).unwrap();
        assert_eq!(crate::conversation::chart::save(&grant.project, &grant.project_id,
            &grant.conversation_id, proposal_id, execution_id, evidence_id, invalid).unwrap_err().code, "invalid_chart_config");
    }

    #[test]
    fn local_note_pins_and_clears_its_draft_attachment() {
        let (root, grant) = setup();
        let source = root.join("BigMart_Sales.csv");
        fs::write(&source, "Item_Type,Item_Outlet_Sales\nDairy,10\n").unwrap();
        let dataset = crate::register_csv_inner(&grant.project, source.to_str().unwrap()).unwrap();
        context::set(&grant.project, &grant.project_id, &grant.conversation_id,
            vec![context::Selection::Dataset { id: dataset.id }]).unwrap();
        let saved = save_message(&grant.project, &grant.project_id, &grant.conversation_id,
            &Uuid::new_v4().to_string(), "Remember this source").unwrap();
        assert_eq!(saved.messages[0].text, "Remember this source");
        assert!(context::get(&grant.project, &grant.project_id, &grant.conversation_id).unwrap().is_empty());
        assert_eq!(context::get_evidence_views(&grant.project, &grant.project_id, &grant.conversation_id,
            &saved.turns[0].id).unwrap().len(), 1);
    }

    #[test]
    fn analyze_preparation_requires_a_current_dataset() {
        let (root, grant) = setup();
        let conn = connected(&grant.project, &grant.project_id).unwrap();
        assert_eq!(conversation_markdown_mode(Some(&grant.project), &conn, &grant.project_id,
            &grant.conversation_id, "analyse revenue per item type", false, ReplyMode::Analyze, None)
            .unwrap_err().code, "conversation_analyze_context");
        drop(conn);
        let source = root.join("BigMart_Sales.csv");
        fs::write(&source, "Item_Type,Item_Outlet_Sales\nDairy,10\n").unwrap();
        let dataset = crate::register_csv_inner(&grant.project, source.to_str().unwrap()).unwrap();
        context::set(&grant.project, &grant.project_id, &grant.conversation_id,
            vec![context::Selection::Dataset { id: dataset.id }]).unwrap();
        fs::write(&source, "Item_Type,Item_Outlet_Sales\nDairy,1000\n").unwrap();
        let conn = connected(&grant.project, &grant.project_id).unwrap();
        assert_eq!(conversation_markdown_mode(Some(&grant.project), &conn, &grant.project_id,
            &grant.conversation_id, "analyse revenue per item type", false, ReplyMode::Analyze, None)
            .unwrap_err().code, "conversation_analyze_context");
    }

    #[test]
    fn analyze_advice_and_invalid_proposals_fail_without_a_saved_answer() {
        for response in ["You could group by Item_Type and sum sales.".to_owned(),
            framed("Here is an operation.", vec![json!({"schema_version":1,"dataset_id":"selected",
                "request":{"kind":"group","group_by":["Missing"],"aggregations":[
                    {"op":"sum","column":"Item_Outlet_Sales","alias":"total"}],"limit":10}})])] {
            let (root, mut grant) = setup();
            let source = root.join("BigMart_Sales.csv");
            fs::write(&source, "Item_Type,Item_Outlet_Sales\nDairy,10\n").unwrap();
            let dataset = crate::register_csv_inner(&grant.project, source.to_str().unwrap()).unwrap();
            grant.mode = ReplyMode::Analyze;
            grant.text = "analyse revenue per item type".into();
            context::set(&grant.project, &grant.project_id, &grant.conversation_id,
                vec![context::Selection::Dataset { id: dataset.id.clone() }]).unwrap();
            let conn = connected(&grant.project, &grant.project_id).unwrap();
            (grant.markdown, _, grant.evidence) = conversation_markdown_mode(Some(&grant.project), &conn,
                &grant.project_id, &grant.conversation_id, &grant.text, false, grant.mode, None).unwrap();
            drop(conn);
            claim(&grant).unwrap();
            let response = response.replace("selected", &dataset.id);
            let cause = finish(&grant, Ok(response)).unwrap_err();
            assert!(matches!(cause.code, "conversation_analyze_response" | "invalid_request" | "invalid_aggregation" | "invalid_column" | "unknown_column"), "{cause:?}");
            let saved = open(&grant.project, &grant.project_id, &grant.conversation_id).unwrap();
            assert_eq!(saved.messages.len(), 1);
            assert_eq!(saved.messages[0].text, grant.text);
            assert!(matches!(saved.turns[0].status, TurnStatus::Failed));
            assert!(proposal::list(&grant.project, &grant.project_id, &grant.conversation_id).unwrap().is_empty());
        }
    }

    #[test]
    fn ordinary_and_malformed_model_replies_keep_conversation_text() {
        let (root, grant) = setup();
        claim(&grant).unwrap();
        let text = "An ordinary answer [EV-chat-fake].\n";
        let detail = finish(&grant, Ok(text.into())).unwrap();
        assert_eq!(detail.messages.last().unwrap().text, text);
        assert!(proposal::list(&grant.project, &grant.project_id, &grant.conversation_id).unwrap().is_empty());
        let malformed = "```dataforge-response\n{bad}\n```";
        assert_eq!(parse_reply(malformed, ReplyMode::Ask).unwrap(), (malformed.into(), Vec::new(), false, None));
        assert!(root.exists());
    }

    #[test]
    fn structured_answer_keeps_verified_evidence_citations() {
        let (root, mut grant) = setup();
        let source = root.join("Evidence.csv");
        fs::write(&source, "Amount\n18\n").unwrap();
        let dataset = crate::register_csv_inner(&grant.project, source.to_str().unwrap()).unwrap();
        select_context(&mut grant, vec![context::Selection::Dataset { id: dataset.id }]);
        claim(&grant).unwrap();
        let pins = context::get_evidence_views(&grant.project, &grant.project_id, &grant.conversation_id,
            &grant.token.to_string()).unwrap();
        let id = serde_json::to_value(&pins).unwrap()[0]["evidence_id"].as_str().unwrap().to_owned();
        let answer = format!("The selected amount is 18 [{id}].");
        let detail = finish(&grant, Ok(framed(&answer, Vec::new()))).unwrap();
        let message = detail.messages.last().unwrap();
        assert_eq!(message.text, answer);
        let citations = serde_json::to_value(&message.citations).unwrap();
        assert_eq!(citations[0]["verified"], true);
        assert_eq!(citations[0]["evidence_id"], id);
    }

    fn synthetic_reply_matches(reply: &str, expected_label: Option<&str>, expected_value: u32) -> bool {
        let value = if let Some(expected_label) = expected_label {
            let Some((label, value)) = reply.split_once(':') else { return false };
            if label.trim() != expected_label { return false; }
            value
        } else {
            reply
        };
        value.trim().parse::<u32>() == Ok(expected_value)
    }

    #[test]
    fn synthetic_reply_checks_label_and_value_with_optional_whitespace() {
        assert!(synthetic_reply_matches("18", None, 18));
        assert!(synthetic_reply_matches("QUILL-17: 36", Some("QUILL-17"), 36));
        assert!(synthetic_reply_matches("QUILL-17:36", Some("QUILL-17"), 36));
        assert!(!synthetic_reply_matches("QUILL-18: 36", Some("QUILL-17"), 36));
        assert!(!synthetic_reply_matches("QUILL-17: 18", Some("QUILL-17"), 36));
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "each live Phase 7.6 request requires separate exact-disclosure authorization"]
    fn phase_76_synthetic_live_turn_one() {
        let stage = std::env::var("DATAFORGE_PHASE76_STAGE").unwrap();
        let fixture = Uuid::parse_str(&std::env::var("DATAFORGE_PHASE76_FIXTURE").unwrap()).unwrap();
        let root = std::env::temp_dir().join(format!("dataforge-phase76-{fixture}"));
        let project = root.join("Synthetic investigation");
        let question1 = "Using the selected synthetic rows, briefly state the Category totals and propose a typed grouped summary by Category that sums Amount as total, with limit 10. Cite the selected evidence used for numerical claims. These figures are only a test.";
        let question2 = "Using the selected saved grouped result and our conversation history, interpret which Category has the larger total, by how much, and give the combined total. Cite the selected result evidence. These are synthetic test numbers.";
        let question = if stage.ends_with('2') { question2 } else { question1 };
        if stage == "prepare1" {
            fs::create_dir(&root).unwrap();
            let state = crate::create_project_inner("Synthetic investigation",root.to_str().unwrap()).unwrap();
            let source = root.join("phase76.csv");
            fs::write(&source,"Category,Amount\nA,7\nA,11\nB,2\n").unwrap();
            let dataset = crate::register_csv_inner(&project,source.to_str().unwrap()).unwrap();
            let request = serde_json::from_value(json!({"kind":"rows","limit":3,"offset":0})).unwrap();
            let result = crate::analytics::run_analytics_inner(&project,&dataset.id,request,
                &crate::analytics::AnalyticsControl::default()).unwrap();
            let result = serde_json::to_value(result).unwrap();
            assert_eq!(result["rows"].as_array().unwrap().len(),3);
            let conn = connected(&project,&state.project.id).unwrap();
            let notebook = crate::notebook::create_in_connection(&conn,"Synthetic source rows").unwrap();
            let block = crate::notebook::add_block_inner(&project,&notebook,"markdown",
                "Synthetic phase 7.6 source rows: Category A has Amount 7 and Amount 11; Category B has Amount 2. These are test values, not real project data.",
                None,None,None,None).unwrap();
            let cell = serde_json::to_value(block).unwrap()["id"].as_str().unwrap().to_owned();
            let chat = create(&project,&state.project.id).unwrap();
            context::set(&project,&state.project.id,&chat.summary.id,vec![
                context::Selection::Dataset { id:dataset.id },
                context::Selection::NotebookCell { id:cell },
            ]).unwrap();
        }
        let state = crate::open_project_inner(project.to_str().unwrap()).unwrap();
        let id = list(&project,&state.project.id).unwrap().pop().unwrap().id;
        if stage == "prepare2" {
            let proposals = serde_json::to_value(proposal::list(&project,&state.project.id,&id).unwrap()).unwrap();
            assert_eq!(proposals[0]["run_status"],"succeeded");
            let execution_id = proposals[0]["execution_id"].as_str().unwrap();
            context::set(&project,&state.project.id,&id,vec![context::Selection::AnalyticalResult { id:execution_id.into() }]).unwrap();
        }
        let conn = connected(&project,&state.project.id).unwrap();
        let (markdown,_,evidence) = conversation_markdown(&conn,&state.project.id,&id,question,false).unwrap();
        assert_eq!(evidence.pins.len(),if stage.ends_with('2') {1} else {2});
        if stage.ends_with('2') {
            assert!(markdown.contains("18.0") && markdown.contains("2.0"));
            assert!(markdown.contains("The synthetic test totals are"));
        } else {
            assert!(markdown.contains("Category A has Amount 7 and Amount 11; Category B has Amount 2"));
        }
        let disclosure = root.join(if stage.ends_with('2') { "turn-2-disclosure.md" } else { "turn-1-disclosure.md" });
        if stage == "prepare1" {
            fs::write(&disclosure,&markdown).unwrap();
            println!("fixture: {fixture}; disclosure: {}\n{markdown}",disclosure.display());
            return;
        }
        if stage == "prepare2" {
            fs::write(&disclosure,&markdown).unwrap();
            println!("fixture: {fixture}; disclosure: {}\n{markdown}",disclosure.display());
            return;
        }
        if stage == "verify1" {
            let saved = open(&project,&state.project.id,&id).unwrap();
            assert_eq!(saved.turns.len(),1);
            assert!(matches!(saved.turns[0].status,TurnStatus::Completed));
            let answer = saved.messages.last().unwrap();
            assert!(answer.text.contains("18") && answer.text.contains("2"));
            let citations = serde_json::to_value(&answer.citations).unwrap();
            assert_eq!(citations.as_array().unwrap().len(),2);
            assert!(citations.as_array().unwrap().iter().all(|item|item["verified"]==true));
            let proposals = serde_json::to_value(proposal::list(&project,&state.project.id,&id).unwrap()).unwrap();
            assert_eq!(proposals.as_array().unwrap().len(),1);
            assert_eq!(proposals[0]["status"],"pending");
            assert_eq!(proposals[0]["request"]["kind"],"group");
            assert_eq!(proposals[0]["request"]["group_by"],json!(["Category"]));
            assert_eq!(proposals[0]["request"]["aggregations"][0]["op"],"sum");
            assert_eq!(proposals[0]["request"]["aggregations"][0]["column"],"Amount");
            assert_eq!(proposals[0]["request"]["limit"],10);
            let runs: i64 = conn.query_row("SELECT COUNT(*) FROM executions WHERE investigation_id=?1",
                [&saved.summary.investigation_id],|row|row.get(0)).unwrap();
            assert_eq!(runs,0);
            println!("verified turn 1 citations and pending proposal: {}",proposals[0]);
            return;
        }
        if stage == "approve_run1" {
            let proposals = serde_json::to_value(proposal::list(&project,&state.project.id,&id).unwrap()).unwrap();
            assert_eq!(proposals.as_array().unwrap().len(),1);
            let item = &proposals[0];
            assert_eq!(item["status"],"pending");
            assert_eq!(item["source_fingerprint"],"691ce981a94f6e019aee15600e259dcb12b6d5f42e99521fa8441f3a2d3eb2db");
            assert_eq!(item["request"],json!({"kind":"group","filters":null,"sort":[],"group_by":["Category"],
                "aggregations":[{"op":"sum","column":"Amount","alias":"total"}],"limit":10,"offset":0}));
            let turn = item["turn_id"].as_str().unwrap();
            let proposal_id = item["id"].as_str().unwrap();
            let binding = item["binding"].as_str().unwrap();
            let control = crate::analytics::AnalyticsControl::default();
            proposal::decide(&project,&state.project.id,&id,turn,proposal_id,binding,true).unwrap();
            let result = proposal::run(&project,&state.project.id,&id,turn,proposal_id,binding,&control).unwrap();
            let result = serde_json::to_value(result).unwrap();
            assert_eq!(result["run_status"],"succeeded");
            assert_eq!(result["source_fingerprint"],item["source_fingerprint"]);
            let rows = result["preview"]["rows"].as_array().unwrap();
            assert_eq!(rows.len(),2);
            assert_eq!(rows[0][0],"A");
            assert_eq!(rows[0][1].as_str().unwrap().parse::<f64>().unwrap(),18.0);
            assert_eq!(rows[1][0],"B");
            assert_eq!(rows[1][1].as_str().unwrap().parse::<f64>().unwrap(),2.0);
            assert_eq!(result["preview"]["has_more"],false);
            let evidence_id = result["evidence_id"].as_str().unwrap();
            let attached = crate::evidence::attach(&project,evidence_id,None,Some("Phase 7.6 grouped result")).unwrap();
            assert_eq!(serde_json::to_value(attached).unwrap()["notebooks"].as_array().unwrap().len(),1);
            let published = crate::evidence::publish_result(&project,evidence_id,"Phase76_totals",&control).unwrap();
            assert!(serde_json::to_value(published).unwrap()["result_id"].as_str().is_some());
            println!("approved, executed, and attached: {result}");
            return;
        }
        if stage == "verify2" {
            let saved = open(&project,&state.project.id,&id).unwrap();
            assert_eq!(saved.turns.len(),2);
            assert!(saved.turns.iter().all(|turn|matches!(turn.status,TurnStatus::Completed)));
            assert_eq!(saved.messages.len(),4);
            let answer = saved.messages.last().unwrap();
            assert!(answer.text.contains("18") && answer.text.contains('2') &&
                answer.text.contains("16") && answer.text.contains("20"));
            let citations = serde_json::to_value(&answer.citations).unwrap();
            assert_eq!(citations.as_array().unwrap().len(),1);
            assert_eq!(citations[0]["verified"],true);
            assert_eq!(citations[0]["selection"]["kind"],"analytical_result");
            let proposals = serde_json::to_value(proposal::list(&project,&state.project.id,&id).unwrap()).unwrap();
            assert_eq!(proposals.as_array().unwrap().len(),1);
            assert_eq!(proposals[0]["run_status"],"succeeded");
            assert!(proposals[0]["result_id"].as_str().is_some());
            assert_eq!(proposals[0]["preview"]["rows"].as_array().unwrap().len(),2);
            let notebook_count: i64 = conn.query_row("SELECT COUNT(*) FROM evidence_notebooks WHERE evidence_id=?1",
                [proposals[0]["evidence_id"].as_str().unwrap()],|row|row.get(0)).unwrap();
            assert_eq!(notebook_count,1);
            println!("reopened two-turn acceptance: {}",answer.text);
            return;
        }
        if stage == "send2" {
            assert_eq!(std::env::var("DATAFORGE_CHAT_RELOAD_DISABLED").as_deref(),Ok("confirmed"));
            assert_eq!(fs::read_to_string(disclosure).unwrap(),markdown);
            fs::OpenOptions::new().write(true).create_new(true).open(root.join("turn-2-attempted")).unwrap();
            let preview = prepare_guarded(|| Ok(project.clone()),&state.project.id,&id,question.into(),
                "gpt-6.2-sol".into(),false).unwrap();
            assert_eq!(preview.text,markdown);
            let saved = start_guarded(|| Ok(project.clone()),&state.project.id,&id,&preview.token.to_string(),
                true,true, |_| {},true).unwrap();
            assert_eq!(saved.turns.len(),2);
            assert!(matches!(saved.turns[1].status,TurnStatus::Completed));
            println!("saved follow-up: {}",saved.messages.last().unwrap().text);
            println!("follow-up citations: {}",serde_json::to_value(&saved.messages.last().unwrap().citations).unwrap());
            return;
        }
        assert_eq!(stage,"send1");
        assert_eq!(std::env::var("DATAFORGE_CHAT_RELOAD_DISABLED").as_deref(),Ok("confirmed"));
        assert_eq!(fs::read_to_string(disclosure).unwrap(),markdown);
        fs::OpenOptions::new().write(true).create_new(true).open(root.join("turn-1-attempted")).unwrap();
        let preview = prepare_guarded(|| Ok(project.clone()),&state.project.id,&id,question.into(),
            "gpt-6.2-sol".into(),false).unwrap();
        assert_eq!(preview.text,markdown);
        let saved = start_guarded(|| Ok(project.clone()),&state.project.id,&id,&preview.token.to_string(),
            true,true, |_| {},true).unwrap();
        assert!(matches!(saved.turns[0].status,TurnStatus::Completed));
        println!("saved answer: {}",saved.messages.last().unwrap().text);
        println!("saved proposals: {}",serde_json::to_value(proposal::list(&project,&state.project.id,&id).unwrap()).unwrap());
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires explicit authorization for each synthetic live Chat turn"]
    fn installed_exec_synthetic_turn() {
        let Ok(number) = std::env::var("DATAFORGE_CHAT_EXEC_TURN") else { return };
        assert_eq!(std::env::var("DATAFORGE_CHAT_RELOAD_DISABLED").as_deref(), Ok("confirmed"));
        let run = Uuid::parse_str(&std::env::var("DATAFORGE_CHAT_FIXTURE").unwrap()).unwrap();
        let root = std::env::temp_dir().join(format!("dataforge-chat-exec-{run}"));
        let project = root.join("Chat protocol");
        let model = "gpt-6.2-sol";
        let (project_id, id, text, expected_label, expected_value, index) = match number.as_str() {
            "1" => {
                fs::create_dir(&root).unwrap();
                let state = crate::create_project_inner("Chat protocol", root.to_str().unwrap()).unwrap();
                let chat = create(&project, &state.project.id).unwrap();
                (state.project.id, chat.summary.id,
                    "In this synthetic test, the label is QUILL-17 and the values are 7 and 11. Reply with only their sum.",
                    None, 18, 0)
            }
            "2" => {
                let state = crate::open_project_inner(project.to_str().unwrap()).unwrap();
                assert!(state.datasets.is_empty());
                let mut chats = list(&project, &state.project.id).unwrap();
                assert_eq!(chats.len(), 1);
                let id = chats.pop().unwrap().id;
                let chat = open(&project, &state.project.id, &id).unwrap();
                assert_eq!(chat.turns.len(), 1);
                assert!(matches!(chat.turns[0].status, TurnStatus::Completed));
                assert_eq!(chat.messages.len(), 2);
                assert!(synthetic_reply_matches(&chat.messages[1].text, None, 18));
                (state.project.id, id,
                    "Using the label and sum from my previous message, reply with the label, a colon, and twice the sum.",
                    Some("QUILL-17"), 36, 1)
            }
            _ => panic!("select one authorized fixture turn"),
        };
        fs::OpenOptions::new().write(true).create_new(true)
            .open(root.join(format!("turn-{number}-attempted"))).unwrap();
        let started = Instant::now();
        let preview = prepare_guarded(|| Ok(project.clone()), &project_id, &id, text.into(), model.into(), false)
            .unwrap_or_else(|cause| panic!("disclosure preflight blocked: {}", cause.code));
        assert!(preview.text.contains(text));
        assert_eq!(preview.model, model);
        assert_eq!(preview.recipient, RECIPIENT);
        assert_eq!(preview.includes_history, index == 1);
        let mut streamed = false;
        let result = start_guarded(|| Ok(project.clone()), &project_id, &id, &preview.token.to_string(),
            true, true, |event| {
                if matches!(event, Progress::Progress { .. }) { streamed = true; }
            }, true);
        println!("end-to-end elapsed: {} ms", started.elapsed().as_millis());
        match advisory::probe().and_then(|diagnostic| serde_json::to_value(diagnostic).map_err(|_| provider_error())) {
            Ok(diagnostic) => println!("post-turn allowance: {}", diagnostic["usage_windows"]),
            Err(_) => println!("post-turn allowance unavailable"),
        }
        let result = result.unwrap_or_else(|cause| panic!("send preflight blocked: {}", cause.code));
        assert!(matches!(result.turns[index].status, TurnStatus::Completed), "{:?}", result.turns[index].status);
        assert!(streamed);
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        let reopened = open(&project, &project_id, &id).unwrap();
        assert_eq!(reopened.messages.len(), (index + 1) * 2);
        assert_eq!(reopened.messages[index * 2].text, text);
        let answer = &reopened.messages[index * 2 + 1].text;
        assert!(synthetic_reply_matches(answer, expected_label, expected_value), "unexpected synthetic reply: {answer:?}");
        assert!(matches!(reopened.turns[index].status, TurnStatus::Completed));
        println!("completed and persisted expected synthetic answer: {answer}");
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "each evidence-backed live turn needs separate authorization"]
    fn installed_exec_evidence_acceptance() {
        let stage = std::env::var("DATAFORGE_CHAT_EVIDENCE_STAGE").unwrap();
        if stage == "probe" {
            let diagnostic = serde_json::to_value(advisory::probe().unwrap()).unwrap();
            println!("installed: {}; version: {}; authentication: {}; route: {}; blocking reasons: {}; usage windows: {}",
                diagnostic["installed"], diagnostic["version"], diagnostic["authentication"],
                diagnostic["route"], diagnostic["blocking_reasons"],
                diagnostic["usage_windows"].as_array().map_or(0, Vec::len));
            return;
        }
        let run = Uuid::parse_str(&std::env::var("DATAFORGE_CHAT_EVIDENCE_FIXTURE").unwrap()).unwrap();
        let root = std::env::temp_dir().join(format!("dataforge-chat-evidence-{run}"));
        let project = root.join("Evidence acceptance");
        let model = "gpt-6.2-sol";
        if stage == "prepare1" {
            fs::create_dir(&root).unwrap();
            let state = crate::create_project_inner("Evidence acceptance", root.to_str().unwrap()).unwrap();
            let chat = create(&project, &state.project.id).unwrap();
            let conn = connected(&project, &state.project.id).unwrap();
            let notebook = crate::notebook::create_in_connection(&conn, "Synthetic figures").unwrap();
            let block = crate::notebook::add_block_inner(&project, &notebook, "markdown",
                "Synthetic QUILL-17 figures: first value 7; second value 11. These are test numbers, not real project data.",
                None, None, None, None).unwrap();
            let cell = serde_json::to_value(block).unwrap()["id"].as_str().unwrap().to_owned();
            context::set(&project, &state.project.id, &chat.summary.id,
                vec![context::Selection::NotebookCell { id: cell }]).unwrap();
        }
        let state = crate::open_project_inner(project.to_str().unwrap()).unwrap();
        let chats = list(&project, &state.project.id).unwrap();
        assert_eq!(chats.len(), 1);
        let id = &chats[0].id;
        let turn = if stage.ends_with('1') { 1 } else { 2 };
        let question = if turn == 1 {
            "Using the selected synthetic QUILL-17 figures, what is the sum of the two values? Cite the selected evidence with its exact bracketed ID."
        } else {
            "Using your previous answer, give the QUILL-17 label and twice that sum. Cite the same selected evidence with its exact bracketed ID."
        };
        let before = open(&project, &state.project.id, id).unwrap();
        assert_eq!(before.turns.len(), turn - 1);
        if turn == 2 {
            assert!(matches!(before.turns[0].status, TurnStatus::Completed));
            assert_eq!(before.messages.len(), 2);
            let prior_refs = serde_json::to_value(&before.messages[1].citations).unwrap();
            assert_eq!(prior_refs.as_array().unwrap().len(), 1);
            assert_eq!(prior_refs[0]["verified"], true);
        }
        let conn = connected(&project, &state.project.id).unwrap();
        let (markdown, includes_history, evidence) =
            conversation_markdown(&conn, &state.project.id, id, question, false).unwrap();
        assert_eq!(includes_history, turn == 2);
        assert_eq!(evidence.pins.len(), 1);
        let pins = serde_json::to_value(&evidence.pins).unwrap();
        let evidence_id = pins[0]["evidence_id"].as_str().unwrap();
        assert!(markdown.contains("first value 7; second value 11"));
        assert!(markdown.contains(evidence_id));
        if turn == 2 { assert!(markdown.contains(&before.messages[1].text)); }
        let preview_file = root.join(format!("turn-{turn}-disclosure.md"));
        if stage.starts_with("prepare") {
            fs::write(&preview_file, &markdown).unwrap();
            println!("recipient: {RECIPIENT}\nmodel: {model}\nexact disclosure:\n{markdown}");
            return;
        }
        assert_eq!(stage, format!("send{turn}"));
        assert_eq!(std::env::var("DATAFORGE_CHAT_RELOAD_DISABLED").as_deref(), Ok("confirmed"));
        assert_eq!(fs::read_to_string(preview_file).unwrap(), markdown);
        fs::OpenOptions::new().write(true).create_new(true)
            .open(root.join(format!("turn-{turn}-attempted"))).unwrap();
        let preview = prepare_guarded(|| Ok(project.clone()), &state.project.id, id,
            question.into(), model.into(), false).unwrap_or_else(|cause| panic!("disclosure preflight blocked: {}", cause.code));
        assert_eq!(preview.text, markdown);
        assert_eq!(preview.recipient, RECIPIENT);
        let result = start_guarded(|| Ok(project.clone()), &state.project.id, id,
            &preview.token.to_string(), true, true, |_| {}, true)
            .unwrap_or_else(|cause| panic!("send preflight blocked: {}", cause.code));
        assert!(matches!(result.turns[turn - 1].status, TurnStatus::Completed));
        crate::open_project_inner(project.to_str().unwrap()).unwrap();
        let reopened = open(&project, &state.project.id, id).unwrap();
        let answer = &reopened.messages[turn * 2 - 1];
        let refs = serde_json::to_value(&answer.citations).unwrap();
        assert_eq!(refs.as_array().unwrap().len(), 1);
        assert_eq!(refs[0]["verified"], true);
        assert_eq!(refs[0]["evidence_id"], evidence_id);
        let pinned = serde_json::to_value(context::get_evidence_views(
            &project, &state.project.id, id, &preview.token.to_string()).unwrap()).unwrap();
        assert_eq!(pinned.as_array().unwrap().len(), 1);
        assert_eq!(pinned[0]["evidence_id"], evidence_id);
        println!("persisted turn {turn} answer: {}", answer.text);
    }

    fn setup() -> (PathBuf, Grant) {
        let root = std::env::temp_dir().join(format!("dataforge-chat-test-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let state = crate::create_project_inner("Chat protocol", root.to_str().unwrap()).unwrap();
        let project = PathBuf::from(state.project.path);
        let chat = create(&project, &state.project.id).unwrap();
        let text = "Exact question\nincluding whitespace.".to_owned();
        let conn = connected(&project, &state.project.id).unwrap();
        let markdown = conversation_markdown(&conn, &state.project.id, &chat.summary.id, &text, false).unwrap().0;
        (root, Grant {
            token: Uuid::new_v4(), project, project_id: state.project.id,
            conversation_id: chat.summary.id, expires: Instant::now() + GRANT_TTL,
            text, model: "synthetic".into(), effort: "low".into(),
            handoff_turn_id:None,
            identity: Some(ConversationIdentity { harness: "fixture".into(), account: [1; 32] }),
            markdown, evidence: context::EvidenceContext::default(), replace: false, mode: ReplyMode::Ask, plan_binding:None, step_binding:None, progress_binding:None, scoped:None, request_origin:RequestOrigin::Analyst,
        })
    }

    #[test]
    fn bounded_history_matches_the_full_transcript_suffix() {
        let (root, grant) = setup();
        claim(&grant).unwrap();
        let mut conn = connected(&grant.project, &grant.project_id).unwrap();
        let tx = conn.transaction().unwrap();
        for sequence in 2..=2401 {
            let role = if sequence % 2 == 0 { "assistant" } else { "user" };
            let body = format!("Record {sequence}\n{}", "history ".repeat(120));
            tx.execute("INSERT INTO conversation_messages(id,conversation_id,turn_id,sequence,role,status,body,created_at)
                VALUES(?1,?2,?3,?4,?5,'saved',?6,?7)",
                params![Uuid::new_v4().to_string(), grant.conversation_id, grant.token.to_string(), sequence, role, body, now()]).unwrap();
        }
        tx.commit().unwrap();
        let without_history = conversation_markdown(&conn, &grant.project_id, &grant.conversation_id, "Newest question", true).unwrap().0;
        let (intro, latest) = without_history.split_once("## Latest user message").unwrap();
        let notice = "Older conversation messages were omitted to fit the context limit.\n\n";
        let mut samples = Vec::new();
        for _ in 0..7 {
            let before = Instant::now();
            let transcript = detail(&conn, summary(&conn, &grant.project_id, &grant.conversation_id).unwrap()).unwrap();
            let mut expected_size = without_history.len() + notice.len();
            let mut suffix = Vec::new();
            for message in transcript.messages.iter().rev() {
                let role = if matches!(message.role, MessageRole::User) { "User" } else { "Assistant" };
                let block = format!("## {role}\n\n    {}\n\n", message.text.replace('\n', "\n    "));
                if expected_size + block.len() > CONTEXT_BYTES { break; }
                expected_size += block.len();
                suffix.push(block);
            }
            suffix.reverse();
            let expected = format!("{intro}{notice}{}## Latest user message{latest}", suffix.concat());
            let before = before.elapsed();
            let after = Instant::now();
            let (actual, has_history, _) = conversation_markdown(&conn, &grant.project_id, &grant.conversation_id, "Newest question", false).unwrap();
            samples.push((before.as_secs_f64() * 1000.0, after.elapsed().as_secs_f64() * 1000.0));
            assert!(has_history && actual.len() <= CONTEXT_BYTES);
            assert_eq!(actual, expected);
        }
        println!("Chat history full versus bounded (ms): {samples:?}");
        drop(conn);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ask_handoff_persists_exact_mentions_and_uses_only_history_before_origin() {
        let (root, mut grant) = setup();
        let csv = root.join("regions.csv");
        fs::write(&csv, "region,revenue\nwest,5\n").unwrap();
        let dataset = crate::register_csv_inner(&grant.project, csv.to_str().unwrap()).unwrap();
        let earlier = "Compare the sales regions";
        save_message(&grant.project, &grant.project_id, &grant.conversation_id, &Uuid::new_v4().to_string(), earlier).unwrap();
        grant.text = format!("And what is the total for @{{dataset:{}|726567696f6e732e637376}}?", dataset.id);
        select_context(&mut grant, Vec::new());
        claim(&grant).unwrap();
        let reply = "```dataforge-response\n{\"schema_version\":1,\"answer\":\"I will execute it.\",\"proposals\":[],\"analysis_needed\":{\"reason\":\"Sum the revenue for the selected regions.\"}}\n```";
        let saved = finish(&grant, Ok(reply.into())).unwrap();
        assert_eq!(saved.messages.last().unwrap().text, "This question needs a calculation.");
        let origin = grant.token.to_string();
        let persisted = open(&grant.project, &grant.project_id, &grant.conversation_id).unwrap();
        let turn = serde_json::to_value(persisted.turns.last().unwrap()).unwrap();
        assert_eq!(turn["analysis_handoff"]["kind"], "analysis_needed");
        assert_eq!(turn["analysis_handoff"]["reason"], "Sum the revenue for the selected regions.");
        let preview = super::super::handoff::resolve(&grant.project, &grant.project_id, &grant.conversation_id, &origin).unwrap();
        assert_eq!(preview.question, grant.text);
        assert!(preview.notice.is_none());
        save_message(&grant.project, &grant.project_id, &grant.conversation_id, &Uuid::new_v4().to_string(), "Unrelated later topic").unwrap();
        let conn = connected(&grant.project, &grant.project_id).unwrap();
        assert_eq!(check_handoff(&conn, &grant.project_id, &grant.conversation_id, Some(&origin), ReplyMode::Analyze,
            RequestOrigin::Analyst, "Changed question").unwrap_err().code, "conversation_handoff_changed");
        assert!(check_handoff(&conn, &grant.project_id, &grant.conversation_id, Some(&origin), ReplyMode::Analyze,
            RequestOrigin::Analyst, &grant.text).is_ok());
        let (markdown, history, evidence) = conversation_markdown_mode_for_origin(Some(&grant.project), &conn,
            &grant.project_id, &grant.conversation_id, &grant.text, false, ReplyMode::Analyze, None, None,
            RequestOrigin::Analyst, Some(&origin)).unwrap();
        assert!(history && markdown.contains(earlier) && markdown.contains("total for @regions.csv"));
        assert!(!markdown.contains("Unrelated later topic") && !markdown.contains("This question needs a calculation."));
        assert!(evidence.has_plan_dataset(&dataset.id));
        drop(conn);
        context::persistent::add(&grant.project, &grant.project_id, &grant.conversation_id,
            context::Selection::Dataset { id: dataset.id.clone() }, 0).unwrap();
        let conn = connected(&grant.project, &grant.project_id).unwrap();
        grant.token = Uuid::new_v4();
        grant.mode = ReplyMode::Analyze;
        grant.handoff_turn_id = Some(origin.clone());
        (grant.markdown, _, grant.evidence) = conversation_markdown_mode_for_origin(Some(&grant.project), &conn,
            &grant.project_id, &grant.conversation_id, &grant.text, false, grant.mode, None, None,
            RequestOrigin::Analyst, Some(&origin)).unwrap();
        drop(conn);
        let _session = attach_scoped(&mut grant, 2);
        claim(&grant).unwrap();
        let proposal = json!({"schema_version":1,"dataset_id":dataset.id,"request":{"kind":"rows",
            "filters":null,"sort":[],"group_by":[],"aggregations":[],"limit":5,"offset":0}});
        let completed = finish(&grant, Ok(framed("I prepared a rows proposal for review.", vec![proposal]))).unwrap();
        assert!(matches!(completed.turns.last().unwrap().status, TurnStatus::Completed));
        assert_eq!(completed.turns.last().unwrap().purpose, "analyze");
        fs::write(csv, "region,revenue\nwest,50\n").unwrap();
        assert!(super::super::handoff::resolve(&grant.project, &grant.project_id, &grant.conversation_id, &origin).unwrap().notice.is_some());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn structured_ask_answers_skip_handoff_and_legacy_replies_keep_neutral_action() {
        let (root, mut grant) = setup();
        claim(&grant).unwrap();
        let saved = finish(&grant, Ok(framed("The answer is shown by the selected evidence.", Vec::new()))).unwrap();
        assert!(saved.turns.last().unwrap().analysis_handoff.is_none());
        assert!(super::super::handoff::resolve(&grant.project, &grant.project_id, &grant.conversation_id,
            &grant.token.to_string()).is_err());
        grant.token = Uuid::new_v4();
        select_context(&mut grant, Vec::new());
        claim(&grant).unwrap();
        let saved = finish(&grant, Ok("An older reply.".into())).unwrap();
        let turn = serde_json::to_value(saved.turns.last().unwrap()).unwrap();
        assert_eq!(turn["analysis_handoff"]["kind"], "analysis_needed");
        assert!(turn["analysis_handoff"].get("reason").is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ask_direct_evidence_requires_verified_citations_to_suppress_fallback() {
        let (root, mut grant) = setup();
        let csv = root.join("data.csv");
        fs::write(&csv, "value\n5\n").unwrap();
        let dataset = crate::register_csv_inner(&grant.project, csv.to_str().unwrap()).unwrap();
        for verified in [false, true] {
            grant.token = Uuid::new_v4();
            select_context(&mut grant, vec![context::Selection::Dataset { id: dataset.id.clone() }]);
            claim(&grant).unwrap();
            let evidence = serde_json::to_value(&grant.evidence.pins[0]).unwrap();
            let citation = if verified { evidence["evidence_id"].as_str().unwrap() } else { "EV-chat-unsupported" };
            let saved = finish(&grant, Ok(framed(&format!("The dataset contains a value column [{citation}]."), Vec::new()))).unwrap();
            assert_eq!(saved.turns.last().unwrap().analysis_handoff.is_none(), verified);
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn first_success_names_the_conversation_and_later_replies_remain_literal() {
        let (root, mut grant) = setup();
        assert!(grant.markdown.starts_with(&format!("{INTRO}{}", title::INSTRUCTIONS)));
        claim(&grant).unwrap();
        let answer = "**Summary**\n\n- Revenue rose.\n";
        let detail = finish(&grant, Ok(format!("DataForge-Title-v1: Regional Revenue Trends\r\n\r\n{answer}"))).unwrap();
        assert_eq!(detail.summary.title, "Regional Revenue Trends");
        assert_eq!(detail.messages[1].text, answer);
        assert_eq!(open(&grant.project, &grant.project_id, &grant.conversation_id).unwrap().summary.title,
            "Regional Revenue Trends");

        grant.token = Uuid::new_v4();
        select_context(&mut grant, Vec::new());
        assert!(!grant.markdown.contains(title::INSTRUCTIONS));
        claim(&grant).unwrap();
        let literal = "DataForge-Title-v1: Keep This Literal\n\nPrinted as an example.";
        let later = finish(&grant, Ok(literal.into())).unwrap();
        assert_eq!(later.summary.title, "Regional Revenue Trends");
        assert_eq!(later.messages.last().unwrap().text, literal);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_first_reply_leaves_naming_pending_and_bad_title_uses_initial_subject() {
        let (root, mut grant) = setup();
        grant.text = "Please show me revenue by region".to_owned();
        select_context(&mut grant, Vec::new());
        claim(&grant).unwrap();
        let failed = finish(&grant, Err(error("audit_advisory_provider_failed", "Synthetic failure"))).unwrap();
        assert_eq!(failed.summary.title, DEFAULT_TITLE);

        grant.token = Uuid::new_v4();
        grant.text = "Retry the chart".to_owned();
        select_context(&mut grant, Vec::new());
        assert!(grant.markdown.contains(title::INSTRUCTIONS));
        claim(&grant).unwrap();
        let detail = finish(&grant, Ok("DataForge-Title-v1: **Invalid**\n\nOrdinary reply.".into())).unwrap();
        assert_eq!(detail.summary.title, "Revenue by region");
        assert_eq!(detail.messages.last().unwrap().text, "Ordinary reply.");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn manual_default_title_during_active_turn_and_legacy_titles_are_protected() {
        let (root, mut grant) = setup();
        claim(&grant).unwrap();
        rename(&grant.project, &grant.project_id, &grant.conversation_id, DEFAULT_TITLE).unwrap();
        let detail = finish(&grant, Ok("DataForge-Title-v1: Suggested Later Name\n\nAnswer.".into())).unwrap();
        assert_eq!(detail.summary.title, DEFAULT_TITLE);
        assert_eq!(detail.messages.last().unwrap().text, "Answer.");

        grant.conversation_id = create(&grant.project, &grant.project_id).unwrap().summary.id;
        let conn = connected(&grant.project, &grant.project_id).unwrap();
        conn.execute_batch("ALTER TABLE conversations DROP COLUMN title_finalized; PRAGMA user_version=38;").unwrap();
        drop(conn);
        grant.token = Uuid::new_v4();
        select_context(&mut grant, Vec::new());
        assert!(!grant.markdown.contains(title::INSTRUCTIONS));
        claim(&grant).unwrap();
        assert_eq!(finish(&grant, Ok("Answer.".into())).unwrap().summary.title, DEFAULT_TITLE);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn composer_mode_cannot_inherit_a_planned_grant() {
        let (root,mut grant) = setup();
        grant.plan_binding = Some(crate::investigation::plan::RequestBinding {
            investigation_id:Uuid::new_v4().to_string(),objective:"A".into(),
            objective_revision_id:Uuid::new_v4().to_string(),plan_revision_id:None,
            plan_digest:None,accepted_steps_json:None,
        });
        assert_eq!(grant.planned_identity().unwrap_err().code,"plan_binding_invalid");
        grant.mode = ReplyMode::Plan;
        assert!(grant.planned_identity().unwrap().is_some());
        grant.plan_binding = None;
        assert_eq!(grant.planned_identity().unwrap_err().code,"plan_binding_invalid");
        fs::remove_dir_all(root).unwrap();
    }

    fn select_context(grant: &mut Grant, selections: Vec<context::Selection>) {
        context::set(&grant.project, &grant.project_id, &grant.conversation_id, selections).unwrap();
        let conn = connected(&grant.project, &grant.project_id).unwrap();
        (grant.markdown, _, grant.evidence) = conversation_markdown(
            &conn, &grant.project_id, &grant.conversation_id, &grant.text, grant.replace,
        ).unwrap();
    }

    #[test]
    fn large_registered_csv_disclosure_requires_consent_and_rechecks_the_persistent_source() {
        use std::io::Write;

        let (root, mut grant) = setup();
        let source = root.join("Products.csv");
        let mut file = fs::File::create(&source).unwrap();
        file.write_all(b"category,amount\n").unwrap();
        let batch = b"A,18\n".repeat(20_000);
        for _ in 0..90 { file.write_all(&batch).unwrap(); }
        drop(file);
        let dataset = crate::register_csv_inner(&grant.project, source.to_str().unwrap()).unwrap();
        assert!(dataset.size_bytes > 8 * 1024 * 1024);
        let selection = context::Selection::Dataset { id: dataset.id };
        context::persistent::add(&grant.project, &grant.project_id, &grant.conversation_id, selection, 0).unwrap();
        let conn = connected(&grant.project, &grant.project_id).unwrap();
        (grant.markdown, _, grant.evidence) = conversation_markdown(
            &conn, &grant.project_id, &grant.conversation_id, &grant.text, false).unwrap();
        let disclosure = serde_json::to_value(&grant.evidence.pins).unwrap();
        assert_eq!(disclosure[0]["snapshot"]["status"], "current");
        assert_eq!(disclosure[0]["snapshot"]["source_fingerprint"], dataset.fingerprint);
        assert!(!grant.markdown.contains(&dataset.path));

        let (project, project_id, conversation_id, token) = (grant.project.clone(), grant.project_id.clone(),
            grant.conversation_id.clone(), grant.token.to_string());
        let control = Mutex::new(Control { grant: Some(grant), ..Control::default() });
        assert!(consume(&control, &project, &project_id, &conversation_id, &token, false, true).is_err());
        let (mut grant, _, _active) = consume(&control, &project, &project_id, &conversation_id, &token, true, true).unwrap();
        claim(&grant).unwrap();
        finish(&grant, Ok("Synthetic answer, no provider was called.".into())).unwrap();
        let saved_turn = &serde_json::to_value(open(&project, &project_id, &conversation_id).unwrap()).unwrap()["turns"][0];
        assert_eq!(saved_turn["provider_model"], "synthetic");
        assert_eq!(saved_turn["reasoning_effort"], "low");

        grant.token = Uuid::new_v4();
        (grant.markdown, _, grant.evidence) = conversation_markdown(
            &conn, &project_id, &conversation_id, &grant.text, false).unwrap();
        fs::OpenOptions::new().append(true).open(&source).unwrap().write_all(b"B,22\n").unwrap();
        assert_eq!(claim(&grant).unwrap_err().code, "conversation_consent_required");
        fs::remove_file(&source).unwrap();
        assert_eq!(claim(&grant).unwrap_err().code, "conversation_consent_required");
        assert_eq!(open(&project, &project_id, &conversation_id).unwrap().turns.len(), 1);
        drop(conn);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn analytical_context_rejects_changed_records_and_pins_the_approved_revision() {
        let (root, mut grant) = setup();
        let file = root.join("Selected.csv");
        fs::write(&file, "revenue\n18\n").unwrap();
        let dataset = crate::register_csv_inner(&grant.project, file.to_str().unwrap()).unwrap();
        let selected = vec![context::Selection::Dataset { id: dataset.id }];
        select_context(&mut grant, selected.clone());
        assert!(grant.markdown.contains("Selected.csv"));
        assert!(!grant.markdown.contains(&dataset.path));
        let other = create(&grant.project, &grant.project_id).unwrap();
        assert!(context::get(&grant.project, &grant.project_id, &other.summary.id).unwrap().is_empty());
        assert!(context::get(&grant.project, "other-project", &grant.conversation_id).is_err());
        assert!(context::set(&grant.project, &grant.project_id, &grant.conversation_id,
            [selected.clone(), selected.clone()].concat()).is_err());

        fs::write(&file, "revenue\n12345\n").unwrap();
        assert_eq!(claim(&grant).unwrap_err().code, "conversation_consent_required");
        assert!(open(&grant.project, &grant.project_id, &grant.conversation_id).unwrap().turns.is_empty());
        select_context(&mut grant, selected);
        assert!(grant.markdown.contains("stale"));
        claim(&grant).unwrap();
        finish(&grant, Ok("The registered source changed.".into())).unwrap();

        fs::remove_file(&file).unwrap();
        context::set(&grant.project, &grant.project_id, &grant.conversation_id, Vec::new()).unwrap();
        crate::open_project_inner(grant.project.to_str().unwrap()).unwrap();
        let turn = grant.token.to_string();
        assert_eq!(context::get_pins(&grant.project, &grant.project_id, &grant.conversation_id, &turn).unwrap(),
            grant.evidence.pins);
        assert!(context::get_pins(&grant.project, &grant.project_id, &other.summary.id, &turn).is_err());
    }

    #[test]
    fn answer_citations_are_scoped_to_the_turn_and_keep_historical_previews() {
        let (root, mut grant) = setup();
        let file = root.join("Citations.csv");
        fs::write(&file, "value\n18\n").unwrap();
        let dataset = crate::register_csv_inner(&grant.project, file.to_str().unwrap()).unwrap();
        select_context(&mut grant, vec![context::Selection::Dataset { id: dataset.id }]);
        let id = serde_json::to_value(&grant.evidence.pins).unwrap()[0]["evidence_id"].as_str().unwrap().to_owned();
        let unsupported = format!("EV-chat-{}", "0".repeat(64));
        claim(&grant).unwrap();
        let answer = format!("The value is 18 [{id}]. An unsupported link [{unsupported}] remains unverified.");
        let result = finish(&grant, Ok(answer.clone())).unwrap();
        let refs = serde_json::to_value(&result.messages[1].citations).unwrap();
        assert_eq!(refs[0]["evidence_id"], id);
        assert_eq!(refs[0]["verified"], true);
        assert_eq!(refs[1]["verified"], false);
        assert_eq!(result.messages[1].text, answer);

        fs::write(&file, "value\n36\n").unwrap();
        let views = serde_json::to_value(context::get_evidence_views(&grant.project, &grant.project_id,
            &grant.conversation_id, &grant.token.to_string()).unwrap()).unwrap();
        assert_eq!(views[0]["snapshot"]["name"], "Citations.csv");
        assert_eq!(views[0]["current_status"], "stale");
        fs::remove_file(&file).unwrap();
        let unavailable = serde_json::to_value(context::get_evidence_views(&grant.project, &grant.project_id,
            &grant.conversation_id, &grant.token.to_string()).unwrap()).unwrap();
        assert_eq!(unavailable[0]["snapshot"]["name"], "Citations.csv");
        assert_eq!(unavailable[0]["current_status"], "missing");
        let sibling = create(&grant.project, &grant.project_id).unwrap();
        assert!(context::get_evidence_views(&grant.project, &grant.project_id,
            &sibling.summary.id, &grant.token.to_string()).is_err());
        crate::open_project_inner(grant.project.to_str().unwrap()).unwrap();
        let reopened = open(&grant.project, &grant.project_id, &grant.conversation_id).unwrap();
        assert_eq!(serde_json::to_value(&reopened.messages[1].citations).unwrap(), refs);
    }

    #[test]
    fn analytical_context_shares_the_budget_and_revokes_changed_selections() {
        let (_root, mut grant) = setup();
        let conn = connected(&grant.project, &grant.project_id).unwrap();
        let notebook = crate::notebook::create_in_connection(&conn, "Fixture").unwrap();
        let selections = (0..8).map(|index| {
            let cell = Uuid::new_v4().to_string();
            let content = format!("Selected revision {index}\n{}", "x".repeat(5_000));
            conn.execute("INSERT INTO notebook_blocks(id,notebook_id,position,kind,content,created_at,updated_at)
                VALUES (?1,?2,?3,'markdown',?4,?5,?5)", params![cell, notebook, index, content, now()]).unwrap();
            context::Selection::NotebookCell { id: cell }
        }).collect::<Vec<_>>();
        drop(conn);
        for _ in 0..4 {
            save_message(&grant.project, &grant.project_id, &grant.conversation_id, &Uuid::new_v4().to_string(),
                &"history ".repeat(1_900)).unwrap();
        }
        select_context(&mut grant, selections.clone());
        assert_eq!(grant.evidence.pins.len(), 8);
        let notices = serde_json::to_value(grant.evidence.notices()).unwrap();
        for (notice, selection) in notices.as_array().unwrap().iter().zip(&selections) {
            assert_eq!(notice["selection"], serde_json::to_value(selection).unwrap());
            assert_eq!(notice["limitations"], serde_json::json!(["record_truncated_by_context_budget"]));
        }
        assert!(grant.markdown.contains("record_truncated_by_context_budget"));
        assert!(grant.markdown.contains("Older conversation messages were omitted"));
        assert!(grant.markdown.len() <= CONTEXT_BYTES);
        context::set(&grant.project, &grant.project_id, &grant.conversation_id, Vec::new()).unwrap();
        context::set(&grant.project, &grant.project_id, &grant.conversation_id, selections).unwrap();
        assert_eq!(claim(&grant).unwrap_err().code, "conversation_consent_required");
    }

    #[test]
    fn consent_is_single_use_expires_and_is_bound_to_project_and_conversation() {
        let (_root, grant) = setup();
        let (project, project_id, id, token) = (grant.project.clone(), grant.project_id.clone(),
            grant.conversation_id.clone(), grant.token.to_string());
        let control = Mutex::new(Control { grant: Some(grant), ..Control::default() });
        for (path, owner, chat, value, approval, reload) in [
            (Path::new("other"), project_id.as_str(), id.as_str(), token.as_str(), true, true),
            (&project, "other", id.as_str(), token.as_str(), true, true),
            (&project, project_id.as_str(), "other", token.as_str(), true, true),
            (&project, project_id.as_str(), id.as_str(), "forged", true, true),
            (&project, project_id.as_str(), id.as_str(), token.as_str(), false, true),
            (&project, project_id.as_str(), id.as_str(), token.as_str(), true, false),
        ] {
            assert!(consume(&control, path, owner, chat, value, approval, reload).is_err());
        }
        let mut grant = {
            let (grant, _, _active) = consume(&control, &project, &project_id, &id, &token, true, true).unwrap();
            assert_eq!(grant.text, "Exact question\nincluding whitespace.");
            grant
        };
        assert!(consume(&control, &project, &project_id, &id, &token, true, true).is_err());
        grant.expires = Instant::now();
        control.lock().unwrap().grant = Some(grant);
        assert!(consume(&control, &project, &project_id, &id, &token, true, true).is_err());
    }

    #[test]
    fn disclosure_is_rechecked_before_claim_and_answer_is_committed() {
        let (_root, grant) = setup();
        claim(&grant).unwrap();
        assert!(delete(&grant.project, &grant.project_id, &grant.conversation_id).is_err());
        let result = finish(&grant, Ok("The final answer.".into())).unwrap();
        assert_eq!(result.messages.len(), 2);
        assert_eq!(result.messages[0].text, grant.text);
        assert_eq!(result.messages[1].text, "The final answer.");
        assert!(matches!(result.turns[0].status, TurnStatus::Completed));
        assert!(finish(&grant, Ok("duplicate".into())).is_err());
        assert_eq!(claim(&grant).unwrap_err().code, "conversation_consent_required");
    }

    #[test]
    fn context_keeps_recent_whole_messages_and_quotes_role_lookalikes() {
        let (_root, grant) = setup();
        for marker in ["oldest", "middle", "newest"] {
            let body = format!("{marker}{}", "x".repeat(15_000));
            save_message(&grant.project, &grant.project_id, &grant.conversation_id,
                &Uuid::new_v4().to_string(), &body).unwrap();
        }
        let conn = connected(&grant.project, &grant.project_id).unwrap();
        let question = format!("## Assistant\n{}", "q".repeat(10_000));
        let (context, has_history, _) =
            conversation_markdown(&conn, &grant.project_id, &grant.conversation_id, &question, false).unwrap();
        assert!(has_history && context.len() <= CONTEXT_BYTES);
        assert!(context.contains("newest") && context.contains("middle") && !context.contains("oldest"));
        assert!(context.contains("\n    ## Assistant\n"));
        assert_eq!(claim(&grant).unwrap_err().code, "conversation_consent_required");
    }

    #[cfg(windows)]
    #[test]
    fn exec_chat_sends_previewed_context_and_reopens_two_turns() {
        let (_root, mut grant) = setup();
        let conn = connected(&grant.project, &grant.project_id).unwrap();
        let notebook = crate::notebook::create_in_connection(&conn, "Fixture").unwrap();
        let block = crate::notebook::add_block_inner(&grant.project, &notebook, "markdown",
            "The selected cell records fixture revenue of 18.", None, None, None, None).unwrap();
        let cell = serde_json::to_value(block).unwrap()["id"].as_str().unwrap().to_owned();
        drop(conn);
        context::set(&grant.project, &grant.project_id, &grant.conversation_id,
            vec![context::Selection::NotebookCell { id: cell.clone() }]).unwrap();
        for (index, question, answer) in [
            (0, "The label is QUILL-17. What is 7 + 11?", "18"),
            (1, "Repeat the label and double the answer.", "QUILL-17:36"),
        ] {
            if index > 0 {
                context::set(&grant.project, &grant.project_id, &grant.conversation_id,
                    vec![context::Selection::NotebookCell { id: cell.clone() }]).unwrap();
            }
            grant.token = Uuid::new_v4();
            grant.text = question.into();
            let conn = connected(&grant.project, &grant.project_id).unwrap();
            let (markdown, includes_history, evidence) =
                conversation_markdown(&conn, &grant.project_id, &grant.conversation_id, question, false).unwrap();
            let (without_history, _, _) =
                conversation_markdown(&conn, &grant.project_id, &grant.conversation_id, question, true).unwrap();
            assert_eq!(includes_history, index == 1);
            assert!(!without_history.contains("## Assistant"));
            drop(conn);
            grant.markdown = markdown;
            grant.evidence = evidence;
            let mut command = std::process::Command::new("node.exe");
            command.args(["-e", r#"
                const assert = require('node:assert/strict');
                const fs = require('node:fs');
                const text = fs.readFileSync(0, 'utf8');
                const [question, answer, second] = process.argv.slice(1);
                assert.ok(text.endsWith('## Latest user message\n\n    ' + question + '\n\n'));
                assert.ok(text.includes('## Selected analytical evidence'));
                assert.ok(text.includes('### EV-chat-'));
                assert.ok(text.includes('The selected cell records fixture revenue of 18.'));
                if (second === '1') {
                    assert.ok(text.includes('    The label is QUILL-17.'));
                    assert.ok(text.includes('## Assistant\n\n    18'));
                }
                for (const event of [
                    {type:'thread.started',thread_id:'fixture'},
                    {type:'turn.started'},
                    {type:'item.completed',item:{type:'agent_message',id:'reply',text:answer}},
                    {type:'turn.completed',usage:{input_tokens:5,cached_input_tokens:0,output_tokens:2,reasoning_output_tokens:0}},
                ]) console.log(JSON.stringify(event));
            "#, question, answer, &index.to_string()]);
            let mut published = false;
            let mut stages = Vec::new();
            dispatch(&grant, &mut command, || false, &mut |event| {
                match event {
                    Progress::Stage { stage } => {
                        if stage == "context_saved" {
                            let saved = open(&grant.project, &grant.project_id, &grant.conversation_id).unwrap();
                            assert_eq!(saved.messages.last().unwrap().text, question);
                        }
                        stages.push(stage);
                    }
                    Progress::Progress { text } => {
                        let saved = open(&grant.project, &grant.project_id, &grant.conversation_id).unwrap();
                        assert_eq!(saved.messages.last().unwrap().text, text);
                        published = true;
                    }
                    Progress::Waiting | Progress::Activity { .. } | Progress::Timing { .. } => {}
                }
            }, false, false).unwrap();
            assert!(published);
            assert_eq!(stages, ["context_saved", "provider_starting"]);
            crate::open_project_inner(grant.project.to_str().unwrap()).unwrap();
            let saved = open(&grant.project, &grant.project_id, &grant.conversation_id).unwrap();
            assert_eq!(saved.messages.len(), (index + 1) * 2);
            assert_eq!(saved.messages.last().unwrap().text, answer);
            assert!(matches!(saved.turns[index].status, TurnStatus::Completed));
            assert_eq!(context::get_pins(&grant.project, &grant.project_id, &grant.conversation_id,
                &grant.token.to_string()).unwrap(), grant.evidence.pins);
        }
    }

    #[test]
    fn assistant_insert_failure_rolls_back_completion() {
        let (_root, grant) = setup();
        claim(&grant).unwrap();
        let conn = connected(&grant.project, &grant.project_id).unwrap();
        conn.execute_batch(
            "CREATE TRIGGER fixture_reject_assistant BEFORE INSERT ON conversation_messages
             WHEN NEW.role='assistant' BEGIN SELECT RAISE(ABORT, 'fixture write failure'); END;"
        ).unwrap();
        assert!(finish(&grant, Ok("The final answer.".into())).is_err());
        let stored = open(&grant.project, &grant.project_id, &grant.conversation_id).unwrap();
        assert_eq!(stored.messages.len(), 1);
        assert!(matches!(stored.turns[0].status, TurnStatus::Running));
        drop(conn);
        crate::open_project_inner(grant.project.to_str().unwrap()).unwrap();
        let recovered = open(&grant.project, &grant.project_id, &grant.conversation_id).unwrap();
        assert_eq!(recovered.messages.len(), 1);
        assert!(matches!(recovered.turns[0].status, TurnStatus::OutcomeUnknown));
    }

    #[test]
    fn schema_sixteen_upgrade_preserves_offline_messages() {
        let (_root, grant) = setup();
        let id = &grant.conversation_id;
        save_message(&grant.project, &grant.project_id, id, &Uuid::new_v4().to_string(), "Offline note").unwrap();
        let conn = connected(&grant.project, &grant.project_id).unwrap();
        conn.execute_batch("DROP TABLE conversation_evidence_pins; DROP TABLE conversation_context_selections;
            DROP TABLE conversation_provider_threads; PRAGMA user_version=16;").unwrap();
        drop(conn);
        crate::open_project_inner(grant.project.to_str().unwrap()).unwrap();
        let conn = connected(&grant.project, &grant.project_id).unwrap();
        conn.prepare("SELECT thread_id FROM conversation_provider_threads").unwrap();
        assert!(context::get(&grant.project, &grant.project_id, id).unwrap().is_empty());
        let stored = open(&grant.project, &grant.project_id, id).unwrap();
        assert_eq!(stored.messages[0].text, "Offline note");
        assert!(matches!(stored.turns[0].status, TurnStatus::LocalOnly));
    }

    #[test]
    fn reopen_quarantines_unfinished_binding_and_rejects_late_publication() {
        let (_root, grant) = setup();
        claim(&grant).unwrap();
        crate::open_project_inner(grant.project.to_str().unwrap()).unwrap();
        let reopened = open(&grant.project, &grant.project_id, &grant.conversation_id).unwrap();
        assert_eq!(reopened.messages.len(), 1);
        assert!(matches!(reopened.turns[0].status, TurnStatus::OutcomeUnknown));
        assert!(finish(&grant, Ok("Late response".into())).is_err());
    }

    #[test]
    fn stop_before_terminal_prevents_late_answer_and_preserves_user_message() {
        let (_root, grant) = setup();
        claim(&grant).unwrap();
        mark_stop(&grant.project, &grant.project_id, &grant.conversation_id, &grant.token.to_string()).unwrap();
        let detail = finish(&grant, Ok("Late response".into())).unwrap();
        assert_eq!(detail.messages.len(), 1);
        assert!(matches!(detail.turns[0].status, TurnStatus::Interrupted));
    }

    #[test]
    #[cfg(not(windows))]
    fn production_transport_requires_windows() {
        let result = start(|| panic!("Production release gate must run before launch"),
            "fixture", "fixture", "fixture", true, true, |_| {});
        assert_eq!(result.unwrap_err().code, "conversation_provider_unverified");
    }

    #[test]
    #[cfg(windows)]
    fn production_transport_rejects_missing_or_forged_consent() {
        let (_root, grant) = setup();
        let token = grant.token.to_string();
        for (consent, reload_disabled) in [(false, true), (true, false), (true, true)] {
            let result = start(|| Ok(grant.project.clone()), &grant.project_id, &grant.conversation_id,
                &token, consent, reload_disabled, |_| panic!("Turn must be rejected before provider preflight"));
            assert_eq!(result.unwrap_err().code, "conversation_consent_required");
        }
        assert!(open(&grant.project, &grant.project_id, &grant.conversation_id).unwrap().turns.is_empty());
    }
}
