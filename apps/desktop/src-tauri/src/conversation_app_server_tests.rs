use super::*;

const FIXTURE: &str = r#"
const readline = require('node:readline');
const mode = process.argv[1];
const threadId = 'thread-fixture';
const cwd = process.cwd();
const sandbox = {type:'workspaceWrite',networkAccess:false,writableRoots:[]};
let turns = 0;
let active = '';
const scope = () => ({threadId, turnId:active});
const turn = (id,status='completed',items=[],view='summary') => ({id,status,items,itemsView:view,error:null});
const send = frame => process.stdout.write(JSON.stringify(frame)+'\n');
const notify = (method, params) => send({method,params});
const done = (status='completed') => notify('turn/completed',{threadId,turn:turn(active,status)});
const writeItem = (id,text,moderation=null) => notify('item/completed',{
    ...scope(),item:{id,type:'agentMessage',text,phase:'final_answer',moderation}
});
const ask = (id, availableDecisions, additional = {}) => send({
    id,method:'item/commandExecution/requestApproval',params:{
        ...scope(),itemId:id,kind:'command',cwd,command:'synthetic',availableDecisions,...additional
    }
});
// A scripted provider exercises tool routing and thread continuity. It does not infer intent.
const saved = {};
const query = (groups, title, measures = [{op:'sum',column:'Item_Outlet_Sales',alias:'revenue'}]) => ({
    tool:'dataforge_query', arguments:{dataset_id:'bigmart',source_fingerprint:'verified',title,
        request:{kind:'group',group_by:groups,aggregations:measures,limit:80}},
});
const reuse = (tool, key, additional = {}) => ({tool, get arguments() {
    if (!saved[key]) process.exit(13);
    return {result_id:saved[key], ...additional};
}});
const read = key => reuse('dataforge_list_results', key, {offset:0});
const present = key => reuse('dataforge_present_result', key);
const tiers = ['Outlet_Location_Type'];
const intentCases = [
    ['What can I do to improve this revenue realistically for every tier?',
        [{...query([...tiers,'Outlet_Type'], 'Revenue and outlet mix', [
            {op:'sum',column:'Item_Outlet_Sales',alias:'revenue'},
            {op:'distinct_count',column:'Outlet_Identifier',alias:'outlets'},
        ]), save:'mix'}],
        'Prioritize format-specific pilots. Type 1 sales per outlet are similar across tiers, so the totals reflect outlet mix and count.\n\n' +
        '| Tier | Pilot |\n| --- | --- |\n| Tier 1 | Test grocery essentials availability |\n' +
        '| Tier 2 | Test replenishment across comparable Type 1 outlets |\n| Tier 3 | Protect availability in the largest format |\n\n' +
        'Compare weekly sales and in-stock rates against comparable outlet-weeks. Costs, margins and transaction periods are unavailable.'],
    ['Which tier has the highest revenue?', [read('mix')], 'Tier 3, at 7.64M in the dataset’s units.'],
    ['Compare all tiers.', [read('mix')],
        '| Tier | Revenue | Outlets |\n| --- | ---: | ---: |\n| Tier 1 | 4.48M | 3 |\n| Tier 2 | 6.47M | 3 |\n| Tier 3 | 7.64M | 4 |'],
    ['Plot revenue by tier.', [{...query(tiers, 'Revenue by tier'), save:'tiers'},
        reuse('dataforge_create_chart', 'tiers', {title:'Revenue by tier',chart:{schema_version:1,kind:'bar',
            category:'Outlet_Location_Type',value:'revenue',x_label:'Tier',y_label:'Revenue',show_legend:false}})],
        'Tier 3 leads in total revenue.'],
    ['What should we improve?', [read('mix')],
        'Test grocery stock availability first. Compare matched outlet-weeks and collect dates and costs before assessing margin.'],
    ['Give me a complete breakdown.', [{...query([...tiers,'Item_Type'], 'Revenue by category'), save:'category'},
        present('mix'), present('category')], 'The two breakdowns cover outlet mix and product categories.'],
    ['What about grocery stores?', [read('mix')],
        'The saved outlet-format comparison includes one grocery store each in Tiers 1 and 3. Test essentials availability there before generalizing.'],
];
let intentStep = 0;
function nextIntentStep() {
    const [,steps,answer] = intentCases[turns-1];
    const step = steps[intentStep];
    if (!step) {
        writeItem('answer', answer);
        return done();
    }
    const id = `intent-${turns}-${intentStep}`;
    send({id,method:'item/tool/call',params:{...scope(),callId:id,tool:step.tool,
        arguments:step.arguments,supportedResultFormat:'structuredContent'}});
}
readline.createInterface({input:process.stdin}).on('line', line => {
    const {id,method,params,result,error} = JSON.parse(line);
    const reply = result => send({id,result});
    if (method === 'initialize') return reply({});
    if (method === 'initialized') return;
    if (method === 'config/read') return reply({config:{features:{goals:false}}});
    if (method === 'thread/read') return reply({thread:{id:threadId,cwd,ephemeral:false,modelProvider:'openai',status:{type:'notLoaded'}}});
    if (method === 'thread/turns/list') return reply({data:[turn('turn-1','completed', mode === 'resume' ? [
        {type:'fileChange',id:'patch-1',status:'completed',changes:[{kind:{type:'add'},path:'report.md',diff:'private'}]},
        {type:'reasoning',id:'private',summary:['private']}
    ] : [])],nextCursor:null});
    if (method === 'thread/start' || method === 'thread/resume') {
        if (params.approvalPolicy !== 'on-request' || params.approvalsReviewer !== 'user') process.exit(3);
        if (method === 'thread/start' && !params.dynamicTools?.some(tool => tool.name === 'dataforge_create_chart' && tool.inputSchema.properties.chart_id?.type === 'string')) process.exit(7);
        if (method === 'thread/start' && !params.dynamicTools?.some(tool => tool.name === 'dataforge_query' &&
            tool.inputSchema.properties.presentation?.enum.includes('supporting') &&
            !tool.inputSchema.required.includes('presentation'))) process.exit(7);
        if (method === 'thread/start' && !params.dynamicTools?.some(tool => tool.name === 'dataforge_present_result' &&
            tool.inputSchema.required.includes('result_id'))) process.exit(7);
        if (method === 'thread/start' && !params.dynamicTools?.some(tool => tool.name === 'dataforge_list_results' &&
            tool.inputSchema.properties.scope?.enum.includes('project') &&
            tool.inputSchema.properties.execution_id?.type === 'string' &&
            tool.inputSchema.properties.result_id?.type === 'string' &&
            tool.inputSchema.properties.offset?.type === 'integer' &&
            !tool.inputSchema.required.includes('result_id'))) process.exit(7);
        if (method === 'thread/start' && !params.dynamicTools?.some(tool => tool.name === 'dataforge_list_notebooks' &&
            tool.inputSchema.properties.notebook_id?.type === 'string')) process.exit(7);
        if (method === 'thread/start' && !params.dynamicTools?.some(tool => tool.name === 'dataforge_list_datasets' &&
            tool.inputSchema.properties.relationship_id?.type === 'string' &&
            tool.inputSchema.properties.action?.enum?.join(',') === 'profile,relationships,refresh,discover,validate' &&
            tool.inputSchema.additionalProperties === false)) process.exit(7);
        if (method === 'thread/resume' && 'dynamicTools' in params) process.exit(8);
        if (!['dataforge_create_chart', 'dataforge_present_result', 'Explicit user requests take precedence',
              'retain its measure, grouping and objective', 'Answer simple questions directly',
              'separate mix and scale from performance', 'Use currency only when established',
              'dataforge_list_notebooks', 'Metadata-only checks cannot prove content identity',
              'Distinguish user confirmation from validation', 'sample overlap never establish a join']
            .every(clause => params.developerInstructions?.includes(clause))) process.exit(9);
        return reply({thread:{id:threadId,cwd,ephemeral:false,modelProvider:'openai',status:{type:'idle'},turns:[]},
            model:params.model,modelProvider:'openai',reasoningEffort:params.config?.model_reasoning_effort,serviceTier:'default',
            approvalPolicy:'on-request',approvalsReviewer:'user',sandbox,cwd,instructionSources:[],runtimeWorkspaceRoots:[cwd]});
    }
    if (method === 'thread/queue/list') return reply({data:[],nextCursor:null});
    if (method === 'turn/interrupt') {
        if (params.threadId !== threadId || params.turnId !== active) process.exit(4);
        done('interrupted');
        return reply({});
    }
    if (method === 'turn/start') {
        if (['analytics','analytics-resume'].includes(mode) &&
            (params.effort !== 'high' || params.collaborationMode.settings.reasoning_effort !== 'high')) process.exit(31);
        active = 'turn-' + (++turns + (mode === 'resume' || mode === 'analytics-resume' ? 1 : 0));
        notify('turn/started',{threadId,turn:turn(active,'inProgress')});
        reply({turn:turn(active,'inProgress')});
        if (mode === 'activity') {
            const item = {type:'commandExecution',id:'read-1',status:'inProgress',command:'cat $SECRET',
                commandActions:[{type:'read',path:'/private/project/Sales.csv',name:'Sales.csv',command:'cat $SECRET'}]};
            notify('item/started',{...scope(),item});
            notify('item/completed',{...scope(),item:{...item,status:'completed',durationMs:34,exitCode:0,aggregatedOutput:'private'}});
            notify('item/completed',{...scope(),item:{type:'reasoning',id:'private',summary:['private']}});
            notify('turn/plan/updated',{...scope(),plan:[{step:'private',status:'pending'}]});
            notify('item/completed',{...scope(),item:{type:'mcpToolCall',id:'mcp-1',status:'failed',
                arguments:{token:'private'},error:{message:'private'}}});
            writeItem('answer','Done');
            return done();
        }
        if (mode === 'intent-sequence') {
            if (params.threadId !== threadId || params.input?.length !== 1 ||
                params.input[0].text !== intentCases[turns-1]?.[0]) process.exit(14);
            intentStep = 0;
            return nextIntentStep();
        }
        if (mode === 'stop') return;
        if (mode === 'permission-decisions') {
            return ask('allow-request', ['accept','acceptForSession','decline']);
        }
        if (mode === 'approval') {
            send({id:'approval-1',method:'item/commandExecution/requestApproval',params:{
                ...scope(),itemId:'tool',kind:'command',cwd,command:'synthetic',availableDecisions:['accept','decline']
            }});
            notify('serverRequest/resolved',{threadId,requestId:'approval-1'});
            writeItem('answer','continued');
            return done();
        }
        if (mode === 'unknown-request') {
            return send({id:22,method:'item/tool/future',params:{...scope(),itemId:'unknown-tool'}});
        }
        if (['analytics', 'analytics-resume', 'analytics-plan', 'analytics-foreign', 'analytics-stop'].includes(mode)) {
            return send({id:'tool-request',method:'item/tool/call',params:{
                ...scope(),threadId:mode === 'analytics-foreign' ? 'foreign-thread' : threadId,
                callId:'call-1',tool:'dataforge_create_chart',arguments:{result_id:'fixture-result'},
                ...(mode === 'analytics-resume' ? {} : {supportedResultFormat:'structuredContent'})
            }});
        }
        if (mode === 'foreign') {
            return notify('turn/completed',{threadId:'other-project',turn:turn(active)});
        }
        notify('item/agentMessage/delta',{...scope(),itemId:'answer',delta:'draft'});
        notify('turn/moderationMetadata',{...scope(),metadata:{unrelatedSchemaField:{nested:true},presentation:'new-value'}});
        if (mode === 'blocked') {
            notify('turn/moderationMetadata',{...scope(),metadata:{final_answer_moderation:{
                item_id:'answer',moderated:true,display:{mode:'block',version:1},promptWellbeingResults:[]
            }}});
            writeItem('answer','withheld fixture',{moderated:true,display:{mode:'block',version:1},promptWellbeingResults:[]});
        } else {
            notify('provider/futureObservation',{...scope(),payload:{a:[1,2]}});
            notify('rawResponseItem/completed',{...scope(),item:{type:'custom_tool_call'}});
            writeItem('answer','canonical reply',{moderated:false,display:null,promptWellbeingResults:[]});
        }
        return done();
    }
    if (id === 22 && error?.code === -32601 && result === undefined) {
        writeItem('answer','declined unsupported callback');
        return done();
    }
    if (id === 'tool-request') {
        if (mode === 'analytics' && (!result.success || result.structuredContent?.chart_id !== 'fixture-chart')) process.exit(9);
        if (mode === 'analytics-resume' && (!result.success || JSON.parse(result.contentItems?.[0]?.text).chart_id !== 'fixture-chart')) process.exit(10);
        if (mode === 'analytics-plan' && (result.success || !result.errorMessage?.includes('Plan mode'))) process.exit(11);
        if (!['analytics','analytics-resume','analytics-plan'].includes(mode)) process.exit(12);
        writeItem('answer','analytics fixture completed');
        return done();
    }
    if (mode === 'intent-sequence' && id === `intent-${turns}-${intentStep}`) {
        const step = intentCases[turns-1][1][intentStep++];
        if (!result?.success) process.exit(15);
        if (step.save) {
            if (!result.structuredContent?.result_id) process.exit(16);
            saved[step.save] = result.structuredContent.result_id;
        }
        return nextIntentStep();
    }
    if (mode === 'permission-decisions' && method === undefined && error === undefined) {
        const decision = (expected) => result?.decision === expected && Object.keys(result).length === 1;
        if (id === 'allow-request' && decision('accept')) {
            return ask('deny-request', ['accept','cancel']);
        }
        if (id === 'deny-request' && decision('cancel')) {
            return ask('wider-request', ['accept','decline'], {networkApprovalContext:{host:'fixture.invalid'}});
        }
        if (id === 'wider-request' && decision('decline')) {
            writeItem('answer','permission choices verified');
            return done();
        }
    }
    process.exit(5);
});
"#;

