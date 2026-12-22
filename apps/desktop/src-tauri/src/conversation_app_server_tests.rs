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
readline.createInterface({input:process.stdin}).on('line', line => {
    const {id,method,params,result,error} = JSON.parse(line);
    const reply = result => send({id,result});
    if (method === 'initialize') return reply({});
    if (method === 'initialized') return;
    if (method === 'config/read') return reply({config:{features:{goals:false}}});
    if (method === 'thread/read') return reply({thread:{id:threadId,cwd,ephemeral:false,modelProvider:'openai',status:{type:'notLoaded'}}});
    if (method === 'thread/turns/list') return reply({data:[turn('turn-1')],nextCursor:null});
    if (method === 'thread/start' || method === 'thread/resume') {
        if (params.approvalPolicy !== 'on-request' || params.approvalsReviewer !== 'user') process.exit(3);
        return reply({thread:{id:threadId,cwd,ephemeral:false,modelProvider:'openai',status:{type:'idle'},turns:[]},
            model:params.model,modelProvider:'openai',reasoningEffort:'low',serviceTier:'default',
            approvalPolicy:'on-request',approvalsReviewer:'user',sandbox,cwd,instructionSources:[],runtimeWorkspaceRoots:[cwd]});
    }
    if (method === 'thread/queue/list') return reply({data:[],nextCursor:null});
    if (method === 'turn/interrupt') {
        if (params.threadId !== threadId || params.turnId !== active) process.exit(4);
        done('interrupted');
        return reply({});
    }
    if (method === 'turn/start') {
        active = 'turn-' + (++turns + (mode === 'resume' ? 1 : 0));
        notify('turn/started',{threadId,turn:turn(active,'inProgress')});
        reply({turn:turn(active,'inProgress')});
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
            return send({id:22,method:'item/tool/call',params:{...scope(),itemId:'unknown-tool'}});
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
    resumed
        .agent_thread(
            "fixture-model",
            "low",
            Some(("thread-fixture", &turn_id, history_digest)),
        )
        .unwrap();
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
        )
        .unwrap();
    assert_eq!(snapshots, [""]);
    assert!(
        matches!(result, TurnOutcome::Completed{text,..} if text == "Codex withheld this response.")
    );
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
    );
    assert!(cleared);
    assert!(matches!(result, Ok(TurnOutcome::Completed{text,..}) if text == "continued"));
}

#[test]
fn conversation_app_server_sends_only_the_current_native_permission_decision() {
    let mut server = server("permission-decisions");
    server.agent_thread("fixture-model", "low", None).unwrap();
    let mut closed = Vec::new();
    let outcome = server.agent_turn(
        "thread-fixture",
        "synthetic",
        &AtomicBool::new(false),
        false,
        |event| {
            if let RenderEvent::PermissionClosed { id } = event {
                closed.push(id);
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
    ).unwrap();
    assert_eq!(closed, ["allow-request", "deny-request", "wider-request"]);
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
            |_| None
        ),
        Ok(TurnOutcome::Cancelled)
    );
    assert!(stopping.input.is_none());
}