fn server(mode: &str) -> AppServer {
    let mut command = Command::new("node.exe");
    command
        .current_dir(std::env::temp_dir())
        .args(["-e", FIXTURE, mode]);
    AppServer::launch_native(command).unwrap()
}

fn run(server: &mut AppServer) -> Result<TurnOutcome> {
    server.agent_turn(
        "thread-fixture",
        "synthetic",
        &AtomicBool::new(false),
        false,
        |_| {},
        |_| None,
        |_| None,
    )
}

#[test]
fn conversation_app_server_routes_opaque_metadata_and_canonical_moderation() {
    let mut ordinary = server("ordinary");
    ordinary.agent_thread("fixture-model", "low", None).unwrap();
    let first = run(&mut ordinary).unwrap();
    let TurnOutcome::Completed {
        turn_id,
        text,
        history_digest,
    } = first
    else {
        panic!("no completion");
    };
    assert_eq!(text, "canonical reply");
    ordinary.shutdown();
    let mut resumed = server("resume");
    let restored = resumed
        .agent_thread(
            "fixture-model",
            "low",
            Some(("thread-fixture", &turn_id, history_digest)),
        )
        .unwrap();
    assert_eq!(restored.history_activity.len(), 1);
    let (turn, operation) = &restored.history_activity[0];
    assert_eq!(turn, "turn-1");
    assert_eq!(operation.item_id, "patch-1");
    assert!(operation.title.contains("report.md"));
    assert!(!format!("{operation:?}").contains("private"));
    assert!(
        matches!(run(&mut resumed), Ok(TurnOutcome::Completed{turn_id,..}) if turn_id == "turn-2")
    );

    let mut blocked = server("blocked");
    blocked.agent_thread("fixture-model", "low", None).unwrap();
    let mut snapshots = Vec::new();
    let result = blocked
        .agent_turn(
            "thread-fixture",
            "synthetic",
            &AtomicBool::new(false),
            false,
            |event| {
                if let RenderEvent::TextSnapshot { text, .. } = event {
                    snapshots.push(text);
                }
            },
            |_| None,
            |_| None,
        )
        .unwrap();
    assert_eq!(snapshots, [""]);
    assert!(
        matches!(result, TurnOutcome::Completed{text,..} if text == "Codex withheld this response.")
    );
}

#[test]
fn conversation_app_server_activity_uses_only_observable_metadata() {
    let mut server = server("activity");
    server.agent_thread("fixture-model", "low", None).unwrap();
    let mut operations = Vec::new();
    server.agent_turn(
        "thread-fixture", "synthetic", &AtomicBool::new(false), false,
        |event| {
            if let RenderEvent::Operation(op) = event {
                operations.push(op);
            }
        }, |_| None, |_| None,
    ).unwrap();
    assert_eq!(operations.len(), 4);
    assert_eq!(operations[0].item_id, operations[1].item_id);
    assert_eq!(operations[0].status, "running");
    assert_eq!(operations[1].status, "completed");
    assert_eq!(operations[1].duration_ms, Some(34));
    assert!(operations[1].title.contains("Sales.csv"));
    assert_eq!(operations[2].item_id, "plan:update");
    assert_eq!(operations[3].status, "failed");
    let snapshot = format!("{operations:?}");
    assert!(!snapshot.contains("private") && !snapshot.contains("SECRET"));
    let mut denied = json!({"type":"commandExecution","id":"denied","status":"declined",
        "commandActions":[{"type":"read","path":"C:/Users/private/.env"}]});
    let op = native_activity::operation(&denied, true).unwrap();
    assert_eq!(op.status, "denied");
    assert!(!op.title.contains(".env"));
    denied["status"] = json!("inProgress");
    assert!(native_activity::operation(&denied, true).is_none());
}

#[test]
fn conversation_app_server_uses_method_not_found_and_checks_terminal_thread() {
    let mut unknown = server("unknown-request");
    unknown.agent_thread("fixture-model", "low", None).unwrap();
    assert!(
        matches!(run(&mut unknown), Ok(TurnOutcome::Completed{text,..}) if text == "declined unsupported callback")
    );
    let mut foreign = server("foreign");
    foreign.agent_thread("fixture-model", "low", None).unwrap();
    assert_eq!(run(&mut foreign), Err(RpcError::Protocol));
    assert!(foreign.input.is_none());
}

#[test]
fn conversation_app_server_clears_resolved_approval_without_blocking_the_reader() {
    let mut approval = server("approval");
    approval.agent_thread("fixture-model", "low", None).unwrap();
    let (_decision, receiver) = mpsc::channel();
    let mut wait = Some(PendingPermission {
        id: "visible-approval".into(),
        receiver,
    });
    let mut cleared = false;
    let result = approval.agent_turn(
        "thread-fixture",
        "synthetic",
        &AtomicBool::new(false),
        false,
        |event| {
            if let RenderEvent::PermissionClosed { id } = event {
                cleared = id == "visible-approval";
            }
        },
        |request| {
            assert!(request.can_allow_once);
            wait.take()
        },
        |_| None,
    );
    assert!(cleared);
    assert!(matches!(result, Ok(TurnOutcome::Completed{text,..}) if text == "continued"));
}

#[test]
fn conversation_app_server_sends_only_the_current_native_permission_decision() {
    let mut server = server("permission-decisions");
    server.agent_thread("fixture-model", "low", None).unwrap();
    let mut closed = Vec::new();
    let mut decisions = Vec::new();
    let outcome = server.agent_turn(
        "thread-fixture",
        "synthetic",
        &AtomicBool::new(false),
        false,
        |event| {
            match event {
                RenderEvent::PermissionClosed { id } => closed.push(id),
                RenderEvent::Operation(op) => decisions.push((op.item_id, op.status)),
                _ => (),
            }
        },
        |request| {
            let id = request.request_id.as_str().unwrap();
            assert_eq!(request.can_allow_once, id != "wider-request");
            let decision = match id {
                "allow-request" | "wider-request" => PermissionDecision::AllowOnce,
                "deny-request" => PermissionDecision::Deny,
                _ => panic!("unexpected fixture request"),
            };
            let (sender, receiver) = mpsc::channel();
            sender.send(decision).unwrap();
            Some(PendingPermission { id: id.into(), receiver })
        },
        |_| None,
    ).unwrap();
    assert_eq!(closed, ["allow-request", "deny-request", "wider-request"]);
    assert_eq!(decisions, [
        ("approval:allow-request:allow-request".to_owned(), "granted".to_owned()),
        ("approval:deny-request:deny-request".to_owned(), "denied".to_owned()),
        ("approval:wider-request:wider-request".to_owned(), "denied".to_owned()),
    ]);
    assert!(matches!(outcome, TurnOutcome::Completed{text,..} if text == "permission choices verified"));
}

#[test]
fn conversation_app_server_interrupt_settles_from_terminal_before_ack() {
    let mut stopping = server("stop");
    stopping.agent_thread("fixture-model", "low", None).unwrap();
    let stop = AtomicBool::new(false);
    assert_eq!(
        stopping.agent_turn(
            "thread-fixture",
            "synthetic",
            &stop,
            false,
            |event| {
                if matches!(event, RenderEvent::Started { .. }) {
                    stop.store(true, Ordering::Release);
                }
            },
            |_| None,
            |_| None,
        ),
        Ok(TurnOutcome::Cancelled)
    );
    assert!(stopping.input.is_none());
}

#[test]
fn conversation_app_server_routes_native_tools_on_start_and_resume() {
    for mode in ["analytics", "analytics-resume", "analytics-plan", "analytics-foreign"] {
        let mut server = server(mode);
        let resume = (mode == "analytics-resume")
            .then(|| ("thread-fixture", "turn-1", checkpoint(base_digest(), "turn-1")));
        let effort = if matches!(mode, "analytics" | "analytics-resume") { "high" } else { "low" };
        server.agent_thread("fixture-model", effort, resume).unwrap();
        let mut called = 0;
        let outcome = server.agent_turn(
            "thread-fixture", "synthetic", &AtomicBool::new(false), mode == "analytics-plan",
            |_| {}, |_| None, |call| {
                called += 1;
                assert_eq!(call.name, "dataforge_create_chart");
                assert_eq!(call.arguments, json!({"result_id":"fixture-result"}));
                PendingTool::spawn(|_| Ok(json!({"chart_id":"fixture-chart"})))
            },
        );
        if mode == "analytics-foreign" {
            assert_eq!(outcome, Err(RpcError::Protocol));
        } else {
            assert!(matches!(outcome, Ok(TurnOutcome::Completed { text, .. }) if text == "analytics fixture completed"));
        }
        assert_eq!(called, usize::from(matches!(mode, "analytics" | "analytics-resume")));
    }
}

#[test]
fn conversation_app_server_replays_bigmart_intents_without_inference() {
    const QUERY: &str = "dataforge_query";
    const READ: &str = "dataforge_list_results";
    const CHART: &str = "dataforge_create_chart";
    const PRESENT: &str = "dataforge_present_result";
    let cases: [(&str, &[&str]); 7] = [
        ("What can I do to improve this revenue realistically for every tier?", &[QUERY]),
        ("Which tier has the highest revenue?", &[READ]),
        ("Compare all tiers.", &[READ]),
        ("Plot revenue by tier.", &[QUERY, CHART]),
        ("What should we improve?", &[READ]),
        ("Give me a complete breakdown.", &[QUERY, PRESENT, PRESENT]),
        ("What about grocery stores?", &[READ]),
    ];
    let mut server = server("intent-sequence");
    server.agent_thread("fixture-model", "low", None).unwrap();
    let mix_rows = json!([
        ["Tier 1", "Grocery Store", "180000", "1"],
        ["Tier 1", "Supermarket Type1", "4300000", "2"],
        ["Tier 2", "Supermarket Type1", "6470000", "3"],
        ["Tier 3", "Grocery Store", "190000", "1"],
        ["Tier 3", "Supermarket Type1", "2140000", "1"],
        ["Tier 3", "Supermarket Type2", "1860000", "1"],
        ["Tier 3", "Supermarket Type3", "3450000", "1"],
    ]);

    for (index, (question, expected_tools)) in cases.into_iter().enumerate() {
        let mut called = Vec::new();
        let outcome = server.agent_turn(
            "thread-fixture", question, &AtomicBool::new(false), false,
            |_| {}, |_| None, |call| {
                let position = called.len();
                let response = match call.name.as_str() {
                    QUERY => {
                        assert!(call.arguments.get("presentation").is_none());
                        let request = &call.arguments["request"];
                        let (id, grouping) = match index {
                            0 => {
                                assert_eq!(request["aggregations"][1]["op"], "distinct_count");
                                assert_eq!(request["aggregations"][1]["column"], "Outlet_Identifier");
                                ("saved-mix", json!(["Outlet_Location_Type", "Outlet_Type"]))
                            }
                            3 => ("saved-tiers", json!(["Outlet_Location_Type"])),
                            5 => ("saved-categories", json!(["Outlet_Location_Type", "Item_Type"])),
                            _ => panic!("unexpected new query for {question}"),
                        };
                        assert_eq!(request["group_by"], grouping);
                        assert_eq!(request["aggregations"][0]["column"], "Item_Outlet_Sales");
                        let mut response = json!({"result_id":id,"presentation":"supporting"});
                        if id == "saved-mix" { response["rows"] = mix_rows.clone(); }
                        response
                    }
                    READ => {
                        assert_eq!(call.arguments, json!({"result_id":"saved-mix","offset":0}));
                        json!({"result_id":"saved-mix","rows":mix_rows})
                    }
                    CHART => {
                        assert_eq!(call.arguments["result_id"], "saved-tiers");
                        assert_eq!(call.arguments["chart"]["category"], "Outlet_Location_Type");
                        json!({"chart_id":"saved-bar"})
                    }
                    PRESENT => {
                        let id = if position == 1 { "saved-mix" } else { "saved-categories" };
                        assert_eq!(call.arguments, json!({"result_id":id}));
                        json!({"result_id":id,"presentation":"inline"})
                    }
                    _ => panic!("unexpected tool: {}", call.name),
                };
                called.push(call.name);
                PendingTool::spawn(move |_| Ok(response))
            },
        );
        let TurnOutcome::Completed { turn_id, text, .. } = outcome.unwrap() else {
            panic!("scripted turn did not complete: {question}");
        };
        assert_eq!(turn_id, format!("turn-{}", index + 1));
        assert_eq!(called, expected_tools, "{question}");
        match index {
            0 => {
                assert!(text.starts_with("Prioritize format-specific pilots") && text.contains("outlet mix and count"));
                assert!(text.contains("weekly sales and in-stock rates") && text.contains("Costs, margins and transaction periods"));
                assert_eq!(text.lines().filter(|line| line.starts_with('|')).count(), 5);
            }
            1 => assert!(text.contains("Tier 3") && text.lines().count() == 1 && !text.contains('|')),
            2 => assert_eq!(text.lines().filter(|line| line.starts_with('|')).count(), 5),
            3 => assert!(!text.contains('|')),
            4 => assert!(text.contains("matched outlet-weeks")),
            5 => assert!(text.contains("outlet mix and product categories")),
            6 => assert!(text.contains("Tiers 1 and 3")),
            _ => unreachable!(),
        }
    }
}

#[test]
fn conversation_app_server_interrupt_cancels_pending_analytics_tool() {
    let mut server = server("analytics-stop");
    server.agent_thread("fixture-model", "low", None).unwrap();
    let stop = AtomicBool::new(false);
    let (finished, receive) = mpsc::channel();
    let outcome = server.agent_turn(
        "thread-fixture", "synthetic", &stop, false, |_| {}, |_| None,
        |_| {
            let finished = finished.clone();
            let pending = PendingTool::spawn(move |abort| {
                let deadline = Instant::now() + Duration::from_secs(2);
                while !abort.load(Ordering::Acquire) && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(5));
                }
                finished.send(abort.load(Ordering::Acquire)).unwrap();
                Err("fixture stopped".into())
            });
            stop.store(true, Ordering::Release);
            pending
        },
    );
    assert_eq!(outcome, Ok(TurnOutcome::Cancelled));
    assert!(receive.recv_timeout(Duration::from_secs(3)).unwrap());
}
